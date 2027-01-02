//! Floating-point arguments and return values of Microsoft x64 functions
//! in the pseudocode (semantic row 74).
//!
//! Each case is a function given by its instruction bytes. The expected
//! text is worked out from the listing beside the case and the Microsoft
//! x64 convention: the Nth argument is in the Nth integer register (RCX,
//! RDX, R8, R9) or in XMM N, and a floating-point result is in XMM0.
//! `before` is the same twin of row 72, which sweep profile v113 selected:
//! it reports such a value and renders none.
//!
//! The tests of `native` run the instructions on the processor the test
//! runs on and evaluate the value the text shows for the argument or the
//! return from the same inputs. The two must be equal bit for bit.

use super::callee_reads::FloatResults;
use super::calls::{ArgPlace, CalleeSource, FloatLane, NoCallees};
use super::hir::{Function, IssueKind, Terminator};
use super::pipeline::{GraphSideInfo, Output, SsaDocument, native};
use super::profile::{self, SemanticProfile};
use super::ssa_build::BuildOptions;
use super::{DecompilationStatus, emit};
use crate::analysis::{AnalysisStatus, Block, FunctionGraph};
use crate::ir::lift_function_for_schema;

const ENTRY: u64 = 0x1_4000_1000;

const RET: &[u8] = &[0xc3];
/// A direct call. Only the callee's name depends on where it stands.
const CALL: &[u8] = &[0xe8, 0x00, 0x10, 0x00, 0x00];

/// A PE32+ x86-64 graph: blocks of instruction bytes laid out one after
/// another from `ENTRY`, each with the indexes of its successor blocks.
fn graph(blocks: &[(&[&[u8]], &[usize])]) -> FunctionGraph {
    let mut graph = super::macho_cleanup::tests::fixture();
    graph.architecture = "x86_64".to_owned();
    graph.format = "pe".to_owned();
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

/// One block that ends in a return or, after a call, in a return.
fn block(instructions: &[&[u8]]) -> FunctionGraph {
    graph(&[(instructions, &[])])
}

struct Run {
    output: Output,
}

impl Run {
    fn text(&self) -> String {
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

    /// The floating-point issues, as (kind, address).
    fn float_issues(&self) -> Vec<(IssueKind, u64)> {
        self.function()
            .issues
            .iter()
            .filter(|issue| {
                matches!(
                    issue.kind,
                    IssueKind::FloatReturnNotRendered | IssueKind::FloatCallArgumentNotRendered
                )
            })
            .map(|issue| (issue.kind, issue.address.unwrap()))
            .collect()
    }

    /// The statements of the text: without the header comments, the
    /// signature and the closing brace.
    fn body(&self) -> Vec<String> {
        self.text()
            .lines()
            .filter(|line| line.starts_with("    "))
            .map(|line| line.trim().to_owned())
            .collect()
    }

    /// The signature line, without its opening brace.
    fn signature(&self) -> String {
        self.text()
            .lines()
            .find(|line| line.ends_with(" {") && !line.starts_with(' '))
            .unwrap_or_default()
            .trim_end_matches(" {")
            .to_owned()
    }
}

fn run_with(graph: &FunctionGraph, profile: &'static SemanticProfile) -> Run {
    run_with_callees(graph, profile, &NoCallees)
}

fn run_with_callees(
    graph: &FunctionGraph,
    profile: &'static SemanticProfile,
    callees: &dyn CalleeSource,
) -> Run {
    let options = BuildOptions {
        call_results: true,
        ..BuildOptions::default()
    };
    let ir = lift_function_for_schema(graph, profile.ir_schema);
    let side = GraphSideInfo::for_semantics(graph, profile, callees);
    Run {
        output: native(ir, side, profile, &options, callees),
    }
}

/// A source whose every callee writes XMM0 and XMM1 on every path that
/// returns: after a direct call they hold its results.
struct Writes;

impl CalleeSource for Writes {
    fn float_results(
        &self,
        _address: u64,
        _convention: crate::ir::CallConvention,
    ) -> Option<FloatResults> {
        Some(FloatResults {
            written: 0b11,
            ..Default::default()
        })
    }
}

/// The dispatcher these tests read the text of: `current()` before the
/// inferred-types layer, whose own tests cover how it prints the same
/// values (`emit_text_inferred_tests`).
fn dispatcher() -> &'static SemanticProfile {
    profile::before_inferred_types()
}

/// Under the profile the dispatcher selects for the graph: a twin of row 74.
fn run(graph: &FunctionGraph) -> Run {
    let selected = profile::for_graph(dispatcher(), graph);
    assert!(selected.renders_xmm_values(), "{}", selected.id);
    run_with(graph, selected)
}

/// [`run`], with a source whose callees write their results ([`Writes`]).
fn run_writing(graph: &FunctionGraph) -> Run {
    let selected = profile::for_graph(dispatcher(), graph);
    assert!(selected.renders_xmm_values(), "{}", selected.id);
    run_with_callees(graph, selected, &Writes)
}

/// Under the same twin of row 72.
fn run_before(graph: &FunctionGraph) -> Run {
    let selected = profile::for_graph(dispatcher(), graph);
    let before = profile::profile(
        selected.id - profile::X86_FLOAT_VALUES_PROFILE + profile::X86_PACKED_CONVERT_PROFILE,
    )
    .expect("the twin of row 72");
    assert!(before.reports_unrendered_xmm_results() && !before.renders_xmm_values());
    assert_eq!(before.passes, selected.passes);
    assert_eq!(before.ir_schema, selected.ir_schema);
    run_with(graph, before)
}

use IssueKind::{FloatCallArgumentNotRendered as Argument, FloatReturnNotRendered as Return};

/// A function row 72 reports and row 74 renders: partial with `issue`
/// before, complete without a floating-point issue after, with this
/// signature and these statements.
#[track_caller]
fn rendered(graph: &FunctionGraph, issue: (IssueKind, u64), signature: &str, body: &[&str]) -> Run {
    shown(graph, issue, signature, body, DecompilationStatus::Complete)
}

/// As [`rendered`], where the body reads XMM0 and the header shows RCX in
/// its position: partial for that alone.
#[track_caller]
fn rendered_without_xmm0(
    graph: &FunctionGraph,
    issue: (IssueKind, u64),
    signature: &str,
    body: &[&str],
) {
    let run = shown(graph, issue, signature, body, DecompilationStatus::Partial);
    let reasons: Vec<&str> = run
        .output
        .decompilation
        .unknowns
        .iter()
        .map(|unknown| unknown.reason.as_str())
        .collect();
    assert_eq!(
        reasons,
        ["xmm0 is read before the code sets it, and no recovered parameter carries it"],
        "{}",
        run.text()
    );
}

#[track_caller]
fn shown(
    graph: &FunctionGraph,
    issue: (IssueKind, u64),
    signature: &str,
    body: &[&str],
    status: DecompilationStatus,
) -> Run {
    let before = run_before(graph);
    assert_eq!(
        before.status(),
        DecompilationStatus::Partial,
        "{}",
        before.text()
    );
    assert_eq!(before.float_issues(), [issue], "{}", before.text());
    let after = run(graph);
    assert_eq!(after.float_issues(), [], "{}", after.text());
    assert_eq!(after.status(), status, "{}", after.text());
    assert_eq!(after.signature(), signature, "{}", after.text());
    assert_eq!(after.body(), body, "{}", after.text());
    after
}

/// A function whose value row 74 cannot place: partial with `issue` under
/// both rows, and the same text.
#[track_caller]
fn kept(graph: &FunctionGraph, issue: (IssueKind, u64)) -> Run {
    let before = run_before(graph);
    let after = run(graph);
    assert_eq!(before.float_issues(), [issue], "{}", before.text());
    assert_eq!(after.float_issues(), [issue], "{}", after.text());
    assert_eq!(
        after.status(),
        DecompilationStatus::Partial,
        "{}",
        after.text()
    );
    assert_eq!(after.text(), before.text());
    after
}

#[test]
fn a_floating_point_return_is_shown_with_the_lane_its_writer_gives() {
    // cvtsi2sd xmm0, ecx; ret: a double made from the first argument.
    rendered(
        &block(&[&[0xf2, 0x0f, 0x2a, 0xc1], RET]),
        (Return, ENTRY),
        "double sub_140001000(uint64_t rcx)",
        &["return (double)(int32_t)(uint32_t)rcx;"],
    );
    // movss xmm0, [rcx]; ret: the load is the lane.
    rendered(
        &block(&[&[0xf3, 0x0f, 0x10, 0x01], RET]),
        (Return, ENTRY),
        "float sub_140001000(uint64_t rcx)",
        &["return *(float*)rcx;"],
    );
    // movss xmm0, [rcx]; addss xmm0, xmm1; ret: the second parameter
    // arrives in XMM1, which the text reads only for its low lane: a
    // `float`.
    rendered(
        &block(&[&[0xf3, 0x0f, 0x10, 0x01], &[0xf3, 0x0f, 0x58, 0xc1], RET]),
        (Return, ENTRY + 4),
        "float sub_140001000(uint64_t rcx, float xmm1 /*~*/)",
        &["return *(float*)rcx + xmm1;"],
    );
    // mov rax, [rcx]; movss xmm0, [rax+8]; ret: the load reads RAX, so
    // what RAX holds at the return is a leftover and XMM0 is the result.
    // Row 72 showed the leftover as the result.
    let graph = block(&[&[0x48, 0x8b, 0x01], &[0xf3, 0x0f, 0x10, 0x40, 0x08], RET]);
    assert_eq!(run_before(&graph).body(), ["return *(uint64_t*)rcx;"]);
    rendered(
        &graph,
        (Return, ENTRY + 3),
        "float sub_140001000(uint64_t rcx)",
        &["return *(float*)(*(uint64_t*)rcx + 8);"],
    );
    // movss xmm0, [rcx]; xorps xmm0, [rdx]; ret: what RDX points to is
    // no constant the image holds, so nothing proves it a sign mask: its
    // upper lanes may be a vector's, and the register is shown whole.
    rendered(
        &block(&[&[0xf3, 0x0f, 0x10, 0x01], &[0x0f, 0x57, 0x02], RET]),
        (Return, ENTRY + 4),
        "/*xmm0*/ uint128_t sub_140001000(uint64_t rcx, uint64_t rdx)",
        &["return /*xmm0*/ (uint128_t)*(uint32_t*)rcx ^ *(uint128_t*)rdx;"],
    );
}

#[test]
fn a_double_in_the_third_position_stands_between_the_integer_arguments() {
    // mov ecx, 1; mov edx, 2; movsd xmm2, [r8]; mov r9d, 4; call; ret:
    // integers in positions 0, 1 and 3, a double in position 2. R8 is the
    // address the double is loaded from and is not set for the call.
    let graph = block(&[
        &[0xb9, 1, 0, 0, 0],
        &[0xba, 2, 0, 0, 0],
        &[0xf2, 0x41, 0x0f, 0x10, 0x10],
        &[0x41, 0xb9, 4, 0, 0, 0],
        CALL,
        RET,
    ]);
    assert_eq!(
        run_before(&graph).body(),
        ["return /*?*/ sub_14000201a(1, 2, r8, 4) /* arguments inferred */;"]
    );
    let after = rendered(
        &graph,
        (Argument, ENTRY + 10),
        "/*?*/ uint64_t sub_140001000(uint64_t rcx, uint64_t rdx, uint64_t r8)",
        &["return /*?*/ sub_14000201a(1, 2, /*double*/ *(double*)r8, 4) /* arguments inferred */;"],
    );
    let function = after.function();
    let [call] = after
        .output
        .emitted
        .as_ref()
        .unwrap()
        .calls
        .calls
        .as_slice()
    else {
        panic!("expected one call")
    };
    let places: Vec<(String, Option<FloatLane>)> = call
        .args
        .iter()
        .map(|arg| match arg.place {
            ArgPlace::Register(var) => (function.var_name(var), arg.float),
            ArgPlace::Stack { offset } => (format!("stack_{offset:x}"), arg.float),
        })
        .collect();
    assert_eq!(
        places,
        [
            ("rcx".to_owned(), None),
            ("rdx".to_owned(), None),
            ("xmm2".to_owned(), Some(FloatLane::Double)),
            ("r9".to_owned(), None),
        ]
    );
}

#[test]
fn a_float_widened_to_a_double_is_the_argument_of_the_call() {
    // cvtss2sd xmm0, xmm0; call; ret: the function's own float parameter,
    // widened, is the callee's double argument.
    rendered(
        &block(&[&[0xf3, 0x0f, 0x5a, 0xc0], CALL, RET]),
        (Argument, ENTRY),
        "/*?*/ uint64_t sub_140001000(float xmm0 /*~*/)",
        &["return /*?*/ sub_140002009(/*double*/ (double)xmm0) /* arguments inferred */;"],
    );
    // cvtss2sd xmm1, xmm0; call; ret: the double is the second argument.
    // The first position holds what the function received there; RCX is
    // shown for it, as for any position before the last one set. The
    // conversion reads the function's own first parameter, so that is a
    // number: RCX only holds what the caller left. It keeps XMM1's other
    // lanes, which the argument (its low lane) does not read.
    rendered(
        &block(&[&[0xf3, 0x0f, 0x5a, 0xc8], CALL, RET]),
        (Argument, ENTRY),
        "/*?*/ uint64_t sub_140001000(float xmm0 /*~*/)",
        &["return /*?*/ sub_140002009(rcx, /*double*/ (double)xmm0) /* arguments inferred */;"],
    );
}

#[test]
fn a_register_handed_on_whole_is_shown_under_its_name() {
    // movaps xmm1, xmm0; call; ret: the function's first XMM parameter as
    // the second argument. Nothing says which lane it holds.
    rendered_without_xmm0(
        &block(&[&[0x0f, 0x28, 0xc8], CALL, RET]),
        (Argument, ENTRY),
        "/*?*/ uint64_t sub_140001000(uint64_t rcx)",
        &["return /*?*/ sub_140002008(rcx, /*xmm1*/ xmm0) /* arguments inferred */;"],
    );
    // xorps xmm1, xmm1; call; ret: zero, as a float or as a double.
    rendered(
        &block(&[&[0x0f, 0x57, 0xc9], CALL, RET]),
        (Argument, ENTRY),
        "/*?*/ uint64_t sub_140001000(uint64_t rcx)",
        &["return /*?*/ sub_140002008(rcx, /*xmm1*/ 0) /* arguments inferred */;"],
    );
    // call; movaps xmm6, xmm0; call; movaps xmm0, xmm6; ret: the first
    // callee's XMM0 result, kept across the second call and returned,
    // where the callee is known to write XMM0.
    let graph = block(&[CALL, &[0x0f, 0x28, 0xf0], CALL, &[0x0f, 0x28, 0xc6], RET]);
    let before = run_before(&graph);
    assert_eq!(
        before.float_issues(),
        [(Return, ENTRY + 13)],
        "{}",
        before.text()
    );
    let after = run_writing(&graph);
    assert_eq!(after.float_issues(), [], "{}", after.text());
    assert_eq!(
        after.status(),
        DecompilationStatus::Complete,
        "{}",
        after.text()
    );
    assert_eq!(after.signature(), "/*xmm0*/ uint128_t sub_140001000()");
    assert_eq!(
        after.body(),
        [
            "sub_140002005(?);",
            "uint128_t v1 = __result_xmm0();",
            "sub_14000200d(?);",
            "return /*xmm0*/ v1;",
        ]
    );
    // Where nothing says what the callee leaves in XMM0 (a callee GCC's
    // -fipa-ra knows may leave the caller's value there), the result is
    // not shown and the function is partial.
    let after = run(&graph);
    assert_eq!(
        after.float_issues(),
        [(Return, ENTRY + 13)],
        "{}",
        after.text()
    );
    assert_eq!(
        after.status(),
        DecompilationStatus::Partial,
        "{}",
        after.text()
    );
    assert!(!after.text().contains("__result_xmm0"), "{}", after.text());
}

#[test]
fn a_variadic_call_that_loads_both_registers_shows_the_value_once() {
    // movsd xmm1, [rdx]; movq rdx, xmm1; call; ret: the copy a variadic
    // callee needs. RDX carries the same bits and is the argument shown;
    // nothing is hidden, under either row, and the text is the same.
    let graph = block(&[
        &[0xf2, 0x0f, 0x10, 0x0a],
        &[0x66, 0x48, 0x0f, 0x7e, 0xca],
        CALL,
        RET,
    ]);
    let (before, after) = (run_before(&graph), run(&graph));
    assert_eq!(after.status(), DecompilationStatus::Complete);
    assert_eq!(after.float_issues(), []);
    assert_eq!(after.text(), before.text());
    assert_eq!(
        after.body(),
        ["return /*?*/ sub_14000200e(rcx, *(uint64_t*)rdx) /* arguments inferred */;"]
    );
    // movsd xmm1, [r8]; mov rdx, [r9]; call; ret: both registers of the
    // second position are loaded for the call alone, from different
    // places. Which of the two the callee takes is not known: the text
    // marks the integer register, names the other one beside it, and the
    // function keeps its reason.
    let after = run(&block(&[
        &[0xf2, 0x41, 0x0f, 0x10, 0x08],
        &[0x49, 0x8b, 0x11],
        CALL,
        RET,
    ]));
    assert_eq!(after.float_issues(), [(Argument, ENTRY)]);
    assert_eq!(after.status(), DecompilationStatus::Partial);
    assert_eq!(
        after.body(),
        [
            "return /*?*/ sub_14000200d(rcx, /*?*/ *(uint64_t*)r9 /* or xmm1=*(double*)r8 */) /* arguments inferred */;"
        ]
    );
}

#[test]
fn a_value_that_cannot_be_placed_stays_partial_with_its_reason() {
    // cvtsi2sd xmm0, ecx; mov eax, 1; ret: a value in XMM0 and one in RAX,
    // each made for the return alone. The convention returns one of them.
    let after = kept(
        &block(&[&[0xf2, 0x0f, 0x2a, 0xc1], &[0xb8, 1, 0, 0, 0], RET]),
        (Return, ENTRY),
    );
    assert_eq!(after.body(), ["return 1;"]);
    // test ecx, ecx; jz ret; cvtsi2sd xmm0, ecx; ret: on the path that
    // jumps, XMM0 still holds what the function was entered with.
    kept(
        &graph(&[
            (&[&[0x85, 0xc9], &[0x74, 0x04]], &[1, 2]),
            (&[&[0xf2, 0x0f, 0x2a, 0xc1]], &[2]),
            (&[RET], &[]),
        ]),
        (Return, ENTRY + 4),
    );
    // cvtdq2pd xmm0, xmm0; ret: a packed conversion leaves two doubles,
    // or MSVC's scalar conversion one. No caller reads the other, so the
    // low lane is returned, marked as uncertain.
    rendered(
        &block(&[&[0xf3, 0x0f, 0xe6, 0xc0], RET]),
        (Return, ENTRY),
        "/*?*/ double sub_140001000(__m128i xmm0)",
        &["return /*?*/ (double)(int32_t)xmm0;"],
    );
    // movups xmm0, [rcx]; ret: sixteen bytes, of no known lane.
    kept(&block(&[&[0x0f, 0x10, 0x01], RET]), (Return, ENTRY));
    // call; movss xmm1, xmm6; call; ret: neither register of the first
    // position is known after the first call, so the second position
    // cannot be placed.
    // The call says which register it is.
    let graph = block(&[CALL, &[0xf3, 0x0f, 0x10, 0xce], CALL, RET]);
    let after = run(&graph);
    assert_eq!(after.float_issues(), [(Argument, ENTRY + 5)]);
    assert_eq!(after.status(), DecompilationStatus::Partial);
    let shown = after.text().matches("(? /* xmm1 not shown */)").count();
    assert_eq!(shown, 1, "{}", after.text());
}

#[test]
fn a_function_without_such_a_value_keeps_its_profile_and_text() {
    // lea eax, [rcx+rdx]; ret: no XMM register. Neither row is selected.
    let graph = block(&[&[0x8d, 0x04, 0x11], RET]);
    let selected = profile::for_graph(profile::current(), &graph);
    assert!(!selected.renders_xmm_values() && !selected.reports_unrendered_xmm_results());
    // cvtsi2sd xmm0, ecx; movq rax, xmm0; ret: the value leaves through
    // RAX. Row 74 is selected, observes nothing more and prints the text
    // of row 72.
    let graph = block(&[
        &[0xf2, 0x0f, 0x2a, 0xc1],
        &[0x66, 0x48, 0x0f, 0x7e, 0xc0],
        RET,
    ]);
    let (before, after) = (run_before(&graph), run(&graph));
    assert_eq!(after.status(), DecompilationStatus::Complete);
    assert_eq!(after.text(), before.text());
    assert!(
        after
            .function()
            .blocks
            .iter()
            .all(|block| match &block.term {
                Terminator::Return { values, .. } =>
                    emit::float_returned(after.function(), values).is_none(),
                _ => true,
            })
    );
}

#[test]
fn a_register_an_instruction_read_is_an_argument_or_a_temporary() {
    // movss xmm1, [rcx]; movss xmm0, [rdx]; addss xmm0, xmm1; call; ret:
    // XMM1 was read into the sum, which is the argument. Nothing shows a
    // second position, so XMM1 is a temporary of the sum and is shown
    // there. Row 72 reported both registers.
    let graph = block(&[
        &[0xf3, 0x0f, 0x10, 0x09],
        &[0xf3, 0x0f, 0x10, 0x02],
        &[0xf3, 0x0f, 0x58, 0xc1],
        CALL,
        RET,
    ]);
    assert_eq!(
        run_before(&graph).float_issues(),
        [(Argument, ENTRY), (Argument, ENTRY + 8)]
    );
    let after = run(&graph);
    assert_eq!(
        after.status(),
        DecompilationStatus::Complete,
        "{}",
        after.text()
    );
    assert_eq!(after.float_issues(), []);
    assert_eq!(
        after.body(),
        [
            "return /*?*/ sub_140002011(/*float*/ *(float*)rdx + *(float*)rcx) /* arguments inferred */;",
        ]
    );
    // movss xmm3, [rcx]; movaps xmm0, xmm3; call; ret: the same with a
    // copy. XMM3 does not make the call one of four arguments.
    let after = run(&block(&[
        &[0xf3, 0x0f, 0x10, 0x19],
        &[0x0f, 0x28, 0xc3],
        CALL,
        RET,
    ]));
    assert_eq!(
        after.status(),
        DecompilationStatus::Complete,
        "{}",
        after.text()
    );
    assert_eq!(
        after.body(),
        ["return /*?*/ sub_14000200c(/*float*/ *(float*)rcx) /* arguments inferred */;"]
    );
    // movss xmm0, [rcx]; movaps xmm1, xmm0; mulss xmm1, [rdx]; call; ret:
    // XMM1 is the second argument, so the call has a first one. XMM0 was
    // read into the product and may be its temporary, or the first
    // argument; so may RCX, which still holds what the function received.
    // The text shows RCX as uncertain with XMM0 named beside it, and the
    // function keeps XMM0's issue.
    let after = run(&block(&[
        &[0xf3, 0x0f, 0x10, 0x01],
        &[0x0f, 0x28, 0xc8],
        &[0xf3, 0x0f, 0x59, 0x0a],
        CALL,
        RET,
    ]));
    assert_eq!(
        after.status(),
        DecompilationStatus::Partial,
        "{}",
        after.text()
    );
    assert_eq!(after.float_issues(), [(Argument, ENTRY)]);
    assert_eq!(
        after.body(),
        [
            "float v1 = *(float*)rcx;",
            "return /*?*/ sub_140002010(/*?*/ rcx /* or xmm0=v1 */, /*float*/ v1 * *(float*)rdx) /* arguments inferred */;",
        ]
    );
    // call; movss xmm0, [rbx]; movaps xmm1, xmm0; mulss xmm1, [rdi]; call;
    // ret: the same after a call, which leaves RCX unknown. XMM0 is shown
    // as an argument the callee may not take. The code loads [rbx] once for
    // both arguments.
    let after = run(&block(&[
        CALL,
        &[0xf3, 0x0f, 0x10, 0x03],
        &[0x0f, 0x28, 0xc8],
        &[0xf3, 0x0f, 0x59, 0x0f],
        CALL,
        RET,
    ]));
    assert_eq!(
        after.status(),
        DecompilationStatus::Complete,
        "{}",
        after.text()
    );
    assert_eq!(after.float_issues(), []);
    assert_eq!(
        after.body(),
        [
            "sub_140002005(?);",
            "float v1 = *(float*)rbx;",
            "return /*?*/ sub_140002015(/*?*/ /*float*/ v1, /*float*/ v1 * *(float*)rdi) /* arguments inferred */;",
        ]
    );
}

/// `void f(S *p) { p->c = p->b; g(p, p->x); }` with a `g(S *, float)` that
/// ignores its second parameter and hands the position on to a function that
/// may take either register: its text lists RDX. XMM1 was loaded for the
/// call and nothing reads it, RDX was read by the store: the number is the
/// argument. Where RDX was set for the call too, the callee's text decides.
#[test]
fn a_number_put_there_for_the_call_is_the_argument_the_callee_ignores() {
    struct HandsOn;
    impl CalleeSource for HandsOn {
        fn argument_reads(
            &self,
            _address: u64,
            _convention: crate::ir::CallConvention,
        ) -> Option<u32> {
            Some(0b1)
        }

        fn argument_uses(
            &self,
            _address: u64,
            _convention: crate::ir::CallConvention,
        ) -> super::callee_reads::ArgumentUses {
            super::callee_reads::ArgumentUses {
                listed: 0b11,
                ..Default::default()
            }
        }
    }
    // movss xmm1, [rcx+28h]
    const NUMBER: &[u8] = &[0xf3, 0x0f, 0x10, 0x49, 0x28];
    let call = |instructions: &[&[u8]]| {
        let graph = block(instructions);
        let text = run_with_callees(&graph, profile::for_graph(dispatcher(), &graph), &HandsOn);
        let text = text.text();
        let line = text
            .lines()
            .find(|line| line.starts_with("    ") && line.contains("sub_140002"));
        line.unwrap_or_else(|| panic!("{text}"))
            .replace("/*?*/ ", "")
    };
    // mov edx, [rcx+8]; mov [rcx+0ch], edx
    let line = call(&[&[0x8b, 0x51, 0x08], &[0x89, 0x51, 0x0c], NUMBER, CALL, RET]);
    assert!(line.contains("(rcx, /*float*/ "), "{line}");
    // mov edx, 5
    let line = call(&[&[0xba, 0x05, 0x00, 0x00, 0x00], NUMBER, CALL, RET]);
    assert!(line.contains("(rcx, 5"), "{line}");
}

#[test]
fn a_method_hands_this_on_beside_a_float_computed_in_xmm0() {
    // test r8d, r8d; je B2; movd xmm1, edx; movd xmm0, r8d; cvtdq2ps xmm1,
    // xmm1; cvtdq2ps xmm0, xmm0; divss xmm1, xmm0; jmp B3; B2: movss xmm1,
    // [rcx+8]; B3: mov rax, [rcx]; jmp [rax+8] (from a private x64 DLL,
    // shortened): XMM0 is the divisor on one path and the entry value on
    // the other. A virtual call takes `this` in RCX and the quotient in
    // XMM1; a static one may take a float in XMM0 instead.
    let graph = graph(&[
        (&[&[0x45, 0x85, 0xc0], &[0x74, 0x15]], &[1, 2]),
        (
            &[
                &[0x66, 0x0f, 0x6e, 0xca],
                &[0x66, 0x41, 0x0f, 0x6e, 0xc0],
                &[0x0f, 0x5b, 0xc9],
                &[0x0f, 0x5b, 0xc0],
                &[0xf3, 0x0f, 0x5e, 0xc8],
                &[0xeb, 0x05],
            ],
            &[3],
        ),
        (&[&[0xf3, 0x0f, 0x10, 0x49, 0x08]], &[3]),
        (&[&[0x48, 0x8b, 0x01], &[0xff, 0x60, 0x08]], &[]),
    ]);
    let after = run(&graph);
    // Which of RCX and XMM0 the callee takes first is not known here: the
    // text shows RCX, and XMM0 keeps its issue (`cvtdq2ps xmm0, xmm0`).
    assert_eq!(
        after.float_issues(),
        [(Argument, ENTRY + 17)],
        "{}",
        after.text()
    );
    assert_eq!(
        after.status(),
        DecompilationStatus::Partial,
        "{}",
        after.text()
    );
    let body = after.body();
    let call = body.last().unwrap();
    assert!(call.contains("(rcx, /*float*/ "), "{}", after.text());
}

#[test]
fn a_value_that_is_an_argument_on_one_path_and_returned_on_the_other() {
    // movss xmm0, [rcx]; test edx, edx; jz ret; call; ret: the float is
    // the callee's argument where the call runs and the result where it
    // does not; after the call XMM0 holds what the callee left there,
    // here its result ([`Writes`]). The definition takes the lane the
    // float path gives: the callee's result is handed on whole and says
    // nothing against it.
    let graph = graph(&[
        (
            &[&[0xf3, 0x0f, 0x10, 0x01], &[0x85, 0xd2], &[0x74, 0x05]],
            &[1, 2],
        ),
        (&[CALL], &[2]),
        (&[RET], &[]),
    ]);
    assert_eq!(
        run_before(&graph).float_issues(),
        [(Return, ENTRY), (Argument, ENTRY)]
    );
    // Where nothing says what the callee leaves in XMM0, what the call path
    // returns is unknown and the function is partial.
    let unknown = run(&graph);
    assert_eq!(
        unknown.status(),
        DecompilationStatus::Partial,
        "{}",
        unknown.text()
    );
    assert!(
        !unknown.text().contains("__result_xmm0"),
        "{}",
        unknown.text()
    );
    let after = run_writing(&graph);
    assert_eq!(
        after.status(),
        DecompilationStatus::Complete,
        "{}",
        after.text()
    );
    assert_eq!(after.float_issues(), []);
    assert_eq!(
        after.signature(),
        "float sub_140001000(uint64_t rcx, uint64_t rdx)"
    );
    assert_eq!(
        after.body(),
        [
            "float v1 = *(float*)rcx;",
            "float v2 = v1;",
            "if ((uint32_t)rdx == 0) return v2;",
            "v2 = sub_14000200d(/*float*/ v1) /* arguments inferred */;",
            "return v2;",
        ]
    );
}

/// The translation check of `eval` (the IR run against the emitted tree
/// from the same seeded state) on functions whose floating-point values
/// are moved and loaded, which that evaluator models: what the tree shows
/// for an XMM argument or for the return is what the IR leaves there.
#[test]
fn the_translation_check_accepts_the_values_the_tree_shows() {
    use super::eval::{self, Event};
    use crate::ssa::Variable;
    let xmm = |index: usize| format!("xmm{index}");
    // (instructions, the XMM argument registers the call shows, whether
    // the return shows XMM0)
    type Case = (&'static [&'static [u8]], &'static [usize], bool);
    let cases: [Case; 5] = [
        // movss xmm0, [rcx]; ret
        (&[&[0xf3, 0x0f, 0x10, 0x01], RET], &[], true),
        // movaps xmm0, xmm3; ret
        (&[&[0x0f, 0x28, 0xc3], RET], &[], true),
        // mov ecx, 1; mov edx, 2; movsd xmm2, [r8]; mov r9d, 4; call; ret
        (
            &[
                &[0xb9, 1, 0, 0, 0],
                &[0xba, 2, 0, 0, 0],
                &[0xf2, 0x41, 0x0f, 0x10, 0x10],
                &[0x41, 0xb9, 4, 0, 0, 0],
                CALL,
                RET,
            ],
            &[2],
            false,
        ),
        // movaps xmm1, xmm0; movss xmm0, [rdx]; call; ret
        (
            &[&[0x0f, 0x28, 0xc8], &[0xf3, 0x0f, 0x10, 0x02], CALL, RET],
            &[0, 1],
            false,
        ),
        // movsd xmm3, [rcx+8]; movaps xmm0, xmm3; call; movaps xmm0, xmm6; ret
        (
            &[
                &[0xf2, 0x0f, 0x10, 0x59, 0x08],
                &[0x0f, 0x28, 0xc3],
                CALL,
                &[0x0f, 0x28, 0xc6],
                RET,
            ],
            &[0],
            true,
        ),
    ];
    for (instructions, arguments, returns) in cases {
        let run = run(&block(instructions));
        assert_eq!(run.float_issues(), [], "{}", run.text());
        let function = run.function();
        let emitted = run.output.emitted.as_ref().unwrap();
        for seed in 1..6 {
            let expected = eval::run_ir(&run.output.ir, seed, 64).unwrap();
            let actual = eval::run_tree(function, &emitted.tree, &emitted.calls, seed, 10_000)
                .unwrap_or_else(|error| {
                    panic!(
                        "{error:?}
{}",
                        run.text()
                    )
                });
            eval::check_refines_tree(&expected, &actual).unwrap_or_else(|error| {
                panic!(
                    "{error}
{}",
                    run.text()
                )
            });
            // The tree's call event carries the XMM registers it shows,
            // with the values the IR run has there.
            let shown: Vec<&str> = actual
                .events
                .iter()
                .filter_map(|event| match event {
                    Event::Call { args, .. } => Some(args),
                    _ => None,
                })
                .flatten()
                .map(|(name, _)| name.as_str())
                .filter(|name| name.starts_with("xmm"))
                .collect();
            let wanted: Vec<String> = arguments.iter().map(|&index| xmm(index)).collect();
            assert_eq!(shown, wanted, "{}", run.text());
            let observed = actual.observed.iter().any(
                |(variable, _)| matches!(variable, Variable::Register { root } if root == "xmm0"),
            );
            assert_eq!(observed, returns, "{}", run.text());
        }
    }
}

/// SSE scalar arithmetic and the conditions on a compare's flags print as
/// C, and what the tree computes is what the IR does, NaN operands among
/// the seeds included.
#[test]
fn scalar_float_operations_and_compares_keep_the_ir_values() {
    use super::eval;
    const MOV_EAX_1: &[u8] = &[0xb8, 1, 0, 0, 0];
    const MOV_EAX_2: &[u8] = &[0xb8, 2, 0, 0, 0];
    const UCOMISS: &[u8] = &[0x0f, 0x2e, 0xc1];
    const COMISD: &[u8] = &[0x66, 0x0f, 0x2f, 0xc1];
    let mut cases: Vec<(String, FunctionGraph)> = Vec::new();
    // ucomiss xmm0, xmm1 (comisd xmm0, xmm1); j<cc> over mov eax, 1; ret
    for (compare, name) in [(UCOMISS, "ucomiss"), (COMISD, "comisd")] {
        for (opcode, code) in [
            (0x77, "a"),
            (0x73, "ae"),
            (0x72, "b"),
            (0x76, "be"),
            (0x74, "e"),
            (0x75, "ne"),
            (0x7a, "p"),
            (0x7b, "np"),
        ] {
            let jump: &[u8] = &[opcode, 0x06];
            cases.push((
                format!("{name} j{code}"),
                graph(&[
                    (&[compare, jump], &[1, 2]),
                    (&[MOV_EAX_1, RET], &[]),
                    (&[MOV_EAX_2, RET], &[]),
                ]),
            ));
        }
        // C's `a == b`: jne and jp to the same place; `a != b`: jne, then
        // jnp past the not-equal block.
        cases.push((
            format!("{name} jne jp"),
            graph(&[
                (&[compare, &[0x75, 0x08]], &[1, 3]),
                (&[&[0x7a, 0x06]], &[2, 3]),
                (&[MOV_EAX_1, RET], &[]),
                (&[MOV_EAX_2, RET], &[]),
            ]),
        ));
        cases.push((
            format!("{name} jne jnp"),
            graph(&[
                (&[compare, &[0x75, 0x02]], &[1, 2]),
                (&[&[0x7b, 0x06]], &[2, 3]),
                (&[MOV_EAX_1, RET], &[]),
                (&[MOV_EAX_2, RET], &[]),
            ]),
        ));
    }
    // ucomisd xmm1, xmm0; seta al / setbe al / setp al; ret
    for set in [0x97, 0x96, 0x9a] {
        let setcc: &[u8] = &[0x0f, set, 0xc0];
        cases.push((
            format!("setcc {set:x}"),
            block(&[&[0x31, 0xc0], &[0x66, 0x0f, 0x2e, 0xc8], setcc, RET]),
        ));
    }
    // movss xmm0, [rcx]; addss xmm0, [rdx]; mulss xmm0, xmm1;
    // minss xmm0, xmm2; maxss xmm0, xmm3; cvttss2si eax, xmm0; ret
    cases.push((
        "single".to_owned(),
        block(&[
            &[0xf3, 0x0f, 0x10, 0x01],
            &[0xf3, 0x0f, 0x58, 0x02],
            &[0xf3, 0x0f, 0x59, 0xc1],
            &[0xf3, 0x0f, 0x5d, 0xc2],
            &[0xf3, 0x0f, 0x5f, 0xc3],
            &[0xf3, 0x0f, 0x2c, 0xc0],
            RET,
        ]),
    ));
    // The conversions that round: addss xmm0, xmm0; cvtss2si eax, xmm0; mov [rcx], eax;
    // cvtsd2si rax, xmm1; mov [rcx+8], rax; cvtss2si rax, [rdx];
    // cvtsd2si edx, [rdx]; add rax, rdx; ret
    cases.push((
        "rounding".to_owned(),
        block(&[
            &[0xf3, 0x0f, 0x58, 0xc0],
            &[0xf3, 0x0f, 0x2d, 0xc0],
            &[0x89, 0x01],
            &[0xf2, 0x48, 0x0f, 0x2d, 0xc1],
            &[0x48, 0x89, 0x41, 0x08],
            &[0xf3, 0x48, 0x0f, 0x2d, 0x02],
            &[0xf2, 0x0f, 0x2d, 0x12],
            &[0x48, 0x01, 0xd0],
            RET,
        ]),
    ));
    // subsd xmm0, xmm1; divsd xmm0, xmm2; sqrtsd xmm0, xmm0;
    // cvtsd2ss xmm0, xmm0; cvtss2sd xmm1, xmm0; cvtsi2sd xmm2, ecx;
    // addsd xmm1, xmm2; movsd [rdx], xmm1; ret
    cases.push((
        "double".to_owned(),
        block(&[
            &[0xf2, 0x0f, 0x5c, 0xc1],
            &[0xf2, 0x0f, 0x5e, 0xc2],
            &[0xf2, 0x0f, 0x51, 0xc0],
            &[0xf2, 0x0f, 0x5a, 0xc0],
            &[0xf3, 0x0f, 0x5a, 0xc8],
            &[0xf2, 0x0f, 0x2a, 0xd1],
            &[0xf2, 0x0f, 0x58, 0xca],
            &[0xf2, 0x0f, 0x11, 0x0a],
            RET,
        ]),
    ));
    // MSVC's scalar conversions through packed ones: movd xmm0, ecx;
    // cvtdq2ps xmm0, xmm0; movss xmm1, [rdx]; cvtps2pd xmm1, xmm1;
    // movsd xmm2, [rdx+8]; cvtpd2ps xmm2, xmm2; addss xmm0, xmm2;
    // movss [rdx], xmm0; movsd [rdx+8], xmm1; ret
    cases.push((
        "packed".to_owned(),
        block(&[
            &[0x66, 0x0f, 0x6e, 0xc1],
            &[0x0f, 0x5b, 0xc0],
            &[0xf3, 0x0f, 0x10, 0x0a],
            &[0x0f, 0x5a, 0xc9],
            &[0xf2, 0x0f, 0x10, 0x52, 0x08],
            &[0x66, 0x0f, 0x5a, 0xd2],
            &[0xf3, 0x0f, 0x58, 0xc2],
            &[0xf3, 0x0f, 0x11, 0x02],
            &[0xf2, 0x0f, 0x11, 0x4a, 0x08],
            RET,
        ]),
    ));
    for (name, graph) in &cases {
        let run = run(graph);
        let text = run.text();
        assert!(!text.contains("__x86_float_"), "{name}\n{text}");
        assert!(!text.contains("__x86_cond_"), "{name}\n{text}");
        assert!(text.contains("default MXCSR"), "{name}\n{text}");
        let function = run.function();
        let emitted = run.output.emitted.as_ref().unwrap();
        for seed in 1..400 {
            let expected = eval::run_ir(&run.output.ir, seed, 64).unwrap();
            let actual = eval::run_tree(function, &emitted.tree, &emitted.calls, seed, 10_000)
                .unwrap_or_else(|error| panic!("{name} {seed}: {error:?}\n{text}"));
            eval::check_refines_tree(&expected, &actual)
                .unwrap_or_else(|error| panic!("{name} {seed}: {error}\n{text}"));
        }
    }
}

/// SSE packed arithmetic, compare masks and lane duplications (IR schema
/// 61) print as their intrinsics, and what the tree computes is what the
/// IR does, NaN lanes among the seeds included.
#[test]
fn packed_float_operations_keep_the_ir_values() {
    use super::eval;
    // A store of 64 bits as those of its halves.
    let halves = |event: &eval::Event| match *event {
        eval::Event::Store {
            address,
            bits: 64,
            value,
        } => [0, 32].map(|at| eval::Event::Store {
            address: address + at / 8,
            bits: 32,
            value: value.map(|value| (value >> at) & 0xffff_ffff),
        }),
        ref event => panic!("{event:?}"),
    };
    let cases: Vec<(&str, FunctionGraph, &[&str])> = vec![
        // movups xmm0, [rcx]; movups xmm1, [rdx]; addps xmm0, xmm1;
        // mulps xmm0, [r8]; subps xmm0, xmm1; divps xmm0, xmm1;
        // minps xmm0, xmm1; maxps xmm0, [r8]; sqrtps xmm2, xmm0;
        // movups [rcx], xmm2; ret
        (
            "single",
            block(&[
                &[0x0f, 0x10, 0x01],
                &[0x0f, 0x10, 0x0a],
                &[0x0f, 0x58, 0xc1],
                &[0x41, 0x0f, 0x59, 0x00],
                &[0x0f, 0x5c, 0xc1],
                &[0x0f, 0x5e, 0xc1],
                &[0x0f, 0x5d, 0xc1],
                &[0x41, 0x0f, 0x5f, 0x00],
                &[0x0f, 0x51, 0xd0],
                &[0x0f, 0x11, 0x11],
                RET,
            ]),
            &[
                "_mm_add_ps",
                "_mm_mul_ps",
                "_mm_sub_ps",
                "_mm_div_ps",
                "_mm_min_ps",
                "_mm_max_ps",
                "_mm_sqrt_ps",
            ],
        ),
        // The same, its lanes put together at the end (haddps xmm2, xmm1;
        // addsubps xmm2, xmm0): every lane is a number of its own.
        // movups xmm0, [rcx]; movups xmm1, [rdx]; addps xmm0, xmm1;
        // mulps xmm0, [r8]; subps xmm0, xmm1; divps xmm0, xmm1;
        // minps xmm0, xmm1; maxps xmm0, [r8]; sqrtps xmm2, xmm0;
        // haddps xmm2, xmm1; addsubps xmm2, xmm0; movups [rcx], xmm2; ret
        (
            "lanes",
            block(&[
                &[0x0f, 0x10, 0x01],
                &[0x0f, 0x10, 0x0a],
                &[0x0f, 0x58, 0xc1],
                &[0x41, 0x0f, 0x59, 0x00],
                &[0x0f, 0x5c, 0xc1],
                &[0x0f, 0x5e, 0xc1],
                &[0x0f, 0x5d, 0xc1],
                &[0x41, 0x0f, 0x5f, 0x00],
                &[0x0f, 0x51, 0xd0],
                &[0xf2, 0x0f, 0x7c, 0xd1],
                &[0xf2, 0x0f, 0xd0, 0xd0],
                &[0x0f, 0x11, 0x11],
                RET,
            ]),
            &[
                "*(float*)rcx = sqrtf(v17) + sqrtf(v18) - v17;",
                "*(float*)(rcx + 4) = sqrtf(v19) + sqrtf(v20) + v18;",
                "*(float*)(rcx + 8) = v1 + v2 - v19;",
                "*(float*)(rcx + 0xc) = v3 + v4 + v20;",
            ],
        ),
        // movupd xmm0, [rcx]; movupd xmm1, [rdx]; addpd xmm0, xmm1;
        // mulpd xmm0, xmm1; hsubpd xmm0, xmm1; movddup xmm1, xmm0;
        // cmppd xmm1, xmm0, 1 (lt); cmppd xmm0, [rdx], 4 (neq);
        // andpd xmm0, xmm1; movupd [rcx], xmm0; ret
        (
            "double",
            block(&[
                &[0x66, 0x0f, 0x10, 0x01],
                &[0x66, 0x0f, 0x10, 0x0a],
                &[0x66, 0x0f, 0x58, 0xc1],
                &[0x66, 0x0f, 0x59, 0xc1],
                &[0x66, 0x0f, 0x7d, 0xc1],
                &[0xf2, 0x0f, 0x12, 0xc8],
                &[0x66, 0x0f, 0xc2, 0xc8, 0x01],
                &[0x66, 0x0f, 0xc2, 0x02, 0x04],
                &[0x66, 0x0f, 0x54, 0xc1],
                &[0x66, 0x0f, 0x11, 0x01],
                RET,
            ]),
            &[
                "_mm_add_pd",
                "_mm_mul_pd",
                "_mm_hsub_pd",
                "_mm_cmplt_pd",
                "_mm_cmpneq_pd",
            ],
        ),
        // movups xmm0, [rcx]; movsldup xmm1, xmm0; movshdup xmm2, [rdx];
        // cmpps xmm1, xmm2, 3 (unord); cmpnless xmm0, xmm2;
        // cmpeqsd xmm2, [rdx]; orps xmm0, xmm1; orps xmm0, xmm2;
        // movups [rcx], xmm0; ret
        (
            "masks",
            block(&[
                &[0x0f, 0x10, 0x01],
                &[0xf3, 0x0f, 0x12, 0xc8],
                &[0xf3, 0x0f, 0x16, 0x12],
                &[0x0f, 0xc2, 0xca, 0x03],
                &[0xf3, 0x0f, 0xc2, 0xc2, 0x06],
                &[0xf2, 0x0f, 0xc2, 0x12, 0x00],
                &[0x0f, 0x56, 0xc1],
                &[0x0f, 0x56, 0xc2],
                &[0x0f, 0x11, 0x01],
                RET,
            ]),
            &["_mm_cmpunord_ps", "_mm_cmpnle_ss(v1, ", "_mm_cmpeq_sd("],
        ),
    ];
    for (name, graph, expected) in &cases {
        let run = run(graph);
        let text = run.text();
        assert!(!text.contains("__x86_float_"), "{name}\n{text}");
        assert!(!text.contains("__opaque"), "{name}\n{text}");
        for part in *expected {
            assert!(text.contains(part), "{name}: {part}\n{text}");
        }
        let function = run.function();
        let emitted = run.output.emitted.as_ref().unwrap();
        for seed in 1..400 {
            let mut expected = eval::run_ir(&run.output.ir, seed, 64).unwrap();
            if *name == "lanes" {
                // One store of each lane.
                expected.events = expected.events.iter().flat_map(halves).collect();
            }
            let actual = eval::run_tree(function, &emitted.tree, &emitted.calls, seed, 10_000)
                .unwrap_or_else(|error| panic!("{name} {seed}: {error:?}\n{text}"));
            eval::check_refines_tree(&expected, &actual)
                .unwrap_or_else(|error| panic!("{name} {seed}: {error}\n{text}"));
        }
    }
}

/// The value the text shows against the processor.
#[cfg(target_arch = "x86_64")]
mod native {
    use std::arch::asm;
    use std::collections::BTreeMap;

    use super::super::eval::{binary, mask};
    use super::super::hir::{IntrinsicDef, Op, ValueId};
    use super::*;
    use crate::ir::{Effect, Location, Value, X86FloatOp};

    /// Where the evaluated function finds the memory block: its RCX.
    const MEMORY: u64 = 0x7000_0000;

    /// The state the instructions start from: XMM0 to XMM3, 64 bytes RCX
    /// points to, and RDX.
    #[repr(C, align(16))]
    #[derive(Clone, Copy)]
    struct Input {
        memory: [u8; 64],
        xmm: [u128; 4],
        rdx: u64,
    }

    /// The instructions as a routine on the host, and as bytes.
    struct Code {
        run: fn(&Input) -> [u128; 4],
        instructions: &'static [&'static [u8]],
    }

    macro_rules! code {
        ($([$($byte:literal),+]),+) => {{
            fn run(input: &Input) -> [u128; 4] {
                let mut output = [0_u128; 4];
                // SAFETY: SSE2 is part of the x86-64 baseline. The block
                // loads XMM0 to XMM3 from `input`, runs the listed
                // instructions, which read `input.memory` through RCX and
                // RDX and write XMM0 to XMM5 only, and stores XMM0 to XMM3
                // to `output`. `input.memory` is 16-byte aligned.
                unsafe {
                    asm!(
                        "movdqu xmm0, xmmword ptr [{seeds}]",
                        "movdqu xmm1, xmmword ptr [{seeds} + 16]",
                        "movdqu xmm2, xmmword ptr [{seeds} + 32]",
                        "movdqu xmm3, xmmword ptr [{seeds} + 48]",
                        $(concat!(".byte ", stringify!($($byte),+)),)+
                        "movdqu xmmword ptr [{output}], xmm0",
                        "movdqu xmmword ptr [{output} + 16], xmm1",
                        "movdqu xmmword ptr [{output} + 32], xmm2",
                        "movdqu xmmword ptr [{output} + 48], xmm3",
                        seeds = in(reg) input.xmm.as_ptr(),
                        output = in(reg) output.as_mut_ptr(),
                        in("rcx") input.memory.as_ptr(),
                        in("rdx") input.rdx,
                        out("xmm0") _,
                        out("xmm1") _,
                        out("xmm2") _,
                        out("xmm3") _,
                        out("xmm4") _,
                        out("xmm5") _,
                        options(nostack),
                    );
                }
                output
            }
            Code {
                run,
                instructions: &[$(&[$($byte),+]),+],
            }
        }};
    }

    /// The low lane of an SSE scalar operation of `left` and `source`, as
    /// the Intel SDM defines it under the default MXCSR.
    fn lane_operation(
        op: X86FloatOp,
        bits: u16,
        integer_bits: Option<u16>,
        left: u128,
        source: u128,
    ) -> u128 {
        let single = |value: u128| f32::from_bits(value as u32);
        let double = |value: u128| f64::from_bits(value as u64);
        // MINSS and MAXSS return the source when either operand is a
        // NaN or both are zeroes.
        match (bits, op) {
            (32, X86FloatOp::Add) => u128::from((single(left) + single(source)).to_bits()),
            (32, X86FloatOp::Subtract) => u128::from((single(left) - single(source)).to_bits()),
            (32, X86FloatOp::Multiply) => u128::from((single(left) * single(source)).to_bits()),
            (32, X86FloatOp::Divide) => u128::from((single(left) / single(source)).to_bits()),
            (32, X86FloatOp::SquareRoot) => u128::from(single(source).sqrt().to_bits()),
            (32, X86FloatOp::Minimum) => {
                let (a, b) = (single(left), single(source));
                u128::from(if a < b { a } else { b }.to_bits())
            }
            (32, X86FloatOp::Maximum) => {
                let (a, b) = (single(left), single(source));
                u128::from(if a > b { a } else { b }.to_bits())
            }
            (64, X86FloatOp::Add) => u128::from((double(left) + double(source)).to_bits()),
            (64, X86FloatOp::Subtract) => u128::from((double(left) - double(source)).to_bits()),
            (64, X86FloatOp::Multiply) => u128::from((double(left) * double(source)).to_bits()),
            (64, X86FloatOp::Divide) => u128::from((double(left) / double(source)).to_bits()),
            (64, X86FloatOp::SquareRoot) => u128::from(double(source).sqrt().to_bits()),
            (32, X86FloatOp::FromSigned) => u128::from(
                match integer_bits {
                    Some(32) => source as u32 as i32 as f32,
                    _ => source as u64 as i64 as f32,
                }
                .to_bits(),
            ),
            (64, X86FloatOp::FromSigned) => u128::from(
                match integer_bits {
                    Some(32) => f64::from(source as u32 as i32),
                    _ => source as u64 as i64 as f64,
                }
                .to_bits(),
            ),
            (64, X86FloatOp::Widen) => u128::from(f64::from(single(source)).to_bits()),
            (32, X86FloatOp::Narrow) => u128::from((double(source) as f32).to_bits()),
            other => panic!("the case needs no {other:?}"),
        }
    }

    /// Evaluates values of a function from an entry state.
    struct Machine<'a> {
        function: &'a Function,
        input: &'a Input,
    }

    impl Machine<'_> {
        fn bits(&self, id: ValueId) -> u16 {
            self.function.value(id).bits
        }

        fn entry(&self, root: &str) -> u128 {
            match root {
                "rcx" => u128::from(MEMORY),
                "rdx" => u128::from(self.input.rdx),
                // The default MXCSR: round to nearest, exceptions masked.
                "mxcsr" => 0x1f80,
                "mxcsr_status" => 0,
                root => match super::super::xmm_results::argument_register(root) {
                    Some(index) => self.input.xmm[usize::from(index)],
                    None => panic!("the case reads {root} at entry"),
                },
            }
        }

        fn load(&self, address: u128, bits: u16) -> u128 {
            let offset = usize::try_from(address - u128::from(MEMORY)).unwrap();
            let bytes = usize::from(bits / 8);
            let mut value = [0_u8; 16];
            value[..bytes].copy_from_slice(&self.input.memory[offset..offset + bytes]);
            u128::from_le_bytes(value)
        }

        fn value(&self, id: ValueId) -> u128 {
            let bits = self.bits(id);
            match &self.function.value(id).op {
                Op::Const(constant) => constant.get() & mask(bits),
                Op::LiveIn(var) => self.entry(&self.function.var_name(*var)),
                Op::Ext { signed: false, v } => self.value(*v),
                Op::Extract { lo, v } => (self.value(*v) >> lo) & mask(bits),
                Op::Insert { lo, into, v } => {
                    let field = mask(self.bits(*v)) << lo;
                    (self.value(*into) & !field) | (self.value(*v) << lo)
                }
                Op::Bin(op, a, b) => binary(*op, self.value(*a), self.value(*b), bits),
                Op::Load { addr, .. } => self.load(self.value(*addr), bits),
                Op::Result { of, index } => self.float(*of, *index),
                // The lane an SSE scalar operation gives, read as a value.
                Op::Intrinsic { name, args } => {
                    let IntrinsicDef::Value {
                        op:
                            super::super::hir::ValueOp::X86Float {
                                op,
                                bits,
                                integer_bits,
                            },
                    } = &self.function.intrinsics[*name as usize]
                    else {
                        panic!("the case needs no intrinsic {name}")
                    };
                    let (left, source) = match args.as_ref() {
                        &[left, source] => (self.value(left), self.value(source)),
                        &[source] => (0, self.value(source)),
                        other => panic!("operands {other:?}"),
                    };
                    lane_operation(*op, *bits, *integer_bits, left, source)
                }
                other => panic!("the case needs no {other:?}"),
            }
        }

        /// Result `index` of an SSE scalar operation: the register with its
        /// low lane replaced, as the Intel SDM defines the instruction.
        fn float(&self, of: ValueId, index: u8) -> u128 {
            let function = self.function;
            let Op::Intrinsic { name, args } = &function.value(of).op else {
                panic!("a result of no intrinsic")
            };
            let IntrinsicDef::Effect {
                effect,
                reads,
                writes,
                ..
            } = &function.intrinsics[*name as usize]
            else {
                panic!("a result of a value intrinsic")
            };
            let Effect::X86Float {
                op,
                bits,
                integer_bits,
                register,
                source,
                first,
            } = effect.as_ref()
            else {
                panic!("the case needs no {effect:?}")
            };
            let read: BTreeMap<String, u128> = reads
                .iter()
                .zip(args.iter())
                .filter(|&(_, &arg)| function.value(arg).class == super::super::hir::Class::Int)
                .map(|(&var, &arg)| (function.var_name(var), self.value(arg)))
                .collect();
            // The exception flags an operation adds are not compared.
            let written = function.var_name(writes[usize::from(index)]);
            if written == "mxcsr_status" {
                return 0;
            }
            assert_eq!(written, register.root.as_str());
            let source_bits = op.source_bits(*bits, *integer_bits).unwrap();
            let source = match source {
                Value::Read { location } => match location.as_ref() {
                    Location::Register { slice } => {
                        (read[slice.root.as_str()] >> slice.low_bit) & mask(source_bits)
                    }
                    Location::Memory { address, bits } => {
                        let parts = address.clone().into_parts();
                        assert!(parts.index.is_none() && parts.segment.is_none());
                        let base = parts.base.expect("a base register");
                        let address = (read[base.root.as_str()] as u64)
                            .wrapping_add(parts.displacement as u64);
                        self.load(u128::from(address), *bits)
                    }
                },
                other => panic!("the case needs no {other:?}"),
            };
            let left = read[first.as_deref().unwrap_or(register).root.as_str()];
            let low = lane_operation(*op, *bits, *integer_bits, left, source);
            (left & !mask(*bits)) | low
        }

        /// The lane of a shown value: the value itself when it is the
        /// lane, its low bits when it is the register.
        fn lane(&self, shown: ValueId, lane: FloatLane) -> u128 {
            self.value(shown) & mask(lane.bits())
        }
    }

    fn inputs() -> Vec<Input> {
        let singles = [
            1.5_f32,
            -0.0,
            3.0e-41,
            f32::MAX,
            -7.25,
            0.1,
            f32::INFINITY,
            16_777_217.0,
        ];
        let doubles = [
            2.5_f64,
            -1.0e-310,
            0.1,
            f64::MAX,
            -3.0,
            1.0e300,
            9.0,
            f64::NEG_INFINITY,
        ];
        let integers = [
            0_u64,
            1,
            0xffff_ffff,
            0x8000_0000,
            0x7fff_ffff,
            16_777_217,
            u64::MAX,
            3,
        ];
        (0..8)
            .map(|round| {
                let single = |index: usize| singles[(round + index) % 8];
                let double = |index: usize| doubles[(round + index) % 8];
                let mut memory = [0_u8; 64];
                // Singles at 0 and 4, doubles at 8 and 16, at 32 a sign
                // mask for the low lane with other bits above it.
                memory[0..4].copy_from_slice(&single(0).to_le_bytes());
                memory[4..8].copy_from_slice(&single(1).to_le_bytes());
                memory[8..16].copy_from_slice(&double(0).to_le_bytes());
                memory[16..24].copy_from_slice(&double(1).to_le_bytes());
                memory[32..48]
                    .copy_from_slice(&0x0123_4567_89ab_cdef_8000_0000_8000_0000_u128.to_le_bytes());
                // A single over a double's upper half in each register, and
                // bits above both.
                let register = |index: usize| {
                    (0xfeed_0000_0000_0000_u128 + index as u128) << 64
                        | u128::from(double(index + 2).to_bits() & !0xffff_ffff)
                        | u128::from(single(index + 2).to_bits())
                };
                Input {
                    memory,
                    xmm: [register(0), register(1), register(2), register(3)],
                    rdx: integers[round],
                }
            })
            .collect()
    }

    /// The return value the text shows for the instructions followed by a
    /// return, against XMM0 on the host.
    #[track_caller]
    fn returns(code: &Code, lane: FloatLane) {
        let mut instructions = code.instructions.to_vec();
        instructions.push(RET);
        let run = run(&block(&instructions));
        assert_eq!(
            run.status(),
            DecompilationStatus::Complete,
            "{}",
            run.text()
        );
        let function = run.function();
        let shown: Vec<(ValueId, FloatLane)> = function
            .blocks
            .iter()
            .filter_map(|block| match &block.term {
                Terminator::Return { values, .. } => Some((
                    emit::float_returned(function, values)?,
                    emit::float_returned_lane(function, values)?,
                )),
                _ => None,
            })
            .collect();
        let [(shown, shown_lane)] = shown.as_slice() else {
            panic!("expected one floating-point return: {}", run.text())
        };
        assert_eq!(*shown_lane, lane, "{}", run.text());
        for input in inputs() {
            let machine = Machine {
                function,
                input: &input,
            };
            let host = (code.run)(&input)[0] & mask(lane.bits());
            assert_eq!(
                machine.lane(*shown, lane),
                host,
                "rdx {:#x}, xmm {:x?}\n{}",
                input.rdx,
                input.xmm,
                run.text()
            );
        }
    }

    /// The floating-point arguments the text shows for the instructions
    /// followed by a call, against the XMM registers on the host.
    #[track_caller]
    fn passes(code: &Code, expected: &[(usize, FloatLane)]) {
        let mut instructions = code.instructions.to_vec();
        instructions.extend([CALL, RET]);
        let run = run(&block(&instructions));
        // A register the body reads that the header has no place for.
        let status = if run.text().contains("xmm0 read as the caller left it") {
            DecompilationStatus::Partial
        } else {
            DecompilationStatus::Complete
        };
        assert_eq!(run.status(), status, "{}", run.text());
        let function = run.function();
        let [call] = run.output.emitted.as_ref().unwrap().calls.calls.as_slice() else {
            panic!("expected one call")
        };
        let shown: Vec<(usize, FloatLane, ValueId)> = call
            .args
            .iter()
            .enumerate()
            .filter_map(|(position, arg)| {
                let ArgPlace::Register(var) = arg.place else {
                    return None;
                };
                let register =
                    super::super::xmm_results::argument_register(&function.var_name(var))?;
                // The argument of a position is in that position's register.
                assert_eq!(usize::from(register), position, "{}", run.text());
                Some((position, arg.float?, arg.value))
            })
            .collect();
        assert_eq!(
            shown
                .iter()
                .map(|&(position, lane, _)| (position, lane))
                .collect::<Vec<_>>(),
            expected,
            "{}",
            run.text()
        );
        for input in inputs() {
            let machine = Machine {
                function,
                input: &input,
            };
            let host = (code.run)(&input);
            for &(position, lane, value) in &shown {
                assert_eq!(
                    machine.lane(value, lane),
                    host[position] & mask(lane.bits()),
                    "xmm{position}: rdx {:#x}, xmm {:x?}\n{}",
                    input.rdx,
                    input.xmm,
                    run.text()
                );
            }
        }
    }

    #[test]
    fn a_shown_return_value_is_what_the_processor_leaves_in_xmm0() {
        // cvtsi2sd xmm0, edx
        returns(&code!([0xf2, 0x0f, 0x2a, 0xc2]), FloatLane::Double);
        // cvtsi2ss xmm0, rdx
        returns(&code!([0xf3, 0x48, 0x0f, 0x2a, 0xc2]), FloatLane::Float);
        // movss xmm0, [rcx]; addss xmm0, xmm1; mulss xmm0, [rcx+4]
        returns(
            &code!(
                [0xf3, 0x0f, 0x10, 0x01],
                [0xf3, 0x0f, 0x58, 0xc1],
                [0xf3, 0x0f, 0x59, 0x41, 0x04]
            ),
            FloatLane::Float,
        );
        // movsd xmm0, [rcx+8]; subsd xmm0, xmm2; divsd xmm0, [rcx+16];
        // sqrtsd xmm0, xmm0
        returns(
            &code!(
                [0xf2, 0x0f, 0x10, 0x41, 0x08],
                [0xf2, 0x0f, 0x5c, 0xc2],
                [0xf2, 0x0f, 0x5e, 0x41, 0x10],
                [0xf2, 0x0f, 0x51, 0xc0]
            ),
            FloatLane::Double,
        );
        // movss xmm0, [rcx]; xorps xmm0, [rcx+32]: a mask read through a
        // pointer is no proven constant; the register whole.
        returns(
            &code!([0xf3, 0x0f, 0x10, 0x01], [0x0f, 0x57, 0x41, 0x20]),
            FloatLane::Register,
        );
        // movaps xmm0, xmm3: the fourth parameter's register, whole.
        returns(&code!([0x0f, 0x28, 0xc3]), FloatLane::Register);
        // cvtsd2ss xmm0, xmm1; movss xmm2, xmm0; movaps xmm0, xmm2: the
        // narrowed double, moved through XMM2 as a scalar and back.
        returns(
            &code!(
                [0xf2, 0x0f, 0x5a, 0xc1],
                [0xf3, 0x0f, 0x10, 0xd0],
                [0x0f, 0x28, 0xc2]
            ),
            FloatLane::Float,
        );
    }

    #[test]
    fn a_shown_argument_is_what_the_processor_leaves_in_its_register() {
        // cvtss2sd xmm1, xmm0; movsd xmm2, [rcx+8]; cvtsi2ss xmm3, edx:
        // a widened float, a loaded double and a converted integer in
        // positions 1 to 3.
        passes(
            &code!(
                [0xf3, 0x0f, 0x5a, 0xc8],
                [0xf2, 0x0f, 0x10, 0x51, 0x08],
                [0xf3, 0x0f, 0x2a, 0xda]
            ),
            &[
                (1, FloatLane::Double),
                (2, FloatLane::Double),
                (3, FloatLane::Float),
            ],
        );
        // cvtsd2ss xmm0, [rcx+8]; maxss xmm0, xmm1; minss xmm0, [rcx]
        passes(
            &code!(
                [0xf2, 0x0f, 0x5a, 0x41, 0x08],
                [0xf3, 0x0f, 0x5f, 0xc1],
                [0xf3, 0x0f, 0x5d, 0x01]
            ),
            &[(0, FloatLane::Float)],
        );
        // movsd xmm0, [rcx+16]; mulsd xmm0, [rcx+8]; movsd xmm1, [rcx+8];
        // addsd xmm1, xmm1: a product and a sum in positions 0 and 1.
        passes(
            &code!(
                [0xf2, 0x0f, 0x10, 0x41, 0x10],
                [0xf2, 0x0f, 0x59, 0x41, 0x08],
                [0xf2, 0x0f, 0x10, 0x49, 0x08],
                [0xf2, 0x0f, 0x58, 0xc9]
            ),
            &[(0, FloatLane::Double), (1, FloatLane::Double)],
        );
    }
}

/// Says that the function at any entry is a part of another function.
struct Part;

impl CalleeSource for Part {
    fn part_owner(&self, _entry: u64) -> Option<super::calls::PartOwner> {
        Some(super::calls::PartOwner {
            owner: ENTRY - 0x100,
            covered: true,
            kind: super::calls::PartKind::ChainedUnwind,
        })
    }
}

/// A return through a return address the function stored over, through a
/// copy of RSP, or with RSP moved off its return address, goes where the
/// function sent it, which the text does not show. A part of another
/// function starts in that function's frame, where neither says so; nor
/// does a store next to the return address.
#[test]
fn a_return_through_a_moved_return_address_is_unresolved() {
    // addsd xmm0, xmm1
    const ADDSD: &[u8] = &[0xf2, 0x0f, 0x58, 0xc1];
    let unresolved = |run: &Run| {
        run.function()
            .issues
            .iter()
            .filter(|issue| issue.kind == IssueKind::UnresolvedContinuation)
            .map(|issue| issue.address.unwrap())
            .collect::<Vec<_>>()
    };
    // addsd; mov rax, rsp; mov [rax], rcx; ret
    let alias = block(&[ADDSD, &[0x48, 0x89, 0xe0], &[0x48, 0x89, 0x08], RET]);
    assert_eq!(unresolved(&run(&alias)), [ENTRY + 10]);
    // addsd; add rsp, 0x28; ret
    let moved = block(&[ADDSD, &[0x48, 0x83, 0xc4, 0x28], RET]);
    assert_eq!(unresolved(&run(&moved)), [ENTRY + 8]);
    let selected = profile::for_graph(dispatcher(), &moved);
    assert_eq!(
        unresolved(&run_with_callees(&moved, selected, &Part)),
        Vec::<u64>::new()
    );
    // addsd; mov [rsp+8], rcx; ret: the caller's home space.
    let home = block(&[ADDSD, &[0x48, 0x89, 0x4c, 0x24, 0x08], RET]);
    assert_eq!(unresolved(&run(&home)), Vec::<u64>::new());
}

/// A source whose every callee reads the four integer argument registers
/// and the two stack argument slots after them, and leaves XMM0 and XMM1
/// as they were.
struct Keeps;

impl CalleeSource for Keeps {
    fn argument_reads(&self, _address: u64, _convention: crate::ir::CallConvention) -> Option<u32> {
        Some(0b1111)
    }

    fn stack_argument_reads(
        &self,
        _address: u64,
        _convention: crate::ir::CallConvention,
    ) -> Option<u32> {
        Some(0b11)
    }

    fn float_results(
        &self,
        _address: u64,
        _convention: crate::ir::CallConvention,
    ) -> Option<FloatResults> {
        Some(FloatResults {
            kept: 0b11,
            ..Default::default()
        })
    }
}

#[test]
fn a_value_left_in_xmm0_across_a_call_that_the_function_used_is_no_certain_result() {
    // sub rsp, 0x48; movq xmm4, rcx; movq xmm5, rdx; movq xmm0, r8;
    // punpcklqdq xmm5, xmm0; movlps [rsp+0x20], xmm4;
    // movhps [rsp+0x28], xmm5; call f; add rsp, 0x48; ret.
    // f keeps XMM0, so R8 is still there at the return, but the function
    // put it there to build f's sixth argument, and RAX holds f's result:
    // either may be what it returns.
    let graph = block(&[
        &[0x48, 0x83, 0xec, 0x48],
        &[0x66, 0x48, 0x0f, 0x6e, 0xe1],
        &[0x66, 0x48, 0x0f, 0x6e, 0xea],
        &[0x66, 0x49, 0x0f, 0x6e, 0xc0],
        &[0x66, 0x0f, 0x6c, 0xe8],
        &[0x0f, 0x13, 0x64, 0x24, 0x20],
        &[0x0f, 0x17, 0x6c, 0x24, 0x28],
        CALL,
        &[0x48, 0x83, 0xc4, 0x48],
        RET,
    ]);
    let selected = profile::for_graph(dispatcher(), &graph);
    let run = run_with_callees(&graph, selected, &Keeps);
    let text = run.text();
    assert!(!text.contains("/*double*/ r8"), "{text}");
    assert!(
        run.body()
            .iter()
            .any(|line| line.starts_with("return /*?*/ sub_")),
        "{text}"
    );
}

/// A source whose every callee takes RCX and XMM1, writes RAX and never XMM0.
struct Leaves;

impl CalleeSource for Leaves {
    fn argument_reads(&self, _address: u64, _convention: crate::ir::CallConvention) -> Option<u32> {
        Some(0b1 | 0b10 << super::callee_reads::FLOAT_READS_SHIFT)
    }

    fn float_results(
        &self,
        address: u64,
        convention: crate::ir::CallConvention,
    ) -> Option<FloatResults> {
        Keeps.float_results(address, convention)
    }

    fn left_alone(&self, _address: u64, _convention: crate::ir::CallConvention) -> u32 {
        super::register_flow::number("xmm0").map_or(0, |number| 1 << number)
    }
}

#[test]
fn an_argument_left_in_xmm0_by_a_call_that_writes_rax_alone_may_be_no_result() {
    // sub rsp, 0x28; movaps xmm0, xmm1; mulss xmm0, xmm2;
    // movaps xmm1, xmm0; call f; add rsp, 0x28; ret.
    // `int g(S *s, float x, float y) { return f(s, x * y); }` and
    // `float g(S *s, float x, float y) { float r = x * y; f(s, r); return r; }`
    // (once the compiler knows that f never writes XMM0) compile alike.
    let graph = block(&[
        &[0x48, 0x83, 0xec, 0x28],
        &[0x0f, 0x28, 0xc1],
        &[0xf3, 0x0f, 0x59, 0xc2],
        &[0x0f, 0x28, 0xc8],
        CALL,
        &[0x48, 0x83, 0xc4, 0x28],
        RET,
    ]);
    let run = run_with_callees(
        &graph,
        profile::for_graph(profile::current(), &graph),
        &Leaves,
    );
    let text = run.text();
    assert!(run.signature().starts_with("/*?*/ "), "{text}");
    assert!(text.contains("// return type: unknown ("), "{text}");
    assert!(text.contains("return /*?*/ "), "{text}");
}

#[test]
fn a_tail_call_of_a_function_that_never_writes_xmm0_has_no_certain_float_result() {
    // movss xmm0, [rcx+4]; comiss xmm1, [rcx]; ja A; ret; A: jmp f.
    // `float g(S *s, float x) { float r = s->b; if (x > s->a) f(s); return r; }`:
    // f gives no float, whatever the text calls XMM0 after it.
    let mut graph = graph(&[
        (
            &[
                &[0xf3, 0x0f, 0x10, 0x41, 0x04],
                &[0x0f, 0x2f, 0x09],
                &[0x77, 0x01],
            ],
            &[1, 2],
        ),
        (&[RET], &[]),
        (&[&[0xe9, 0x00, 0x10, 0x00, 0x00]], &[]),
    ]);
    // The jump follows five, three, two and one bytes.
    graph.warnings.push(format!(
        "{}jump at 0x{:x} leaves the function",
        crate::analysis::TAIL_JUMP_WARNING_PREFIX,
        ENTRY + 11
    ));
    let selected = profile::for_graph(profile::current(), &graph);
    let text = run_with_callees(&graph, selected, &Leaves).text();
    let jump = text.lines().find(|line| line.contains("tail call"));
    assert!(
        jump.is_some_and(|line| line.contains("return /*?*/ ")),
        "{text}"
    );
    // One that writes it returns it.
    let text = run_with_callees(&graph, selected, &Writes).text();
    let jump = text.lines().find(|line| line.contains("tail call"));
    assert!(jump.is_some_and(|line| !line.contains("/*?*/")), "{text}");
}

#[test]
fn a_system_v_number_beside_rax_may_be_half_of_the_result() {
    let text = |code: &[&[u8]]| {
        let mut graph = block(code);
        graph.format = "elf".to_owned();
        let selected = profile::for_graph(profile::current(), &graph);
        run_with(&graph, selected).text()
    };
    // `struct P { double a; long b; };` is returned in XMM0 and RAX:
    // `P f(double *p, double *q, long n) { double s = *p * *p; *q = s; return {s, n + 1}; }`
    // and `long f(...) { *q = *p * *p; return n + 1; }` compile alike:
    // movsd xmm0, [rdi]; mulsd xmm0, xmm0; movsd [rsi], xmm0;
    // lea rax, [rdx+1]; ret.
    let double = text(&[
        &[0xf2, 0x0f, 0x10, 0x07],
        &[0xf2, 0x0f, 0x59, 0xc0],
        &[0xf2, 0x0f, 0x11, 0x06],
        &[0x48, 0x8d, 0x42, 0x01],
        RET,
    ]);
    assert!(double.contains("// return type: unknown ("), "{double}");
    assert!(double.contains("return /*?*/ "), "{double}");
    // The same with a `float` and a `long`.
    let load: &[u8] = &[0xf3, 0x0f, 0x10, 0x07];
    let multiply: &[u8] = &[0xf3, 0x0f, 0x59, 0xc0];
    let store: &[u8] = &[0xf3, 0x0f, 0x11, 0x06];
    let float = text(&[load, multiply, store, &[0x48, 0x8d, 0x42, 0x01], RET]);
    assert!(float.contains("return /*?*/ "), "{float}");
    // `struct { float a; int b; }` is in RAX alone: lea eax, [rdx+1] is an
    // `int` result.
    let int = text(&[load, multiply, store, &[0x8d, 0x42, 0x01], RET]);
    assert!(!int.contains("/*?*/"), "{int}");
    // Nor is a `bool` written over a pointer: mov rax, [rdi];
    // movss xmm0, [rax]; ...; test edx, edx; seta al.
    let flag = text(&[
        &[0x48, 0x8b, 0x07],
        &[0xf3, 0x0f, 0x10, 0x00],
        multiply,
        store,
        &[0x85, 0xd2],
        &[0x0f, 0x97, 0xc0],
        RET,
    ]);
    assert!(!flag.contains("XMM0 may hold a double result"), "{flag}");
}
