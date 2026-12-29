//! The lowest stack pointer of a function (`stack_floor`), from one block
//! of x86-64 instruction bytes.

use super::stack_floor::{goes_on_after_other_code, lowest_stack_pointer, stack_facts};
use crate::analysis::{
    AnalysisStatus, Block, ExceptionCleanup, ExceptionCleanupEvidence, FunctionGraph,
    PeExceptionScopeEvidence, PeExceptionTermination,
};

const ENTRY: u64 = 0x1_4000_1000;

fn graph(instructions: &[&[u8]]) -> FunctionGraph {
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
    graph
}

const CALL: &[u8] = &[0xe8, 0, 0, 0, 0];
const RET: &[u8] = &[0xc3];

#[test]
fn pushes_and_an_allocation_set_the_lowest_stack_pointer() {
    // push rbx; sub rsp, 0x40; call; add rsp, 0x40; pop rbx; ret
    let code: &[&[u8]] = &[
        &[0x53],
        &[0x48, 0x83, 0xec, 0x40],
        CALL,
        &[0x48, 0x83, 0xc4, 0x40],
        &[0x5b],
        RET,
    ];
    assert_eq!(lowest_stack_pointer(&graph(code)), Some(-0x48));
}

#[test]
fn a_frame_pointer_frame_is_followed_through_leave() {
    // push rbp; mov rbp, rsp; sub rsp, 0x30; call; leave; ret
    let code: &[&[u8]] = &[
        &[0x55],
        &[0x48, 0x89, 0xe5],
        &[0x48, 0x83, 0xec, 0x30],
        CALL,
        &[0xc9],
        RET,
    ];
    assert_eq!(lowest_stack_pointer(&graph(code)), Some(-0x38));
}

#[test]
fn a_probed_allocation_counts_its_size() {
    // mov eax, 0x2010; call __chkstk; sub rsp, rax; ...; add rsp, 0x2010; ret
    let code: &[&[u8]] = &[
        &[0xb8, 0x10, 0x20, 0, 0],
        CALL,
        &[0x48, 0x29, 0xc4],
        &[0x48, 0x81, 0xc4, 0x10, 0x20, 0, 0],
        RET,
    ];
    // The call goes to the next instruction, ENTRY + 10.
    let probed = |probe: u64| {
        let mut graph = graph(code);
        graph.warnings.push(format!(
            "{}0x{probe:x} rax",
            crate::analysis::STACK_PROBE_WARNING_PREFIX
        ));
        graph
    };
    assert_eq!(lowest_stack_pointer(&probed(ENTRY + 10)), Some(-0x2010));
    // Any other callee may return anything in RAX: the allocation is not
    // known (a callee that returns 0x40 allocates 0x40, not N).
    assert_eq!(lowest_stack_pointer(&graph(code)), None);
    assert_eq!(lowest_stack_pointer(&probed(ENTRY + 0x20)), None);
}

#[test]
fn a_variable_or_aligned_stack_pointer_is_not_known() {
    for code in [
        // push rbp; mov rbp, rsp; sub rsp, rdi (a variable allocation)
        &[&[0x55][..], &[0x48, 0x89, 0xe5], &[0x48, 0x29, 0xfc], RET][..],
        // push rbp; mov rbp, rsp; and rsp, -0x20
        &[
            &[0x55][..],
            &[0x48, 0x89, 0xe5],
            &[0x48, 0x83, 0xe4, 0xe0],
            RET,
        ][..],
        // call; sub rsp, rax (the allocation a callee returned)
        &[CALL, &[0x48, 0x29, 0xc4][..], RET][..],
        // enter 0x20, 0
        &[&[0xc8, 0x20, 0, 0][..], RET][..],
    ] {
        assert_eq!(lowest_stack_pointer(&graph(code)), None, "{code:x?}");
    }
}

#[test]
fn msvc_restores_the_stack_pointer_from_the_register_it_saved_it_in() {
    // mov r11, rsp; push rbx; sub rsp, 0x50; call; mov rbx, [r11+0x10];
    // lea r11, [rsp+0x50]; mov rsp, r11; pop rbx; ret
    let code: &[&[u8]] = &[
        &[0x4c, 0x8b, 0xdc],
        &[0x53],
        &[0x48, 0x83, 0xec, 0x50],
        CALL,
        &[0x4c, 0x8d, 0x5c, 0x24, 0x50],
        &[0x49, 0x8b, 0xe3],
        &[0x5b],
        RET,
    ];
    assert_eq!(lowest_stack_pointer(&graph(code)), Some(-0x58));
}

#[test]
fn code_the_walk_cannot_place_leaves_the_stack_pointer_unknown() {
    // sub rsp, 0x28; jmp rax (no known targets, the frame still there)
    let jump = graph(&[&[0x48, 0x83, 0xec, 0x28], &[0xff, 0xe0]]);
    let mut jump = jump;
    jump.blocks[0].instructions[1].flow = "indirect_branch".to_owned();
    assert_eq!(lowest_stack_pointer(&jump), None);
    // A tail jump once the frame is gone is no such code.
    let mut tail = graph(&[
        &[0x48, 0x83, 0xec, 0x28],
        &[0x48, 0x83, 0xc4, 0x28],
        &[0xff, 0xe0],
    ]);
    tail.blocks[0].instructions[2].flow = "indirect_branch".to_owned();
    assert_eq!(lowest_stack_pointer(&tail), Some(-0x28));
    // A block no edge from the entry reaches.
    let mut orphan = graph(&[&[0x48, 0x83, 0xec, 0x28], CALL, RET]);
    let mut other = orphan.blocks[0].clone();
    other.start = ENTRY + 0x100;
    orphan.blocks.push(other);
    assert_eq!(lowest_stack_pointer(&orphan), None);
}

/// What the function does with the bytes above its return address: an
/// argument register stored in its home slot, anything else stored in one, a
/// slot read before it is written, and an address made of one.
#[test]
fn the_slots_above_the_return_address_are_told_apart() {
    let code: &[&[u8]] = &[
        &[0x48, 0x89, 0x4c, 0x24, 0x08], // mov [rsp + 8], rcx
        &[0x48, 0x89, 0x5c, 0x24, 0x10], // mov [rsp + 0x10], rbx
        &[0x48, 0x8b, 0x44, 0x24, 0x28], // mov rax, [rsp + 0x28]
        &[0x89, 0x44, 0x24, 0x28],       // mov [rsp + 0x28], eax
        &[0x48, 0x83, 0xec, 0x28],       // sub rsp, 0x28
        &[0x48, 0x8b, 0x54, 0x24, 0x30], // mov rdx, [rsp + 0x30]
        &[0x4c, 0x89, 0x4c, 0x24, 0x40], // mov [rsp + 0x40], r9
        &[0x48, 0x8d, 0x4c, 0x24, 0x48], // lea rcx, [rsp + 0x48]
        &[0x48, 0x83, 0xc4, 0x28],       // add rsp, 0x28
        &[0xc3],                         // ret
    ];
    let mut pe = graph(code);
    pe.format = "pe".to_owned();
    let facts = stack_facts(&pe).unwrap();
    assert!(facts.microsoft);
    assert_eq!(facts.lowest, -0x28);
    assert_eq!(facts.homed.iter().copied().collect::<Vec<_>>(), [8]);
    assert_eq!(facts.saved.iter().copied().collect::<Vec<_>>(), [0x10]);
    assert!(facts.only_saves(0x10) && !facts.only_saves(8));
    // 0x18 is the home slot of R8, not of R9.
    assert_eq!(
        facts.rewritten.iter().copied().collect::<Vec<_>>(),
        [0x18, 0x28]
    );
    assert_eq!(
        facts.entry_reads.iter().copied().collect::<Vec<_>>(),
        [0x28]
    );
    assert!(facts.read_at_entry(0x28) && !facts.read_at_entry(8));
    assert_eq!(facts.addresses.iter().copied().collect::<Vec<_>>(), [0x20]);
}

/// A callee handed the address of a slot may write it: what the function
/// reads there after the call is not the caller's. A read before the call
/// is, also where the address is made first.
#[test]
fn a_slot_a_callee_may_write_is_not_read_at_entry() {
    let reads = |code: &[&[u8]]| {
        let facts = stack_facts(&graph(code)).unwrap();
        facts.entry_reads.into_iter().collect::<Vec<_>>()
    };
    let lea: &[u8] = &[0x48, 0x8d, 0x4c, 0x24, 0x30]; // lea rcx, [rsp + 0x30]
    let load: &[u8] = &[0x48, 0x8b, 0x44, 0x24, 0x30]; // mov rax, [rsp + 0x30]
    let store: &[u8] = &[0x48, 0x89, 0x44, 0x24, 0x30]; // mov [rsp + 0x30], rax
    assert_eq!(reads(&[lea, load, store, CALL, RET]), [0x30]);
    assert!(reads(&[store, lea, CALL, load, RET]).is_empty());
    assert!(reads(&[lea, CALL, load, RET]).is_empty());
}

/// A jump out of the function hands its stack arguments on, not the home
/// space, which the target owns; a return hands nothing on.
#[test]
fn the_stack_arguments_of_a_tail_call_are_handed_on() {
    let home: &[u8] = &[0x48, 0x89, 0x44, 0x24, 0x18]; // mov [rsp + 0x18], rax
    let fifth: &[u8] = &[0x48, 0x89, 0x44, 0x24, 0x28]; // mov [rsp + 0x28], rax
    let sixth: &[u8] = &[0x0f, 0x11, 0x44, 0x24, 0x30]; // movups [rsp + 0x30], xmm0
    let handed = |format: &str, jump: Option<&str>| {
        let last: &[u8] = match jump {
            Some("branch") => &[0xe9, 0, 0x10, 0, 0],
            Some(_) => &[0xff, 0xe0],
            None => RET,
        };
        let mut graph = graph(&[home, fifth, sixth, last]);
        graph.format = format.to_owned();
        if let Some(flow) = jump {
            graph.blocks[0].instructions[3].flow = flow.to_owned();
        }
        let facts = stack_facts(&graph).unwrap();
        assert_eq!(
            facts.rewritten.into_iter().collect::<Vec<_>>(),
            [0x18, 0x28, 0x30, 0x38]
        );
        facts.handed.into_iter().collect::<Vec<_>>()
    };
    for flow in ["branch", "indirect_branch"] {
        assert_eq!(handed("pe", Some(flow)), [0x28, 0x30, 0x38]);
        // System V has no home space.
        assert_eq!(handed("elf", Some(flow)), [0x18, 0x28, 0x30, 0x38]);
    }
    assert!(handed("pe", None).is_empty());
    // RDI and RCX are argument registers there, stored for the target.
    for store in [
        &[0x48, 0x89, 0x7c, 0x24, 0x08][..],
        &[0x48, 0x89, 0x4c, 0x24, 0x08],
    ] {
        let mut graph = graph(&[store, &[0xe9, 0, 0x10, 0, 0]]);
        graph.format = "elf".to_owned();
        graph.blocks[0].instructions[1].flow = "branch".to_owned();
        let facts = stack_facts(&graph).unwrap();
        assert_eq!(facts.handed.into_iter().collect::<Vec<_>>(), [8]);
    }
}

/// RBX is a saved register until the function changes it, and a slot that
/// holds one of its values too has an object.
#[test]
fn a_changed_register_is_no_save() {
    let save: &[u8] = &[0x48, 0x89, 0x5c, 0x24, 0x10]; // mov [rsp + 0x10], rbx
    let change: &[u8] = &[0x48, 0x8b, 0xd9]; // mov rbx, rcx
    let only = |code: &[&[u8]]| stack_facts(&graph(code)).unwrap().only_saves(0x10);
    assert!(only(&[save, change, RET]));
    assert!(!only(&[change, save, RET]));
    assert!(!only(&[save, change, save, RET]));
}

/// `alloca`: what the function does below the frame of known size does not
/// hide that frame, which the frame pointer still places.
#[test]
fn a_computed_allocation_leaves_the_frame_above_it_known() {
    // push rbp; sub rsp, 0x40; lea rbp, [rsp+0x20]; mov [rbp+8], rcx; call;
    // sub rsp, rax; mov [rsp+0x20], rcx; lea rcx, [rbp+8]; call;
    // lea rsp, [rbp+0x20]; pop rbp; ret
    let code: &[&[u8]] = &[
        &[0x55],
        &[0x48, 0x83, 0xec, 0x40],
        &[0x48, 0x8d, 0x6c, 0x24, 0x20],
        &[0x48, 0x89, 0x4d, 0x08],
        CALL,
        &[0x48, 0x2b, 0xe0],
        &[0x48, 0x89, 0x4c, 0x24, 0x20],
        &[0x48, 0x8d, 0x4d, 0x08],
        CALL,
        &[0x48, 0x8d, 0x65, 0x20],
        &[0x5d],
        RET,
    ];
    let graph = graph(code);
    let facts = stack_facts(&graph).expect("facts");
    assert_eq!(facts.lowest, -0x48);
    assert_eq!(facts.variable.into_iter().collect::<Vec<_>>(), [-0x48]);
    assert_eq!(facts.addresses.into_iter().collect::<Vec<_>>(), [-0x20]);
    // Who asks for the lowest stack pointer alone is told there is none.
    assert_eq!(lowest_stack_pointer(&graph), None);
}

/// Only the saves among the pushes are stores of the compiler's: `push rcx`
/// may make room for a variable.
#[test]
fn the_stores_in_the_frame_are_known() {
    let facts = stack_facts(&graph(&[
        &[0x53],                   // push rbx
        &[0x51],                   // push rcx
        &[0x48, 0x83, 0xec, 0x20], // sub rsp, 0x20
        &[0x89, 0x54, 0x24, 0x18], // mov [rsp + 0x18], edx
        &[0x33, 0xdb],             // xor ebx, ebx
        &[0x53],                   // push rbx
        &[0x5b],                   // pop rbx
        CALL,
        &[0x48, 0x83, 0xc4, 0x28], // add rsp, 0x28
        &[0x5b],                   // pop rbx
        &[0xc3],                   // ret
    ]))
    .unwrap();
    assert!(facts.calls);
    assert_eq!(facts.stored, [(-8, 8), (-0x18, 4)].into());
}

/// A function of `/GS` has a handler that checks the cookie alone, one with
/// `__try` or a `catch` one that runs code of the program in the frame.
#[test]
fn a_cookie_check_is_no_code_an_exception_runs_in_the_frame() {
    let shared = |change: &dyn Fn(&mut ExceptionCleanup)| {
        let mut graph = graph(&[&[0xc3]]);
        graph.warnings = vec![format!(
            "{}0x1700 is identified by its code: every path returns ExceptionContinueSearch",
            crate::analysis::HANDLER_PROVENANCE_PREFIX
        )];
        let mut cleanup = ExceptionCleanup {
            blocks: Vec::new(),
            evidence: ExceptionCleanupEvidence {
                ordinary_block_count: 1,
                code_end: ENTRY + 1,
                descriptor_file_offset: 0x280,
                descriptor_bytes: String::new(),
                lsda_address: None,
                lsda_file_offset: None,
                macho_lsda_type_table: None,
                pe_scope_table: Some(PeExceptionScopeEvidence {
                    kind: "gs_cookie_check".to_owned(),
                    language_data_address: 0x4448,
                    language_data_file_offset: 0x3448,
                    language_handler_address: 0x1700,
                    handler_slot_address: None,
                    termination_callbacks: Vec::new(),
                    witnesses: Vec::new(),
                    fh4: None,
                }),
                go_recovery: None,
                call_sites: Vec::new(),
                status: AnalysisStatus::Complete,
                call_targets: Vec::new(),
                stack_arguments: Vec::new(),
            },
        };
        change(&mut cleanup);
        graph.exception_cleanup = Some(Box::new(cleanup));
        let guarded = stack_facts(&graph).unwrap().guarded;
        let resumed = goes_on_after_other_code(&graph);
        (guarded, resumed)
    };
    let resumed = |change: &dyn Fn(&mut ExceptionCleanup)| shared(change).1;
    let guarded = |change: &dyn Fn(&mut ExceptionCleanup)| shared(change).0;
    assert!(!guarded(&|_| {}));
    // The cleanups of a function without a catch run when it is left.
    let kind = |kind: &'static str| {
        move |cleanup: &mut ExceptionCleanup| {
            cleanup.evidence.pe_scope_table.as_mut().unwrap().kind = kind.to_owned();
        }
    };
    assert!(!resumed(&|_| {}));
    assert!(!resumed(&kind("fh3_catch")));
    assert!(!resumed(&kind("fh4")));
    assert!(resumed(&kind("c_scope")));
    assert!(resumed(&|cleanup| cleanup.evidence.pe_scope_table = None));
    assert!(resumed(&|cleanup| {
        cleanup.evidence.lsda_address = Some(0x2000);
    }));
    let info = |unsupported: &[&str]| crate::analysis::PeFh4Evidence {
        function_info_address: 0x4448,
        unwind_actions: Vec::new(),
        catch_continuations: Vec::new(),
        unsupported: unsupported.iter().map(ToString::to_string).collect(),
    };
    for (unsupported, expected) in [(&[][..], false), (&["a catch"][..], true)] {
        let found = resumed(&|cleanup| {
            cleanup.evidence.pe_scope_table.as_mut().unwrap().fh4 = Some(info(unsupported));
        });
        assert_eq!(found, expected);
    }
    for kind in ["c_scope", "fh3_catch", "fh4"] {
        assert!(guarded(&|cleanup| {
            cleanup.evidence.pe_scope_table.as_mut().unwrap().kind = kind.to_owned();
        }));
    }
    assert!(guarded(&|cleanup| cleanup.evidence.pe_scope_table = None));
    assert!(guarded(
        &|cleanup| cleanup.evidence.call_targets = vec![0x1800]
    ));
    assert!(guarded(&|cleanup| {
        let table = cleanup.evidence.pe_scope_table.as_mut().unwrap();
        table.termination_callbacks = vec![PeExceptionTermination {
            protected_start: ENTRY,
            protected_end: ENTRY + 1,
            callback_address: 0x1800,
            file_offset: 0x3448,
            bytes: String::new(),
        }];
    }));
    // A handler the analysis could not read is one it warns of, and a part of
    // another function's frame has the note alone.
    for warning in [
        "Windows exception metadata: the handler is not identified",
        "Windows language handler provenance: 0x1700 is identified by its code; this code is a \
         chained fragment of the function at 0x1000",
    ] {
        let mut graph = graph(&[&[0xc3]]);
        graph.warnings = vec![warning.to_owned()];
        assert!(stack_facts(&graph).unwrap().guarded);
    }
}
