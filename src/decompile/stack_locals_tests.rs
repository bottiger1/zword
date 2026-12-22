//! Stack slots as variables (`stack_locals`): each text is what the
//! function's instructions store and read, so a slot may become a variable
//! only where no other name of its bytes stays.

use std::collections::BTreeSet;

use super::guesses::{Guesses, apply_framed_with};
use super::stack_floor::StackFacts;

/// The facts of a Windows function that makes the addresses `addresses` and
/// writes the slots `rewritten`.
fn windows(addresses: &[i64], rewritten: &[i64]) -> StackFacts {
    StackFacts {
        lowest: -0x28,
        microsoft: true,
        addresses: addresses.iter().copied().collect(),
        rewritten: rewritten.iter().copied().collect(),
        ..StackFacts::default()
    }
}

fn readable(text: &str, facts: &StackFacts) -> String {
    let mut shown: Vec<String> = text.lines().map(str::to_owned).collect();
    apply_framed_with(
        &mut shown,
        true,
        &Guesses::default(),
        Some(facts),
        None,
        &[],
    );
    shown.join("\n")
}

fn unchanged(text: &str, facts: &StackFacts) {
    assert_eq!(readable(text, facts), text);
}

/// The callee is handed 4 bytes the function names and may write 8.
#[test]
fn a_home_slot_a_callee_is_handed_is_declared_whole() {
    let text = readable(
        "uint64_t f(uint64_t rcx) {\n\
         \x20   *(uint32_t*)(rsp + 0x10) = 7;\n\
         \x20   g(rsp + 0x10);\n\
         \x20   return *(uint32_t*)(rsp + 0x10) + *(uint32_t*)(rsp + 0x14);\n\
         }",
        &windows(&[0x10], &[0x10]),
    );
    assert!(text.starts_with("// assumes: each 8-byte slot of the home space"));
    for line in [
        "    uint32_t home_10[2];\n",
        "    home_10[0] = 7;\n",
        "    g(home_10);\n",
        "    return home_10[0] + home_10[1];\n",
    ] {
        assert!(text.contains(line), "{text}");
    }
}

/// `down(pair + 2)`: the end of the object in slot 0x10 is the address of
/// slot 0x18, so both are one structure; past the last home slot the text
/// keeps the addresses.
#[test]
fn a_slot_whose_end_a_callee_is_handed_shares_a_structure() {
    let text = readable(
        "uint64_t f(uint64_t rcx) {\n\
         \x20   *(uint64_t*)(rsp + 0x10) = rcx;\n\
         \x20   return down(rsp + 0x18);\n\
         }",
        &windows(&[0x18], &[0x10]),
    );
    for line in [
        "struct home_f {\n    uint64_t home_10;\n    uint8_t home_18[8];\n};\n",
        "    home.home_10 = rcx;\n",
        "    return down(home.home_18);\n",
    ] {
        assert!(text.contains(line), "{text}");
    }
    unchanged(
        "uint64_t f(uint64_t rcx) {\n\
         \x20   *(uint64_t*)(rsp + 0x20) = rcx;\n\
         \x20   return down(rsp + 0x28);\n\
         }",
        &windows(&[0x28], &[0x20]),
    );
}

/// A callee handed the slot of the first unnamed argument steps on to the
/// next ones; a slot the function stores another value in is not one.
#[test]
fn slots_of_unnamed_arguments_keep_their_addresses() {
    let source = "uint64_t f(uint64_t rcx, uint64_t rdx, uint64_t r8, uint64_t r9) {\n\
         \x20   *(uint64_t*)(rsp + 0x18) = r8;\n\
         \x20   *(uint64_t*)(rsp + 0x20) = r9;\n\
         \x20   return v(rcx, rsp + 0x18);\n\
         }";
    let mut facts = windows(&[0x18], &[]);
    facts.homed = BTreeSet::from([0x18, 0x20]);
    unchanged(source, &facts);
    facts.rewritten = BTreeSet::from([0x18]);
    assert!(readable(source, &facts).contains("home_18 = r8;"));
    // An address of a stack argument the function never writes.
    unchanged(
        "uint64_t f(uint64_t rcx, uint64_t stack_28) {\n\
         \x20   return v(rcx, rsp + 0x28);\n\
         }",
        &windows(&[0x28], &[]),
    );
}

#[test]
fn a_stack_argument_the_function_writes_is_its_parameter() {
    let facts = windows(&[0x28], &[0x28]);
    let body = "\x20   *(uint64_t*)(rsp + 0x28) = *(uint64_t*)(rsp + 0x28) + 1;\n\
         \x20   return g(rsp + 0x28);\n\
         }";
    let text = readable(&format!("uint64_t f(uint64_t stack_28) {{\n{body}"), &facts);
    assert!(
        text.contains("    stack_28 = stack_28 + 1;\n    return g(&stack_28);\n"),
        "{text}"
    );
    // No parameter carries what the slot holds at entry.
    let mut facts = facts;
    facts.entry_reads = BTreeSet::from([0x28]);
    unchanged(&format!("uint64_t f() {{\n{body}"), &facts);
    facts.entry_reads.clear();
    facts.entry_escapes = BTreeSet::from([0x28]);
    unchanged(&format!("uint64_t f() {{\n{body}"), &facts);
    // One narrower than its slot does not hold all a callee may read.
    unchanged(
        &format!("uint64_t f(uint32_t stack_28) {{\n{body}"),
        &windows(&[0x28], &[0x28]),
    );
}

/// Bytes used at two types are one variable, read through casts.
#[test]
fn a_slot_at_two_types_is_one_variable() {
    let text = readable(
        "uint64_t f(uint32_t rcx) {\n\
         \x20   *(uint32_t*)(rsp - 0x18) = rcx;\n\
         \x20   float v1 = *(float*)(rsp - 0x18);\n\
         \x20   *(uint8_t*)(rsp - 0x17) = 1;\n\
         \x20   return *(uint8_t*)(rsp - 0x18) + (uint64_t)v1;\n\
         }",
        &windows(&[], &[]),
    );
    for line in [
        "    uint32_t local_18;\n",
        "    local_18 = rcx;\n",
        "    float v1 = *(float*)&local_18;\n",
        "    *(uint8_t*)((uint8_t*)&local_18 + 1) = 1;\n",
        "    return (uint8_t)local_18 + (uint64_t)v1;\n",
    ] {
        assert!(text.contains(line), "{text}");
    }
}

/// What may use the bytes by another name: an address the text does not
/// show, an instruction that is not lifted, a value the caller left, and an
/// index that carries a frame address into the home space.
#[test]
fn bytes_something_else_may_use_keep_their_addresses() {
    let frame = "uint64_t f(uint64_t rcx) {\n\
         \x20   *(uint64_t*)(rsp - 0x18) = rcx;\n\
         \x20   return *(uint64_t*)(rsp - 0x18);\n\
         }";
    // One object holds the whole frame then.
    let text = readable(frame, &windows(&[-0x20], &[]));
    assert!(text.contains("    frame.slot_18 = rcx;\n"), "{text}");
    let home = "uint64_t f(uint64_t rcx) {\n\
         \x20   *(uint64_t*)(rsp + 8) = rcx;\n\
         \x20   __opaque(\"xsave [rsp]\", memory);\n\
         \x20   return *(uint64_t*)(rsp + 8);\n\
         }";
    unchanged(home, &windows(&[], &[]));
    unchanged(&home.replace("+ 8", "- 8"), &windows(&[], &[]));
    let mut facts = windows(&[], &[]);
    facts.entry_reads = BTreeSet::from([0x10]);
    unchanged(
        "uint64_t f() {\n\
         \x20   return *(uint64_t*)(rsp + 0x10);\n\
         }",
        &facts,
    );
    unchanged(
        "uint64_t f(uint32_t rcx) {\n\
         \x20   fill(rsp + 8, 8);\n\
         \x20   fill(rsp - 0x18, 0x10);\n\
         \x20   return *(uint32_t*)(rsp - 0x28 + (uint64_t)(rcx & 1) * 4 + 0x30);\n\
         }",
        &windows(&[8, -0x18], &[]),
    );
}

/// The header says the store of RCX is left out, so a read of its slot has
/// no variable to read; the slot of RDX has.
#[test]
fn a_home_slot_whose_store_is_left_out_keeps_its_address() {
    for space in ["home space", "home space for va_start"] {
        let text = readable(
            &format!(
                "// assumes: spills of rcx to the {space} not shown\n\
                 uint64_t f(uint64_t rcx, uint64_t rdx) {{\n\
                 \x20   *(uint64_t*)(rsp + 0x10) = rdx;\n\
                 \x20   return *(uint64_t*)(rsp + 8) + *(uint64_t*)(rsp + 0x10);\n\
                 }}"
            ),
            &windows(&[], &[]),
        );
        assert!(
            text.contains("    return *(uint64_t*)(rsp + 8) + home_10;\n"),
            "{text}"
        );
    }
}
