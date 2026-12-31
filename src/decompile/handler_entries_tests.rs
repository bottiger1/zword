use super::*;
use crate::decompile::ssa_build::tests::instruction;
use crate::ir::{CallConvention, LiftStatus};

fn step(routine: usize, start: u64, clears: bool, leaves: &[&str], successors: &[u64]) -> Step {
    Step {
        routine,
        start,
        clears,
        leaves: leaves.iter().map(|&root| root.to_owned()).collect(),
        successors: successors.to_vec(),
    }
}

fn left(steps: &[Step], entered: &[u64], target: u64) -> Vec<String> {
    let entered: Vec<(u64, bool)> = entered.iter().map(|&start| (start, false)).collect();
    left_from(steps, &entered, target)
}

fn left_from(steps: &[Step], entered: &[(u64, bool)], target: u64) -> Vec<String> {
    left_by_calls(steps, entered, &BTreeSet::from([target]))
        .remove(&target)
        .expect("a routine goes on there")
        .into_iter()
        .collect()
}

/// `mov rsi, [rsp]; call __cxa_end_catch; jmp body`: the call leaves nothing
/// in rsi, also when it is in a block or a routine of its own. (The call is
/// one of `__cxa_end_catch`: `Called::clears`.)
#[test]
fn a_call_ends_what_a_routine_wrote_to_a_register_it_does_not_preserve() {
    let split = [
        step(0, 0x10, true, &["rsi"], &[0x20]),
        step(0, 0x20, true, &[], &[0x100]),
    ];
    assert!(left(&split, &[0x10], 0x100).is_empty());
    let shared = [
        step(0, 0x10, false, &["rsi"], &[0x40]),
        step(1, 0x40, true, &[], &[0x100]),
    ];
    assert!(left(&shared, &[0x10, 0x40], 0x100).is_empty());
}

/// `call __cxa_end_catch; mov eax, -1; jmp body`: what is written behind the
/// last call is there, whichever way leads to the body.
#[test]
fn what_a_routine_writes_behind_its_last_call_is_left() {
    let direct = [step(0, 0x10, true, &["rax"], &[0x100])];
    assert_eq!(left(&direct, &[0x10], 0x100), ["rax"]);
    // One way calls something behind the write, the other does not.
    let forked = [
        step(0, 0x10, true, &["rcx"], &[0x20, 0x30]),
        step(0, 0x20, true, &[], &[0x30]),
        step(0, 0x30, false, &["rdx"], &[0x100]),
    ];
    assert_eq!(left(&forked, &[0x10], 0x100), ["rcx", "rdx"]);
    // The write is in another routine than the jump into the body, around a
    // loop.
    let shared = [
        step(0, 0x10, true, &["rax"], &[0x40]),
        step(1, 0x40, false, &[], &[0x40, 0x100]),
    ];
    assert_eq!(left(&shared, &[0x10, 0x40], 0x100), ["rax"]);
}

/// The unwinder enters a landing pad with the exception object in rax and the
/// type selector in rdx; a call of the pad ends that.
#[test]
fn a_landing_pad_without_a_call_leaves_the_exception_object() {
    let moves = [step(0, 0x10, false, &[], &[0x100])];
    assert_eq!(left_from(&moves, &[(0x10, true)], 0x100), ["rax", "rdx"]);
    let calls = [step(0, 0x10, true, &[], &[0x100])];
    assert!(left_from(&calls, &[(0x10, true)], 0x100).is_empty());
    // Through a routine the pad goes on in.
    let shared = [
        step(0, 0x10, false, &[], &[0x40]),
        step(1, 0x40, false, &["rcx"], &[0x100]),
    ];
    let entered = [(0x10, true), (0x40, false)];
    assert_eq!(left_from(&shared, &entered, 0x100), ["rax", "rcx", "rdx"]);
    // A pad whose first instruction is the body's own has no block.
    assert_eq!(left_from(&[], &[(0x100, true)], 0x100), ["rax", "rdx"]);
}

/// One pad goes on in the body where another pad starts: what it leaves is
/// there, not behind that pad.
#[test]
fn a_place_in_the_body_may_be_where_another_landing_pad_starts() {
    let steps = [
        step(0, 0x10, true, &["rcx"], &[0x100]),
        step(1, 0x100, false, &["rdi"], &[0x104]),
    ];
    let entered = [(0x10, true), (0x100, true)];
    let left = left_by_calls(&steps, &entered, &BTreeSet::from([0x100, 0x104]));
    let at = |target: u64| left[&target].iter().map(String::as_str).collect::<Vec<_>>();
    assert_eq!(at(0x100), ["rcx"]);
    assert_eq!(at(0x104), ["rax", "rdi", "rdx"]);
}

/// `__handed_rcx(0x100, v1)` in the body: what a routine leaves in rcx where
/// it goes on in another is read only if that one neither writes it nor
/// calls another image on the way to the body.
#[test]
fn a_register_read_in_the_body_is_read_through_a_routine_that_leaves_it() {
    let passed = |routine, start, calls, written: &[&str], successors: &[u64]| Passed {
        routine,
        start,
        ended: Ended {
            calls,
            written: written.iter().map(|&root| root.to_owned()).collect(),
        },
        successors: successors.to_vec(),
    };
    let lines = [
        "    v2 = __handed_rcx(0x100, v1) + __handed_rbx(0x100, 0);",
        "    return __handed_xmm1(0x140, v3);",
    ];
    let body = marks(lines.into_iter());
    assert!(is_read(&body, 0x100, "rcx") && is_read(&body, 0x100, "rbx"));
    assert!(is_read(&body, 0x140, "xmm1") && !is_read(&body, 0x140, "rcx"));
    assert_eq!(body.len(), 2);
    let read = |blocks: &[Passed]| {
        let reads = read_behind(body.clone(), &[0x10, 0x40], blocks);
        assert!(is_read(&reads, 0x100, "rcx"));
        (reads.get(&0x40).into_iter().flatten().cloned()).collect::<Vec<_>>()
    };
    let first = || passed(0, 0x10, true, &["rax"], &[0x40]);
    // Through two blocks and a loop.
    let through = [
        first(),
        passed(1, 0x40, false, &["rdx"], &[0x50]),
        passed(1, 0x50, false, &[], &[0x50, 0x100]),
    ];
    assert_eq!(read(&through), ["rbx", "rcx"]);
    // `call __cxa_end_catch` keeps rbx.
    assert_eq!(
        read(&[first(), passed(1, 0x40, true, &[], &[0x100])]),
        ["rbx"]
    );
    let writes = passed(1, 0x40, false, &["rcx"], &[0x100]);
    assert_eq!(read(&[first(), writes]), ["rbx"]);
    // One way writes rcx, the other does not.
    let forked = [
        first(),
        passed(1, 0x40, false, &["rbx"], &[0x50, 0x100]),
        passed(1, 0x50, false, &["rcx"], &[0x100]),
    ];
    assert_eq!(read(&forked), ["rcx"]);
}

/// An import at 0x10, the runtime's `__cxa_end_catch` linked into the image at
/// 0x20 and a function of the image at 0x30.
struct Image;

impl CalleeSource for Image {
    fn unbound_import(&self, address: u64) -> bool {
        address == 0x10
    }

    fn name(&self, address: u64) -> Option<String> {
        match address {
            0x10 => Some("load".to_owned()),
            0x20 => Some("__cxa_end_catch".to_owned()),
            _ => None,
        }
    }
}

/// g++ keeps a value in a caller-saved register only over a call of a function
/// it compiles in the same translation unit.
#[test]
fn only_a_call_of_the_same_translation_unit_keeps_a_register() {
    let called = |target| {
        let effect = Effect::AbiCall {
            target,
            convention: CallConvention::SysvAmd64,
            link_address: None,
            go_evidence: None,
        };
        let called = call(&instruction(0x100, LiftStatus::Exact, vec![effect]), &Image).unwrap();
        (called.void, called.clears)
    };
    let direct = |address| called(ControlTarget::Direct { address });
    assert_eq!(direct(0x10), (false, true));
    assert_eq!(direct(0x20), (true, true));
    assert_eq!(direct(0x30), (false, false));
    let pointer = crate::ir::Value::Constant {
        value: 0x10,
        bits: 64,
    };
    assert_eq!(
        called(ControlTarget::Indirect { value: pointer }),
        (false, false)
    );
}
