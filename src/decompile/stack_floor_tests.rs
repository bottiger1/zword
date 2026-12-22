//! The lowest stack pointer of a function (`stack_floor`), from one block
//! of x86-64 instruction bytes.

use super::stack_floor::{lowest_stack_pointer, stack_facts};
use crate::analysis::{AnalysisStatus, Block, FunctionGraph};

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
    // 0x18 is the home slot of R8, not of R9.
    assert_eq!(
        facts.rewritten.iter().copied().collect::<Vec<_>>(),
        [0x10, 0x18, 0x28]
    );
    assert_eq!(
        facts.entry_reads.iter().copied().collect::<Vec<_>>(),
        [0x28]
    );
    assert!(facts.read_at_entry(0x28) && !facts.read_at_entry(8));
    assert_eq!(facts.addresses.iter().copied().collect::<Vec<_>>(), [0x20]);
}

/// A callee is handed a slot: one written before the call holds the
/// function's value, one written after its address is made but read before
/// that holds the caller's, and one not wholly written may.
#[test]
fn a_slot_handed_to_a_callee_may_hold_what_the_caller_left() {
    let slots = |code: &[&[u8]]| {
        let facts = stack_facts(&graph(code)).unwrap();
        (
            facts.entry_reads.into_iter().collect::<Vec<_>>(),
            facts.entry_escapes.into_iter().collect::<Vec<_>>(),
        )
    };
    let lea: &[u8] = &[0x48, 0x8d, 0x4c, 0x24, 0x30]; // lea rcx, [rsp + 0x30]
    let load: &[u8] = &[0x48, 0x8b, 0x44, 0x24, 0x30]; // mov rax, [rsp + 0x30]
    let store: &[u8] = &[0x48, 0x89, 0x44, 0x24, 0x30]; // mov [rsp + 0x30], rax
    let half: &[u8] = &[0x89, 0x44, 0x24, 0x30]; // mov [rsp + 0x30], eax
    let call: &[u8] = &[0xe8, 0, 0, 0, 0];
    let ret: &[u8] = &[0xc3];
    assert_eq!(
        slots(&[lea, load, store, call, ret]),
        (vec![0x30], Vec::new())
    );
    assert_eq!(
        slots(&[store, lea, call, load, ret]),
        (Vec::new(), Vec::new())
    );
    assert_eq!(slots(&[half, lea, call, load, ret]), (vec![], vec![0x30]));
    assert_eq!(slots(&[lea, call, load, ret]), (vec![], vec![0x30]));
}
