//! Stack slots as variables (`stack_locals`): each text is what the
//! function's instructions store and read, so a slot may become a variable
//! only where no other name of its bytes stays.

use std::collections::{BTreeMap, BTreeSet};

use super::guesses::{Guesses, apply_framed_with};
use super::stack_floor::StackFacts;
use super::stack_types::Pointee;

/// The facts of a Windows function that makes the addresses `addresses` and
/// writes the slots `rewritten`.
fn windows(addresses: &[i64], rewritten: &[i64]) -> StackFacts {
    StackFacts {
        entered_by_call: true,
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
    let slot = "*(float*)(rsp + 0x38)";
    let short = text.replace(
        &format!("{slot} = {slot} * {slot}"),
        &format!("{slot} *= {slot}"),
    );
    assert_eq!(readable(text, facts), short);
}

/// The callee is handed 4 bytes the function names and may write 8.
#[test]
fn a_home_slot_a_callee_is_handed_is_declared_whole() {
    let text = readable(
        "uint64_t f(uint64_t rcx) {\n\
         \x20   *(uint32_t*)(rsp + 8) = 7;\n\
         \x20   g(rsp + 8);\n\
         \x20   return *(uint32_t*)(rsp + 8) + *(uint32_t*)(rsp + 0xc);\n\
         }",
        &windows(&[8], &[8]),
    );
    assert!(text.starts_with("// assumes: each 8-byte slot of the home space"));
    for line in [
        "    uint32_t home_8[2];\n",
        "    home_8[0] = 7;\n",
        "    g(home_8);\n",
        "    return home_8[0] + home_8[1];\n",
    ] {
        assert!(text.contains(line), "{text}");
    }
}

/// `void adv(int *&)`, `adv(int **&)`, `adv(int ***&)` with the parameter
/// `p` of the caller in its home slot: the callee stores there, so it is
/// given the slot, not the value in it, and what comes back is read there.
#[test]
fn a_reference_to_a_pointer_is_given_the_slot() {
    for pointer in ["int *", "int **", "int ***", "const char **"] {
        let text = readable(
            &format!(
                "uint64_t f(uint64_t rcx) {{\n\
                 \x20   *(uint64_t*)(rsp + 8) = rcx;\n\
                 \x20   adv(*({pointer}*)(rsp + 8));\n\
                 \x20   return *(uint64_t*)(rsp + 8);\n\
                 }}"
            ),
            &windows(&[8], &[8]),
        );
        let place = text
            .split_once(&format!("adv(*({pointer}*)"))
            .unwrap_or_else(|| panic!("a value is given: {text}"))
            .1;
        assert!(
            place.starts_with("&home_8") || place.starts_with("(rsp + 8)"),
            "{text}"
        );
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

/// `f = a; down(&e + 1); use(&f)`: the address of a stack argument is the
/// end of the argument below it, which the caller filled whether or not the
/// text names it.
#[test]
fn a_stack_argument_whose_address_is_used_keeps_it() {
    let body = "\x20   *(uint64_t*)(rsp + 0x30) = rcx;\n\
         \x20   v1 = down(rsp + 0x30);\n\
         \x20   return use(rsp + 0x30) + v1;\n\
         }";
    let facts = windows(&[0x30], &[0x30]);
    unchanged(&format!("uint64_t f(uint64_t rcx) {{\n{body}"), &facts);
    unchanged(
        &format!("uint64_t f(uint64_t rcx, uint64_t stack_30) {{\n{body}"),
        &facts,
    );
    // The callee may write the argument below by the same address.
    unchanged(
        "uint64_t f(uint64_t rcx, uint64_t stack_28) {\n\
         \x20   down(rsp + 0x30);\n\
         \x20   return *(uint64_t*)(rsp + 0x28);\n\
         }",
        &windows(&[0x30], &[]),
    );
}

/// `down(&a + 1)`: the header says that the spill of `a` is left out, so the
/// callee walks down into bytes no variable holds.
#[test]
fn the_end_of_a_slot_the_text_does_not_show_keeps_its_address() {
    let body = "uint64_t f(uint64_t rcx) {\n\
         \x20   uint64_t v1 = down(rsp + 0x10);\n\
         \x20   return v1 + rcx;\n\
         }";
    let mut facts = windows(&[0x10], &[]);
    facts.homed = BTreeSet::from([8]);
    unchanged(
        &format!("// assumes: spills of rcx to the home space not shown\n{body}"),
        &facts,
    );
    // Nor where no line says so, or where the slot has a value of its own.
    unchanged(body, &facts);
    facts.homed.clear();
    facts.rewritten = BTreeSet::from([8, 0x10]);
    unchanged(
        &body.replace(") {\n", ") {\n    *(uint64_t*)(rsp + 0x10) = 5;\n"),
        &facts,
    );
}

/// The object below may be one only the callee writes; a slot that holds a
/// saved register is no object.
#[test]
fn an_unused_slot_below_is_part_of_the_structure() {
    let source = "uint64_t f(uint64_t rcx) {\n\
         \x20   *(uint64_t*)(rsp + 0x10) = rcx;\n\
         \x20   return g(rsp + 0x10);\n\
         }";
    let text = readable(source, &windows(&[0x10], &[0x10]));
    for line in [
        "struct home_f {\n    uint8_t pad_8[8];\n    uint64_t home_10;\n};\n",
        "    home.home_10 = rcx;\n",
        "    return g(&home.home_10);\n",
    ] {
        assert!(text.contains(line), "{text}");
    }
    let mut facts = windows(&[0x10], &[0x10]);
    facts.saved = BTreeSet::from([8]);
    let text = readable(source, &facts);
    assert!(
        text.contains("    home_10 = rcx;\n    return g(&home_10);\n"),
        "{text}"
    );
}

/// `return five(a, b, c, d, a + 1);`: the store is the fifth argument of the
/// call, not a local.
#[test]
fn a_stack_argument_of_a_tail_call_keeps_its_address() {
    let source = "/*?*/ auto f(uint64_t rcx) {\n\
         \x20   *(uint64_t*)(rsp + 0x28) = rcx + 1;\n\
         \x20   return five(?); /* tail call */\n\
         }";
    let mut facts = windows(&[], &[0x28]);
    facts.handed = BTreeSet::from([0x28]);
    unchanged(source, &facts);
    unchanged(&source.replace("rcx)", "rcx, uint64_t stack_28)"), &facts);
    // Where it stays in the function it is a local.
    facts.handed.clear();
    assert!(readable(source, &facts).contains("    stack_28 = rcx + 1;\n"));
}

/// `t[i - 10]` of an array in a home slot: the address without the index
/// lies in the frame.
#[test]
fn an_index_from_below_an_array_in_the_home_space_keeps_its_address() {
    let source = "uint64_t f(uint64_t rcx) {\n\
         \x20   *(uint64_t*)(rsp - 8) = rdi;\n\
         \x20   fill(rsp + 8, 8);\n\
         \x20   return *(uint8_t*)(rsp - 0x28 + rcx + 0x26);\n\
         }";
    unchanged(source, &windows(&[8], &[]));
    // An index from the start of a frame array is one into that array.
    let text = readable(
        &source
            .replace("fill(rsp + 8, 8)", "fill(rsp + 8, rsp - 0x20)")
            .replace("+ 0x26", "+ 8"),
        &windows(&[8, -0x20], &[]),
    );
    assert!(text.contains("fill(home_8, &frame.obj_20)"), "{text}");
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

/// The same instructions in a part of a function: the slots are that
/// function's, which may have handed them on before it jumped here.
#[test]
fn slots_of_a_part_keep_their_addresses() {
    let text = "uint64_t part(uint64_t rcx) {\n\
                \x20   *(uint64_t*)(rsp + 0x20) = rcx;\n\
                \x20   *(uint64_t*)(rsp - 0x10) = rcx;\n\
                \x20   other(0);\n\
                \x20   return down(rsp + 0x20) + *(uint64_t*)(rsp + 0x20) + *(uint64_t*)(rsp - 0x10);\n\
                }";
    let function = windows(&[0x20], &[0x20]);
    assert!(readable(text, &function).contains("home_20"));
    unchanged(
        text,
        &StackFacts {
            entered_by_call: false,
            ..function
        },
    );
}

/// Bits stored as an integer into a slot that most accesses read as a number
/// stay an integer's: only a zero is the same bits as either.
#[test]
fn a_number_is_given_an_integer_zero_and_no_other() {
    let body = |value: &str| {
        format!(
            "uint64_t f(uint64_t rcx) {{\n\
             \x20   *(uint32_t*)(rsp - 0x10) = {value};\n\
             \x20   *(uint32_t*)(rsp - 0x20) = *(uint32_t*)(rsp - 0x10) = {value};\n\
             \x20   *(float*)rcx = *(float*)(rsp - 0x10) + *(float*)(rsp - 0x10) + *(float*)(rsp - 0x10);\n\
             \x20   return *(uint32_t*)(rsp - 0x20);\n\
             }}"
        )
    };
    let text = readable(&body("0"), &windows(&[], &[]));
    assert!(text.contains("    float local_10;\n"), "{text}");
    assert!(text.contains("\n    local_10 = 0;\n"), "{text}");
    assert!(text.contains("\n    local_20 = local_10 = 0;\n"), "{text}");
    for value in ["1", "0x3f800000", "v1", "rcx == 0", "rcx != 0"] {
        let text = readable(&body(value), &windows(&[], &[]));
        assert!(
            text.contains(&format!("\n    *(uint32_t*)&local_10 = {value};\n")),
            "{text}"
        );
        assert!(!text.contains(" local_10 = "), "{text}");
    }
}

/// Eight bytes of zeros assigned on to a number may have been a pointer's.
#[test]
fn a_zero_of_a_chain_of_eight_bytes_is_converted() {
    let text = readable(
        "uint64_t f(uint64_t rcx) {\n\
         \x20   *(uint64_t*)(rsp - 0x10) = 0;\n\
         \x20   *(uint64_t*)(rsp - 0x10) = *(uint64_t*)(rsp - 0x20) = 0;\n\
         \x20   *(double*)rcx = *(double*)(rsp - 0x10) + *(double*)(rsp - 0x10) + *(double*)(rsp - 0x10);\n\
         \x20   return *(uint64_t*)(rsp - 0x20);\n\
         }",
        &windows(&[], &[]),
    );
    assert!(text.contains("    double local_10;\n"), "{text}");
    assert!(text.contains("\n    local_10 = 0;\n"), "{text}");
    assert!(
        text.contains("\n    *(uint64_t*)&local_10 = local_20 = 0;\n"),
        "{text}"
    );
}

/// `log(Color(..), "%s")`: the object a callee takes by reference is spelled
/// by its type, whose size the text does not say; the other slots stay
/// variables too.
#[test]
fn an_object_a_call_takes_by_reference_has_its_home_slot() {
    let text = "uint64_t f(uint64_t rcx) {\n\
         \x20   *(uint64_t*)(rsp + 0x18) = 5;\n\
         \x20   *(uint32_t*)(rsp + 8) = 0xff00ff00;\n\
         \x20   g(rcx, *(const struct Tint *)(rsp + 8), \"x\");\n\
         \x20   return *(uint64_t*)(rsp + 0x18);\n\
         }";
    let shown = readable(text, &windows(&[8], &[8, 0x18]));
    for line in [
        "    home_8[0] = 0xff00ff00;\n",
        "    g(rcx, *(const struct Tint*)home_8, \"x\");\n",
        "    home_18 = 5;\n",
        "    return home_18;\n",
    ] {
        assert!(shown.contains(line), "{shown}");
    }
    // Its address is not made: the type may be one of more bytes.
    unchanged(text, &windows(&[], &[8, 0x18]));
}

/// A result that points to a structure starts the line with `struct`.
#[test]
fn a_function_that_returns_a_structure_has_its_slots() {
    let shown = readable(
        "struct Node *f(uint64_t rcx) {\n\
         \x20   *(uint64_t*)(rsp - 0x18) = rcx;\n\
         \x20   return g(rsp - 0x18);\n\
         }",
        &windows(&[-0x18], &[]),
    );
    assert!(shown.contains("return g(&frame.obj_18);"), "{shown}");
}

/// `if (first) scale = scale * scale;` for the seventh argument, a float the
/// function keeps in its own slot: the sixth, which it does not use, comes
/// before it.
#[test]
fn an_argument_the_function_writes_is_a_parameter() {
    let source = "float f(uint64_t rcx, uint64_t rdx, uint64_t r8, uint64_t r9, uint64_t stack_28) {\n\
         \x20   if (rcx != 0) {\n\
         \x20       *(float*)(rsp + 0x38) = *(float*)(rsp + 0x38) * *(float*)(rsp + 0x38);\n\
         \x20   }\n\
         \x20   return *(float*)(rsp + 0x38) + (float)stack_28;\n\
         }";
    let mut facts = windows(&[], &[0x38]);
    facts.entry_reads = BTreeSet::from([0x28, 0x38]);
    assert_eq!(
        readable(source, &facts),
        "float f(uint64_t rcx, uint64_t rdx, uint64_t r8, uint64_t r9, uint64_t stack_28, \
         uint64_t stack_30, float stack_38) {\n\
         \x20   if (rcx != 0) {\n\
         \x20       stack_38 *= stack_38;\n\
         \x20   }\n\
         \x20   return stack_38 + (float)stack_28;\n\
         }"
    );
    // The declaration does not say where the arguments before it are.
    for list in [
        "uint64_t rcx",
        "uint64_t rcx, uint64_t rdx, uint64_t r8, uint64_t r9, uint64_t stack_30",
    ] {
        let text = source.replace(
            "uint64_t rcx, uint64_t rdx, uint64_t r8, uint64_t r9, uint64_t stack_28",
            list,
        );
        unchanged(&text, &facts);
    }
    // Its address goes somewhere, or a tail call takes the slot.
    let mut other = facts.clone();
    other.addresses = BTreeSet::from([0x38]);
    unchanged(source, &other);
    let mut other = facts.clone();
    other.handed = BTreeSet::from([0x38]);
    unchanged(source, &other);
    // Never read before it is written: a local in a slot of the caller's.
    facts.entry_reads.remove(&0x38);
    assert!(!readable(source, &facts).contains("float stack_38)"));
}

/// `mov rax, rsp` of a prologue is a value of RAX nothing reads once the
/// function returns a byte: the stack has its names.
#[test]
fn a_prologue_that_copies_the_stack_pointer_keeps_no_address() {
    let source = "uint64_t f(uint64_t rcx) {\n\
         \x20   uint64_t v1 = rsp;\n\
         \x20   *(uint32_t*)(rsp + 0x10) = 1;\n\
         \x20   use(rcx);\n\
         \x20   return *(uint32_t*)(rsp + 0x10);\n\
         }";
    let text = readable(source, &windows(&[], &[0x10]));
    assert!(text.contains("    home_10 = 1;\n"), "{text}");
    assert!(!text.contains("rsp"), "{text}");
    // Read: it stays, and so do the addresses.
    let source = source.replace("use(rcx)", "use(v1)");
    unchanged(&source, &windows(&[], &[0x10]));
}

/// No identifier ends the names of `T::operator=`, `find<int>` or the
/// conversion `T::operator U *`: what they are handed is an address as any
/// other argument is. The types of their parameters are fixed, so a pointer
/// that C++ does not make one of them by itself stays a number.
/// `v1 < v2 > (…)` is no name.
#[test]
fn an_operator_or_a_template_is_handed_a_home_slot() {
    let source = |call: &str| {
        format!(
            "uint64_t f(uint64_t rcx) {{\n\
             \x20   *(uint32_t*)(rsp + 8) = 0;\n\
             \x20   {call};\n\
             \x20   return *(uint32_t*)(rsp + 8);\n\
             }}"
        )
    };
    let mut facts = windows(&[8], &[8]);
    let pointee = |spelled: &str, exact| Pointee {
        spelled: spelled.to_owned(),
        exact,
        constant: false,
        bytes: None,
    };
    for name in [
        "a::B::operator=",
        "operator<<",
        "operator!",
        "a::B<c::D>::operator c::D *",
        "find<int>",
        "a::find<b::C<int,4>,D const *>",
    ] {
        for (taken, handed) in [
            (Some(pointee("unsigned int", Some("uint32_t"))), "home_8"),
            (Some(pointee("void", None)), "home_8"),
            (Some(pointee("int", Some("int32_t"))), "(uint64_t)home_8"),
            (Some(pointee("struct Hit", None)), "(uint64_t)home_8"),
            (None, "(uint64_t)home_8"),
        ] {
            for at in 0..2 {
                let mut list = vec![Some(pointee("void", None)); 2];
                list[at] = taken.clone();
                facts.taken = BTreeMap::from([(name.to_owned(), list)]);
                let call = |slot: &str| match at {
                    0 => format!("{name}({slot}, rcx)"),
                    _ => format!("{name}(rcx, {slot})"),
                };
                let text = readable(&source(&call("rsp + 8")), &facts);
                assert!(text.contains(&format!("    {};\n", call(handed))), "{text}");
                assert!(!text.contains("*)(rsp"), "{text}");
            }
        }
        // The comma of `g<a,b>` may be read as one between arguments.
        facts.taken = BTreeMap::from([(name.to_owned(), vec![None, Some(pointee("void", None))])]);
        for (first, handed) in [("g(rcx, 1)", "home_8"), ("g<a,b>(rcx)", "(uint64_t)home_8")] {
            let text = readable(&source(&format!("{name}({first}, rsp + 8)")), &facts);
            assert!(
                text.contains(&format!("    {name}({first}, {handed});\n")),
                "{text}"
            );
        }
        // Without types, or with those of another name.
        for other in [None, Some(format!("z{name}")), Some(format!("z::{name}"))] {
            let list = vec![Some(pointee("void", None))];
            facts.taken = other.map(|other| (other, list)).into_iter().collect();
            let text = readable(&source(&format!("{name}(rsp + 8, rcx)")), &facts);
            assert!(
                text.contains(&format!("    {name}((uint64_t)home_8, rcx);\n")),
                "{text}"
            );
        }
    }
    for text in [
        "v1 = rcx < v2 > (x)",
        "v1 = v3 = (rcx <v2 > (x))",
        "v1 = operators<(x)",
        "v1 = v2 >> (x)",
    ] {
        let at = text.find('x').unwrap();
        let handed = crate::decompile::stack_objects::call_argument(text, at, at + 1);
        assert!(!handed, "{text}");
    }
}

/// `if (&value >= first && &value < last)`, then `&value - first` as a number
/// of elements: neither steps the address. How it lies to another address of
/// the stack is not what two variables say.
#[test]
fn a_home_slot_whose_address_is_compared_is_a_variable() {
    let source = |use_: &str| {
        format!(
            "uint64_t f(uint64_t rcx, uint64_t rdx) {{\n\
             \x20   *(uint64_t*)(rsp + 0x10) = rdx;\n\
             \x20   {use_}\n\
             \x20   return *(uint64_t*)(rsp + 0x10);\n\
             }}"
        )
    };
    // Slot 8 holds a register for the caller, so 0x10 is not its end.
    let mut facts = windows(&[0x10], &[0x10]);
    facts.saved = BTreeSet::from([8]);
    for use_ in [
        "if (rsp + 0x10 >= v1 || (v2 = *(uint64_t*)rcx) > rsp + 0x10) g(v1);",
        "if (v1 != 0 && rsp + 0x10 < v1) g(v1);",
        "v3 = (int64_t)(rsp + 0x10 - v1) >> 3;",
    ] {
        let text = readable(&source(use_), &facts);
        let named = use_.replace("rsp + 0x10", "(uint64_t)&home_10");
        assert!(text.contains(&format!("    {named}\n")), "{text}");
        assert!(text.contains("    home_10 = rdx;\n"), "{text}");
    }
    for use_ in [
        "if (rsp + 0x10 + v2 >= v1) g(v1);",
        "if (v1 >= rsp + 0x10 + v2) g(v1);",
        "if (rsp + 0x10 >= rsp + v1) g(v1);",
        "if (v1 != 0 && (rsp + v1) * 1 < rsp + 0x10) g(v1);",
        "v3 = rsp + 0x10 - v1;",
        "v3 = (int64_t)(rsp + 0x10 - v1 * 8) >> 3;",
        "v3 = (int64_t)(rsp + 0x10 - 8) >> 3;",
    ] {
        unchanged(&source(use_), &facts);
    }
}

/// `show(const color &)`: a reference is to an object, so the address is not
/// the end of the one below, whether that is used or not.
#[test]
fn a_home_slot_taken_by_reference_is_a_variable_of_its_own() {
    let source = "uint64_t f(uint64_t rcx) {\n\
         \x20   *(uint32_t*)(rsp + 0x20) = 7;\n\
         \x20   return show(*(const struct color *)(rsp + 0x20));\n\
         }";
    let facts = windows(&[0x20], &[0x20]);
    let text = readable(source, &facts);
    assert!(!text.contains("struct home_f"), "{text}");
    assert!(
        text.contains("return show(*(const struct color*)home_20);"),
        "{text}"
    );
    // By address in another call: it may be the end of what lies below.
    let both = source.replace("    return", "    down(rsp + 0x20);\n    return");
    let text = readable(&both, &facts);
    assert!(text.contains("struct home_f {"), "{text}");
    assert!(text.contains("down(home.home_20);"), "{text}");
}

/// `seen.digit[c - '0'] = 1` of a structure in the slot at 8 adds `c` to
/// `rsp - 0x28`: no constant says which slot an index is into.
#[test]
fn a_home_slot_beside_an_index_has_no_name_for_a_comparison_or_an_operator() {
    let source = |lines: &[&str]| {
        format!(
            "uint64_t f(uint64_t rcx, uint64_t rdx) {{\n    {}\n    \
             return *(uint64_t*)(rsp + 0x10);\n}}",
            lines.join("\n    ")
        )
    };
    let mut facts = windows(&[0x10], &[0x10]);
    facts.saved = BTreeSet::from([8]);
    let store = "*(uint64_t*)(rsp + 0x10) = rdx;";
    // Kept in a variable: the text does not show an index into the slot.
    let index = "uint8_t *v9 = (uint8_t *)(rsp - 0x28);";
    for use_ in [
        "if (rsp + 0x10 >= v1) g(v1);",
        "v3 = (int64_t)(rsp + 0x10 - v1) >> 3;",
        "find<int>(rsp + 0x10);",
        "a::B::operator=(rcx, rsp + 0x10);",
        "a::B::operator=(rcx, *(const struct color *)(rsp + 0x10));",
        "show(*(const struct color *)(rsp + 0x10));",
    ] {
        let alone = readable(&source(&[store, use_]), &facts);
        assert!(!alone.contains("*)(rsp"), "{alone}");
        let beside = readable(&source(&[store, index, use_, "v9[rdx] = 1;"]), &facts);
        if !use_.starts_with("show") {
            assert!(beside.contains("(rsp + 0x10) = rdx;"), "{beside}");
        }
    }
}
