//! The inferred-types layer (semantic profiles with
//! `PassSet::INFERRED_TYPES`): each case is a PE32+ x86-64 function given by
//! its instruction bytes, printed under the dispatcher before the
//! struct-types layer and under the dispatcher before the layer. The expected text is worked out from the listing beside
//! the case: what C computes from the new text is the value the old text
//! states.

use super::calls::NoCallees;
use super::pipeline::{GraphSideInfo, Output, native};
use super::profile::{self, SemanticProfile};
use super::ssa_build::BuildOptions;
use crate::analysis::{AnalysisStatus, Block, FunctionGraph};
use crate::ir::lift_function_for_schema;

const ENTRY: u64 = 0x1_4000_1000;
const RET: &[u8] = &[0xc3];

/// One block of instruction bytes from `ENTRY`.
fn block(instructions: &[&[u8]]) -> FunctionGraph {
    let mut graph = super::macho_cleanup::tests::fixture();
    graph.architecture = "x86_64".to_owned();
    graph.format = "pe".to_owned();
    graph.exception_cleanup = None;
    graph.call_targets.clear();
    graph.status = AnalysisStatus::Complete;
    graph.entry = ENTRY;
    let template = graph.blocks[0].instructions[0].clone();
    let mut records = Vec::new();
    let mut address = ENTRY;
    for bytes in instructions {
        let mut record = template.clone();
        record.address = address;
        record.size = bytes.len() as u32;
        record.bytes = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        record.flow = "next".to_owned();
        record.text = String::new();
        record.successors.clear();
        address += bytes.len() as u64;
        records.push(record);
    }
    graph.instruction_count = records.len();
    graph.blocks = vec![Block {
        start: ENTRY,
        instructions: records,
        successors: Vec::new(),
    }];
    graph.limits.max_instructions = 4096;
    graph.limits.max_blocks = 256;
    graph
}

fn run_with(graph: &FunctionGraph, dispatcher: &'static SemanticProfile) -> Output {
    let selected = profile::for_graph(dispatcher, graph);
    let options = BuildOptions {
        call_results: true,
        ..BuildOptions::default()
    };
    let ir = lift_function_for_schema(graph, selected.ir_schema);
    let side = GraphSideInfo::for_semantics(graph, selected, &NoCallees);
    native(ir, side, selected, &options, &NoCallees)
}

/// The text before the layer and under the dispatcher before the
/// struct-types layer, which types some of these pointers as structures
/// (`struct_types_tests`).
fn texts(instructions: &[&[u8]]) -> (String, String, Output) {
    let graph = block(instructions);
    let before = run_with(&graph, profile::before_inferred_types());
    let after = run_with(&graph, profile::before_struct_types());
    assert!(after.profile.has_inferred_types());
    assert!(!before.profile.has_inferred_types());
    (
        before.decompilation.text(),
        after.decompilation.text(),
        after,
    )
}

fn has(text: &str, line: &str) {
    assert!(
        crate::decompile::emit::tests::unclaimed(text)
            .lines()
            .any(|candidate| candidate.trim() == line.replace("/*?*/ ", "")),
        "missing `{line}` in:\n{text}"
    );
}

#[test]
fn a_parameter_read_only_at_32_bits_is_declared_at_32_bits() {
    // mov eax, ecx; add eax, 1; ret
    let (before, after, output) = texts(&[&[0x89, 0xc8], &[0x83, 0xc0, 0x01], RET]);
    has(&before, "uint64_t sub_140001000(uint64_t rcx) {");
    has(&after, "uint64_t sub_140001000(uint32_t rcx) {");
    // C adds two `uint32_t` modulo 2^32, then the return widens it.
    has(&after, "return rcx + 1;");
    let types = output
        .decompilation
        .library_types
        .as_ref()
        .expect("the inferred type is reported");
    assert_eq!(types.basis, "inferred");
    let row = &types.inferred[0];
    assert_eq!((row.name.as_str(), row.ty.as_str()), ("rcx", "uint32_t"));
    assert_eq!(row.source, "inferred_from_use");
}

#[test]
fn a_parameter_read_at_one_width_is_a_pointer_to_it() {
    // mov eax, [rcx+8]; add eax, [rcx+0xc]; ret
    let (before, after, _) = texts(&[&[0x8b, 0x41, 0x08], &[0x03, 0x41, 0x0c], RET]);
    has(&before, "uint64_t sub_140001000(uint64_t rcx) {");
    has(&after, "uint64_t sub_140001000(uint32_t *rcx) {");
    // `rcx + 8` bytes is element 2 of a `uint32_t *`, `rcx + 0xc` element 3.
    has(&after, "return rcx[2] + rcx[3];");
}

#[test]
fn a_pointer_also_read_as_an_integer_is_converted_where_it_is() {
    // mov eax, [rcx]; add eax, [rcx+4]; add eax, [rcx+8]; add rax, rcx; ret
    let (_, after, _) = texts(&[
        &[0x8b, 0x01],
        &[0x03, 0x41, 0x04],
        &[0x03, 0x41, 0x08],
        &[0x48, 0x01, 0xc8],
        RET,
    ]);
    // Three accesses save their casts and the integer read costs one.
    has(&after, "uint64_t sub_140001000(uint32_t *rcx) {");
    assert!(after.contains("(uint64_t)rcx"), "{after}");
    assert!(after.contains("*rcx + rcx[1] + rcx[2]"), "{after}");
}

#[test]
fn a_truncation_the_destination_makes_is_not_printed() {
    // mov eax, ecx; add eax, edx; mov [r8], eax; ret
    let (before, after, _) = texts(&[&[0x89, 0xc8], &[0x01, 0xd0], &[0x41, 0x89, 0x00], RET]);
    assert!(before.contains("(uint32_t)"), "{before}");
    // Both registers are read at 32 bits only, the store is of 32 bits.
    has(
        &after,
        "uint64_t sub_140001000(uint32_t rcx, uint32_t rdx, uint32_t *r8) {",
    );
    has(&after, "uint32_t v1 = rcx + rdx;");
    has(&after, "*r8 = v1;");
}

#[test]
fn a_byte_mask_compared_needs_no_cut() {
    // movzx eax, byte [rcx]; and eax, 0x40; ret
    let (_, after, _) = texts(&[&[0x0f, 0xb6, 0x01], &[0x83, 0xe0, 0x40], RET]);
    // The load is the only access through rcx: one byte.
    has(&after, "uint64_t sub_140001000(uint8_t *rcx) {");
    assert!(!after.contains("(uint8_t)"), "{after}");
}

#[test]
fn earlier_profiles_keep_their_text() {
    let graph = block(&[&[0x8b, 0x41, 0x08], &[0x03, 0x41, 0x0c], RET]);
    let before = run_with(&graph, profile::before_inferred_types());
    assert!(
        before
            .decompilation
            .library_types
            .as_ref()
            .is_none_or(|types| types.inferred.is_empty())
    );
    has(
        &before.decompilation.text(),
        "return *(uint32_t*)(rcx + 8) + *(uint32_t*)(rcx + 0xc);",
    );
}

#[test]
fn a_frame_slot_and_a_fixed_address_global_are_named() {
    // mov [rsp-8], rcx; mov eax, [0x3000]; ret
    let (before, after, _) = texts(&[
        &[0x48, 0x89, 0x4c, 0x24, 0xf8],
        &[0x8b, 0x04, 0x25, 0x00, 0x30, 0x00, 0x00],
        RET,
    ]);
    assert!(before.contains("*(uint64_t*)(rsp - 8) = rcx;"), "{before}");
    has(&after, "uint64_t local_8;");
    has(&after, "extern uint32_t g_3000;");
    has(&after, "local_8 = rcx;");
    has(&after, "return g_3000;");
}

#[test]
fn a_frame_slot_read_before_any_store_stays_memory() {
    // mov rax, [rsp-8]; ret: the slot holds what the stack held.
    let (_, after, _) = texts(&[&[0x48, 0x8b, 0x44, 0x24, 0xf8], RET]);
    assert!(after.contains("*(uint64_t*)(rsp - 8)"), "{after}");
    assert!(!after.contains("local_8"), "{after}");
}

#[test]
fn a_frame_slot_reused_at_two_widths_is_one_local_per_width() {
    // mov [rsp-8], rcx; mov rax, [rsp-8]; mov [rsp-8], edx;
    // add eax, [rsp-8]; ret: each load reads the store of its own width.
    let graph = block(&[
        &[0x48, 0x89, 0x4c, 0x24, 0xf8],
        &[0x48, 0x8b, 0x44, 0x24, 0xf8],
        &[0x89, 0x54, 0x24, 0xf8],
        &[0x03, 0x44, 0x24, 0xf8],
        RET,
    ]);
    let before = run_with(&graph, profile::before_exact_casts())
        .decompilation
        .text();
    let after = run_with(&graph, profile::current()).decompilation.text();
    assert!(before.contains("*(uint32_t*)(rsp - 8)"), "{before}");
    assert!(!after.contains("(rsp - 8)"), "{after}");
    has(&after, "uint32_t local_8_32;");
    has(&after, "uint64_t local_8_64;");
}

#[test]
fn a_frame_slot_reused_at_two_widths_read_as_numbers_is_one_local() {
    // mov [rsp-8], rcx; mov r8, [rsp-8]; mov dword [rsp-8], 5;
    // mov eax, [rsp-8]; add rax, r8; ret: the 32-bit load, zero-extended,
    // reads the literal its store gave, which `uint64_t local_8` holds
    // zero-extended (the propagated-types layer).
    let graph = block(&[
        &[0x48, 0x89, 0x4c, 0x24, 0xf8],
        &[0x4c, 0x8b, 0x44, 0x24, 0xf8],
        &[0xc7, 0x44, 0x24, 0xf8, 0x05, 0x00, 0x00, 0x00],
        &[0x8b, 0x44, 0x24, 0xf8],
        &[0x4c, 0x01, 0xc0],
        RET,
    ]);
    let before = run_with(&graph, profile::before_propagated_types())
        .decompilation
        .text();
    let after = run_with(&graph, profile::current()).decompilation.text();
    has(&before, "uint32_t local_8_32;");
    has(&before, "uint64_t local_8_64;");
    assert!(!after.contains("local_8_"), "{after}");
    has(&after, "uint64_t local_8;");
    has(&after, "local_8 = 5;");
}

#[test]
fn a_frame_slot_reused_at_two_widths_read_as_a_sum_keeps_both() {
    // As above with a signed byte stored: mov [rsp-8], rcx;
    // mov r8, [rsp-8]; mov [rsp-8], edx; mov eax, [rsp-8]; add rax, r8;
    // ret: the store's value is no literal or unsigned variable printed,
    // so the slot keeps one local per width.
    let graph = block(&[
        &[0x48, 0x89, 0x4c, 0x24, 0xf8],
        &[0x4c, 0x8b, 0x44, 0x24, 0xf8],
        &[0x89, 0x54, 0x24, 0xf8],
        &[0x8b, 0x44, 0x24, 0xf8],
        &[0x4c, 0x01, 0xc0],
        RET,
    ]);
    let after = run_with(&graph, profile::current()).decompilation.text();
    has(&after, "uint32_t local_8_32;");
    has(&after, "uint64_t local_8_64;");
}

#[test]
fn a_slot_a_call_reads_keeps_the_width_of_each_store() {
    // sub rsp, 0x48; mov qword [rsp+0x20], -1; mov dword [rsp+0x20], edx;
    // call; add rsp, 0x48; ret: the call's fifth argument is 0xffffffff
    // above EDX, which no store of the zero extension of EDX shows.
    let graph = block(&[
        &[0x48, 0x83, 0xec, 0x48],
        &[0x48, 0xc7, 0x44, 0x24, 0x20, 0xff, 0xff, 0xff, 0xff],
        &[0x89, 0x54, 0x24, 0x20],
        CALL,
        &[0x48, 0x83, 0xc4, 0x48],
        RET,
    ]);
    let after = run_with(&graph, profile::current()).decompilation.text();
    for line in after.lines().map(str::trim) {
        assert!(
            !(line.ends_with("= rdx;") && line.starts_with("local_")),
            "{after}"
        );
    }
    assert!(
        after.lines().any(|line| {
            let line = line.trim();
            line.contains("rdx;") && (line.contains("uint32_t") || line.contains("_32 ="))
        }),
        "{after}"
    );
}

#[test]
fn a_load_of_another_width_than_the_last_store_stays_memory() {
    // mov [rsp-8], rcx; mov eax, [rsp-8]; ret: the 32-bit load reads the
    // low half of the 64-bit store.
    let (_, after, _) = texts(&[
        &[0x48, 0x89, 0x4c, 0x24, 0xf8],
        &[0x8b, 0x44, 0x24, 0xf8],
        RET,
    ]);
    assert!(after.contains("*(uint32_t*)(rsp - 8)"), "{after}");
    assert!(!after.contains("local_8"), "{after}");
}

// The Microsoft x64 home space: entry RSP + 8 .. + 0x28.

const CALL: &[u8] = &[0xe8, 0x00, 0x10, 0x00, 0x00];

#[test]
fn a_parameter_spilled_to_its_home_slot_reads_as_the_parameter() {
    // mov [rsp+8], rcx; mov rax, [rsp+8]; ret: the slot holds RCX's entry
    // value wherever it is read.
    let graph = block(&[
        &[0x48, 0x89, 0x4c, 0x24, 0x08],
        &[0x48, 0x8b, 0x44, 0x24, 0x08],
        RET,
    ]);
    let after = run_with(&graph, profile::current()).decompilation.text();
    assert!(!after.contains("rsp + 8"), "{after}");
    assert!(!after.contains("home_8"), "{after}");
    has(&after, "return rcx;");
    assert!(
        after.contains("spills of rcx to the home space not shown"),
        "{after}"
    );
}

#[test]
fn a_home_slot_holding_another_value_is_a_local() {
    // mov qword [rsp+0x10], 5; mov rax, [rsp+0x10]; ret: a variable of the
    // source in RDX's slot.
    let graph = block(&[
        &[0x48, 0xc7, 0x44, 0x24, 0x10, 5, 0, 0, 0],
        &[0x48, 0x8b, 0x44, 0x24, 0x10],
        RET,
    ]);
    let after = run_with(&graph, profile::current()).decompilation.text();
    assert!(!after.contains("rsp + 0x10"), "{after}");
    has(&after, "uint64_t home_10;");
    has(&after, "home_10 = 5;");
    has(&after, "return home_10;");
    // mov [rsp+0x10], rcx; mov rax, [rsp+0x10]; ret: RCX parked there.
    let graph = block(&[
        &[0x48, 0x89, 0x4c, 0x24, 0x10],
        &[0x48, 0x8b, 0x44, 0x24, 0x10],
        RET,
    ]);
    let after = run_with(&graph, profile::current()).decompilation.text();
    assert!(!after.contains("home_10"), "{after}");
    has(&after, "return /*?*/ rcx;");
}

#[test]
fn a_home_slot_is_read_again_after_a_call_that_may_return_twice() {
    // sub rsp, 0x28; mov [rsp+0x30], edx; <rdx = ...>; call; mov eax,
    // [rsp+0x30]; add rsp, 0x28; ret
    let after = |rdx: &'static [u8]| {
        let graph = block(&[
            &[0x48, 0x83, 0xec, 0x28],
            &[0x89, 0x54, 0x24, 0x30],
            rdx,
            CALL,
            &[0x8b, 0x44, 0x24, 0x30],
            &[0x48, 0x83, 0xc4, 0x28],
            RET,
        ]);
        run_with(&graph, profile::current()).decompilation.text()
    };
    // xor edx, edx
    let once = after(&[0x33, 0xd2]);
    assert!(
        !once.contains("home_8") && !once.contains("rsp + 8"),
        "{once}"
    );
    // mov rdx, rsp: what MSVC hands `setjmp`, which an image need not name.
    // The code between its two returns may have changed the slot.
    let twice = after(&[0x48, 0x8b, 0xd4]);
    has(&twice, "*(uint32_t*)(rsp + 8) = rdx;");
    has(&twice, "return /*?*/ *(uint32_t*)(rsp + 8);");
}

#[test]
fn a_slot_written_in_two_halves_and_read_whole_stays_memory() {
    // mov [rsp-0x10], ecx; mov [rsp-0xc], edx; mov rax, [rsp-0x10]; ret
    // (`union { uint32_t w[2]; uint64_t q; }`): a variable for the first
    // half would leave the load of the whole reading memory never written.
    let graph = block(&[
        &[0x89, 0x4c, 0x24, 0xf0],
        &[0x89, 0x54, 0x24, 0xf4],
        &[0x48, 0x8b, 0x44, 0x24, 0xf0],
        RET,
    ]);
    let after = run_with(&graph, profile::current()).decompilation.text();
    assert!(!after.contains("local_"), "{after}");
    has(&after, "*(uint32_t*)(rsp - 0x10) = rcx;");
    has(&after, "*(uint32_t*)(rsp - 0xc) = rdx;");
    has(&after, "return *(uint64_t*)(rsp - 0x10);");
}

#[test]
fn a_home_slot_whose_address_is_passed_stays_memory() {
    // mov [rsp+0x10], rcx; lea rcx, [rsp+0x10]; lea rdx, [rsp+0x18]; call;
    // mov rax, [rsp+0x10]; ret: the callee may read and change any byte of
    // the frame, so the slot is neither a parameter nor a local.
    let graph = block(&[
        &[0x48, 0x89, 0x4c, 0x24, 0x10],
        &[0x48, 0x8d, 0x4c, 0x24, 0x10],
        &[0x48, 0x8d, 0x54, 0x24, 0x18],
        CALL,
        &[0x48, 0x8b, 0x44, 0x24, 0x10],
        RET,
    ]);
    let after = run_with(&graph, profile::current()).decompilation.text();
    assert!(!after.contains("home_10"), "{after}");
    has(&after, "*(uint64_t*)(rsp + 0x10) = rcx;");
    has(&after, "return /*?*/ *(uint64_t*)(rsp + 0x10);");
    assert!(!after.contains("spills of"), "{after}");
}

#[test]
fn a_home_slot_read_before_any_store_stays_memory() {
    // mov rax, [rsp+0x18]; ret: the slot holds what the caller left.
    let graph = block(&[&[0x48, 0x8b, 0x44, 0x24, 0x18], RET]);
    let after = run_with(&graph, profile::current()).decompilation.text();
    assert!(after.contains("*(uint64_t*)(rsp + 0x18)"), "{after}");
}

#[test]
fn a_system_v_function_has_no_home_space() {
    // The same bytes as a System V function: entry RSP + 0x10 is the
    // caller's.
    let mut graph = block(&[
        &[0x48, 0x89, 0x4c, 0x24, 0x10],
        &[0x48, 0x8b, 0x44, 0x24, 0x10],
        RET,
    ]);
    graph.format = "elf".to_owned();
    let after = run_with(&graph, profile::current()).decompilation.text();
    assert!(after.contains("*(uint64_t*)(rsp + 0x10) = rcx;"), "{after}");
    assert!(!after.contains("home_"), "{after}");
}

#[test]
fn a_saved_and_restored_xmm6_is_a_hidden_save() {
    // movaps [rsp-0x18], xmm6; xorps xmm6, xmm6; movaps xmm6, [rsp-0x18];
    // ret: XMM6 is preserved by the Microsoft x64 convention.
    let graph = block(&[
        &[0x0f, 0x29, 0x74, 0x24, 0xe8],
        &[0x0f, 0x57, 0xf6],
        &[0x0f, 0x28, 0x74, 0x24, 0xe8],
        RET,
    ]);
    let after = run_with(&graph, profile::current()).decompilation.text();
    assert!(!after.contains("= xmm6"), "{after}");
    assert!(!after.contains("rsp - 0x18"), "{after}");
    assert!(after.contains("saves of xmm6 not shown"), "{after}");
}

#[test]
fn an_xmm6_save_read_back_into_another_register_stays() {
    // movaps [rsp-0x18], xmm6; mov rax, [rsp-0x18]; ret: the slot is read.
    let graph = block(&[
        &[0x0f, 0x29, 0x74, 0x24, 0xe8],
        &[0x48, 0x8b, 0x44, 0x24, 0xe8],
        RET,
    ]);
    let after = run_with(&graph, profile::current()).decompilation.text();
    assert!(after.contains("xmm6"), "{after}");
    assert!(!after.contains("saves of xmm6"), "{after}");
}

/// sub rsp, 0x38; <before>; lea rcx, [rsp+0x28]; call; <after>;
/// add rsp, 0x38; ret: a call given the frame address entry RSP - 0x10.
fn around_a_frame_call(before: &[&[u8]], after: &[&[u8]]) -> String {
    let mut code: Vec<&[u8]> = vec![&[0x48, 0x83, 0xec, 0x38]];
    code.extend_from_slice(before);
    code.extend_from_slice(&[&[0x48, 0x8d, 0x4c, 0x24, 0x28], CALL]);
    code.extend_from_slice(after);
    code.extend_from_slice(&[&[0x48, 0x83, 0xc4, 0x38], RET]);
    run_with(&block(&code), profile::current())
        .decompilation
        .text()
}

#[test]
fn a_slot_in_use_when_a_frame_address_is_given_away_stays_memory() {
    // mov dword [rsp+0x20], edx before the call, mov eax, [rsp+0x20]
    // after: the callee may reach entry RSP - 0x18 from the address it is
    // given and change it.
    let after = around_a_frame_call(&[&[0x89, 0x54, 0x24, 0x20]], &[&[0x8b, 0x44, 0x24, 0x20]]);
    assert!(!after.contains("local_18"), "{after}");
    assert!(!after.contains("&local_10"), "{after}");
    assert!(after.contains("rsp - 0x18"), "{after}");
    assert!(!after.contains("touches only the object"), "{after}");
    // Stored before the call and never read: the callee may read it.
    let after = around_a_frame_call(&[&[0x89, 0x54, 0x24, 0x20]], &[]);
    assert!(!after.contains("local_18"), "{after}");
    // Stored and read after the call only: the callee may have given the
    // address to a thread, which writes the slot between the two.
    let after = around_a_frame_call(&[], &[&[0x89, 0x54, 0x24, 0x20], &[0x8b, 0x44, 0x24, 0x20]]);
    assert!(!after.contains("local_18"), "{after}");
    assert!(after.contains("rsp - 0x18"), "{after}");
}

#[test]
fn a_slot_used_only_where_no_frame_address_was_given_away_has_a_name() {
    // sub rsp, 0x38; test r8b, 1; je other; lea rcx, [rsp+0x28]; call;
    // jmp end; other: mov [rsp+0x20], edx; mov eax, [rsp+0x20];
    // end: add rsp, 0x38; ret. No path to a use of the slot has given
    // the address, and none gives it after that.
    let mut graph = block(&[
        &[0x48, 0x83, 0xec, 0x38],
        &[0x41, 0xf6, 0xc0, 0x01],
        &[0x74, 0x0c],
        &[0x48, 0x8d, 0x4c, 0x24, 0x28],
        CALL,
        &[0xeb, 0x08],
        &[0x89, 0x54, 0x24, 0x20],
        &[0x8b, 0x44, 0x24, 0x20],
        &[0x48, 0x83, 0xc4, 0x38],
        RET,
    ]);
    let mut code = std::mem::take(&mut graph.blocks[0].instructions);
    let (given, other, end) = (code[3].address, code[6].address, code[8].address);
    code[2].flow = "conditional_branch".to_owned();
    code[2].successors = vec![given, other];
    code[5].flow = "branch".to_owned();
    code[5].successors = vec![end];
    let last = code.split_off(8);
    let slot = code.split_off(6);
    let call = code.split_off(3);
    graph.blocks = [
        (code, vec![given, other]),
        (call, vec![end]),
        (slot, vec![end]),
        (last, Vec::new()),
    ]
    .into_iter()
    .map(|(instructions, successors)| Block {
        start: instructions[0].address,
        instructions,
        successors,
    })
    .collect();
    let after = run_with(&graph, profile::current()).decompilation.text();
    has(&after, "uint32_t local_18;");
}

#[test]
fn the_one_object_holding_all_the_locals_is_a_structure() {
    // sub rsp, 0x38; lea rcx, [rsp+0x20]; call; mov eax, [rsp+0x24];
    // add eax, [rsp+0x20]; add rax, [rsp+0x28]; add rsp, 0x38; ret: the
    // object reaches from entry RSP - 0x18, right above the home space the
    // call is given, to the return address: a callee given it reaches no
    // other byte of the frame.
    let graph = block(&[
        &[0x48, 0x83, 0xec, 0x38],
        &[0x48, 0x8d, 0x4c, 0x24, 0x20],
        CALL,
        &[0x8b, 0x44, 0x24, 0x24],
        &[0x03, 0x44, 0x24, 0x20],
        &[0x48, 0x03, 0x44, 0x24, 0x28],
        &[0x48, 0x83, 0xc4, 0x38],
        RET,
    ]);
    let after = run_with(&graph, profile::current()).decompilation.text();
    for line in [
        "uint32_t field_0;",
        "uint32_t field_4;",
        "uint64_t field_8;",
        "uint8_t pad_10[8];",
    ] {
        has(&after, line);
    }
    assert!(after.contains("(&local_18)"), "{after}");
    assert!(after.contains("local_18.field_4"), "{after}");
    assert!(!after.contains("rsp - "), "{after}");
}

#[test]
fn a_frame_address_kept_in_a_slot_nothing_loads_is_given_to_no_callee() {
    // sub rsp, 0x38; mov [rsp+0x20], rcx; lea rax, [rsp+0x20];
    // mov [rsp+0x28], rax; xor ecx, ecx; call; mov rax, [rsp+0x20];
    // add rsp, 0x38; ret: a dead pointer variable; the call is given no
    // frame address, so the slot read across it keeps its name.
    let graph = block(&[
        &[0x48, 0x83, 0xec, 0x38],
        &[0x48, 0x89, 0x4c, 0x24, 0x20],
        &[0x48, 0x8d, 0x44, 0x24, 0x20],
        &[0x48, 0x89, 0x44, 0x24, 0x28],
        &[0x31, 0xc9],
        CALL,
        &[0x48, 0x8b, 0x44, 0x24, 0x20],
        &[0x48, 0x83, 0xc4, 0x38],
        RET,
    ]);
    let after = run_with(&graph, profile::current()).decompilation.text();
    assert!(after.contains("local_18"), "{after}");
    assert!(!after.contains("rsp - 0x18"), "{after}");
}

#[test]
fn a_pointer_a_callee_hands_back_may_reach_any_frame_slot() {
    // sub rsp, 0x38; lea rcx, [rsp+0x28]; call; mov [rsp+0x20], rbx;
    // mov qword [rax], 0; mov rax, [rsp+0x20]; add rsp, 0x38; ret: the
    // callee may return the frame address it was given, or one below it,
    // so the store through its result may write the slot between the
    // slot's store and load.
    let graph = block(&[
        &[0x48, 0x83, 0xec, 0x38],
        &[0x48, 0x8d, 0x4c, 0x24, 0x28],
        CALL,
        &[0x48, 0x89, 0x5c, 0x24, 0x20],
        &[0x48, 0xc7, 0x00, 0x00, 0x00, 0x00, 0x00],
        &[0x48, 0x8b, 0x44, 0x24, 0x20],
        &[0x48, 0x83, 0xc4, 0x38],
        RET,
    ]);
    let after = run_with(&graph, profile::current()).decompilation.text();
    assert!(after.contains("rsp - 0x18"), "{after}");
    assert!(!after.contains("local_18"), "{after}");
}

#[test]
fn objects_passed_by_address_to_a_call_stay_memory() {
    // Nothing bounds what a callee given a frame address reads and
    // writes: no object it may reach is laid out as a local, a structure
    // or a byte array.
    let graphs = [
        // lea rcx, [rsp-0x10]; lea rdx, [rsp-8]; call; mov eax, [rsp-0x10];
        // ret: a narrow slot.
        block(&[
            &[0x48, 0x8d, 0x4c, 0x24, 0xf0],
            &[0x48, 0x8d, 0x54, 0x24, 0xf8],
            CALL,
            &[0x8b, 0x44, 0x24, 0xf0],
            RET,
        ]),
        // push rbx; sub rsp, 0x20; lea rcx, [rsp+0x18]; call;
        // mov eax, [rsp+0x18]; add rsp, 0x20; pop rbx; ret: an object up to
        // a register save.
        block(&[
            &[0x53],
            &[0x48, 0x83, 0xec, 0x20],
            &[0x48, 0x8d, 0x4c, 0x24, 0x18],
            CALL,
            &[0x8b, 0x44, 0x24, 0x18],
            &[0x48, 0x83, 0xc4, 0x20],
            &[0x5b],
            RET,
        ]),
        // sub rsp, 0x38; lea rcx, [rsp+0x18]; call; mov eax, [rsp+0x24];
        // add eax, [rsp+0x20]; add rax, [rsp+0x28]; add rsp, 0x38; ret: an
        // object read at several offsets, 8 bytes above the home space the
        // call is given: the callee may reach the 8 bytes below it.
        block(&[
            &[0x48, 0x83, 0xec, 0x38],
            &[0x48, 0x8d, 0x4c, 0x24, 0x28],
            CALL,
            &[0x8b, 0x44, 0x24, 0x2c],
            &[0x03, 0x44, 0x24, 0x28],
            &[0x48, 0x03, 0x44, 0x24, 0x20],
            &[0x48, 0x83, 0xc4, 0x38],
            RET,
        ]),
        // lea rcx, [rsp-0x18]; lea rdx, [rsp-0x10]; call; ret: objects
        // nothing accesses.
        block(&[
            &[0x48, 0x8d, 0x4c, 0x24, 0xe8],
            &[0x48, 0x8d, 0x54, 0x24, 0xf0],
            CALL,
            RET,
        ]),
    ];
    for graph in &graphs {
        let after = run_with(graph, profile::current()).decompilation.text();
        assert!(!after.contains("local_"), "{after}");
        assert!(!after.contains("struct "), "{after}");
        assert!(after.contains("(rsp - 0x"), "{after}");
        assert!(!after.contains("bounded by the frame layout"), "{after}");
    }
}

// The struct-types layer (`PassSet::STRUCT_TYPES`).

/// The text under the dispatcher before the struct-types layer and under
/// `current()`.
fn struct_texts(instructions: &[&[u8]]) -> (String, String, Output) {
    let graph = block(instructions);
    let before = run_with(&graph, profile::before_struct_types());
    let after = run_with(&graph, profile::current());
    assert!(after.profile.has_struct_types());
    assert!(!before.profile.has_struct_types());
    assert_eq!(after.decompilation.status, before.decompilation.status);
    (
        before.decompilation.text(),
        after.decompilation.text(),
        after,
    )
}

#[test]
fn a_pointer_accessed_at_several_offsets_points_to_a_structure() {
    // mov eax, [rcx+8]; add rax, [rcx+0x10]; ret
    let (before, after, output) =
        struct_texts(&[&[0x8b, 0x41, 0x08], &[0x48, 0x03, 0x41, 0x10], RET]);
    // Before the layer: a `uint32_t *` whose 64-bit access keeps its cast.
    has(
        &before,
        "return rcx[2] + *(uint64_t*)(rcx + 4 /* 0x10 bytes */);",
    );
    let lines: Vec<&str> = after.lines().collect();
    assert_eq!(
        lines[..6],
        [
            "struct s_140001000_1 {",
            "    uint8_t pad_0[8];",
            "    uint32_t field_8;",
            "    uint8_t pad_c[4];",
            "    uint64_t field_10;",
            "};",
        ],
        "{after}"
    );
    has(
        &after,
        "uint64_t sub_140001000(struct s_140001000_1 *rcx) {",
    );
    assert!(after.contains("rcx->field_8"), "{after}");
    assert!(after.contains("rcx->field_10"), "{after}");
    assert!(!after.contains("*(uint"), "{after}");
    let types = output
        .decompilation
        .library_types
        .as_ref()
        .expect("reported");
    let row = types
        .inferred
        .iter()
        .find(|row| row.name == "rcx")
        .expect("rcx is reported");
    assert_eq!(row.ty, "struct s_140001000_1 *");
    assert_eq!(row.source, "inferred_from_use");
    assert_eq!(row.role, "every access is a field at a constant offset");
}

#[test]
fn stores_through_a_structure_pointer_are_fields() {
    // mov dword [rcx+4], 1; mov [rcx+8], rdx; ret
    let (_, after, _) = struct_texts(&[
        &[0xc7, 0x41, 0x04, 0x01, 0x00, 0x00, 0x00],
        &[0x48, 0x89, 0x51, 0x08],
        RET,
    ]);
    has(
        &after,
        "void sub_140001000(struct s_140001000_1 *rcx, uint64_t rdx) {",
    );
    has(&after, "rcx->field_4 = 1;");
    has(&after, "rcx->field_8 = rdx;");
    has(&after, "uint32_t field_4;");
}

/// The field is one of the widths, the other a cast of its address.
#[test]
fn two_widths_at_one_offset_are_one_field() {
    // mov eax, [rcx+8]; movzx edx, byte [rcx+8]; add eax, edx;
    // add eax, [rcx+0x10]; ret
    let (_, after, _) = struct_texts(&[
        &[0x8b, 0x41, 0x08],
        &[0x0f, 0xb6, 0x51, 0x08],
        &[0x01, 0xd0],
        &[0x03, 0x41, 0x10],
        RET,
    ]);
    has(&after, "uint32_t field_8;");
    has(
        &after,
        "return rcx->field_8 + *(uint8_t*)&rcx->field_8 + rcx->field_10;",
    );
}

#[test]
fn a_pointer_in_other_arithmetic_is_no_structure() {
    // mov eax, [rcx]; add eax, [rcx+4]; add eax, [rcx+8]; add rax, rcx; ret
    let (before, after, _) = struct_texts(&[
        &[0x8b, 0x01],
        &[0x03, 0x41, 0x04],
        &[0x03, 0x41, 0x08],
        &[0x48, 0x01, 0xc8],
        RET,
    ]);
    assert_eq!(before, after);
    has(&after, "uint64_t sub_140001000(uint32_t *rcx) {");
}

// Incoming stack arguments the header declares.

#[test]
fn a_stack_parameter_read_at_32_bits_is_the_parameter() {
    // mov eax, [rsp+0x28]; ret: the fifth Microsoft x64 argument.
    let (before, after, _) = texts(&[&[0x8b, 0x44, 0x24, 0x28], RET]);
    assert!(before.contains("*(uint32_t*)(rsp + 0x28)"), "{before}");
    assert!(after.contains("uint32_t stack_28) {"), "{after}");
    has(&after, "return /*?*/ stack_28;");
}

#[test]
fn a_stack_parameter_read_at_two_widths_reads_its_low_bits() {
    // mov eax, [rsp+0x28]; movzx ecx, byte [rsp+0x28]; add eax, ecx; ret
    let (_, after, _) = texts(&[
        &[0x8b, 0x44, 0x24, 0x28],
        &[0x0f, 0xb6, 0x4c, 0x24, 0x28],
        &[0x01, 0xc8],
        RET,
    ]);
    assert!(after.contains("uint32_t stack_28) {"), "{after}");
    assert!(after.contains("(uint8_t)stack_28"), "{after}");
    assert!(!after.contains("rsp + 0x28"), "{after}");
}

#[test]
fn a_stored_stack_parameter_is_assigned() {
    // mov [rsp+0x28], rcx; mov rax, [rsp+0x30]; add rax, [rsp+0x28]; ret
    let graph = block(&[
        &[0x48, 0x89, 0x4c, 0x24, 0x28],
        &[0x48, 0x8b, 0x44, 0x24, 0x30],
        &[0x48, 0x03, 0x44, 0x24, 0x28],
        RET,
    ]);
    let after = run_with(&graph, profile::current()).decompilation.text();
    assert!(
        after.contains("uint64_t stack_28, uint64_t stack_30) {"),
        "{after}"
    );
    assert!(!after.contains("rsp + 0x"), "{after}");
    has(&after, "stack_28 = rcx;");
}

#[test]
fn a_stack_parameter_stored_narrower_than_it_is_read_stays_memory() {
    // mov [rsp+0x28], ecx; mov rax, [rsp+0x28]; ret: the load reads bytes
    // the store leaves as the caller wrote them.
    let graph = block(&[
        &[0x89, 0x4c, 0x24, 0x28],
        &[0x48, 0x8b, 0x44, 0x24, 0x28],
        &[0x48, 0x03, 0x44, 0x24, 0x30],
        RET,
    ]);
    let after = run_with(&graph, profile::current()).decompilation.text();
    assert!(after.contains("*(uint32_t*)(rsp + 0x28) = "), "{after}");
    assert!(
        after.contains("*(uint64_t*)(rsp + 0x28) + stack_30"),
        "{after}"
    );
}

#[test]
fn a_stack_parameter_below_an_address_let_go_stays_memory() {
    // lea rcx, [rsp+0x20]; call; mov eax, [rsp+0x28]; ret: the object at
    // the home space's end may be a `va_start` that reaches the argument.
    let (_, after, _) = texts(&[
        &[0x48, 0x8d, 0x4c, 0x24, 0x20],
        CALL,
        &[0x8b, 0x44, 0x24, 0x28],
        RET,
    ]);
    assert!(after.contains("*(uint32_t*)(rsp + 0x28)"), "{after}");
}

#[test]
fn a_stack_parameter_read_inside_its_slot_stays_memory() {
    // mov eax, [rsp+0x28]; add eax, [rsp+0x2c]; ret
    let (_, after, _) = texts(&[&[0x8b, 0x44, 0x24, 0x28], &[0x03, 0x44, 0x24, 0x2c], RET]);
    assert!(after.contains("*(uint32_t*)(rsp + 0x28)"), "{after}");
    assert!(after.contains("*(uint32_t*)(rsp + 0x2c)"), "{after}");
}

#[test]
fn a_system_v_stack_parameter_is_the_parameter() {
    // mov rax, [rsp+8]; ret: the seventh System V argument.
    let mut graph = block(&[&[0x48, 0x8b, 0x44, 0x24, 0x08], RET]);
    graph.format = "elf".to_owned();
    let after = run_with(&graph, profile::current()).decompilation.text();
    assert!(after.contains("uint64_t stack_8) {"), "{after}");
    has(&after, "return /*?*/ stack_8;");
}

// Frame objects whose extent only the frame layout bounds.

#[test]
fn no_frame_assumption_is_stated_when_no_frame_name_is_printed() {
    // push rbx; mov dword [rsp+0x10], 7; lea rcx, [rsp+0x10]; call;
    // pop rbx; ret: the home object reaches the end of the home space and
    // stays memory; the slot of RBX's save is known but printed nowhere,
    // so the text names no frame object and rests on no assumption about
    // one.
    let graph = block(&[
        &[0x53],
        &[0xc7, 0x44, 0x24, 0x10, 0x07, 0x00, 0x00, 0x00],
        &[0x48, 0x8d, 0x4c, 0x24, 0x10],
        CALL,
        &[0x5b],
        RET,
    ]);
    let after = run_with(&graph, profile::current()).decompilation.text();
    assert!(after.contains("rsp + 8"), "{after}");
    assert!(after.contains("saves of rbx not shown"), "{after}");
    assert!(!after.contains("home_"), "{after}");
    assert!(!after.contains("touches only the object"), "{after}");
}

#[test]
fn a_home_object_reaching_into_spilled_parameters_stays_memory() {
    // mov [rsp+0x20], r9; lea rcx, [rsp+0x18]; call; ret: a `va_start`
    // over the spilled R9 may read on into the stack arguments.
    let graph = block(&[
        &[0x4c, 0x89, 0x4c, 0x24, 0x20],
        &[0x48, 0x8d, 0x4c, 0x24, 0x18],
        CALL,
        RET,
    ]);
    let after = run_with(&graph, profile::current()).decompilation.text();
    assert!(after.contains("rsp + 0x18"), "{after}");
    assert!(!after.contains("home_18"), "{after}");
}

#[test]
fn a_stack_argument_stored_before_a_tail_call_stays_memory() {
    // mov rax, [rsp+0x30]; mov [rsp+0x28], rax; jmp: the store may be the
    // fifth argument of the function jumped to, which reads the same slot.
    let mut graph = block(&[
        &[0x48, 0x8b, 0x44, 0x24, 0x30],
        &[0x48, 0x89, 0x44, 0x24, 0x28],
        &[0xe9, 0x00, 0x10, 0x00, 0x00],
    ]);
    let jump = ENTRY + 10;
    let record = graph.blocks[0].instructions.last_mut().unwrap();
    record.flow = "jump".to_owned();
    graph.warnings.push(format!(
        "{}jump at 0x{jump:x} to 0x{:x}, test",
        crate::analysis::TAIL_JUMP_WARNING_PREFIX,
        jump + 5 + 0x1000
    ));
    let after = run_with(&graph, profile::current()).decompilation.text();
    assert!(after.contains("tail call"), "{after}");
    assert!(
        after.contains("*(uint64_t*)(rsp + 0x28) = stack_30;"),
        "{after}"
    );
}

// Arithmetic on a frame address leaves only its object memory.

#[test]
fn an_array_indexed_by_a_variable_leaves_a_slot_below_it_named() {
    // sub rsp, 0x48; mov [rsp+0x28], rcx; and edx, 3;
    // mov eax, [rsp+rdx*4+0x30]; add rax, [rsp+0x28]; add rsp, 0x48; ret:
    // the array at entry RSP - 0x18 is read at a variable index; the slot
    // at - 0x20 lies below it.
    let graph = block(&[
        &[0x48, 0x83, 0xec, 0x48],
        &[0x48, 0x89, 0x4c, 0x24, 0x28],
        &[0x83, 0xe2, 0x03],
        &[0x8b, 0x44, 0x94, 0x30],
        &[0x48, 0x03, 0x44, 0x24, 0x28],
        &[0x48, 0x83, 0xc4, 0x48],
        RET,
    ]);
    let after = run_with(&graph, profile::current()).decompilation.text();
    has(&after, "uint64_t local_20;");
    has(&after, "local_20 = rcx;");
    assert!(!after.contains("rsp - 0x20"), "{after}");
    // The array stays memory.
    assert!(after.contains("rsp - 0x48 + "), "{after}");
    assert!(
        after.contains("a pointer indexed from a frame address stays below the register saves"),
        "{after}"
    );
}

/// sub rsp, 0x48; mov [rsp+0x28], rcx; lea rax, [rsp+0x30];
/// mov [rsp+8], rax; mov rax, [rsp+8]; <index>; mov dword [rax+rdx*4], 0;
/// mov rax, [rsp+0x28]; add rsp, 0x48; ret: the frame address entry RSP -
/// 0x18 is kept in a slot and loaded back (a pointer variable at -O0),
/// then indexed.
fn reloaded_frame_address(index: &[u8]) -> String {
    let graph = block(&[
        &[0x48, 0x83, 0xec, 0x48],
        &[0x48, 0x89, 0x4c, 0x24, 0x28],
        &[0x48, 0x8d, 0x44, 0x24, 0x30],
        &[0x48, 0x89, 0x44, 0x24, 0x08],
        &[0x48, 0x8b, 0x44, 0x24, 0x08],
        index,
        &[0xc7, 0x04, 0x90, 0x00, 0x00, 0x00, 0x00],
        &[0x48, 0x8b, 0x44, 0x24, 0x28],
        &[0x48, 0x83, 0xc4, 0x48],
        RET,
    ]);
    run_with(&graph, profile::current()).decompilation.text()
}

#[test]
fn a_frame_address_loaded_back_and_indexed_below_leaves_the_whole_frame_memory() {
    // movsxd rdx, edx: the index may be negative, and the store may reach
    // the slot at - 0x20 below the address.
    let after = reloaded_frame_address(&[0x48, 0x63, 0xd2]);
    assert!(!after.contains("local_20"), "{after}");
    assert!(after.contains("rsp - 0x20"), "{after}");
    // and edx, 3: it reaches only upward, and the slot below is named.
    let after = reloaded_frame_address(&[0x83, 0xe2, 0x03]);
    has(&after, "local_20 = rcx;");
}

#[test]
fn a_frame_address_read_through_a_pointer_to_it_is_followed() {
    // sub rsp, 0x48; mov [rsp+0x28], rcx; lea rax, [rsp+0x30];
    // mov [rsp+8], rax; lea rax, [rsp+8]; mov [rsp+0x10], rax;
    // mov rax, [rsp+0x10]; mov rax, [rax]; movsxd rdx, edx;
    // mov dword [rax+rdx*4], 0; mov rax, [rsp+0x28]; add rsp, 0x48; ret:
    // `int **pp = &p; (*pp)[k] = 0;` with p the frame address entry RSP -
    // 0x18. The index may be negative and reach the slot at - 0x20.
    let graph = block(&[
        &[0x48, 0x83, 0xec, 0x48],
        &[0x48, 0x89, 0x4c, 0x24, 0x28],
        &[0x48, 0x8d, 0x44, 0x24, 0x30],
        &[0x48, 0x89, 0x44, 0x24, 0x08],
        &[0x48, 0x8d, 0x44, 0x24, 0x08],
        &[0x48, 0x89, 0x44, 0x24, 0x10],
        &[0x48, 0x8b, 0x44, 0x24, 0x10],
        &[0x48, 0x8b, 0x00],
        &[0x48, 0x63, 0xd2],
        &[0xc7, 0x04, 0x90, 0x00, 0x00, 0x00, 0x00],
        &[0x48, 0x8b, 0x44, 0x24, 0x28],
        &[0x48, 0x83, 0xc4, 0x48],
        RET,
    ]);
    let after = run_with(&graph, profile::current()).decompilation.text();
    assert!(!after.contains("local_20"), "{after}");
    assert!(after.contains("rsp - 0x20"), "{after}");
}

/// sub rsp, 0x48; mov [rsp+0x28], rcx; lea rax, [rsp+0x30];
/// mov [0x2000], rax; <rest>; mov rax, [rsp+0x28]; add rsp, 0x48; ret: the
/// frame address entry RSP - 0x18 stored in a global.
fn frame_address_in_a_global(rest: &[&[u8]]) -> String {
    let mut code: Vec<&[u8]> = vec![
        &[0x48, 0x83, 0xec, 0x48],
        &[0x48, 0x89, 0x4c, 0x24, 0x28],
        &[0x48, 0x8d, 0x44, 0x24, 0x30],
        &[0x48, 0x89, 0x04, 0x25, 0x00, 0x20, 0x00, 0x00],
    ];
    code.extend_from_slice(rest);
    code.extend_from_slice(&[
        &[0x48, 0x8b, 0x44, 0x24, 0x28],
        &[0x48, 0x83, 0xc4, 0x48],
        RET,
    ]);
    run_with(&block(&code), profile::current())
        .decompilation
        .text()
}

#[test]
fn a_frame_address_kept_in_a_global_and_read_back_leaves_the_whole_frame_memory() {
    // mov rax, [0x2000]; movsxd rdx, edx; mov dword [rax+rdx*4], 0: the
    // function reads the address back from the global and writes below
    // it.
    let after = frame_address_in_a_global(&[
        &[0x48, 0x8b, 0x04, 0x25, 0x00, 0x20, 0x00, 0x00],
        &[0x48, 0x63, 0xd2],
        &[0xc7, 0x04, 0x90, 0x00, 0x00, 0x00, 0x00],
    ]);
    assert!(!after.contains("local_20"), "{after}");
    // Never read back here: another thread may read the global and write
    // below the address, so the slot in use then stays memory too.
    let after = frame_address_in_a_global(&[]);
    assert!(!after.contains("local_20"), "{after}");
    has(&after, "*(uint64_t*)(rsp - 0x20) = rcx;");
}

#[test]
fn a_sign_extended_index_leaves_the_whole_frame_memory() {
    // As above with movsxd rdx, edx for the mask: the index may be
    // negative, and the store may reach the slot below the array.
    let graph = block(&[
        &[0x48, 0x83, 0xec, 0x48],
        &[0x48, 0x89, 0x4c, 0x24, 0x28],
        &[0x48, 0x8d, 0x4c, 0x24, 0x30],
        CALL,
        &[0x48, 0x63, 0xd2],
        &[0x8b, 0x44, 0x94, 0x30],
        &[0x48, 0x03, 0x44, 0x24, 0x28],
        &[0x48, 0x83, 0xc4, 0x48],
        RET,
    ]);
    let after = run_with(&graph, profile::current()).decompilation.text();
    assert!(!after.contains("local_20"), "{after}");
    assert!(after.contains("rsp - 0x20"), "{after}");
}

#[test]
fn a_masked_frame_address_leaves_the_whole_frame_memory() {
    // mov [rsp-0x10], rcx; lea rax, [rsp-0x40]; and rax, -32;
    // mov [rax], rdx; mov rax, [rsp-0x10]; ret: the realigned pointer may
    // reach any slot.
    let graph = block(&[
        &[0x48, 0x89, 0x4c, 0x24, 0xf0],
        &[0x48, 0x8d, 0x44, 0x24, 0xc0],
        &[0x48, 0x83, 0xe0, 0xe0],
        &[0x48, 0x89, 0x10],
        &[0x48, 0x8b, 0x44, 0x24, 0xf0],
        RET,
    ]);
    let after = run_with(&graph, profile::current()).decompilation.text();
    assert!(after.contains("*(uint64_t*)(rsp - 0x10) = rcx;"), "{after}");
    assert!(!after.contains("local_"), "{after}");
}

#[test]
fn an_unmodelled_instruction_without_memory_effects_keeps_the_frame_named() {
    // mov qword [rsp-8], 5; (an instruction whose effects are bounded to no
    // tracked state); mov rax, [rsp-8]; ret
    let graph = block(&[
        &[0x48, 0xc7, 0x44, 0x24, 0xf8, 5, 0, 0, 0],
        &[0xf3, 0x0f, 0x1e, 0xfb],
        &[0x48, 0x8b, 0x44, 0x24, 0xf8],
        RET,
    ]);
    let after = run_with(&graph, profile::current()).decompilation.text();
    assert!(after.contains("__opaque("), "{after}");
    assert!(!after.contains(", memory)"), "{after}");
    has(&after, "uint64_t local_8;");
    assert!(!after.contains("rsp - 8"), "{after}");
}

// Frame objects accessed at several offsets (the struct-types layer).

#[test]
fn overlapping_accesses_of_an_object_passed_by_address_stay_memory() {
    // As above with a 64-bit read at 0 over the 32-bit field at 4.
    let graph = block(&[
        &[0x48, 0x83, 0xec, 0x38],
        &[0x48, 0x8d, 0x4c, 0x24, 0x20],
        CALL,
        &[0x8b, 0x44, 0x24, 0x24],
        &[0x48, 0x03, 0x44, 0x24, 0x20],
        &[0x48, 0x83, 0xc4, 0x38],
        RET,
    ]);
    let after = run_with(&graph, profile::current()).decompilation.text();
    assert!(!after.contains("struct"), "{after}");
    assert!(after.contains("*(uint32_t*)(rsp - 0x14)"), "{after}");
}

#[test]
fn a_misaligned_access_of_an_object_passed_by_address_stays_memory() {
    // As above with a 32-bit read at offset 2 of the object.
    let graph = block(&[
        &[0x48, 0x83, 0xec, 0x38],
        &[0x48, 0x8d, 0x4c, 0x24, 0x20],
        CALL,
        &[0x8b, 0x44, 0x24, 0x22],
        &[0x48, 0x83, 0xc4, 0x38],
        RET,
    ]);
    let after = run_with(&graph, profile::current()).decompilation.text();
    assert!(!after.contains("struct"), "{after}");
    assert!(after.contains("*(uint32_t*)(rsp - 0x16)"), "{after}");
}

#[test]
fn an_index_with_a_constant_below_an_object_keeps_the_object_memory() {
    // sub rsp, 0x58; lea rcx, [rsp+0x10]; call; mov byte [rsp+rax-0x10], 0;
    // mov eax, [rsp+0x28]; add eax, [rsp+0x10]; add rsp, 0x58; ret: the
    // store is `buf[n - 0x20]` for the object at entry RSP - 0x48, whose
    // lowest computed address lies below it.
    let graph = block(&[
        &[0x48, 0x83, 0xec, 0x58],
        &[0x48, 0x8d, 0x4c, 0x24, 0x10],
        CALL,
        &[0xc6, 0x44, 0x04, 0xf0, 0x00],
        &[0x8b, 0x44, 0x24, 0x28],
        &[0x03, 0x44, 0x24, 0x10],
        &[0x48, 0x83, 0xc4, 0x58],
        RET,
    ]);
    let after = run_with(&graph, profile::current()).decompilation.text();
    assert!(!after.contains("struct"), "{after}");
    assert!(after.contains("*(uint32_t*)(rsp - 0x30)"), "{after}");
}

/// The text under the current profile.
fn current_text(instructions: &[&[u8]]) -> String {
    run_with(&block(instructions), profile::current())
        .decompilation
        .text()
}

/// `<extend>; mov rcx, rax; <op> rcx, rax; and eax, 0x1f; movzx eax,
/// byte [rdx+rax]; neg rax; and rax, rcx; ret`: the zero extension of ECX
/// or CX is both operands of `op`, inline, and indexes a byte.
fn both_sides(extend: &[u8], op: &[u8]) -> String {
    current_text(&[
        extend,
        &[0x48, 0x89, 0xc1],
        op,
        &[0x83, 0xe0, 0x1f],
        &[0x0f, 0xb6, 0x04, 0x02],
        &[0x48, 0xf7, 0xd8],
        &[0x48, 0x21, 0xc8],
        RET,
    ])
}

#[test]
fn a_value_widened_on_both_sides_keeps_one_extension() {
    // imul rcx, rax: the 64-bit square of the zero-extended ECX. Either
    // operand may go without its cast (C widens it to the other's
    // `uint64_t`), never both: `rcx * rcx` multiplies modulo 2^32.
    let text = both_sides(&[0x89, 0xc8], &[0x48, 0x0f, 0xaf, 0xc8]);
    assert!(!text.contains("rcx * rcx"), "{text}");
    assert!(
        text.contains("rcx * (uint64_t)rcx") || text.contains("(uint64_t)rcx * rcx"),
        "{text}"
    );
    // add rcx, rax: the 64-bit sum, which carries into bit 32.
    let text = both_sides(&[0x89, 0xc8], &[0x48, 0x01, 0xc1]);
    assert!(!text.contains("rcx + rcx"), "{text}");
    assert!(text.contains("(uint64_t)rcx * 2"), "{text}");
    // Counter-case: a 64-bit other operand lets the extension go.
    // mov eax, ecx; imul rax, rdx; ret
    let text = current_text(&[&[0x89, 0xc8], &[0x48, 0x0f, 0xaf, 0xc2], RET]);
    assert!(
        text.contains("return rcx * rdx;") || text.contains("return rdx * rcx;"),
        "{text}"
    );
}

#[test]
fn a_square_of_a_16_bit_value_is_not_an_int_product() {
    // movzx eax, cx; ...; imul rcx, rax: the 64-bit square of the
    // zero-extended CX. Both operands printed as the 16-bit value would be
    // promoted to `int`, whose product overflows from 46341 on.
    let text = both_sides(&[0x0f, 0xb7, 0xc1], &[0x48, 0x0f, 0xaf, 0xc8]);
    assert!(!text.contains("rcx * rcx"), "{text}");
    assert!(
        text.contains("rcx * (uint64_t)rcx") || text.contains("(uint64_t)rcx * rcx"),
        "{text}"
    );
}

/// `r = c & 1 ? *x : constant; return r op x[1];` as compilers lay it out:
/// test r8b, 1; `set`: mov eax, constant (or edx, ...); je +2;
/// mov eax, [rcx]; mov edx, [rcx + 4]; `operation`; ret. The constant is
/// printed in place on its own path.
fn chosen(set: &[u8], operation: &[&[u8]]) -> String {
    let mut instructions: Vec<&[u8]> = vec![
        &[0x41, 0xf6, 0xc0, 0x01],
        set,
        &[0x74, 0x02],
        &[0x8b, 0x01],
        &[0x8b, 0x51, 0x04],
    ];
    instructions.extend(operation);
    instructions.push(RET);
    let mut graph = block(&instructions);
    let mut code = std::mem::take(&mut graph.blocks[0].instructions);
    let after = code[4].address;
    let taken = code[3].address;
    code[2].flow = "conditional_branch".to_owned();
    code[2].successors = vec![after, taken];
    let last = code.split_off(4);
    let load = code.split_off(3);
    graph.blocks = [
        (code, vec![after, taken]),
        (load, vec![after]),
        (last, Vec::new()),
    ]
    .into_iter()
    .map(|(instructions, successors)| Block {
        start: instructions[0].address,
        instructions,
        successors,
    })
    .collect();
    let output = run_with(&graph, profile::current());
    crate::decompile::emit::tests::unclaimed(&output.decompilation.text())
}

#[test]
fn a_constant_printed_for_a_variable_leaves_the_operation_its_width() {
    // Each operation is on 64-bit registers. `field_4` is a
    // `uint32_t` and the constant an `int` or `unsigned`, so without a
    // cast C computes in 32 bits: the sum loses its carry, the difference
    // its borrow.
    let ones: &[u8] = &[0xb8, 0xff, 0xff, 0xff, 0xff];
    let two: &[u8] = &[0xb8, 0x02, 0x00, 0x00, 0x00];
    let load = "(uint64_t)rcx->field_4";
    for (set, operation, expected) in [
        // add rax, rdx
        (
            ones,
            &[0x48u8, 0x01, 0xd0][..],
            [
                format!("{load} + 0xffffffff"),
                format!("0xffffffff + {load}"),
            ],
        ),
        // sub rax, rdx
        (
            two,
            &[0x48, 0x29, 0xd0],
            [format!("2 - {load}"), String::new()],
        ),
        // imul rax, rdx
        (
            ones,
            &[0x48, 0x0f, 0xaf, 0xc2],
            [
                format!("{load} * 0xffffffff"),
                format!("0xffffffff * {load}"),
            ],
        ),
    ] {
        let text = chosen(set, &[operation]);
        assert!(
            expected
                .iter()
                .any(|line| !line.is_empty() && text.contains(line)),
            "missing {expected:?} in:\n{text}"
        );
    }
}

#[test]
fn a_constant_printed_for_a_variable_costs_no_cast_where_c_is_wide_enough() {
    // xor eax, edx: 32 bits, as C computes it.
    let text = chosen(&[0xb8, 0xff, 0xff, 0xff, 0xff], &[&[0x31, 0xd0]]);
    assert!(text.contains("(0xffffffff ^ rcx->field_4)"), "{text}");
    // mov rdx, [rcx + 4]; add rax, rdx: a 64-bit operand makes the sum one
    // of 64 bits. The 32-bit load before it is a read nothing uses.
    let text = chosen(
        &[0xb8, 0xff, 0xff, 0xff, 0xff],
        &[&[0x48, 0x8b, 0x51, 0x04], &[0x48, 0x01, 0xd0]],
    );
    assert!(
        text.contains("return v1 + *(uint64_t*)&rcx->field_4;")
            && text.contains(" = rcx->field_4;"),
        "{text}"
    );
}

#[test]
fn a_product_of_literals_that_fits_an_int_needs_no_cast() {
    // lea rax, [rdx+rax*4] with 3 in rax: C's `3 * 4` is the
    // `int` 12, but the sum with a `uint32_t` is still one of 64 bits.
    let text = chosen(
        &[0xb8, 0x03, 0x00, 0x00, 0x00],
        &[&[0x48, 0x8d, 0x04, 0x82]],
    );
    assert!(!text.contains("(uint64_t)3"), "{text}");
    assert!(text.contains("(uint64_t)rcx->field_4 + 3 * 4"), "{text}");
}

#[test]
fn a_home_slot_read_as_a_double_is_the_parameter_whose_spill_is_hidden() {
    // mov [rsp+0x10], rdx; movsd xmm0, [rsp+0x10]; addsd xmm0, xmm0; ret:
    // `union { uint64_t u; double d; } g; g.u = b; return g.d + g.d;`
    let graph = block(&[
        &[0x48, 0x89, 0x54, 0x24, 0x10],
        &[0xf2, 0x0f, 0x10, 0x44, 0x24, 0x10],
        &[0xf2, 0x0f, 0x58, 0xc0],
        RET,
    ]);
    let text = run_with(&graph, profile::current()).decompilation.text();
    // The slot has no other store: a text that hides this one must not
    // name the slot.
    assert!(!text.contains("home_10"), "{text}");
    assert!(!text.contains("rsp + 0x10"), "{text}");
    assert!(text.contains("__double_from_bits(rdx)"), "{text}");
}

#[test]
fn a_home_slot_reached_by_an_index_keeps_its_spill() {
    // mov [rsp+0x10], rdx; and r8d, 1; mov eax, [rsp+r8*4+0x10]; ret:
    // `union { uint64_t u; uint32_t w[2]; } g; g.u = b; return g.w[c & 1];`
    let graph = block(&[
        &[0x48, 0x89, 0x54, 0x24, 0x10],
        &[0x41, 0x83, 0xe0, 0x01],
        &[0x42, 0x8b, 0x44, 0x84, 0x10],
        RET,
    ]);
    let text = run_with(&graph, profile::current()).decompilation.text();
    has(&text, "*(uint64_t*)(rsp + 0x10) = rdx;");
    assert!(!text.contains("spills of"), "{text}");
}

#[test]
fn a_home_slot_reached_by_a_biased_index_keeps_its_spill() {
    // mov [rsp+8], rcx; movzx eax, byte [rsp+rcx-2]; ret: what MSVC /O2
    // makes of `((uint8_t *)&a)[a - 10]`. The constant part is below the
    // return address and the byte is in the slot, since `a` is 10 to 17.
    let graph = block(&[
        &[0x48, 0x89, 0x4c, 0x24, 0x08],
        &[0x0f, 0xb6, 0x44, 0x0c, 0xfe],
        RET,
    ]);
    let text = run_with(&graph, profile::current()).decompilation.text();
    has(&text, "*(uint64_t*)(rsp + 8) = rcx;");
    assert!(!text.contains("spills of"), "{text}");
}

#[test]
fn a_slot_stored_in_halves_and_read_whole_has_no_name() {
    // mov [rsp+8], ecx; mov [rsp+0xc], edx; mov rax, [rsp+8]; ret:
    // `union { uint32_t w[2]; uint64_t u; } g; g.w[0] = a; g.w[1] = b;
    // return g.u;`. The same below the return address.
    for (displacement, name) in [(0x08u8, "rsp + 8"), (0xf0, "rsp - 0x10")] {
        let graph = block(&[
            &[0x89, 0x4c, 0x24, displacement],
            &[0x89, 0x54, 0x24, displacement + 4],
            &[0x48, 0x8b, 0x44, 0x24, displacement],
            RET,
        ]);
        let text = run_with(&graph, profile::current()).decompilation.text();
        // The load prints as memory, so the store of its low half must.
        assert!(!text.contains("home_"), "{text}");
        assert!(!text.contains("local_"), "{text}");
        has(&text, &format!("*(uint32_t*)({name}) = rcx;"));
    }
}

#[test]
fn a_parameter_whose_end_pointer_is_passed_stays_memory() {
    // mov [rsp+8], rcx; sub rsp, 0x28; lea rcx, [rsp+0x38]; call;
    // mov rax, [rsp+0x30]; add rsp, 0x28; ret:
    // `clear_before(&a + 1); return a;` with `p[-1] = 0` in the callee.
    let graph = block(&[
        &[0x48, 0x89, 0x4c, 0x24, 0x08],
        &[0x48, 0x83, 0xec, 0x28],
        &[0x48, 0x8d, 0x4c, 0x24, 0x38],
        CALL,
        &[0x48, 0x8b, 0x44, 0x24, 0x30],
        &[0x48, 0x83, 0xc4, 0x28],
        RET,
    ]);
    let text = run_with(&graph, profile::current()).decompilation.text();
    assert!(!text.contains("spills of"), "{text}");
    has(&text, "*(uint64_t*)(rsp + 8) = rcx;");
    assert!(!text.contains("return rcx"), "{text}");
    assert!(text.contains("*(uint64_t*)(rsp + 8);"), "{text}");
}

/// `int a[4] = {n, n, n, n}; for (int *p = a; p != a + 4; p++) t += *p;`:
/// sub rsp, 0x38; mov [rsp+0x10], ecx; mov [rsp+0x14], ecx;
/// mov [rsp+0x18], ecx; mov [rsp+0x1c], ecx; lea rax, [rsp+0x10];
/// lea rdx, [rsp+0x20]; loop: add ecx, [rax]; add rax, 4; cmp rax, rdx;
/// jne loop; mov eax, ecx; add rsp, 0x38; ret. The end is a distance from
/// the stack pointer, so the array has to be memory at its place there: an
/// object with a name of its own is not 0x10 bytes below `rsp - 0x18`.
#[test]
fn an_array_walked_to_an_end_address_stays_memory() {
    let mut graph = block(&[
        &[0x48, 0x83, 0xec, 0x38],
        &[0x89, 0x4c, 0x24, 0x10],
        &[0x89, 0x4c, 0x24, 0x14],
        &[0x89, 0x4c, 0x24, 0x18],
        &[0x89, 0x4c, 0x24, 0x1c],
        &[0x48, 0x8d, 0x44, 0x24, 0x10],
        &[0x48, 0x8d, 0x54, 0x24, 0x20],
        &[0x03, 0x08],
        &[0x48, 0x83, 0xc0, 0x04],
        &[0x48, 0x39, 0xd0],
        &[0x75, 0xf5],
        &[0x89, 0xc8],
        &[0x48, 0x83, 0xc4, 0x38],
        RET,
    ]);
    let mut head = std::mem::take(&mut graph.blocks[0].instructions);
    let (again, after) = (head[7].address, head[11].address);
    head[10].flow = "conditional_branch".to_owned();
    head[10].successors = vec![after, again];
    let last = head.split_off(11);
    let body = head.split_off(7);
    graph.blocks = [
        (head, vec![again]),
        (body, vec![after, again]),
        (last, Vec::new()),
    ]
    .into_iter()
    .map(|(instructions, successors)| Block {
        start: instructions[0].address,
        instructions,
        successors,
    })
    .collect();
    let text = run_with(&graph, profile::current()).decompilation.text();
    assert!(text.contains("rsp - 0x18"), "{text}");
    assert!(!text.contains("local_"), "{text}");
}

/// `int a[4]; f(1, 2, 3, 4, a[k & 3]);`: sub rsp, 0x58;
/// mov [rsp+0x44], ecx; and ecx, 3; mov eax, [rsp+rcx*4+0x40];
/// mov [rsp+0x20], eax; mov ecx, 1; mov edx, 2; mov r8d, 3; mov r9d, 4;
/// call; add rsp, 0x58; ret. The array starts at `rsp + 0x40`, above the
/// slot of the fifth argument, which no index into it reaches.
#[test]
fn an_index_into_an_array_does_not_reach_the_arguments_below_it() {
    let text = |displacement: u8| {
        let mut graph = block(&[
            &[0x48, 0x83, 0xec, 0x58],
            &[0x89, 0x4c, 0x24, 0x44],
            &[0x83, 0xe1, 0x03],
            &[0x8b, 0x44, 0x8c, displacement],
            &[0x89, 0x44, 0x24, 0x20],
            &[0xb9, 1, 0, 0, 0],
            &[0xba, 2, 0, 0, 0],
            &[0x41, 0xb8, 3, 0, 0, 0],
            &[0x41, 0xb9, 4, 0, 0, 0],
            &[0xe8, 0, 1, 0, 0],
            &[0x48, 0x83, 0xc4, 0x58],
            RET,
        ]);
        graph.blocks[0].instructions[9].flow = "call".to_owned();
        run_with(&graph, profile::current()).decompilation.text()
    };
    let above = text(0x40);
    assert!(above.contains("(1, 2, 3, 4, "), "{above}");
    // An array at the slot itself: a load through the index may read it.
    let at = text(0x20);
    assert!(!at.contains("(1, 2, 3, 4, "), "{at}");
}

/// `int f(int *p, float x, float y, int k) { float w, h = *(float *)(p + 1);
/// do { w = x; x = y * h; y = w; k++; } while (k < *p); return k; }`:
/// movss xmm3, [rcx+4]; loop: movaps xmm0, xmm1; movaps xmm1, xmm2;
/// mulss xmm1, xmm3; movaps xmm2, xmm0; inc r9d; cmp r9d, [rcx]; jl loop;
/// mov eax, r9d; ret. XMM0 holds `w`, which the loop has read, and nothing
/// but the return reads what the last move sets: the result is `k`.
/// With movaps xmm0, xmm2; mulss xmm0, xmm3 after the loop, both registers
/// hold a value only a return reads, and the text claims neither.
#[test]
fn a_register_set_for_the_return_wins_over_a_spent_float() {
    let text = |after: &[&[u8]]| {
        let mut code: Vec<&[u8]> = vec![
            &[0xf3, 0x0f, 0x10, 0x59, 0x04],
            &[0x0f, 0x28, 0xc1],
            &[0x0f, 0x28, 0xca],
            &[0xf3, 0x0f, 0x59, 0xcb],
            &[0x0f, 0x28, 0xd0],
            &[0x41, 0xff, 0xc1],
            &[0x44, 0x3b, 0x09],
            &[0x7c, 0xeb],
        ];
        code.extend(after);
        code.extend([&[0x44, 0x89, 0xc8][..], RET]);
        let mut graph = block(&code);
        let mut head = std::mem::take(&mut graph.blocks[0].instructions);
        let (again, out) = (head[1].address, head[8].address);
        head[7].flow = "conditional_branch".to_owned();
        head[7].successors = vec![out, again];
        let last = head.split_off(8);
        let body = head.split_off(1);
        graph.blocks = [
            (head, vec![again]),
            (body, vec![out, again]),
            (last, Vec::new()),
        ]
        .into_iter()
        .map(|(instructions, successors)| Block {
            start: instructions[0].address,
            instructions,
            successors,
        })
        .collect();
        run_with(&graph, profile::current()).decompilation.text()
    };
    let header = |text: &str| {
        text.lines()
            .find(|line| line.ends_with(") {") && line.contains("sub_"))
            .unwrap_or_default()
            .to_owned()
    };
    let spent = text(&[]);
    assert!(header(&spent).starts_with("uint64_t "), "{spent}");
    let both = text(&[&[0x0f, 0x28, 0xc2], &[0xf3, 0x0f, 0x59, 0xc3]]);
    assert!(
        header(&both).starts_with("/*?*/") || both.contains("// partial"),
        "{both}"
    );
}

/// GCC's `int a[4]; t = va(7, 1, 2, 3, 4, 5, 6, 7); return t + a[n & 3];`:
/// sub rsp, 0x18; mov [rsp], esi; mov ebx, esi; and ebx, 3; six argument
/// registers; push 7; push 6; call; add eax, [rsp+rbx*4+0x10]; add rsp, 0x28;
/// ret. The array is indexed from the stack pointer the pushes left, which is
/// the address of the seventh argument, and starts 0x10 bytes above it.
#[test]
fn an_index_counted_from_a_pushed_argument_does_not_reach_it() {
    let text = |displacement: u8| {
        let mut graph = block(&[
            &[0x48, 0x83, 0xec, 0x18],
            &[0x89, 0x34, 0x24],
            &[0x89, 0xf3],
            &[0x83, 0xe3, 0x03],
            &[0xbf, 7, 0, 0, 0],
            &[0xbe, 1, 0, 0, 0],
            &[0xba, 2, 0, 0, 0],
            &[0xb9, 3, 0, 0, 0],
            &[0x41, 0xb8, 4, 0, 0, 0],
            &[0x41, 0xb9, 5, 0, 0, 0],
            &[0x6a, 7],
            &[0x6a, 6],
            &[0xe8, 0, 1, 0, 0],
            &[0x03, 0x44, 0x9c, displacement],
            &[0x48, 0x83, 0xc4, 0x28],
            RET,
        ]);
        graph.format = "elf".to_owned();
        graph.blocks[0].instructions[12].flow = "call".to_owned();
        run_with(&graph, profile::current()).decompilation.text()
    };
    let above = text(0x10);
    assert!(above.contains("(7, 1, 2, 3, 4, 5, "), "{above}");
    // An array at the argument itself: the load may read it.
    let at = text(0);
    assert!(at.contains("(7, 1, 2, 3, 4, 5)"), "{at}");
}

/// MSVC's `int a[4]; .. a[k & 3] += 5; vs(7, 1, 2, 3, 4, 5, a[k & 3], 77);`:
/// the store of the last argument comes before `add [rsp+rax*4+0x40], 5`,
/// which writes the array and nothing below it.
#[test]
fn a_stack_argument_stored_before_an_array_element_is_listed() {
    let text = |array: u8| {
        let mut graph = block(&[
            &[0x48, 0x83, 0xec, 0x58],
            &[0x44, 0x89, 0x4c, 0x24, 0x40],
            &[0xc7, 0x44, 0x24, 0x38, 0x4d, 0, 0, 0],
            &[0x44, 0x89, 0xc8],
            &[0x83, 0xe0, 0x03],
            &[0x83, 0x44, 0x84, array, 0x05],
            &[0x8b, 0x44, 0x84, 0x40],
            &[0x89, 0x44, 0x24, 0x30],
            &[0xc7, 0x44, 0x24, 0x28, 5, 0, 0, 0],
            &[0xc7, 0x44, 0x24, 0x20, 4, 0, 0, 0],
            &[0xb9, 7, 0, 0, 0],
            &[0xba, 1, 0, 0, 0],
            &[0x41, 0xb8, 2, 0, 0, 0],
            &[0x41, 0xb9, 3, 0, 0, 0],
            &[0xe8, 0, 1, 0, 0],
            &[0x48, 0x83, 0xc4, 0x58],
            RET,
        ]);
        graph.blocks[0].instructions[14].flow = "call".to_owned();
        run_with(&graph, profile::current()).decompilation.text()
    };
    let call = |text: &str| {
        text.lines()
            .find(|line| line.contains("(7, 1, 2, 3, "))
            .unwrap_or_else(|| panic!("{text}"))
            .to_owned()
    };
    let above = text(0x40);
    assert!(call(&above).contains("0x4d"), "{above}");
    // An array that starts at the slot may have written it.
    let at = text(0x38);
    assert!(!call(&at).contains("0x4d"), "{at}");
}
