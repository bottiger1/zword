use super::*;
use crate::analysis::{
    AnalysisStatus, BoundaryConfidence, ExceptionCallSite, ExceptionCleanupEvidence,
    HANDLER_PROVENANCE_PREFIX, InstructionRecord, Limits, PeExceptionScopeEvidence,
    PeExceptionScopeWitness, PeFh4Catch, PeFh4Evidence,
};
use crate::decompile::{DecompilationStatus, pipeline, profile};

const ENTRY: u64 = 0x1_4000_1000;
const JOIN: u64 = ENTRY + 0xc;
const CONTINUATION: u64 = ENTRY + 0x11;
const FUNCLET: u64 = 0x1_4000_3000;

fn record(address: u64, bytes: &[u8], flow: &str, successors: &[u64]) -> InstructionRecord {
    InstructionRecord {
        address,
        size: bytes.len() as u32,
        bytes: bytes.iter().map(|byte| format!("{byte:02x}")).collect(),
        text: String::new(),
        flow: flow.to_owned(),
        successors: successors.to_vec(),
        thumb_it: None,
        jump_table: None,
        go_call: None,
        pe_import: None,
        xbe_kernel_import: None,
    }
}

fn fh4(continuations: &[u64]) -> PeExceptionScopeEvidence {
    let witness = |address| PeExceptionScopeWitness {
        address,
        file_offset: address - 0x1_4000_0000,
        bytes: "1180501c06001905".to_owned(),
    };
    PeExceptionScopeEvidence {
        kind: "fh4".to_owned(),
        language_data_address: 0x1_4000_4000,
        language_data_file_offset: 0x4000,
        language_handler_address: 0x1_4000_5000,
        handler_slot_address: None,
        termination_callbacks: Vec::new(),
        witnesses: vec![witness(0x1_4000_4000)],
        fh4: Some(PeFh4Evidence {
            function_info_address: 0x1_4000_4004,
            unwind_actions: Vec::new(),
            catch_continuations: continuations
                .iter()
                .map(|&continuation_address| PeFh4Catch {
                    catch_function_address: FUNCLET,
                    continuation_address,
                    protected_ranges: vec![ENTRY + 4..ENTRY + 0xa],
                    record: witness(0x1_4000_4010),
                    clause: None,
                })
                .collect(),
            unsupported: Vec::new(),
        }),
    }
}

/// `sub rsp, 28h; call 140002000h; nop; xor eax, eax; add rsp, 28h; ret`
/// as one ordinary block, and a catch continuation after it that the FH4
/// record names: `<head>; jmp` to the `add rsp, 28h` inside that block.
fn function(head: &[u8]) -> FunctionGraph {
    assert_eq!(head.len(), 5);
    let ordinary = Block {
        start: ENTRY,
        instructions: vec![
            record(ENTRY, &[0x48, 0x83, 0xec, 0x28], "next", &[ENTRY + 4]),
            record(
                ENTRY + 4,
                &[0xe8, 0xf7, 0x0f, 0x00, 0x00],
                "call",
                &[ENTRY + 9],
            ),
            record(ENTRY + 9, &[0x90], "next", &[ENTRY + 0xa]),
            record(ENTRY + 0xa, &[0x33, 0xc0], "next", &[JOIN]),
            record(JOIN, &[0x48, 0x83, 0xc4, 0x28], "next", &[JOIN + 4]),
            record(JOIN + 4, &[0xc3], "return", &[]),
        ],
        successors: Vec::new(),
    };
    let detached = Block {
        start: CONTINUATION,
        instructions: vec![
            record(CONTINUATION, head, "next", &[CONTINUATION + 5]),
            record(CONTINUATION + 5, &[0xeb, 0xf4], "branch", &[JOIN]),
        ],
        successors: vec![JOIN],
    };
    FunctionGraph {
        schema_version: 1,
        stage: "reachable_disassembly".to_owned(),
        format: "pe".to_owned(),
        architecture: "x86_64".to_owned(),
        arm_mode: None,
        entry: ENTRY,
        limits: Limits {
            max_instructions: 64,
            max_blocks: 16,
        },
        status: AnalysisStatus::Partial,
        boundary_confidence: BoundaryConfidence::Verified,
        instruction_count: 8,
        blocks: vec![ordinary],
        exception_cleanup: Some(Box::new(ExceptionCleanup {
            evidence: ExceptionCleanupEvidence {
                ordinary_block_count: 1,
                code_end: ENTRY + 0x18,
                descriptor_file_offset: 0x6000,
                descriptor_bytes: "001000001810000000400000".to_owned(),
                lsda_address: None,
                lsda_file_offset: None,
                macho_lsda_type_table: None,
                pe_scope_table: Some(fh4(&[CONTINUATION])),
                go_recovery: None,
                call_sites: Vec::new(),
                status: AnalysisStatus::Partial,
                call_targets: Vec::new(),
                stack_arguments: Vec::new(),
            },
            blocks: vec![detached],
        })),
        call_targets: vec![0x1_4000_2000],
        warnings: vec![
            format!("{HANDLER_PROVENANCE_PREFIX}0x140005000 is named by an import"),
            CONTINUATION_ENTRY_WARNING.to_owned(),
        ],
    }
}

/// `mov eax, 1`
const MOV_EAX_1: [u8; 5] = [0xb8, 0x01, 0x00, 0x00, 0x00];
/// `lea rax, [rbx+rbx+1]`
const MOV_EAX_EBX: [u8; 5] = [0x48, 0x8d, 0x44, 0x1b, 0x01];

fn run(graph: &FunctionGraph) -> crate::decompile::Decompilation {
    pipeline::run(graph, &pipeline::Context::current()).decompilation
}

/// The same twin offsets as `current()` over row `base`.
fn current_over(base: profile::ProfileId) -> &'static profile::SemanticProfile {
    let current = profile::current();
    profile::profile(current.id - profile::base_profile_id(current.id) + base)
        .expect("a twin with the offsets of current()")
}

/// The dispatcher before row 73: the same twin offsets over row 72.
fn run_before(graph: &FunctionGraph) -> crate::decompile::Decompilation {
    let before = current_over(profile::X86_PACKED_CONVERT_PROFILE);
    assert_eq!(
        profile::base_profile_id(before.id),
        profile::X86_PACKED_CONVERT_PROFILE
    );
    pipeline::run(graph, &pipeline::Context::for_profile(before)).decompilation
}

/// Whether the text says that code is missing, whatever it names.
fn source_partial(decompilation: &crate::decompile::Decompilation) -> bool {
    reasons(decompilation)
        .iter()
        .any(|reason| reason.starts_with("source IR coverage is partial"))
}

fn reasons(decompilation: &crate::decompile::Decompilation) -> Vec<&str> {
    decompilation
        .unknowns
        .iter()
        .map(|unknown| unknown.reason.as_str())
        .collect()
}

#[test]
fn a_catch_continuation_is_rendered_as_a_routine_after_the_body() {
    let graph = function(&MOV_EAX_1);
    assert!(has_continuations(&graph));
    let selected = profile::for_graph(profile::current(), &graph);
    assert!(selected.renders_pe_catch_continuations());
    assert_eq!(selected.ir_schema, 67);

    let before = run_before(&graph);
    assert_eq!(before.status, DecompilationStatus::Partial);
    assert!(source_partial(&before));
    assert!(!before.text().contains("exception continuation"));

    let now = run(&graph);
    let text = now.text();
    assert_eq!(now.status, DecompilationStatus::Complete, "{text}\n{now:?}");
    assert!(now.unknowns.is_empty(), "{:?}", now.unknowns);
    // The body is the text the earlier dispatcher gives, line for line.
    let body = before.lines.len();
    assert!(now.lines.len() > body);
    for (old, new) in before.lines.iter().zip(&now.lines) {
        assert_eq!(old.text, new.text);
    }
    // Then the notes and the routine.
    let tail: Vec<&str> = now.lines[body..]
        .iter()
        .map(|line| line.text.as_str())
        .collect();
    assert!(
        tail[0].starts_with("// exception continuation 0x140001011:"),
        "{text}"
    );
    let notes = tail.join("\n");
    assert!(
        notes.contains(
            "// observed: FH4 handler record at 0x140004010 (file offset 0x4010, bytes 1180501c06001905) of FuncInfo 0x140004004 names catch funclet 0x140003000"
        ),
        "{text}"
    );
    assert!(
        notes.contains("try region at 0x140001004..0x14000100a"),
        "{text}"
    );
    assert!(notes.contains("// inferred: when the catch funclet returns"));
    assert!(notes.contains("assumed and not checked"));
    assert!(
        notes.contains("exception_continuation_140001011("),
        "{text}"
    );
    assert!(!notes.contains("sub_140001011"), "{text}");
    // It goes on in the body's epilogue, shown once there, with the value
    // it leaves in rax: the function returns 1 on that path.
    assert!(
        notes.contains("    __continue_in_body(0x14000100c); // rax = 1\n"),
        "{text}"
    );
    assert!(
        !notes
            .lines()
            .any(|line| line.trim_start().starts_with("return")),
        "{text}"
    );
    // A routine's lines cite their instructions and carry no tokens.
    assert!(now.lines[body..].iter().all(|line| line.tokens.is_empty()));
    assert!(
        now.lines[body..]
            .iter()
            .filter_map(|line| line.source.as_ref())
            .all(|source| source.address >= JOIN)
    );
}

#[test]
fn a_register_the_continuation_reads_first_is_named() {
    let now = run(&function(&MOV_EAX_EBX));
    let text = now.text();
    assert_eq!(now.status, DecompilationStatus::Complete, "{text}");
    // A register the convention preserves is named, not listed.
    assert!(
        text.ends_with(
            "void exception_continuation_140001011() {\n    __continue_in_body(0x14000100c); // rax = rbx * 2 + 1\n}"
        ),
        "{text}"
    );
    // The note before the routine says what RBX holds: no clause says it
    // again.
    assert!(
        text.contains("a register it reads before writing is what the unwinder or the handler left, shown by its name"),
        "{text}"
    );
    assert!(!text.contains("read as the caller left"), "{text}");
}

/// `lea rax, [rax+rax+1]`
const LEA_RAX_RAX: [u8; 5] = [0x48, 0x8d, 0x44, 0x00, 0x01];

#[test]
fn the_exception_code_a_c_scope_continuation_reads_is_declared_by_its_note_alone() {
    let mut graph = function(&LEA_RAX_RAX);
    let cleanup = graph.exception_cleanup.as_mut().unwrap();
    let scope = cleanup.evidence.pe_scope_table.as_mut().unwrap();
    scope.kind = "c_scope".to_owned();
    scope.fh4 = None;
    cleanup.evidence.status = AnalysisStatus::Complete;
    cleanup.evidence.call_sites = vec![ExceptionCallSite {
        protected_start: ENTRY + 4,
        protected_end: ENTRY + 0xa,
        landing_pad: Some(CONTINUATION),
        action: None,
        file_offset: 0x4008,
        bytes: "04100000091000000100000011100000".to_owned(),
        clauses: Vec::new(),
        table: None,
    }];
    let text = run(&graph).text();
    assert!(text.contains("rax then holds the exception code"), "{text}");
    let routine = &text[text.find("exception_continuation_140001011(").expect(&text)..];
    assert!(routine.contains("rax = rax * 2 + 1"), "{text}");
    assert!(!text.contains("read as the caller left"), "{text}");
}

#[test]
fn what_the_handler_data_leaves_open_stays_a_reason() {
    // Metadata the reader could not decode.
    let mut graph = function(&MOV_EAX_1);
    graph
        .warnings
        .push("Windows FH4 metadata: FH4 catch has no explicit continuation address".to_owned());
    let now = run(&graph);
    assert_eq!(now.status, DecompilationStatus::Partial);
    assert!(source_partial(&now));
    assert!(now.text().contains("exception_continuation_140001011("));

    // A callback inside the owner.
    let mut graph = function(&MOV_EAX_1);
    graph.warnings.push(
        "Windows exception callback at 0x140001011 lies inside its owner 0x140001000..0x140001018 or a fragment chained to it: it is code of this function that only an exception reaches (1 such callbacks)"
            .to_owned(),
    );
    assert_eq!(run(&graph).status, DecompilationStatus::Partial);

    // A warning of the detached traversal the pipeline does not account for.
    let mut graph = function(&MOV_EAX_1);
    graph.warnings.push(format!(
        "{DETACHED_WARNING_PREFIX}decode failed at 0x140001016"
    ));
    let now = run(&graph);
    assert_eq!(now.status, DecompilationStatus::Partial);
    assert!(source_partial(&now));

    // One it does account for, in the routine as in the body.
    let mut graph = function(&MOV_EAX_1);
    graph.warnings.push(format!(
        "{DETACHED_WARNING_PREFIX}unresolved indirect call at 0x140009999"
    ));
    let now = run(&graph);
    assert_eq!(now.status, DecompilationStatus::Complete, "{}", now.text());

    // Without the warning that the analysis gives such a graph, nothing
    // selects row 73. Its call selects row 75, which would render a
    // continuation as row 73 does, but there is none to render.
    let mut graph = function(&MOV_EAX_1);
    graph.warnings.pop();
    assert!(!has_continuations(&graph));
    let selected = profile::for_graph(profile::current(), &graph);
    assert_ne!(
        profile::base_profile_id(selected.id),
        profile::PE_CATCH_CONTINUATION_PROFILE
    );
    assert!(super::sections(&graph).is_empty());
    assert!(!run(&graph).text().contains("exception continuation"));
    graph.blocks[0].instructions[1].flow = "next".to_owned();
    assert!(!profile::for_graph(profile::current(), &graph).renders_pe_catch_continuations());
}

#[test]
fn a_continuation_that_cannot_be_cut_out_is_named_and_partial() {
    // The record names an address no decoded instruction starts at.
    let mut graph = function(&MOV_EAX_1);
    let cleanup = graph.exception_cleanup.as_mut().unwrap();
    cleanup.evidence.pe_scope_table = Some(fh4(&[CONTINUATION, CONTINUATION + 1]));
    let now = run(&graph);
    let text = now.text();
    assert_eq!(now.status, DecompilationStatus::Partial);
    assert!(
        reasons(&now).contains(
            &"exception continuation is not rendered: no decoded instruction starts at 0x140001012"
        ),
        "{:?}",
        now.unknowns
    );
    assert!(text.contains("exception_continuation_140001011("), "{text}");
    assert!(
        text.contains("// exception continuation 0x140001012: code of this function that only an exception reaches; not rendered: no decoded instruction starts at 0x140001012"),
        "{text}"
    );

    // A routine that is partial itself: its jump leaves the decoded blocks.
    let mut graph = function(&MOV_EAX_1);
    let cleanup = graph.exception_cleanup.as_mut().unwrap();
    cleanup.blocks[0].instructions[1] = record(
        CONTINUATION + 5,
        &[0xeb, 0x10],
        "branch",
        &[CONTINUATION + 0x17],
    );
    cleanup.blocks[0].successors = vec![CONTINUATION + 0x17];
    let now = run(&graph);
    assert_eq!(now.status, DecompilationStatus::Partial, "{}", now.text());
    assert!(
        reasons(&now)
            .iter()
            .any(|reason| reason.starts_with("in an exception continuation: ")),
        "{:?}",
        now.unknowns
    );
}

#[test]
fn routines_are_cut_so_that_no_instruction_is_in_two_blocks() {
    let graph = function(&MOV_EAX_1);
    let sections = sections(&graph);
    let [section] = sections.as_slice() else {
        panic!("one continuation");
    };
    assert_eq!(section.address, CONTINUATION);
    let routine = section.graph.as_ref().unwrap();
    assert_eq!(routine.entry, CONTINUATION);
    assert!(routine.exception_cleanup.is_none());
    assert!(
        !routine
            .warnings
            .iter()
            .any(|w| w == CONTINUATION_ENTRY_WARNING)
    );
    // The detached block, which leaves for the body's code at the join:
    // that code is the body's, not the routine's.
    let shape: Vec<(u64, usize, &[u64])> = routine
        .blocks
        .iter()
        .map(|block| (block.start, block.instructions.len(), &block.successors[..]))
        .collect();
    assert_eq!(shape, [(CONTINUATION, 2, &[JOIN][..])]);
    assert_eq!(routine.instruction_count, 2);

    // A second continuation inside the first one's blocks cuts them.
    let mut two = function(&MOV_EAX_1);
    two.exception_cleanup
        .as_mut()
        .unwrap()
        .evidence
        .pe_scope_table = Some(fh4(&[CONTINUATION, JOIN + 4]));
    let sections = super::sections(&two);
    assert_eq!(sections.len(), 2);
    let ret = sections[0].graph.as_ref().unwrap();
    assert_eq!(sections[0].address, JOIN + 4);
    assert_eq!(ret.blocks.len(), 1);
    assert_eq!(ret.blocks[0].instructions.len(), 1);

    // A continuation inside the body's code (the body loops back into
    // it): the routine is its first instruction, and the body's code after
    // it is left to the body, not printed again.
    let mut looped = function(&MOV_EAX_1);
    let cleanup = looped.exception_cleanup.as_mut().unwrap();
    cleanup.evidence.pe_scope_table = Some(fh4(&[JOIN]));
    looped.blocks[0].successors = vec![ENTRY + 9];
    let sections = super::sections(&looped);
    let routine = sections[0].graph.as_ref().unwrap();
    let shape: Vec<(u64, usize, &[u64])> = routine
        .blocks
        .iter()
        .map(|block| (block.start, block.instructions.len(), &block.successors[..]))
        .collect();
    assert_eq!(shape, [(JOIN, 1, &[JOIN + 4][..])]);

    // A jump back to the entry is a jump into the body: the routine hands
    // over there.
    let mut reenters = function(&MOV_EAX_1);
    let detached = &mut reenters.exception_cleanup.as_mut().unwrap().blocks[0];
    detached.successors = vec![ENTRY];
    detached.instructions[1].successors = vec![ENTRY];
    detached.instructions[1].bytes =
        format!("eb{:02x}", ENTRY.wrapping_sub(CONTINUATION + 7) as u8);
    let sections = super::sections(&reenters);
    let routine = sections[0].graph.as_ref().unwrap();
    assert_eq!(routine.blocks.len(), 1);
    assert_eq!(routine.blocks[0].successors, [ENTRY]);

    // A duplicated block and too many continuations are refused.
    let mut duplicated = function(&MOV_EAX_1);
    let copy = duplicated.blocks[0].clone();
    duplicated
        .exception_cleanup
        .as_mut()
        .unwrap()
        .blocks
        .push(copy);
    assert!(super::sections(&duplicated)[0].graph.is_err());
    let mut many = function(&MOV_EAX_1);
    let all: Vec<u64> = (0..MAX_SECTIONS as u64 + 3)
        .map(|i| CONTINUATION + i)
        .collect();
    many.exception_cleanup
        .as_mut()
        .unwrap()
        .evidence
        .pe_scope_table = Some(fh4(&all));
    let sections = super::sections(&many);
    assert_eq!(sections.len(), MAX_SECTIONS + 3);
    assert!(
        sections[MAX_SECTIONS]
            .graph
            .as_ref()
            .unwrap_err()
            .contains("more than 64")
    );
    assert_eq!(run(&many).status, DecompilationStatus::Partial);
}

#[test]
fn a_c_scope_target_is_a_continuation_too_and_other_images_are_not() {
    let mut graph = function(&MOV_EAX_1);
    let cleanup = graph.exception_cleanup.as_mut().unwrap();
    let scope = cleanup.evidence.pe_scope_table.as_mut().unwrap();
    scope.kind = "c_scope".to_owned();
    scope.fh4 = None;
    cleanup.evidence.status = AnalysisStatus::Complete;
    cleanup.evidence.call_sites = vec![ExceptionCallSite {
        protected_start: ENTRY + 4,
        protected_end: ENTRY + 0xa,
        landing_pad: Some(CONTINUATION),
        action: None,
        file_offset: 0x4008,
        bytes: "04100000091000000100000011100000".to_owned(),
        clauses: Vec::new(),
        table: None,
    }];
    let now = run(&graph);
    let text = now.text();
    assert_eq!(now.status, DecompilationStatus::Complete, "{text}");
    assert!(
        text.contains("// observed: C scope table at 0x140004000 of the language handler 0x140005000 names this target for 0x140001004..0x14000100a (record at file offset 0x4008, bytes 04100000091000000100000011100000)"),
        "{text}"
    );
    assert!(text.contains("rax then holds the exception code"), "{text}");
    assert!(!text.contains("catch funclet"), "{text}");
    assert!(!text.contains("// not analyzed"), "{text}");
    // A filter that is a function is named and keeps the function partial;
    // the routine is rendered all the same.
    let mut filtered = graph.clone();
    filtered
        .exception_cleanup
        .as_mut()
        .unwrap()
        .evidence
        .call_sites[0]
        .bytes = "04100000091000003012000011100000".to_owned();
    let now = run(&filtered);
    let text = now.text();
    assert_eq!(now.status, DecompilationStatus::Partial);
    assert_eq!(
        reasons(&now),
        [
            "the exception filter at RVA 0x1230 of a C scope record is not analyzed: it decides whether the handler runs and can resume the guarded code with a changed context"
        ]
    );
    assert!(text.contains("exception_continuation_140001011("), "{text}");
    assert!(
        text.contains("// not analyzed: the exception filter at RVA 0x1230"),
        "{text}"
    );
    filtered
        .exception_cleanup
        .as_mut()
        .unwrap()
        .evidence
        .call_sites[0]
        .bytes = "0410".to_owned();
    assert_eq!(
        reasons(&run(&filtered)),
        ["the bytes of a C scope record do not give its filter"]
    );
    // A detached traversal that was partial without saying why is a gap.
    let mut silent = graph.clone();
    silent.exception_cleanup.as_mut().unwrap().evidence.status = AnalysisStatus::Partial;
    let now = run(&silent);
    assert_eq!(now.status, DecompilationStatus::Partial);
    assert!(source_partial(&now));

    for (format, architecture) in [("elf", "x86_64"), ("pe", "aarch64"), ("macho", "x86_64")] {
        let mut other = function(&MOV_EAX_1);
        other.format = format.to_owned();
        other.architecture = architecture.to_owned();
        assert!(!has_continuations(&other), "{format} {architecture}");
        assert!(super::sections(&other).is_empty());
    }
    let mut none = function(&MOV_EAX_1);
    none.exception_cleanup
        .as_mut()
        .unwrap()
        .evidence
        .pe_scope_table = Some(fh4(&[]));
    assert!(!has_continuations(&none));
    none.exception_cleanup = None;
    assert!(!has_continuations(&none));
}

/// The fixture with the call in its ordinary block replaced by a five-byte
/// `nop dword [rax+rax]`.
fn function_without_call(head: &[u8]) -> FunctionGraph {
    let mut graph = function(head);
    let call = &mut graph.blocks[0].instructions[1];
    call.bytes = "0f1f440000".to_owned();
    call.flow = "next".to_owned();
    graph.call_targets.clear();
    graph
}

#[test]
fn a_continuation_with_a_call_selects_row_75_and_keeps_its_routine() {
    let graph = function(&MOV_EAX_1);
    assert!(has_continuations(&graph));
    assert!(profile::graph_has_pe_x64_call(&graph));
    // Today's dispatcher gives row 81, which renders what row 75 does.
    let selected = profile::for_graph(profile::current(), &graph);
    assert_eq!(
        profile::base_profile_id(selected.id),
        profile::X86_GUARD_DISPATCH_PROFILE
    );
    assert!(selected.renders_pe_catch_continuations());
    assert!(selected.carries_registers_through_loads());
    let callees = crate::decompile::calls::NoCallees;
    assert_eq!(
        profile::for_graph_with_callees(profile::current(), &graph, &callees),
        selected
    );
    let now = run(&graph);
    let text = now.text();
    assert_eq!(now.status, DecompilationStatus::Complete, "{text}");
    assert!(text.contains("exception_continuation_140001011("), "{text}");
    assert!(
        text.contains("__continue_in_body(0x14000100c); // rax = 1"),
        "{text}"
    );
    // Row 73 (sweep v114) still selects and renders as it did: the saved
    // v114 text of this graph is what row 73 gives it today, and row 75
    // gives the same text where no load is carried to a call.
    let row_73 = profile::for_graph(current_over(profile::PE_CATCH_CONTINUATION_PROFILE), &graph);
    assert_eq!(
        profile::base_profile_id(row_73.id),
        profile::PE_CATCH_CONTINUATION_PROFILE
    );
    // The same twin offsets over the two rows.
    assert_eq!(
        selected.id - row_73.id,
        profile::X86_GUARD_DISPATCH_PROFILE - profile::PE_CATCH_CONTINUATION_PROFILE
    );
    let v114 = pipeline::run(&graph, &pipeline::Context::for_profile(row_73)).decompilation;
    assert!(v114.text().contains("exception_continuation_140001011("));
    assert_eq!(v114.status, DecompilationStatus::Complete);
    let v116 = pipeline::run(&graph, &pipeline::Context::for_profile(selected)).decompilation;
    assert_eq!(v116.text(), text);
    assert_eq!(v114.text(), v116.text());
}

#[test]
fn a_continuation_without_a_call_keeps_row_73() {
    let graph = function_without_call(&MOV_EAX_1);
    assert!(has_continuations(&graph));
    assert!(!profile::graph_has_pe_x64_call(&graph));
    let selected = profile::for_graph(profile::current(), &graph);
    assert_eq!(
        profile::base_profile_id(selected.id),
        profile::PE_CATCH_CONTINUATION_PROFILE
    );
    assert_eq!(
        profile::for_graph(current_over(profile::PE_CATCH_CONTINUATION_PROFILE), &graph),
        selected
    );
    assert!(selected.renders_pe_catch_continuations());
    assert!(!selected.carries_registers_through_loads());
    let now = run(&graph);
    assert!(
        now.text().contains("exception_continuation_140001011("),
        "{}",
        now.text()
    );

    // A call only inside the continuation counts: its routine is
    // decompiled under the function's profile.
    let mut graph = function_without_call(&MOV_EAX_1);
    let head = &mut graph.exception_cleanup.as_mut().unwrap().blocks[0].instructions[0];
    head.bytes = "e8eaffffff".to_owned();
    head.flow = "call".to_owned();
    assert!(profile::graph_has_pe_x64_call(&graph));
    assert_eq!(
        profile::base_profile_id(profile::for_graph(profile::current(), &graph).id),
        profile::X86_GUARD_DISPATCH_PROFILE
    );
    // Detached blocks of a graph without a rendered continuation do not.
    graph.warnings.pop();
    assert!(!has_continuations(&graph));
    assert!(!profile::graph_has_pe_x64_call(&graph));
}

/// `function` as an x86-64 ELF graph whose call-site table sends the call's
/// exceptions to a landing pad at `CONTINUATION`, every row decoded.
fn elf_function(head: &[u8]) -> FunctionGraph {
    let mut graph = function(head);
    graph.format = "elf".to_owned();
    graph.status = AnalysisStatus::Complete;
    graph.warnings = Vec::new();
    let cleanup = graph.exception_cleanup.as_mut().unwrap();
    cleanup.evidence.pe_scope_table = None;
    cleanup.evidence.lsda_address = Some(0x4000);
    cleanup.evidence.lsda_file_offset = Some(0x4000);
    cleanup.evidence.status = AnalysisStatus::Complete;
    cleanup.evidence.call_sites = vec![ExceptionCallSite {
        protected_start: ENTRY + 4,
        protected_end: ENTRY + 9,
        landing_pad: Some(CONTINUATION),
        action: None,
        file_offset: 0x4000,
        bytes: "040500".to_owned(),
        clauses: Vec::new(),
        table: None,
    }];
    graph
}

#[test]
fn a_partial_elf_landing_pad_makes_the_function_partial_and_says_where() {
    let complete = run(&elf_function(&MOV_EAX_1));
    assert_eq!(
        complete.status,
        DecompilationStatus::Complete,
        "{}",
        complete.text()
    );
    assert!(
        complete.text().contains("landing_pad_140001011("),
        "{}",
        complete.text()
    );
    assert!(
        !complete.text().contains("// partial:"),
        "{}",
        complete.text()
    );

    // The pad's jump leaves the decoded blocks: its routine is partial, and
    // so is the function, whose code it is; the pad's text says where.
    let mut graph = elf_function(&MOV_EAX_1);
    let cleanup = graph.exception_cleanup.as_mut().unwrap();
    cleanup.blocks[0].instructions[1] = record(
        CONTINUATION + 5,
        &[0xeb, 0x10],
        "branch",
        &[CONTINUATION + 0x17],
    );
    cleanup.blocks[0].successors = vec![CONTINUATION + 0x17];
    let now = run(&graph);
    let text = now.text();
    assert_eq!(now.status, DecompilationStatus::Partial, "{text}");
    assert!(
        reasons(&now)
            .iter()
            .any(|reason| reason.starts_with("in an exception continuation: ")),
        "{:?}",
        now.unknowns
    );
    let pad = text.find("// landing pad 0x140001011").expect("pad notes");
    let partial = text.find("\n// partial: ").expect("the pad's partial line");
    let routine = text.find("landing_pad_140001011(").expect("pad routine");
    assert!(pad < partial && partial < routine, "{text}");

    // A pad traversal that is partial makes the routine partial, which
    // its own text says, and the function.
    let cleanup = graph.exception_cleanup.as_mut().unwrap();
    cleanup.evidence.status = AnalysisStatus::Partial;
    let now = run(&graph);
    assert_eq!(now.status, DecompilationStatus::Partial, "{}", now.text());
    assert!(now.text().contains("\n// partial: "), "{}", now.text());

    // Rows left out: the function stays partial with the routine.
    graph.warnings.push(format!(
        "{}{}1024 with a landing pad are not decoded",
        crate::analysis::LANDING_PAD_WARNING_PREFIX,
        crate::analysis::ROWS_LEFT_OUT_WARNING
    ));
    let now = run(&graph);
    assert_eq!(now.status, DecompilationStatus::Partial, "{}", now.text());
    assert!(
        reasons(&now)
            .iter()
            .any(|reason| reason.starts_with("in an exception continuation: ")),
        "{:?}",
        now.unknowns
    );
    assert!(!now.text().contains("\n// partial: "), "{}", now.text());
}

/// A landing pad that rows of two call-site tables send exceptions to, the
/// function's own and a cold part's: each note names the table that holds
/// its rows.
#[test]
fn a_landing_pad_note_names_the_table_of_each_row() {
    let mut graph = elf_function(&MOV_EAX_1);
    let cleanup = graph.exception_cleanup.as_mut().unwrap();
    let mut cold = cleanup.evidence.call_sites[0].clone();
    cold.protected_start = ENTRY + 9;
    cold.protected_end = ENTRY + 0xa;
    cold.file_offset = 0x5000;
    cold.table = Some(0x5000);
    cleanup.evidence.call_sites.push(cold);
    let text = run(&graph).text();
    assert!(
        text.contains(&format!(
            "// observed: the call-site table at 0x4000 sends exceptions raised in 0x{:x}..0x{:x} here",
            ENTRY + 4,
            ENTRY + 9
        )),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "// observed: the call-site table at 0x5000 sends exceptions raised in 0x{:x}..0x{:x} here",
            ENTRY + 9,
            ENTRY + 0xa
        )),
        "{text}"
    );
}

#[test]
fn code_two_landing_pads_reach_is_shown_once() {
    const PAD_A: u64 = ENTRY + 0x20;
    const PAD_B: u64 = ENTRY + 0x30;
    const SHARED: u64 = ENTRY + 0x40;
    let mut graph = elf_function(&MOV_EAX_1);
    let cleanup = graph.exception_cleanup.as_mut().unwrap();
    // Two pads that set a register and jump to the same code, which goes
    // on in the body's epilogue.
    let pad = |start: u64, head: &[u8]| Block {
        start,
        instructions: vec![
            record(start, head, "next", &[start + 5]),
            record(
                start + 5,
                &[0xeb, (SHARED - (start + 7)) as u8],
                "branch",
                &[SHARED],
            ),
        ],
        successors: vec![SHARED],
    };
    cleanup.blocks = vec![
        pad(PAD_A, &MOV_EAX_1),
        pad(PAD_B, &[0xb8, 0x02, 0x00, 0x00, 0x00]),
        Block {
            start: SHARED,
            instructions: vec![
                record(SHARED, &MOV_EAX_EBX, "next", &[SHARED + 5]),
                record(
                    SHARED + 5,
                    &[0xeb, (JOIN.wrapping_sub(SHARED + 7)) as u8],
                    "branch",
                    &[JOIN],
                ),
            ],
            successors: vec![JOIN],
        },
    ];
    let mut second = cleanup.evidence.call_sites[0].clone();
    cleanup.evidence.call_sites[0].landing_pad = Some(PAD_A);
    second.protected_start = ENTRY + 9;
    second.protected_end = ENTRY + 0xa;
    second.landing_pad = Some(PAD_B);
    cleanup.evidence.call_sites.push(second);
    let sections = elf_sections(&graph);
    let names: Vec<&str> = sections
        .iter()
        .map(|section| section.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "landing_pad_140001020",
            "landing_pad_140001030",
            "landing_pad_shared_140001040"
        ]
    );
    // No instruction is in two routines.
    let mut seen = BTreeSet::new();
    for section in &sections {
        let routine = section.graph.as_ref().expect("rendered");
        for block in &routine.blocks {
            for instruction in &block.instructions {
                assert!(
                    seen.insert(instruction.address),
                    "{:#x}",
                    instruction.address
                );
            }
        }
    }
    let decompilation = run(&graph);
    let text = decompilation.text();
    assert_eq!(
        decompilation.status,
        DecompilationStatus::Complete,
        "{text}"
    );
    assert!(
        decompilation.unknowns.is_empty(),
        "{:?}",
        decompilation.unknowns
    );
    assert_eq!(
        text.matches("__continue_in(landing_pad_shared_140001040);")
            .count(),
        2,
        "{text}"
    );
    assert_eq!(
        text.matches("landing_pad_shared_140001040(").count(),
        1,
        "{text}"
    );
    assert!(
        text.contains(
            "// landing pad code 0x140001040: code of this function that only an exception reaches, which landing_pad_140001020, landing_pad_140001030 continue in;"
        ),
        "{text}"
    );

    // Pads that go on in the body's own code (a catch handler rejoining
    // the code after its try): that code is the body's, shown once there,
    // and each pad ends with a jump to it. Here they rejoin at the call.
    const CALL: u64 = ENTRY + 4;
    let rejoin = |at: u64| {
        let mut joined = graph.clone();
        let cleanup = joined.exception_cleanup.as_mut().unwrap();
        cleanup.blocks.pop();
        for block in &mut cleanup.blocks {
            let last = block.instructions.last_mut().unwrap();
            last.bytes = format!("eb{:02x}", (at.wrapping_sub(last.address + 2)) as u8);
            last.successors = vec![at];
            block.successors = vec![at];
        }
        joined
    };
    let joined = rejoin(CALL);
    let names: Vec<String> = elf_sections(&joined)
        .into_iter()
        .map(|section| section.name)
        .collect();
    assert_eq!(names, ["landing_pad_140001020", "landing_pad_140001030"]);
    let decompilation = run(&joined);
    let text = decompilation.text();
    assert_eq!(
        text.matches("__continue_in_body(0x140001004);").count(),
        2,
        "{text}"
    );
    // Each hands over what it set.
    assert!(
        text.contains("__continue_in_body(0x140001004); // rax = 1\n"),
        "{text}"
    );
    assert!(
        text.contains("__continue_in_body(0x140001004); // rax = 2\n"),
        "{text}"
    );
    assert!(!text.contains("landing_pad_shared"), "{text}");
    assert_eq!(
        decompilation.status,
        DecompilationStatus::Complete,
        "{text}"
    );
    // No instruction of the body is in a routine.
    let body: BTreeSet<u64> = joined
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .map(|instruction| instruction.address)
        .collect();
    for section in elf_sections(&joined) {
        for block in &section.graph.expect("rendered").blocks {
            for instruction in &block.instructions {
                assert!(
                    !body.contains(&instruction.address),
                    "{:#x}",
                    instruction.address
                );
            }
        }
    }
    // Rejoining the body's epilogue: each pad hands over the value it
    // leaves in rax, which the body's return gives back; the epilogue is
    // shown once, in the body.
    let joined = rejoin(JOIN);
    let decompilation = run(&joined);
    let text = decompilation.text();
    assert!(
        text.contains("    __continue_in_body(0x14000100c); // rax = 1\n"),
        "{text}"
    );
    assert!(
        text.contains("    __continue_in_body(0x14000100c); // rax = 2\n"),
        "{text}"
    );
    assert_eq!(text.matches("return").count(), 1, "{text}");
    assert_eq!(
        decompilation.status,
        DecompilationStatus::Complete,
        "{text}"
    );

    // A single pad reaching the code keeps it in its own routine.
    graph
        .exception_cleanup
        .as_mut()
        .unwrap()
        .evidence
        .call_sites
        .pop();
    let sections = elf_sections(&graph);
    assert_eq!(sections.len(), 1);
    assert!(!run(&graph).text().contains("__continue_in("));
}

/// Code that two landing pads go on in after each sets the first argument
/// register calls with that register set: the call takes the argument
/// they set, not a value the shared routine was entered with.
#[test]
fn an_argument_every_entering_pad_sets_is_set_in_the_shared_code() {
    const PAD_A: u64 = ENTRY + 0x20;
    const PAD_B: u64 = ENTRY + 0x30;
    const SHARED: u64 = ENTRY + 0x40;
    const CALLEE: u64 = 0x1_4000_2000;
    let mut graph = elf_function(&MOV_EAX_1);
    let cleanup = graph.exception_cleanup.as_mut().unwrap();
    // `mov rdi, rax; jmp SHARED`
    let pad = |start: u64| Block {
        start,
        instructions: vec![
            record(start, &[0x48, 0x89, 0xc7], "next", &[start + 3]),
            record(
                start + 3,
                &[0xeb, (SHARED - (start + 5)) as u8],
                "branch",
                &[SHARED],
            ),
        ],
        successors: vec![SHARED],
    };
    let rel = (CALLEE.wrapping_sub(SHARED + 5) as u32).to_le_bytes();
    cleanup.blocks = vec![
        pad(PAD_A),
        pad(PAD_B),
        // `call CALLEE; jmp JOIN`
        Block {
            start: SHARED,
            instructions: vec![
                record(
                    SHARED,
                    &[0xe8, rel[0], rel[1], rel[2], rel[3]],
                    "call",
                    &[SHARED + 5],
                ),
                record(
                    SHARED + 5,
                    &[0xeb, (JOIN.wrapping_sub(SHARED + 7)) as u8],
                    "branch",
                    &[JOIN],
                ),
            ],
            successors: vec![JOIN],
        },
    ];
    cleanup.evidence.call_targets = vec![CALLEE];
    let mut second = cleanup.evidence.call_sites[0].clone();
    cleanup.evidence.call_sites[0].landing_pad = Some(PAD_A);
    second.protected_start = ENTRY + 9;
    second.protected_end = ENTRY + 0xa;
    second.landing_pad = Some(PAD_B);
    cleanup.evidence.call_sites.push(second);
    let text = run(&graph).text();
    let shared = &text[text.find("landing_pad_shared_140001040() {").expect(&text)..];
    assert!(shared.contains("sub_140002000(rdi)"), "{text}");
    assert!(!shared.contains("/*?*/"), "{text}");
}

/// The calls of a hir function with the preserved registers their build
/// recorded, by address.
fn observed_calls(function: &crate::decompile::hir::Function) -> Vec<(u64, usize)> {
    let mut calls: Vec<(u64, usize)> = function
        .values
        .iter()
        .filter_map(|value| match &value.op {
            crate::decompile::hir::Op::Call(site) => {
                let &first = function.origins.members(value.origin).first()?;
                let address = function.insns.get(first as usize)?.address;
                Some((address, site.preserved.recorded()))
            }
            _ => None,
        })
        .collect();
    calls.sort_unstable();
    calls
}

#[test]
fn a_call_a_catch_guards_records_the_registers_its_continuation_resumes_with() {
    // FH4: the call at ENTRY + 4 lies in the catch record's try region.
    let graph = function(&MOV_EAX_1);
    assert_eq!(protected_calls(&graph), [ENTRY + 4]);
    let output = pipeline::run(&graph, &pipeline::Context::current());
    let body = output.ssa.hir().expect("a native profile keeps its HIR");
    let observed = observed_calls(body);
    assert!(
        observed
            .iter()
            .any(|&(address, preserved)| address == ENTRY + 4 && preserved > 0),
        "{observed:?}"
    );
    // A C scope or FH3 catch row guards it the same way.
    let mut rows = function(&MOV_EAX_1);
    let cleanup = rows.exception_cleanup.as_mut().unwrap();
    let scope = cleanup.evidence.pe_scope_table.as_mut().unwrap();
    scope.kind = "fh3_catch".to_owned();
    scope.fh4 = None;
    cleanup.evidence.call_sites = vec![ExceptionCallSite {
        protected_start: ENTRY + 4,
        protected_end: ENTRY + 0xa,
        landing_pad: Some(CONTINUATION),
        action: None,
        file_offset: 0x4008,
        bytes: "04100000091000000100000011100000".to_owned(),
        clauses: Vec::new(),
        table: None,
    }];
    assert_eq!(protected_calls(&rows), [ENTRY + 4]);
}

#[test]
fn a_call_outside_every_guarded_range_records_nothing() {
    // The try region ends before the call.
    let mut graph = function(&MOV_EAX_1);
    let cleanup = graph.exception_cleanup.as_mut().unwrap();
    let scope = cleanup.evidence.pe_scope_table.as_mut().unwrap();
    for catch in &mut scope.fh4.as_mut().unwrap().catch_continuations {
        catch.protected_ranges = std::iter::once(ENTRY..ENTRY + 4).collect();
    }
    assert!(protected_calls(&graph).is_empty());
    // A function the handler data names no continuation of.
    let mut plain = function(&MOV_EAX_1);
    plain
        .warnings
        .retain(|warning| warning != CONTINUATION_ENTRY_WARNING);
    assert!(protected_calls(&plain).is_empty());
}

/// `tests/fixtures/msvc_catch/catch.dll` (see its README), built by MSVC:
/// `guarded_flag` (0x180001000) and `guarded_step` (0x180001040) call
/// through a pointer inside a try region whose catch continues in the
/// function; `plain_step` (0x180001060) has no try region.
#[test]
fn an_msvc_call_a_try_guards_records_the_registers_its_catch_continuation_resumes_with() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/msvc_catch/catch.dll");
    let image = crate::image::Image::open(&path).expect("open image");
    let limits = Limits {
        max_instructions: 4096,
        max_blocks: 1024,
    };
    for (entry, call) in [
        (0x1_8000_1000u64, 0x1_8000_101cu64),
        (0x1_8000_1040, 0x1_8000_1049),
    ] {
        let graph = crate::analysis::analyze_function(&image, entry, limits).expect("analysis");
        assert!(
            has_continuations(&graph),
            "0x{entry:x}: {:?}",
            graph.warnings
        );
        assert_eq!(protected_calls(&graph), [call], "0x{entry:x}");
        let output = pipeline::run(&graph, &pipeline::Context::current());
        let body = output.ssa.hir().expect("a native profile keeps its HIR");
        let observed = observed_calls(body);
        assert!(
            observed
                .iter()
                .any(|&(address, preserved)| address == call && preserved > 0),
            "0x{entry:x}: {observed:?}"
        );
    }
    let plain = crate::analysis::analyze_function(&image, 0x1_8000_1060, limits).expect("analysis");
    assert!(protected_calls(&plain).is_empty());
}

/// `tests/fixtures/msvc_fh3/fh3.dll` (see its README), built by MSVC with
/// the FH3 tables: every catch's continuation is what its funclet returns,
/// shown as a routine of the function, with the try's guarded calls.
#[test]
fn msvc_fh3_catch_funclets_give_their_continuations() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/msvc_fh3/fh3.dll");
    let image = crate::image::Image::open(&path).expect("open image");
    let limits = Limits {
        max_instructions: 4096,
        max_blocks: 1024,
    };
    let continuations = |graph: &FunctionGraph| -> Vec<(u64, u64)> {
        let mut rows: Vec<_> = graph
            .exception_cleanup
            .iter()
            .flat_map(|cleanup| &cleanup.evidence.pe_scope_table)
            .flat_map(|scope| &scope.fh4)
            .flat_map(|fh3| &fh3.catch_continuations)
            .map(|catch| (catch.catch_function_address, catch.continuation_address))
            .collect();
        rows.sort_unstable();
        rows.dedup();
        rows
    };
    for (entry, expected, guarded) in [
        (
            0x1_8000_1020u64,
            &[(0x1_8000_1eb0u64, 0x1_8000_104eu64)][..],
            0x1_8000_1049u64,
        ),
        (
            0x1_8000_1070,
            &[
                (0x1_8000_1ee0, 0x1_8000_1093),
                (0x1_8000_1f04, 0x1_8000_1093),
            ],
            0x1_8000_108e,
        ),
        (
            0x1_8000_10b0,
            &[(0x1_8000_1f30, 0x1_8000_10db)],
            0x1_8000_10d6,
        ),
        (
            0x1_8000_1100,
            &[(0x1_8000_1f60, 0x1_8000_113e)],
            0x1_8000_112e,
        ),
        (
            0x1_8000_1170,
            &[
                (0x1_8000_1fa0, 0x1_8000_11b1),
                (0x1_8000_1fc6, 0x1_8000_11c5),
            ],
            0x1_8000_11a7,
        ),
        // The rethrowing catch has no continuation; the other has one.
        (
            0x1_8000_1200,
            &[(0x1_8000_200c, 0x1_8000_1231)],
            0x1_8000_122c,
        ),
        // The catch inside the catch continues in the outer funclet.
        (
            0x1_8000_1250,
            &[(0x1_8000_2030, 0x1_8000_1281)],
            0x1_8000_127c,
        ),
        (
            0x1_8000_12a0,
            &[
                (0x1_8000_2080, 0x1_8000_12cb),
                (0x1_8000_2080, 0x1_8000_12da),
            ],
            0,
        ),
        (
            0x1_8000_2030,
            &[(0x1_8000_2056, 0x1_8000_2048)],
            0x1_8000_2042,
        ),
    ] {
        let graph = crate::analysis::analyze_function(&image, entry, limits).expect("analysis");
        assert!(
            !graph
                .warnings
                .iter()
                .any(|warning| warning.starts_with("Windows FH3")),
            "0x{entry:x}: {:?}",
            graph.warnings
        );
        assert_eq!(continuations(&graph), expected, "0x{entry:x}");
        assert!(
            has_continuations(&graph),
            "0x{entry:x}: {:?}",
            graph.warnings
        );
        if guarded != 0 {
            assert!(
                protected_calls(&graph).contains(&guarded),
                "0x{entry:x}: {:?}",
                protected_calls(&graph)
            );
        }
        let text = run(&graph).text();
        for &(_, continuation) in expected {
            assert!(
                text.contains(&format!("exception_continuation_{continuation:x}")),
                "0x{entry:x}:\n{}",
                text
            );
        }
    }
    // The rethrowing catch keeps the proof of its throw (the import's name
    // among them) as evidence; a function with no rethrow has none.
    let throw_name = crate::analysis::hex(b"_CxxThrowException\0");
    for (entry, proved) in [(0x1_8000_1200u64, true), (0x1_8000_1020, false)] {
        let graph = crate::analysis::analyze_function(&image, entry, limits).expect("analysis");
        let named = graph
            .exception_cleanup
            .iter()
            .flat_map(|cleanup| &cleanup.evidence.pe_scope_table)
            .flat_map(|scope| &scope.witnesses)
            .any(|witness| witness.bytes == throw_name);
        assert_eq!(named, proved, "0x{entry:x}");
    }
    // The catch by reference names its type and the reference.
    let graph = crate::analysis::analyze_function(&image, 0x1_8000_1070, limits).expect("analysis");
    let clauses: Vec<_> = graph
        .exception_cleanup
        .iter()
        .flat_map(|cleanup| &cleanup.evidence.pe_scope_table)
        .flat_map(|scope| &scope.fh4)
        .flat_map(|fh3| &fh3.catch_continuations)
        .filter_map(|catch| catch.clause.clone())
        .map(|clause| {
            (
                clause.type_name,
                clause.qualifiers & 8 != 0,
                clause.catch_all,
            )
        })
        .collect();
    assert_eq!(
        clauses,
        [
            (Some(".?AUFault@@".to_owned()), true, false),
            (None, false, true)
        ]
    );
    // No try: nothing.
    let plain = crate::analysis::analyze_function(&image, 0x1_8000_11e0, limits).expect("analysis");
    assert!(continuations(&plain).is_empty());
    assert!(protected_calls(&plain).is_empty());
}

/// `tests/fixtures/msvc_fh3_static/fh3s.dll` (see its README): the
/// statically linked `__CxxFrameHandler3` and the cookie wrapper in front of
/// it are identified by their code (MSVC 14.50's runtime bodies), so their
/// owners are not left partial for a handler known only from its owners'
/// data. With one byte of the handler's body changed, no audited body
/// matches and the owners' data is all that identifies it.
#[test]
fn a_statically_linked_fh3_handler_is_identified_by_its_code() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/msvc_fh3_static/fh3s.dll");
    let limits = Limits {
        max_instructions: 4096,
        max_blocks: 1024,
    };
    let check = |image: &crate::image::Image, by_code: bool| {
        // catch_fault names the handler, catch_with_buffer the wrapper.
        for entry in [0x1_8000_1030u64, 0x1_8000_1060] {
            let graph = crate::analysis::analyze_function(image, entry, limits).expect("analysis");
            let provenance: Vec<&String> = graph
                .warnings
                .iter()
                .filter(|warning| warning.starts_with(HANDLER_PROVENANCE_PREFIX))
                // Where the function's exception state is, whoever the
                // handler is.
                .filter(|warning| !warning.starts_with(crate::analysis::EXCEPTION_STATE_PREFIX))
                .collect();
            assert!(!provenance.is_empty(), "0x{entry:x}: {:?}", graph.warnings);
            let from_data = provenance
                .iter()
                .any(|warning| warning.contains(crate::analysis::HANDLER_BY_OWNER_DATA));
            let from_code = provenance
                .iter()
                .all(|warning| warning.contains("identified by its code"));
            assert_eq!(
                (from_code, from_data),
                (by_code, !by_code),
                "0x{entry:x}: {:?}",
                graph.warnings
            );
            assert!(
                has_continuations(&graph),
                "0x{entry:x}: {:?}",
                graph.warnings
            );
            // The gap that leaves an owner partial for its handler.
            let gap = graph
                .warnings
                .iter()
                .any(|warning| warning.contains("identified by its owners' data alone"));
            assert_eq!(gap, !by_code, "0x{entry:x}: {:?}", graph.warnings);
        }
    };
    let image = crate::image::Image::open(&path).expect("open image");
    check(&image, true);
    // An FH3 catch funclet returns the continuation's address, which is
    // read from its code: the note assumes no FH4 index.
    let graph = crate::analysis::analyze_function(&image, 0x1_8000_1030, limits).expect("analysis");
    let notes: Vec<String> = sections(&graph)
        .into_iter()
        .flat_map(|section| section.notes)
        .collect();
    let notes = notes.join("\n");
    assert!(
        notes.contains(
            "// inferred: when the catch funclet returns, the runtime resumes this function at \
             the address it returns, here, in its own frame"
        ),
        "{notes}"
    );
    assert!(!notes.contains("an index into"), "{notes}");
    // `sub rsp, 0x40` in the handler's prologue becomes `sub rsp, 0x48`.
    let mut bytes = std::fs::read(&path).expect("read fixture");
    assert_eq!(
        bytes[0x16e8 + 0x10..0x16e8 + 0x14],
        [0x48, 0x83, 0xec, 0x40]
    );
    bytes[0x16e8 + 0x13] = 0x48;
    let changed = std::env::temp_dir().join(format!("zword-fh3s-changed-{}", std::process::id()));
    std::fs::write(&changed, &bytes).expect("write changed copy");
    let image = crate::image::Image::open(&changed).expect("open changed copy");
    check(&image, false);
    let _ = std::fs::remove_file(&changed);
}

/// `tests/fixtures/msvc_fh4_cleanups/cleanups.dll` (see its README): the
/// handler is known by its owners' data alone. `cleanup_only` has all of its
/// code shown whatever the handler does. Where one instruction is jumped
/// over, only the handler could know what those bytes are for, and where the
/// data of one owner does not decode, nothing says what the handler of any
/// is: then the functions are partial and say why.
#[test]
fn a_cleanup_owner_is_whole_only_with_all_its_code_and_every_owners_data() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/msvc_fh4_cleanups/cleanups.dll");
    let original = std::fs::read(&path).expect("read fixture");
    let limits = Limits {
        max_instructions: 4096,
        max_blocks: 512,
    };
    const CLEANUP_ONLY: u64 = 0x1_8000_10a0;
    const CLEANUP_SWITCH: u64 = 0x1_8000_10e0;
    let reasons_of = |name: &str, change: Option<(usize, &[u8], &[u8])>, entry: u64| {
        let mut bytes = original.clone();
        if let Some((at, old, new)) = change {
            assert_eq!(&bytes[at..at + old.len()], old, "{name}");
            bytes[at..at + new.len()].copy_from_slice(new);
        }
        let changed =
            std::env::temp_dir().join(format!("zword-fh4-{name}-{entry:x}-{}", std::process::id()));
        std::fs::write(&changed, &bytes).expect("write copy");
        let image = crate::image::Image::open(&changed).expect("open copy");
        let graph = crate::analysis::analyze_function(&image, entry, limits).expect("analysis");
        let _ = std::fs::remove_file(&changed);
        let run = run(&graph);
        reasons(&run).join("\n")
    };
    let by_data = "identified by its owners' data alone";
    for entry in [CLEANUP_ONLY, CLEANUP_SWITCH] {
        let found = reasons_of("same", None, entry);
        assert!(!found.contains("source IR"), "{found}");
    }
    // `lea rcx, [rsp+40h]` becomes `jmp` over its last three bytes.
    let jumped = Some((
        0x4c0,
        &[0x48, 0x8d, 0x4c, 0x24, 0x40][..],
        &[0xeb, 0x03][..],
    ));
    let found = reasons_of("jumped", jumped, CLEANUP_ONLY);
    assert!(found.contains(by_data), "{found}");
    // The bytes jumped over start as padding does.
    let padded = Some((
        0x4c0,
        &[0x48, 0x8d, 0x4c, 0x24, 0x40][..],
        &[0xeb, 0x03, 0xcc, 0x90, 0xc3][..],
    ));
    let found = reasons_of("padded", padded, CLEANUP_ONLY);
    assert!(found.contains(by_data), "{found}");
    // `cmp eax, 6` before the jump table becomes `cmp eax, 5`: the seventh
    // entry and the code of its case are left.
    let short = Some((0x4fd, &[0x83, 0xf8, 0x06][..], &[0x83, 0xf8, 0x05][..]));
    let found = reasons_of("short", short, CLEANUP_SWITCH);
    assert!(found.contains(by_data), "{found}");
    // `cleanup_switch` names another routine as its handler, whose only
    // owner it is: each of the two is assumed on the data of its own owners,
    // and with the other's data damaged this one still stands.
    let other = |name, more: Option<(usize, u8)>| {
        let mut new = original[0x17d4c..0x17d70].to_vec();
        assert_eq!(new[0x20..], [0xa8, 0x29, 0, 0]);
        new[0x20..].copy_from_slice(&[0x50, 0x10, 0, 0]);
        if let Some((at, byte)) = more {
            new[at - 0x17d4c] = byte;
        }
        let change = Some((0x17d4c, &original[0x17d4c..0x17d70], &new[..]));
        [CLEANUP_ONLY, CLEANUP_SWITCH].map(|entry| reasons_of(name, change, entry))
    };
    for found in other("shared", None) {
        assert!(!found.contains("source IR"), "{found}");
    }
    let [damaged_owner, sound_owner] = other("shared-damaged", Some((0x17d54, 0x70)));
    assert!(damaged_owner.contains("source IR"), "{damaged_owner}");
    assert!(!sound_owner.contains("source IR"), "{sound_owner}");
    // The FuncInfo of `cleanup_only` names an unwind map outside the image.
    let damaged = Some((
        0x17d51,
        &[0x59, 0x93, 0x01, 0x00][..],
        &[0x59, 0x93, 0x01, 0x70][..],
    ));
    for entry in [CLEANUP_ONLY, CLEANUP_SWITCH] {
        let found = reasons_of("damaged", damaged, entry);
        assert!(
            found.contains("source IR coverage is partial: Windows "),
            "{found}"
        );
        assert_eq!(found.contains(by_data), entry == CLEANUP_SWITCH, "{found}");
    }
}
