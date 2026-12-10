//! The `--readable` guess for stack objects (`stack_objects`).

use super::guesses::{Candidate, Guesses, apply, apply_with};
use super::stack_objects::pointer_accesses;

fn readable(text: &str) -> (String, Guesses) {
    let mut shown: Vec<String> = text.lines().map(str::to_owned).collect();
    let guesses = apply(&mut shown, true, &Guesses::default());
    (shown.join("\n"), guesses)
}

#[test]
fn an_object_passed_by_address_is_one_structure_local() {
    let (text, guesses) = readable(
        "void f(uint64_t *rcx, uint64_t rdx) {\n\
         \x20   if (*rcx != 2) {\n\
         \x20       *(uint64_t*)(rsp - 0x20) = rdx;\n\
         \x20       *(uint64_t*)(rsp - 0x28) = (uint64_t)&g_1000;\n\
         \x20       *(uint8_t*)(rsp - 0x18) = 0;\n\
         \x20       g(rcx, rsp - 0x28) /* arguments inferred */;\n\
         \x20       h(rsp - 0x28);\n\
         \x20   }\n\
         }",
    );
    assert_eq!(
        text,
        "struct obj_28 {\n\
         \x20   uint64_t f_0;\n\
         \x20   uint64_t f_8;\n\
         \x20   uint8_t f_10;\n\
         };\n\
         // guesses: 1 marked /*~*/ (stack object 1)\n\
         void f(uint64_t *rcx, uint64_t rdx) {\n\
         \x20   struct obj_28 local_28 /*~*/; /*~ 0x11 bytes from rsp - 0x28 */\n\
         \x20   if (*rcx != 2) {\n\
         \x20       local_28.f_8 = rdx;\n\
         \x20       local_28.f_0 = (uint64_t)&g_1000;\n\
         \x20       local_28.f_10 = 0;\n\
         \x20       g(rcx, &local_28) /* arguments inferred */;\n\
         \x20       h(&local_28);\n\
         \x20   }\n\
         }"
    );
    assert_eq!(guesses.count(Candidate::StackObject), 1);
}

#[test]
fn what_a_callee_touches_sizes_the_object() {
    let mut shown: Vec<String> = "uint64_t f() {\n\
         \x20   *(uint32_t*)(rsp - 0x38) = 1;\n\
         \x20   g(rsp - 0x38);\n\
         \x20   return *(uint64_t*)(rsp - 0x18);\n\
         }"
    .lines()
    .map(str::to_owned)
    .collect();
    let callees = |name: &str, index: usize| (name == "g" && index == 0).then_some((0, 0x28));
    let guesses = apply_with(&mut shown, true, &Guesses::default(), Some(&callees));
    assert_eq!(guesses.count(Candidate::StackObject), 1);
    assert_eq!(
        shown.join("\n"),
        "struct obj_38 {\n\
         \x20   uint32_t f_0;\n\
         \x20   uint8_t pad_4[0x1c];\n\
         \x20   uint64_t f_20;\n\
         };\n\
         // guesses: 1 marked /*~*/ (stack object 1)\n\
         uint64_t f() {\n\
         \x20   struct obj_38 local_38 /*~*/; /*~ 0x28 bytes from rsp - 0x38 */\n\
         \x20   local_38.f_0 = 1;\n\
         \x20   g(&local_38);\n\
         \x20   return local_38.f_20;\n\
         }"
    );
}

#[test]
fn a_callee_reaching_below_its_pointer_joins_the_objects_it_spans() {
    // g is given &a[3] and writes p[-2], which lies in the bytes the
    // function uses above &a[0] (given to h): one object from the lower
    // address.
    let mut shown: Vec<String> = "uint64_t f(uint64_t rdi) {\n\
         \x20   *(uint64_t*)(rsp - 0x38) = rdi;\n\
         \x20   h(rsp - 0x38);\n\
         \x20   g(rsp - 0x20);\n\
         \x20   return *(uint64_t*)(rsp - 0x30) + *(uint64_t*)(rsp - 0x18);\n\
         }"
    .lines()
    .map(str::to_owned)
    .collect();
    let callees = |name: &str, _: usize| (name == "g").then_some((-0x10, 8));
    let guesses = apply_with(&mut shown, true, &Guesses::default(), Some(&callees));
    assert_eq!(guesses.count(Candidate::StackObject), 1);
    let text = shown.join("\n");
    assert!(text.contains("/*~ 0x28 bytes from rsp - 0x38 */"), "{text}");
    assert!(
        text.contains("    g((uint8_t*)&local_38 + 0x18);"),
        "{text}"
    );
    assert!(
        text.contains("    return local_38.f_8 + local_38.f_20;"),
        "{text}"
    );
}

#[test]
fn accesses_of_several_widths_at_once_stay_casts_of_the_object() {
    let (text, _) = readable(
        "uint64_t f() {\n\
         \x20   g(rsp - 0x28);\n\
         \x20   return *(uint64_t*)(rsp - 0x28) + *(uint32_t*)(rsp - 0x24);\n\
         }",
    );
    assert!(
        text.contains("struct obj_28 {\n    uint8_t pad_0[8];\n};"),
        "{text}"
    );
    assert!(
        text.contains("return *(uint64_t*)&local_28 + *(uint32_t*)((uint8_t*)&local_28 + 4);"),
        "{text}"
    );
}

#[test]
fn addresses_used_as_values_keep_their_value() {
    let (text, _) = readable(
        "uint64_t f(uint64_t rax) {\n\
         \x20   uint64_t v1 = rsp - 0x28;\n\
         \x20   *(uint64_t*)(rsp - 0x28) = 1;\n\
         \x20   *(uint64_t*)(rsp - 0x28 + rax * 8) = 0;\n\
         \x20   return *(uint64_t*)(rsp - 0x20) + v1;\n\
         }",
    );
    assert!(
        text.contains("uint64_t v1 = (uint64_t)&local_28;"),
        "{text}"
    );
    assert!(
        text.contains("*(uint64_t*)((uint64_t)&local_28 + rax * 8) = 0;"),
        "{text}"
    );
    assert!(text.contains("return local_28.f_8 + v1;"), "{text}");
}

#[test]
fn an_address_not_a_whole_operand_leaves_its_object_alone() {
    let source = "uint64_t f(uint64_t rax) {\n\
         \x20   g(rsp - 0x28);\n\
         \x20   return rax - rsp - 0x28;\n\
         }";
    let (text, guesses) = readable(source);
    assert_eq!(text, source);
    assert_eq!(guesses.total(), 0);
}

#[test]
fn only_the_functions_own_routine_is_rewritten() {
    let (text, _) = readable(
        "void f() {\n\
         \x20   Guard::Guard(rsp - 0x18);\n\
         \x20   Guard::~Guard(rsp - 0x18);\n\
         }\n\
         void landing_pad_19ca() {\n\
         \x20   Guard::~Guard(rsp - 0x18);\n\
         }",
    );
    assert!(text.contains("    Guard::Guard(&local_18);\n"), "{text}");
    assert!(
        text.contains("void landing_pad_19ca() {\n    Guard::~Guard(rsp - 0x18);\n}"),
        "{text}"
    );
}

#[test]
fn frame_bytes_only_accessed_keep_their_spelling() {
    let source = "uint64_t f(uint64_t rdi) {\n\
         \x20   *(uint64_t*)(rsp - 0x10) = rdi;\n\
         \x20   g();\n\
         \x20   return *(uint64_t*)(rsp - 0x10);\n\
         }";
    assert_eq!(readable(source).0, source);
}

#[test]
fn a_parameter_home_slot_far_above_the_object_is_not_part_of_it() {
    // -O0: `a[4]` is given to a callee, `a[3]` sits below it and the
    // parameter's home slot 0x18 bytes above.
    let (text, _) = readable(
        "uint64_t f(uint32_t rdi) {\n\
         \x20   *(uint32_t*)(rsp - 0xc) = rdi;\n\
         \x20   *(uint32_t*)(rsp - 0x2c) = *(uint32_t*)(rsp - 0xc);\n\
         \x20   *(uint32_t*)(rsp - 0x28) = 1;\n\
         \x20   g(rsp - 0x28);\n\
         \x20   return *(uint32_t*)(rsp - 0x2c) + *(uint32_t*)(rsp - 0x28);\n\
         }",
    );
    assert!(text.contains("/*~ 4 bytes from rsp - 0x28 */"), "{text}");
    assert!(
        text.contains("    *(uint32_t*)(rsp - 0xc) = rdi;"),
        "{text}"
    );
}

#[test]
fn a_callees_accesses_through_its_parameter_are_read_from_its_text() {
    let untyped = [
        "void g(uint64_t rdi, uint64_t rsi) {",
        "    *(uint32_t*)(rdi - 4) = 0;",
        "    *(uint64_t*)(rdi + 0x10) = *(uint64_t*)(rsi + 8);",
        "    *(uint8_t*)rdi = 2;",
        "}",
    ];
    assert_eq!(
        pointer_accesses(&untyped, "rdi"),
        vec![(-4, 4), (0x10, 8), (0, 1)]
    );
    assert_eq!(pointer_accesses(&untyped, "rsi"), vec![(8, 8)]);
    let typed = [
        "void g(uint32_t *rdi) {",
        "    rdi[3] = 0;",
        "    rdi[-1] = 0;",
        "    *rdi = *rdi - 4;",
        "}",
    ];
    assert_eq!(
        pointer_accesses(&typed, "rdi"),
        vec![(12, 4), (-4, 4), (0, 4), (0, 4)]
    );
}
