//! The `--readable` view (`guesses`).

use serde_json::json;

use super::guesses::{
    Candidate, Guesses, OTHER_RESULT, apply, apply_answer, declare_part, shown_arguments,
    shows_fewer,
};

fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::to_owned).collect()
}

fn readable(text: &str) -> (String, Guesses) {
    let mut shown = lines(text);
    let guesses = apply(&mut shown, true, &Guesses::default());
    (shown.join("\n"), guesses)
}

#[test]
fn equality_compares_without_nan_tests_read_as_operators() {
    let (text, guesses) = readable(
        "void f(float a, float b) {\n\
         \x20   if (islessgreater(a, b)) g();\n\
         \x20   if (!islessgreater(a * a + b, 0.0f) && h()) g();\n\
         \x20   v = (uint8_t)islessgreater(a, b);\n\
         \x20   w = islessgreater(*(float*)(p + 4), a) ? 1 : 2;\n\
         \x20   puts(\"islessgreater(a, b)\");\n\
         }",
    );
    assert_eq!(
        text,
        "// guesses: 4 marked /*~*/ (compare without NaNs 4)\n\
         void f(float a, float b) {\n\
         \x20   if (a != b /*~*/) g();\n\
         \x20   if (a * a + b == 0.0f /*~*/ && h()) g();\n\
         \x20   v = (uint8_t)(a != b) /*~*/;\n\
         \x20   w = *(float*)(p + 4) != a /*~*/ ? 1 : 2;\n\
         \x20   puts(\"islessgreater(a, b)\");\n\
         }"
    );
    assert_eq!(guesses.count(Candidate::NoNanCompare), 4);
}

#[test]
fn compares_whose_operands_are_tested_for_nans_stay() {
    let text = "void f(float a, float b) {\n\
                \x20   if (islessgreater(a, b) || isunordered(b, a)) g();\n\
                \x20   if (islessgreater(a & 1, b)) g();\n\
                }";
    let (shown, guesses) = readable(text);
    assert_eq!(
        shown,
        "// guesses: 1 marked /*~*/ (compare without NaNs 1)\n\
         void f(float a, float b) {\n\
         \x20   if (islessgreater(a, b) || isunordered(b, a)) g();\n\
         \x20   if ((a & 1) != b /*~*/) g();\n\
         }"
    );
    assert_eq!(guesses.total(), 1);
}

#[test]
fn a_function_returning_nothing_on_a_path_is_likely_void() {
    let (text, guesses) = readable(
        "// assumes: something unusual\n\
         uint64_t sub_1000(uint64_t *rdi) {\n\
         \x20   if (*rdi == 0) return;\n\
         \x20   uint64_t v1 = sub_2000(rdi);\n\
         \x20   if (v1 != 0) return v1;\n\
         \x20   if (rdi[1] != 0) return (v1 & 0xffffffffffffff00) | 1;\n\
         \x20   if (rdi[2] != 0) return *(uint64_t*)(rdi + 1 /* 8 bytes */);\n\
         \x20   return (**(uint64_t*)(*rdi + 8))(rdi); /* tail call */\n\
         }\n\
         void landing_pad_1100() {\n\
         \x20   return;\n\
         }",
    );
    assert_eq!(
        text,
        "// assumes: something unusual\n\
         // guesses: 1 marked /*~*/ (likely void 1)\n\
         void /*~*/ sub_1000(uint64_t *rdi) {\n\
         \x20   if (*rdi == 0) return;\n\
         \x20   uint64_t v1 = sub_2000(rdi);\n\
         \x20   if (v1 != 0) return /*~ v1 */;\n\
         \x20   if (rdi[1] != 0) return /*~ (v1 & 0xffffffffffffff00) | 1 */;\n\
         \x20   if (rdi[2] != 0) return *(uint64_t*)(rdi + 1 /* 8 bytes */);\n\
         \x20   return (**(uint64_t*)(*rdi + 8))(rdi); /* tail call */\n\
         }\n\
         void landing_pad_1100() {\n\
         \x20   return;\n\
         }"
    );
    assert_eq!(guesses.count(Candidate::LikelyVoid), 1);
}

#[test]
fn constants_values_everywhere_and_other_types_are_not_likely_void() {
    for text in [
        "uint64_t f() {\n    if (g()) return;\n    return 0;\n}",
        "uint64_t f() {\n    if (g()) return;\n    return (uint64_t)-1;\n}",
        "uint64_t f() {\n    if (g()) return v1;\n    return v2;\n}",
        "uint32_t f() {\n    if (g()) return;\n    return v2;\n}",
        "uint64_t f() {\n    puts(\"return;\");\n    return v2; // return;\n}",
    ] {
        let (shown, guesses) = readable(text);
        assert_eq!(shown, text);
        assert_eq!(guesses.total(), 0);
    }
}

#[test]
fn guesses_of_other_layers_are_counted_and_pages_get_none() {
    let mut answer = json!({
        "offset": 0,
        "next_offset": null,
        "pseudocode": "void f(struct Class_A *rdi /*~*/) {\n    if (islessgreater(a, b)) g();\n}\n",
        "classes": {"readable": {"parameter_class": 1}},
    });
    apply_answer(&mut answer);
    assert_eq!(
        answer["pseudocode"],
        "// guesses: 2 marked /*~*/ (compare without NaNs 1, parameter class 1)\n\
         void f(struct Class_A *rdi /*~*/) {\n    if (a != b /*~*/) g();\n}\n"
    );
    assert_eq!(answer["readable"]["guesses"], 2);
    assert_eq!(answer["readable"]["candidates"]["no_nan_compare"], 1);
    let page = "uint64_t f() {\n    if (islessgreater(a, b)) return;\n";
    let mut answer = json!({"offset": 0, "next_offset": 2, "pseudocode": page});
    apply_answer(&mut answer);
    assert_eq!(answer["pseudocode"], page);
    assert_eq!(answer["readable"]["guesses"], 0);
    assert!(answer["readable"]["page"].is_string());
}

#[test]
fn counted_loops_read_as_for_loops() {
    let (text, guesses) = readable(
        "void f(uint32_t *rdi) {\n\
         \x20   uint64_t v1;\n\
         \x20   uint8_t v2;\n\
         \x20   v1 = 0;\n\
         \x20   while (true) {\n\
         \x20       rdi[v1] = 0;\n\
         \x20       v2 = 3;\n\
         \x20       while (true) {\n\
         \x20           g(v1, v2);\n\
         \x20           if (v2 == 9) break;\n\
         \x20           v2 = v2 + 1;\n\
         \x20       }\n\
         \x20       if (v1 == 0x2c) break;\n\
         \x20       v1 = v1 + 1;\n\
         \x20   }\n\
         }",
    );
    assert_eq!(
        text,
        "// guesses: 2 marked /*~*/ (counted loop 2)\n\
         void f(uint32_t *rdi) {\n\
         \x20   uint64_t v1;\n\
         \x20   uint8_t v2;\n\
         \x20   for (v1 = 0; v1 < 0x2d /*~*/; v1++) {\n\
         \x20       rdi[v1] = 0;\n\
         \x20       for (v2 = 3; v2 < 10 /*~*/; v2++) {\n\
         \x20           g(v1, v2);\n\
         \x20       }\n\
         \x20   }\n\
         }"
    );
    assert_eq!(guesses.count(Candidate::CountedLoop), 2);
    // An initialiser that declares the counter moves into the `for`.
    let (text, _) = readable(
        "void f(void) {\n\
         \x20   int32_t v1 = 1;\n\
         \x20   while (true) {\n\
         \x20       g(v1);\n\
         \x20       if (v1 == 7) break;\n\
         \x20       v1 = v1 + 1;\n\
         \x20   }\n\
         }",
    );
    assert_eq!(
        text,
        "// guesses: 1 marked /*~*/ (counted loop 1)\n\
         void f(void) {\n\
         \x20   for (int32_t v1 = 1; v1 < 8 /*~*/; v1++) {\n\
         \x20       g(v1);\n\
         \x20   }\n\
         }"
    );
}

#[test]
fn loops_whose_counter_escapes_stay() {
    for body in [
        // Read after the loop: it would see C + 1.
        "    uint64_t v1;\n    v1 = 0;\n    while (true) {\n        g(v1);\n        if (v1 == 9) break;\n        v1 = v1 + 1;\n    }\n    return v1;\n",
        // Written in the body.
        "    uint64_t v1;\n    v1 = 0;\n    while (true) {\n        v1 = g(v1);\n        if (v1 == 9) break;\n        v1 = v1 + 1;\n    }\n",
        // Its address taken.
        "    uint64_t v1;\n    v1 = 0;\n    while (true) {\n        g(&v1);\n        if (v1 == 9) break;\n        v1 = v1 + 1;\n    }\n",
        // A continue skips the step here, not in a for.
        "    uint64_t v1;\n    v1 = 0;\n    while (true) {\n        if (g(v1)) continue;\n        if (v1 == 9) break;\n        v1 = v1 + 1;\n    }\n",
        // A label: a way into the body.
        "    uint64_t v1;\n    v1 = 0;\n    goto label_1;\n    while (true) {\n    label_1:\n        g(v1);\n        if (v1 == 9) break;\n        v1 = v1 + 1;\n    }\n",
        // C + 1 does not fit the type.
        "    uint8_t v1;\n    v1 = 0;\n    while (true) {\n        g(v1);\n        if (v1 == 0xff) break;\n        v1 = v1 + 1;\n    }\n",
        // Starts above the last value.
        "    uint64_t v1;\n    v1 = 10;\n    while (true) {\n        g(v1);\n        if (v1 == 9) break;\n        v1 = v1 + 1;\n    }\n",
        // Declared by its initialiser, read after the loop.
        "    uint64_t v1 = 0;\n    while (true) {\n        g(v1);\n        if (v1 == 9) break;\n        v1 = v1 + 1;\n    }\n    g(v1);\n",
        // A parameter: its declaration is the function's.
        "    rdi = 0;\n    while (true) {\n        g(rdi);\n        if (rdi == 9) break;\n        rdi = rdi + 1;\n    }\n",
    ] {
        let text = format!("void f(uint64_t rdi) {{\n{body}}}");
        let (shown, guesses) = readable(&text);
        let short = text
            .replace("v1 = v1 + 1;", "v1++;")
            .replace("rdi = rdi + 1;", "rdi++;");
        assert_eq!(shown, short);
        assert_eq!(guesses.total(), 0);
    }
}

#[test]
fn conversions_to_int_given_to_calls_read_as_int_arguments() {
    let (text, guesses) = readable(
        "void f(float a, uint64_t rdi) {\n\
         \x20   g(1, (uint64_t)(uint32_t)(int32_t)a);\n\
         \x20   (*rdi)((uint32_t)(int32_t)(a * 2.0f), (uint64_t)(uint32_t)(int32_t)*(float*)(rdi + 8));\n\
         \x20   h((uint64_t)(uint32_t)(int32_t)k((uint32_t)(int32_t)a));\n\
         \x20   v = (uint64_t)(uint32_t)(int32_t)a;\n\
         \x20   g((uint64_t)(uint32_t)(int32_t)a + 1, (float)(int32_t)(uint32_t)(int32_t)a);\n\
         \x20   g((float)((uint32_t)(int32_t)a));\n\
         \x20   puts(\"g((uint32_t)(int32_t)a)\");\n\
         }",
    );
    assert_eq!(
        text,
        "// guesses: 5 marked /*~*/ (int argument 5)\n\
         void f(float a, uint64_t rdi) {\n\
         \x20   g(1, (int32_t)a /*~*/);\n\
         \x20   (*rdi)((int32_t)(a * 2.0f) /*~*/, (int32_t)*(float*)(rdi + 8) /*~*/);\n\
         \x20   h((int32_t)k((int32_t)a /*~*/) /*~*/);\n\
         \x20   v = (uint64_t)(uint32_t)(int32_t)a;\n\
         \x20   g((uint64_t)(uint32_t)(int32_t)a + 1, (float)(int32_t)(uint32_t)(int32_t)a);\n\
         \x20   g((float)((uint32_t)(int32_t)a));\n\
         \x20   puts(\"g((uint32_t)(int32_t)a)\");\n\
         }"
    );
    assert_eq!(guesses.count(Candidate::IntArgument), 5);
}

#[test]
fn callees_resembling_one_library_function_are_named_as_guesses() {
    let (text, guesses) = readable(
        "// assumes: a call shown with `(?)` may take arguments; callees whose code resembles \
         library code without an exact match (not named): sub_10 ~ lsx_alloc (set lib, \
         prototype: 1 parameter), sub_20 ~ one of twin_a, twin_b (set lib), sub_30 ~ used (set \
         lib, prototype: 1 parameter), sub_40 ~ possibly lsx_free (set lib), sub_50 ~ \
         lsx_plain (set lib)\n\
         uint64_t f(void) {\n\
         \x20   uint64_t used = sub_10(4) + sub_100(1);\n\
         \x20   puts(\"sub_10\");\n\
         \x20   sub_40(used);\n\
         \x20   sub_50(used);\n\
         \x20   return sub_20(used) + sub_30(2) + (uint64_t)&sub_10;\n\
         }",
    );
    assert_eq!(guesses.count(Candidate::LibraryName), 1);
    // A weaker match (`possibly`) and one with no declared prototype are
    // candidates only: they keep their address names.
    assert_eq!(
        text.lines().skip(1).collect::<Vec<_>>(),
        [
            "// guesses: 1 marked /*~*/ (library name 1)",
            "uint64_t f(void) {",
            "    uint64_t used = lsx_alloc/*~*/(4) + sub_100(1);",
            "    puts(\"sub_10\");",
            "    sub_40(used);",
            "    sub_50(used);",
            "    return sub_20(used) + sub_30(2) + (uint64_t)&lsx_alloc/*~*/;",
            "}",
        ]
    );
    // A page of a longer function makes no guesses.
    let mut page = lines(
        "// assumes: callee whose code resembles library code without an exact match (not \
         named): sub_10 ~ lsx_alloc (set lib, prototype: 1 parameter)\nvoid f(void) {\n    \
         sub_10();\n}",
    );
    assert_eq!(apply(&mut page, false, &Guesses::default()).total(), 0);
}

#[test]
fn a_named_callee_s_calls_show_at_most_its_prototype_s_arguments() {
    let (text, guesses) = readable(
        "// assumes: callees whose code resembles library code without an exact match (not \
         named): sub_10 ~ lsx_fill (set lib, prototype: 3 parameters), sub_20 ~ lsx_print (set \
         lib, prototype: 1 parameter and more), sub_30 ~ lsx_copy (set lib, prototype: 2 \
         parameters)\n\
         void f(uint64_t *rcx, uint64_t r9) {\n\
         \x20   sub_10(rcx, 0, 0x100, r9);\n\
         \x20   sub_10(rcx, 0, sub_40(r9));\n\
         \x20   sub_20(\"%d\", 1, r9);\n\
         \x20   sub_30(rcx);\n\
         \x20   sub_30(rcx, r9, sub_40(1));\n\
         }",
    );
    assert_eq!(guesses.count(Candidate::LibraryName), 3);
    assert_eq!(
        text.lines().skip(2).collect::<Vec<_>>(),
        [
            "void f(uint64_t *rcx, uint64_t r9) {",
            // An argument past the declared three moves into a comment.
            "    lsx_fill/*~*/(rcx, 0, 0x100 /*~ r9 */);",
            "    lsx_fill/*~*/(rcx, 0, sub_40(r9));",
            // A variadic prototype trims nothing.
            "    lsx_print/*~*/(\"%d\", 1, r9);",
            // Fewer arguments than declared stay as shown; one with a call
            // cannot move into a comment, so the call stays whole.
            "    lsx_copy/*~*/(rcx);",
            "    lsx_copy/*~*/(rcx, r9, sub_40(1));",
            "}",
        ]
    );
}

#[test]
fn a_named_callee_s_call_keeps_a_floating_point_argument_past_its_count() {
    // System V lists XMM arguments after the integer ones: with a spurious
    // integer argument shown, the real double would fall past the count.
    let (text, guesses) = readable(
        "// assumes: callees whose code resembles library code without an exact match (not \
         named): sub_10 ~ lsx_scale (set lib, prototype: 2 parameters)\n\
         void f(uint64_t *rdi, uint64_t rsi, uint64_t rdx) {\n\
         \x20   sub_10(rdi, rsi, /*double*/ g_8);\n\
         \x20   sub_10(rdi, rsi, /*xmm1*/ rdx);\n\
         \x20   sub_10(rdi, rsi, rdx);\n\
         }",
    );
    assert_eq!(guesses.count(Candidate::LibraryName), 1);
    assert_eq!(
        text.lines().skip(2).collect::<Vec<_>>(),
        [
            "void f(uint64_t *rdi, uint64_t rsi, uint64_t rdx) {",
            "    lsx_scale/*~*/(rdi, rsi, /*double*/ g_8);",
            "    lsx_scale/*~*/(rdi, rsi, /*xmm1*/ rdx);",
            "    lsx_scale/*~*/(rdi, rsi /*~ rdx */);",
            "}",
        ]
    );
}

#[test]
fn an_inferred_void_return_comments_out_its_value_without_the_notes() {
    // The value's address note cannot stand inside the guess's comment:
    // it is left out. Before, the value stayed, returned from a `void`
    // function.
    let (shown, guesses) = readable(
        "// return type: inferred void (no caller reads RAX, RDX or XMM0)\n\
         /*?*/ uint64_t f(uint64_t rdi) {\n\
         \x20   *(uint64_t*)&g /* 0x5328 */ = 0;\n\
         \x20   return /*?*/ (uint64_t)&g /* 0x5328 */;\n\
         }",
    );
    assert_eq!(
        shown,
        "// return type: inferred void (no caller reads RAX, RDX or XMM0)\n\
         // guesses: 1 marked /*~*/ (inferred return type 1)\n\
         void /*~*/ f(uint64_t rdi) {\n\
         \x20   *(uint64_t*)&g /* 0x5328 */ = 0;\n\
         \x20   return /*~ (uint64_t)&g */;\n\
         }"
    );
    assert_eq!(guesses.count(Candidate::InferredReturn), 1);
}

#[test]
fn an_inferred_return_type_keeps_the_whole_name() {
    // The type goes, the name stays: also one with spaces of its own.
    for (old, name) in [
        ("uint64_t ", "f"),
        ("uint64_t ", "Pool<Node<char,Less<char> > >::get"),
        ("uint64_t ", "Pool<Node<char,Less<char> >,void *>::get"),
        ("uint64_t ", "`anonymous namespace'::get"),
        ("uint64_t ", "Grid::operator unsigned int"),
        ("uint64_t ", "Grid::operator char const *"),
        ("struct Pool<Node<char,void *> > *", "Grid::get"),
        ("long ", "f"),
        ("long ", "Pool<Node<int> >::operator bool"),
        ("unsigned long long ", "Grid::operator long"),
        ("const char *", "Grid::get"),
        ("bool ", "Grid::get"),
        ("/*double*/ uint64_t ", "Pool<Map<int,int> >::get"),
    ] {
        for (said, new) in [
            ("void (no caller reads RAX, RDX or XMM0)", "void"),
            ("integer (RAX, or XMM0; 2 call sites read RAX)", "uint64_t"),
        ] {
            let (shown, guesses) = readable(&format!(
                "// return type: inferred {said}\n\
                 /*?*/ {old}{name}(uint64_t rdi) {{\n\
                 \x20   g_1 = rdi;\n\
                 \x20   return /*?*/ 0;\n\
                 }}"
            ));
            let header = format!("\n{new} /*~*/ {name}(uint64_t rdi) {{\n");
            assert!(shown.contains(&header), "{header}\n{shown}");
            assert_eq!(guesses.count(Candidate::InferredReturn), 1);
        }
    }
}

/// The callers read XMM0, which the text shows as a `float`: `movss` leaves
/// no double.
#[test]
fn an_inferred_result_in_xmm0_keeps_the_float_the_text_shows() {
    let (shown, guesses) = readable(
        "// return type: inferred float (XMM0 may hold a double result; 2 call sites read XMM0)\n\
         /*?*/ float f(float *rdi) {\n\
         \x20   return /*?*/ rdi[1];\n\
         }",
    );
    assert!(shown.contains("\nfloat /*~*/ f(float *rdi) {\n"), "{shown}");
    assert!(shown.contains("    return rdi[1];\n"), "{shown}");
    assert_eq!(guesses.count(Candidate::InferredReturn), 1);
}

#[test]
fn an_inferred_void_return_of_a_call_becomes_a_statement() {
    // C returns no call's value from a `void` function, and the call must
    // stay.
    let (shown, guesses) = readable(
        "// return type: inferred void (no caller reads RAX, RDX or XMM0)\n\
         /*?*/ uint64_t f() {\n\
         \x20   if (g_1 != 0) return /*?*/ 0;\n\
         \x20   return /*?*/ sub_7000(3);\n\
         }",
    );
    assert_eq!(
        shown,
        "// return type: inferred void (no caller reads RAX, RDX or XMM0)\n\
         // guesses: 1 marked /*~*/ (inferred return type 1)\n\
         void /*~*/ f() {\n\
         \x20   if (g_1 != 0) return /*~ 0 */;\n\
         \x20   sub_7000(3);\n\
         }"
    );
    assert_eq!(guesses.count(Candidate::InferredReturn), 1);
}

#[test]
fn a_return_register_left_over_from_other_work_is_likely_void() {
    let text = |line: &str| {
        format!(
            "// return type: unknown ({line})\n\
             /*?*/ uint64_t f(uint64_t rcx) {{\n\
             \x20   uint64_t v1 = sub_7000(3);\n\
             \x20   *(uint32_t*)rcx = 1;\n\
             \x20   return /*?*/ v1;\n\
             }}"
        )
    };
    let (shown, guesses) = readable(&text("RAX, or void; RAX looks left over from other work"));
    assert!(
        shown.ends_with(
            "void /*~*/ f(uint64_t rcx) {\n\
             \x20   sub_7000(3);\n\
             \x20   *(uint32_t*)rcx = 1;\n\
             }"
        ),
        "{shown}"
    );
    assert_eq!(guesses.count(Candidate::LikelyVoid), 1);
    // Without that evidence nothing is guessed.
    let plain = text("RAX, or void");
    assert_eq!(readable(&plain).0, plain);
}

/// Every exit hands on what a call left, `/*?*/ auto`, and one of the calls
/// goes through a pointer.
#[test]
fn a_left_over_result_of_calls_alone_is_likely_void() {
    let text = |line: &str| {
        format!(
            "// return type: unknown (RAX or XMM0 from sub_7000(){line})\n\
             /*?*/ auto f(uint64_t *rcx) {{\n\
             \x20   if (rcx[1] == 0) return sub_7000(rcx); /* tail call */\n\
             \x20   return ((**(uint64_t*)(*rcx + 8))(rcx, 1)); /* tail call */\n\
             }}"
        )
    };
    let (shown, guesses) = readable(&text("; RAX looks left over from other work"));
    assert!(
        shown.ends_with(
            "void /*~*/ f(uint64_t *rcx) {\n\
             \x20   if (rcx[1] == 0) {\n\
             \x20       sub_7000(rcx); /* tail call */\n\
             \x20       return;\n\
             \x20   }\n\
             \x20   (**(uint64_t*)(*rcx + 8))(rcx, 1); /* tail call */\n\
             }"
        ),
        "{shown}"
    );
    assert_eq!(guesses.count(Candidate::LikelyVoid), 1);
    let plain = text("");
    assert_eq!(readable(&plain).0, plain);
}

#[test]
fn an_inferred_double_return_declares_a_double() {
    // The header notes the bits of a double before its register type: the
    // guess applies all the same, and returns the double, not its bits.
    // Before, the declaration was not found and nothing changed.
    let (shown, guesses) = readable(
        "// return type: inferred double (XMM0 may hold a double result; 2 call sites read XMM0)\n\
         /*?*/ /*double*/ uint64_t hd(uint64_t *rdi) {\n\
         \x20   double v1 = 1.0 + *(double*)rdi;\n\
         \x20   *(double*)rdi = v1;\n\
         \x20   return /*?*/ /*double*/ __double_bits(v1);\n\
         }",
    );
    assert_eq!(
        shown,
        "// return type: inferred double (XMM0 may hold a double result; 2 call sites read XMM0)\n\
         // guesses: 1 marked /*~*/ (inferred return type 1)\n\
         double /*~*/ hd(uint64_t *rdi) {\n\
         \x20   double v1 = 1.0 + *(double*)rdi;\n\
         \x20   *(double*)rdi = v1;\n\
         \x20   return v1;\n\
         }"
    );
    assert_eq!(guesses.count(Candidate::InferredReturn), 1);
}

#[test]
fn a_declaration_claiming_no_type_is_likely_void_too() {
    // The code leaves the type open (`/*?*/`): a path returning nothing
    // makes the same guess, and the value's mark does not nest in the
    // guess's comment. Before, the declaration was not guessed.
    let (shown, guesses) = readable(
        "// return type: unknown (RAX, or its first double argument unchanged)\n\
         /*?*/ uint64_t f(uint64_t *rdi) {\n\
         \x20   if (*rdi == 0) return;\n\
         \x20   return /*?*/ rdi[1];\n\
         }",
    );
    assert_eq!(
        shown,
        "// return type: unknown (RAX, or its first double argument unchanged)\n\
         // guesses: 1 marked /*~*/ (likely void 1)\n\
         void /*~*/ f(uint64_t *rdi) {\n\
         \x20   if (*rdi == 0) return;\n\
         \x20   (void)rdi[1];\n\
         }"
    );
    assert_eq!(guesses.count(Candidate::LikelyVoid), 1);
    // A constant returned on another path is still no void guess.
    let text = "/*?*/ uint64_t f(uint64_t *rdi) {\n\
                \x20   if (*rdi == 0) return;\n\
                \x20   return /*?*/ 0;\n\
                }";
    let (shown, guesses) = readable(text);
    assert_eq!(shown, text);
    assert_eq!(guesses.total(), 0);
}

#[test]
fn a_function_writing_only_the_result_s_low_byte_returns_a_byte() {
    // Every return writes AL alone (`mov al, 1`), returns a small
    // constant, or returns a value the code reads as its low byte.
    let (shown, guesses) = readable(
        "// return type: unknown (RAX as code another function may start at leaves it)\n\
         /*?*/ uint64_t f(uint64_t *rcx) {\n\
         \x20   uint64_t v1 = sub_2000(rcx);\n\
         \x20   if ((uint8_t)v1 == 0) return /*?*/ v1;\n\
         \x20   if (rcx[1] != 0) return /*?*/ (v1 & 0xffffffffffffff00) | 1;\n\
         \x20   if (rcx[2] != 0) return 0;\n\
         \x20   return /*?*/ ((uint64_t)rcx[3] /* 0x18 bytes */ & 0xffffffffffffff00) | (rcx[4] != 0);\n\
         }",
    );
    assert_eq!(
        shown,
        "// return type: unknown (RAX as code another function may start at leaves it)\n\
         // guesses: 1 marked /*~*/ (byte result 1)\n\
         uint8_t /*~*/ f(uint64_t *rcx) {\n\
         \x20   uint8_t v1 = sub_2000(rcx);\n\
         \x20   if (v1 == 0) return v1;\n\
         \x20   if (rcx[1] != 0) return 1;\n\
         \x20   if (rcx[2] != 0) return 0;\n\
         \x20   return ((uint64_t)rcx[3] /* 0x18 bytes */ & 0xffffffffffffff00) | (rcx[4] != 0);\n\
         }"
    );
    assert_eq!(guesses.count(Candidate::ByteResult), 1);
}

/// The body `text` shows, without its header and what precedes it.
fn body_shown(text: &str) -> (Vec<String>, Guesses) {
    let (shown, guesses) = readable(text);
    let lines: Vec<String> = shown.lines().map(str::to_owned).collect();
    let at = lines.iter().position(|line| line.ends_with('{')).unwrap();
    (lines[at + 1..lines.len() - 1].to_vec(), guesses)
}

/// `(void)*status; return 1;` leaves the value read in the register whose
/// low byte then holds the result: the read is an effect of the function, and
/// no other line makes it.
#[test]
fn a_byte_result_keeps_what_the_bits_above_it_read() {
    for upper in [
        "*rdi",
        "(uint64_t)*(uint32_t*)rdi",
        "rdi[2]",
        "((struct S *)rdi)->field_8",
        "g_5000",
        "g_5000[1]",
        // An object of the program, called like the printer's variables.
        "(uint64_t)armed",
        "rdi / rsi",
    ] {
        let line = format!("    return (({upper}) & 0xffffffffffffff00) | 1;");
        let (body, guesses) = body_shown(&format!(
            "uint64_t f(uint64_t *rdi, uint64_t rsi) {{\n{line}\n}}"
        ));
        assert_eq!(body, [line]);
        assert_eq!(guesses.count(Candidate::ByteResult), 1);
    }
    // What a register holds reads nothing, nor does an address.
    for upper in ["rsi", "(uint64_t)rdi + 8", "(uint64_t)&g_5000"] {
        let (body, _) = body_shown(&format!(
            "uint64_t f(uint64_t *rdi, uint64_t rsi) {{\n    \
             return (({upper}) & 0xffffffffffffff00) | 1;\n}}"
        ));
        assert_eq!(body, ["    return 1;"], "{upper}");
    }
    let (body, _) = body_shown(
        "uint64_t f() {\n    extern uint32_t v8;\n    \
         return (v8 & 0xffffffffffffff00) | 1;\n}",
    );
    assert!(body[1].contains("v8 & 0xffffffffffffff00"), "{body:?}");
}

/// A comment reads nothing: the value a function without a result leaves in
/// RAX is read by a statement of its own.
#[test]
fn a_function_guessed_void_still_makes_the_read_it_returned() {
    let header = "// return type: inferred void (no caller reads RAX, RDX or XMM0)\n\
                  /*?*/ uint64_t f(uint64_t *rdi, uint64_t rsi) {\n";
    for (value, statement) in [
        ("*rdi", "(void)*rdi;"),
        ("rdi[1]", "(void)rdi[1];"),
        ("(uint64_t)*(uint32_t*)rdi", "(void)*(uint32_t*)rdi;"),
        ("rdi[1] + 1", "(void)(rdi[1] + 1);"),
        ("rdi[1] /* 8 bytes */", "(void)rdi[1];"),
        ("g_5000", "(void)g_5000;"),
    ] {
        let (body, guesses) = body_shown(&format!(
            "{header}    *rdi = 1;\n    return /*?*/ {value};\n}}"
        ));
        assert_eq!(
            body,
            ["    *rdi = 1;".to_owned(), format!("    {statement}")]
        );
        assert_eq!(guesses.count(Candidate::InferredReturn), 1);
        // On a path of its own.
        let (body, _) = body_shown(&format!(
            "{header}    if (rsi != 0) return /*?*/ {value};\n    sub_1000();\n    return;\n}}"
        ));
        let text = body.join("\n");
        assert!(text.contains(&format!("    {statement}\n")), "{text}");
        assert!(text.contains("sub_1000();"), "{text}");
        // The guess a path returning nothing makes.
        let (body, guesses) = body_shown(&format!(
            "/*?*/ uint64_t f(uint64_t *rdi, uint64_t rsi) {{\n\
             \x20   if (rsi == 0) return;\n    return /*?*/ {value};\n}}"
        ));
        assert_eq!(guesses.count(Candidate::LikelyVoid), 1);
        let text = body.join("\n");
        let kept = text.contains(&format!("    {statement}"))
            // A value with a note in it stays as it is.
            || text.contains(&format!("    return /*?*/ {value};"));
        assert!(kept, "{text}");
    }
}

/// `mov al, [rdi]` keeps the bits of RAX above the byte, which no parameter
/// holds and the text does not declare: only the byte is read.
#[test]
fn a_statement_that_keeps_a_read_names_no_register_the_text_does_not_declare() {
    for (value, shown) in [
        (
            "(rax & 0xffffffffffffff00) | *(uint8_t*)rdi",
            "(void)*(uint8_t*)rdi;",
        ),
        (
            "(rax & 0xffffffffffff0000) | rdi->field_2",
            "(void)rdi->field_2;",
        ),
        (
            "(rax & 0xffffffffffffff00) | (*rdi != 0)",
            "(void)(*rdi != 0);",
        ),
        (
            "((uint32_t)rax + *rdi) + rdi[1]",
            "(void)*rdi; (void)rdi[1];",
        ),
        (
            "(unknown_rax_1010 & 0xffffffffffffff00) | rdi[rsi]",
            "(void)rdi[rsi];",
        ),
        // The register the function was given is declared.
        (
            "(rsi & 0xffffffffffffff00) | *rdi",
            "(void)((rsi & 0xffffffffffffff00) | *rdi);",
        ),
    ] {
        let header = "// return type: inferred void (no caller reads RAX, RDX or XMM0)\n\
                      /*?*/ uint64_t f(uint64_t *rdi, uint64_t rsi) {\n";
        let (body, _) = body_shown(&format!(
            "{header}    *rdi = 1;\n    return /*?*/ {value};\n}}"
        ));
        assert_eq!(body, ["    *rdi = 1;".to_owned(), format!("    {shown}")]);
        let (body, _) = body_shown(&format!(
            "/*?*/ uint64_t f(uint64_t *rdi, uint64_t rsi) {{\n\
             \x20   if (rsi == 0) return;\n    return /*?*/ {value};\n}}"
        ));
        assert!(body.contains(&format!("    {shown}")), "{body:?}");
    }
    // Where the read itself needs the register, or stands behind a test of
    // it, nothing is left to print: the value stays in the comment.
    for value in [
        "*(uint8_t*)rax",
        "rdi[rax]",
        "rdi[2] + rdi[rax]",
        "rax != 0 && *rdi != 0",
        "*rdi / rax",
    ] {
        for text in [
            format!(
                "// return type: inferred void (no caller reads RAX, RDX or XMM0)\n\
                 /*?*/ uint64_t f(uint64_t *rdi, uint64_t rsi) {{\n    *rdi = 1;\n    \
                 return /*?*/ {value};\n}}"
            ),
            format!(
                "/*?*/ uint64_t f(uint64_t *rdi, uint64_t rsi) {{\n    \
                 if (rsi == 0) return;\n    return /*?*/ {value};\n}}"
            ),
        ] {
            let (body, _) = body_shown(&text);
            let last = format!("    return /*~ {value} */;");
            assert_eq!(body.last(), Some(&last), "{body:?}");
        }
    }
    // The bits above a byte result.
    let (body, _) = body_shown(
        "uint64_t f(uint64_t *rdi) {\n    \
         return ((rax + *rdi) & 0xffffffffffffff00) | 1;\n}",
    );
    assert_eq!(body, ["    return 1;"]);
}

/// Nor does an argument its callee does not take.
#[test]
fn an_argument_kept_for_its_read_names_no_register_the_text_does_not_declare() {
    let (body, _) = body_shown(&format!(
        "// assumes: microsoft_x64 at 4 calls with inferred arguments; {}: sub_10 r8 r9\n\
         void f(uint64_t *rcx, uint64_t rdx) {{\n\
         \x20   sub_10(rcx, 2, (unknown_r8_10 & 0xffffffffffffff00) | *(uint8_t*)rcx);\n\
         \x20   sub_10(rcx, 2, *rcx, unknown_r9_10);\n\
         \x20   sub_10(rcx, 2, unknown_r8_10, *rcx);\n\
         \x20   sub_10(rcx, 2, rcx[unknown_r8_10]);\n\
         }}",
        super::guesses::UNREAD,
    ));
    assert_eq!(
        body,
        [
            "    sub_10(rcx, 2, *(uint8_t*)rcx);",
            "    sub_10(rcx, 2, *rcx /*~ not read by the callee: r9 unknown_r9_10 */);",
            "    sub_10(rcx, 2 /*~ not read by the callee: r8 unknown_r8_10, r9 *rcx */);",
            "    sub_10(rcx, 2 /*~ not read by the callee: r8 rcx[unknown_r8_10] */);",
        ]
    );
    let (body, _) = body_shown(
        "// assumes: callees whose code resembles library code without an exact match (not \
         named): sub_10 ~ lsx_fill (set lib, prototype: 2 parameters)\n\
         void f(uint64_t *rcx) {\n\
         \x20   sub_10(rcx, 0, (r8 & 0xffffffffffffff00) | *(uint8_t*)rcx, r9);\n\
         \x20   sub_10(rcx, 0, r8, *rcx);\n\
         }",
    );
    assert_eq!(
        body,
        [
            "    lsx_fill/*~*/(rcx, 0, *(uint8_t*)rcx /*~ r9 */);",
            "    lsx_fill/*~*/(rcx, 0 /*~ r8, *rcx */);",
        ]
    );
    // A pointer to a function is a parameter like any other.
    let (body, _) = body_shown(
        "void f(struct R *r, void (__cdecl *g)(int, int)) {\n    \
         g(1, ((uint64_t)g & 0xffffffffffffff00) | 2) /* arguments inferred */;\n}",
    );
    assert_eq!(
        body,
        ["    g(1, 2 /*~ low byte; upper bits of (uint64_t)g kept */) /* arguments inferred */;"]
    );
}

/// So is a call, however its callee is named.
#[test]
fn a_function_guessed_void_still_makes_the_call_it_returned() {
    for call in [
        "sub_1000(rdi)",
        "operator delete[](rdi)",
        "operator delete(rdi)",
        "Pool<char *>::~Pool<char *>(rdi)",
        "release<struct item>(rdi, 1)",
        "(**(uint64_t*)(*rdi + 8))(rdi)",
    ] {
        let (body, guesses) = body_shown(&format!(
            "// return type: inferred void (no caller reads RAX, RDX or XMM0)\n\
             /*?*/ uint64_t f(uint64_t *rdi) {{\n    *rdi = 1;\n    return /*?*/ {call};\n}}"
        ));
        assert_eq!(body, ["    *rdi = 1;".to_owned(), format!("    {call};")]);
        assert_eq!(guesses.count(Candidate::InferredReturn), 1);
        // Nor does an argument no callee takes, or the bits above a byte.
        let line = format!("    sub_10(1, {call}) /* arguments inferred */;");
        let (body, _) = body_shown(&format!(
            "// assumes: sysv_amd64 at 1 call with inferred arguments; {}: sub_10 rsi\n\
             void f(uint64_t *rdi) {{\n{line}\n}}",
            super::guesses::UNREAD,
        ));
        assert_eq!(body, [line]);
        let line = format!("    return ({call} & 0xffffffffffffff00) | 1;");
        let (body, _) = body_shown(&format!("uint64_t f(uint64_t *rdi) {{\n{line}\n}}"));
        assert_eq!(body, [line]);
    }
}

/// The value of a variable of the function's, whatever its name, and the
/// address of a function are no read: they go into a comment.
#[test]
fn variables_and_functions_a_void_function_leaves_are_no_reads() {
    let body = |more: &str| {
        body_shown(&format!(
            "// return type: inferred void (no caller reads RAX, RDX or XMM0)\n\
             /*?*/ uint64_t f(uint64_t *rdi) {{\n{more}}}"
        ))
        .0
    };
    let left = |more: &str| body(more).last().unwrap().clone();
    assert_eq!(
        left(
            "    rdi[1] = (uint64_t)less /* 0x5328 */;\n    return /*?*/ (uint64_t)less /* 0x5328 */;\n"
        ),
        "    return /*~ (uint64_t)less */;"
    );
    assert_eq!(
        left("    uint64_t len = sub_1000();\n    rdi[1] = len;\n    return /*?*/ len + 1;\n"),
        "    return /*~ len + 1 */;"
    );
    // An object of the program called like one of them.
    assert_eq!(
        left("    extern uint64_t len;\n    rdi[1] = 0;\n    return /*?*/ len + 1;\n"),
        "    (void)(len + 1);"
    );
    assert_eq!(
        left("    rdi[1] = (uint64_t)&less /* 0x5328 */;\n    return /*?*/ (uint64_t)less;\n"),
        "    (void)less;"
    );
    assert_eq!(
        left("    rdi[len /* 0x18 bytes */] = 2;\n    return /*?*/ len + 1;\n"),
        "    (void)(len + 1);"
    );
}

/// An argument no callee takes goes into a comment, but not with the read it
/// makes.
#[test]
fn an_argument_that_reads_memory_does_not_move_into_a_comment() {
    let (body, _) = body_shown(
        "// assumes: callees whose code resembles library code without an exact match (not \
         named): sub_10 ~ lsx_fill (set lib, prototype: 3 parameters)\n\
         void f(uint64_t *rcx, uint64_t r9) {\n\
         \x20   sub_10(rcx, 0, 1, r9);\n\
         \x20   sub_10(rcx, 0, 1, *rcx);\n\
         \x20   sub_10(rcx, 0, 1, g_5000);\n\
         \x20   sub_10(rcx, 0, 1, rcx[r9], r9);\n\
         }",
    );
    assert_eq!(
        body,
        [
            "    lsx_fill/*~*/(rcx, 0, 1 /*~ r9 */);",
            "    lsx_fill/*~*/(rcx, 0, 1, *rcx);",
            "    lsx_fill/*~*/(rcx, 0, 1, g_5000);",
            "    lsx_fill/*~*/(rcx, 0, 1, rcx[r9], r9);",
        ]
    );
    let (body, _) = body_shown(&format!(
        "// assumes: microsoft_x64 at 5 calls with inferred arguments; {}: sub_10 r8 r9\n\
         void f(uint64_t *rcx, uint64_t rdx) {{\n\
         \x20   sub_10(rcx, 2, rdx, *rcx);\n\
         \x20   sub_10(rcx, 2, rcx[1], rdx);\n\
         \x20   sub_10(rcx, 2, g_5000, 4);\n\
         \x20   sub_10(rcx, 2, &((struct S *)rcx)->field_8, &home.home_18);\n\
         \x20   sub_10(rcx, 2, (uint64_t)&rcx[rdx].field_8, &rcx[*rcx]);\n\
         }}",
        super::guesses::UNREAD,
    ));
    assert_eq!(
        body,
        [
            "    sub_10(rcx, 2, rdx, *rcx);",
            "    sub_10(rcx, 2, rcx[1] /*~ not read by the callee: r9 rdx */);",
            "    sub_10(rcx, 2, g_5000 /*~ not read by the callee: r9 4 */);",
            // An address is no read; one with a read in it is.
            "    sub_10(rcx, 2 /*~ not read by the callee: r8 &((struct S *)rcx)->field_8, r9 &home.home_18 */);",
            "    sub_10(rcx, 2, (uint64_t)&rcx[rdx].field_8, &rcx[*rcx]);",
        ]
    );
    for upper in ["*rcx", "rcx[1]", "g_5000", "(uint64_t)*(uint32_t*)rcx"] {
        let line = format!(
            "    sub_1000(rcx, ({upper} & 0xffffffffffffff00) | 1) /* arguments inferred */;"
        );
        let (body, guesses) = body_shown(&format!("void f(uint64_t *rcx) {{\n{line}\n}}"));
        assert_eq!(body, [line]);
        assert_eq!(guesses.count(Candidate::ByteArgument), 0);
    }
}

#[test]
fn a_byte_result_hands_on_calls_and_values_only_written_as_bytes() {
    // Callers read RAX (`uint64_t /*~*/`), which says nothing of the width;
    // `this /*~*/` is another guess's mark. `v2` is written through AL.
    let (shown, _) = readable(
        "uint64_t /*~*/ f(struct C *this /*~*/) {\n\
         \x20   uint64_t v2;\n\
         \x20   uint64_t v1 = sub_2000(this);\n\
         \x20   g_1 = v1;\n\
         \x20   if (this->field_8 == 0) return ((*v1)(this));\n\
         \x20   if (v1 != 0) {\n\
         \x20       v2 = (v1 & 0xffffffffffffff00) | 1;\n\
         \x20   } else {\n\
         \x20       v2 = (v1 & 0xffffffffffffff00) | 0;\n\
         \x20   }\n\
         \x20   return v2;\n\
         }",
    );
    assert_eq!(
        shown.lines().skip(1).collect::<Vec<_>>().join("\n"),
        "uint8_t /*~*/ f(struct C *this /*~*/) {\n\
         \x20   uint64_t v1 = sub_2000(this);\n\
         \x20   g_1 = v1;\n\
         \x20   if (this->field_8 == 0) return ((*v1)(this));\n\
         \x20   return v1 != 0 ? 1 : 0;\n\
         }"
    );
}

#[test]
fn a_function_each_of_whose_returns_gives_a_pointer_is_declared_so() {
    // `if (!p->next) return 0; if (n) return &p->next->at; return p;`: the
    // same 64 bits, and `f(p) + 8` counts bytes with `void *` too.
    let (shown, guesses) = readable(
        "uint64_t f(struct s_1000_1 *rcx, uint32_t rdx) {\n\
         \x20   struct s_1000_1 *v1 = rcx->field_8;\n\
         \x20   if (v1 == 0) return 0;\n\
         \x20   if (rdx != 0) return (uint64_t)&v1->field_18;\n\
         \x20   return (uint64_t)rcx;\n\
         }",
    );
    assert_eq!(
        shown,
        "// guesses: 1 marked /*~*/ (pointer result 1)\n\
         void * /*~*/ f(struct s_1000_1 *rcx, uint32_t rdx) {\n\
         \x20   struct s_1000_1 *v1 = rcx->field_8;\n\
         \x20   if (v1 == 0) return 0;\n\
         \x20   if (rdx != 0) return &v1->field_18;\n\
         \x20   return rcx;\n\
         }"
    );
    assert_eq!(guesses.count(Candidate::PointerResult), 1);
    // The class of `this` comes from a guess and not from a signature.
    let (shown, _) = readable(
        "uint64_t /*~*/ A::f(struct A *this /* this: A, B */) {\n    return (uint64_t)this;\n}",
    );
    assert!(shown.contains("\nvoid * /*~*/ A::f("), "{shown}");
    assert!(shown.contains("    return this;"), "{shown}");
}

#[test]
fn a_result_that_may_be_a_number_is_no_pointer() {
    for text in [
        // Only 0; a number beside a pointer; no value on one path.
        "uint64_t f(uint64_t *rcx) {\n    return 0;\n}",
        "uint64_t f(uint64_t *rcx) {\n    if (*rcx == 0) return 1;\n    return (uint64_t)rcx;\n}",
        "/*?*/ uint64_t f(uint64_t *rcx) {\n    return /*?*/ (uint64_t)rcx;\n}",
        // Arithmetic on the number a pointer is, and a cast of an integer.
        "uint64_t f(uint64_t *rcx) {\n    return (uint64_t)rcx + 8;\n}",
        "uint64_t f(uint64_t *rcx) {\n    return (uint64_t)rcx & 0xfff;\n}",
        "uint64_t f(uint64_t *rcx) {\n    return (uint64_t)*rcx;\n}",
        "uint64_t f(uint32_t rcx) {\n    return (uint64_t)rcx;\n}",
        "uint64_t f(uint32_t rcx) {\n    int32_t *v1 = g_1, v2 = 1;\n    return (uint64_t)v2;\n}",
        // `void *` takes no `const` pointer; a local's address stays a number,
        // of which a compiler does not make 0.
        "uint64_t f(const char *rcx) {\n    return (uint64_t)rcx;\n}",
        "uint64_t f() {\n    uint32_t local_18[2];\n    return (uint64_t)&local_18;\n}",
        // The signature that names the parameter gives the return type too.
        "uint64_t f(struct T *item) {\n    return (uint64_t)item;\n}",
        "uint64_t f(struct T *this) {\n    return (uint64_t)this;\n}",
        "uint64_t first() {\n    extern struct T *g_1;\n    return (uint64_t)g_1;\n}",
        // `struct { T *at; long n; }` of which a caller reads both registers.
        "// return type: inferred integer (RAX:RDX may hold a two-register result; RAX read at 1 \
         call site)\n/*?*/ uint64_t f(uint64_t *rdi) {\n    return /*?*/ (uint64_t)rdi;\n}",
        // What another exit returns the text does not show.
        "uint64_t f(uint64_t *rcx) {\n    if (*rcx == 0) __jump_indirect(rcx[1]);\n    \
         return (uint64_t)rcx;\n}",
        "uint64_t f(uint64_t *rcx) {\n    if (*rcx == 0) __jump_unrecovered(0x1200);\n    \
         return (uint64_t)rcx;\n}",
    ] {
        let (shown, guesses) = readable(text);
        assert_eq!(guesses.count(Candidate::PointerResult), 0, "{shown}");
        assert!(!shown.contains("void *"), "{shown}");
    }
}

#[test]
fn a_known_signature_says_what_a_function_returns() {
    // `uint64_t key(T *)` whose debug information names no parameter, and a
    // compiler's copy of a function, whose signature the header cannot take.
    let text = "uint64_t f(struct T *rdi) {\n    return (uint64_t)rdi;\n}";
    for (types, count) in [
        (json!({"applied": true}), 1),
        (json!({"signature": {"decl": "uint64_t f(struct T *)"}}), 0),
        (json!({"signature_not_applied": true}), 0),
    ] {
        let mut shown = lines(text);
        let prior = Guesses::default().with_references(&types);
        let guesses = apply(&mut shown, true, &prior);
        assert_eq!(guesses.count(Candidate::PointerResult), count, "{shown:?}");
    }
}

/// `bool f(T *p) { if (p->kind == 2) return true; return p->n == g(); }`:
/// `mov al, 1` on one path, `sete al` over a cleared register on the other.
#[test]
fn comparisons_and_loaded_bytes_are_byte_results() {
    for value in [
        "rcx[1] == v1",
        "!(v1 * 2 >= rcx[3])",
        "(v1 & 4) != 0 && g(1, 2) > 0",
        "*(uint8_t*)(v1 + 0x6f)",
        "*(uint8_t*)v1",
    ] {
        let (shown, guesses) = readable(&format!(
            "uint64_t f(uint64_t *rcx) {{\n\
             \x20   uint32_t v1 = rcx[2];\n\
             \x20   if (*rcx == 2) return (rax & 0xffffffffffffff00) | 1;\n\
             \x20   return {value};\n\
             }}"
        ));
        assert!(shown.contains("uint8_t /*~*/ f("), "{shown}");
        assert!(shown.contains(" == 2) return 1;"), "{shown}");
        assert!(shown.contains(&format!("    return {value};")), "{shown}");
        assert_eq!(guesses.count(Candidate::ByteResult), 1);
    }
}

#[test]
fn returns_of_more_than_a_byte_are_no_byte_result() {
    for value in [
        "v1 & rcx[1] == 2",
        "rcx[1] == 2 ? v1 : 0",
        "v1 + (rcx[1] == 2)",
        "*(uint8_t*)(v1 + 8) + 1",
        "*(uint8_t*)v1 << 8",
        "*(uint32_t*)(v1 + 8)",
    ] {
        let text = format!(
            "uint64_t f(uint64_t *rcx) {{\n\
             \x20   uint32_t v1 = rcx[2];\n\
             \x20   if (*rcx == 2) return (rax & 0xffffffffffffff00) | 1;\n\
             \x20   return {value};\n\
             }}"
        );
        assert_eq!(readable(&text).0, text);
    }
    for text in [
        // No return writes the low byte alone.
        "uint64_t f() {\n    return 1;\n}",
        // A constant past a byte.
        "uint64_t f() {\n    if (g()) return 0x100;\n    return (v1 & 0xffffffffffffff00) | 1;\n}",
        // A value the code never reads as a byte.
        "uint64_t f() {\n    if (g()) return v2;\n    return (v1 & 0xffffffffffffff00) | 1;\n}",
        // A path returning nothing (likely void instead).
        "uint32_t f() {\n    if (g()) return;\n    return (v1 & 0xffffffffffffff00) | 1;\n}",
        // Upper bits that cannot move into a comment.
        "uint64_t f() {\n    return (g() & 0xffffffffffffff00) | 1;\n}",
    ] {
        let (shown, guesses) = readable(text);
        assert_eq!(shown, text);
        assert_eq!(guesses.total(), 0);
    }
}

/// Neither a `?` behind the note of its register nor the registers a note
/// names as only possible are arguments the call shows; a literal's commas
/// and brackets are none of the list's.
#[test]
fn only_arguments_with_a_value_are_counted_as_shown() {
    for (list, shown) in [
        ("()", 0),
        ("(?)", 0),
        ("(/*xmm0*/ ?, /*xmm1*/ ?, 7)", 1),
        ("(v, d, 2.0 /* rsi, rdx=0x40? */)", 3),
        ("( /* rcx=v1? */)", 0),
        ("(\"a), ?\", g(1, ?)[2], ',')", 3),
    ] {
        assert_eq!(shown_arguments(list, 0), Some(shown), "{list}");
    }
    assert_eq!(shown_arguments("(a, b", 0), None);
    assert_eq!(shown_arguments("f(a)", 0), None);
    assert_eq!(
        shows_fewer("1 parameter", Some(0)),
        "/* the prototype has 1 parameter; the call shows 0 */"
    );
    // Not known, or no fewer: no number.
    let unknown = "/* the arguments shown could not be checked against the prototype */";
    assert_eq!(shows_fewer("3 parameters", None), unknown);
    assert_eq!(shows_fewer("3 parameters", Some(3)), unknown);
}

#[test]
fn a_system_v_call_of_floats_takes_no_integer_arguments_as_a_guess() {
    const HEADER: &str = "// assumes: a call of a function with no known prototype may also \
                          take integer arguments this function received; floating-point \
                          arguments are listed after integer arguments; their positions are \
                          not known\n";
    let guessed = |body: &str| {
        readable(&format!(
            "{HEADER}/*float*/ uint32_t f(uint128_t xmm0, uint128_t xmm1) {{\n{body}\n}}"
        ))
    };
    let (text, guesses) = guessed(
        "    local_c = xmm1;\n\
         \x20   (*p)(?, /*float*/ __float_bits(a), /*xmm0*/ xmm0);\n\
         \x20   return /*float*/ (uint32_t)v1;",
    );
    assert_eq!(guesses.count(Candidate::NoIntegerArguments), 1, "{text}");
    assert!(
        text.contains(
            "(*p)(/*~ no integer arguments */ /*float*/ __float_bits(a), /*xmm0*/ xmm0);"
        ),
        "{text}"
    );
    for body in [
        // An integer the function set is listed before the `?`; one after
        // it, or nothing but it: left as it is.
        "    (*p)(v1, ?, /*float*/ 1.0f);",
        "    (*p)(?, rcx, /*float*/ 1.0f);",
        "    (*p)(?);",
        // A call before it may leave the registers unknown, or a loop may
        // reach it again: no guess.
        "    g();\n    (*p)(?, /*float*/ 1.0f);",
        "    v1 = (uint32_t)(*q)(?);\n    (*p)(?, /*float*/ 1.0f);",
        "    do {\n        (*p)(?, /*float*/ 1.0f);\n    } while (v1 != 0);",
        "    if (v1 != 0) g();\n    (*p)(?, /*float*/ 1.0f);",
    ] {
        let (text, guesses) = guessed(body);
        assert_eq!(guesses.count(Candidate::NoIntegerArguments), 0, "{text}");
    }
    // Code after `if (` is not a call before it.
    let (text, guesses) = guessed("    if (v1 != 0) v2 = 1;\n    (*p)(?, /*float*/ 1.0f);");
    assert_eq!(guesses.count(Candidate::NoIntegerArguments), 1, "{text}");
    // A function with an integer parameter, or a text without the System V
    // clause (a Microsoft x64 `?` stands for a position): no guess.
    for text in [
        format!(
            "{HEADER}uint64_t f(uint64_t rdi, uint128_t xmm0) {{\n\x20   (*p)(?, /*float*/ x);\n}}"
        ),
        "// assumes: a call of a function with no known prototype may also take integer arguments \
         this function received\nuint64_t f(uint128_t xmm0) {\n\x20   (*p)(?, /*float*/ x);\n}"
            .to_owned(),
    ] {
        let (shown, guesses) = readable(&text);
        assert_eq!(guesses.count(Candidate::NoIntegerArguments), 0, "{shown}");
    }
}

#[test]
fn a_microsoft_x64_position_of_either_register_reads_the_one_the_function_reads_as_a_guess() {
    const HEADER: &str = "// assumes: microsoft_x64 at 3 calls with inferred arguments\n";
    // The function reads RCX and XMM1 itself; neither R8 nor XMM2.
    let (text, guesses) = readable(&format!(
        "{HEADER}uint64_t f(uint64_t rcx, uint128_t xmm1) {{\n\
         \x20   v2 = *(uint32_t*)rcx + (uint32_t)xmm1;\n\
         \x20   (*p)(?, /*float*/ x);\n\
         \x20   v1 = g(rcx, ?, ?, 4) + h(?, 2);\n\
         \x20   (*p)(rcx, ?);\n\
         \x20   (*q)(rcx, 1, 2, 3, ?, 5);\n\
         \x20   return v1 ? v1 : 2;\n\
         }}"
    ));
    assert_eq!(guesses.count(Candidate::PositionRegister), 3, "{text}");
    assert_eq!(
        text.lines().skip(2).collect::<Vec<_>>(),
        [
            "uint64_t f(uint64_t rcx, uint128_t xmm1) {",
            "    v2 = *(uint32_t*)rcx + (uint32_t)xmm1;",
            // RCX read as a parameter: the integer register, whatever
            // else the call passes.
            "    (*p)(rcx/*~ or xmm0 */, /*float*/ x);",
            // XMM1 read: the XMM register; R8 and XMM2 not read: `?`.
            "    v1 = g(rcx, /*xmm1*/ xmm1/*~ or rdx */, ?, 4) + h(rcx/*~ or xmm0 */, 2);",
            // A last `?` may stand for further arguments; a fifth
            // argument is on the stack.
            "    (*p)(rcx, ?);",
            "    (*q)(rcx, 1, 2, 3, ?, 5);",
            "    return v1 ? v1 : 2;",
            "}",
        ]
    );
    // Neither register read (only handed on), or both: no guess, also
    // where the call passes floating point or the function returns it.
    for text in [
        format!("{HEADER}/*double*/ uint64_t f(uint64_t rcx) {{\n\x20   (*p)(?, /*float*/ x);\n}}"),
        format!(
            "{HEADER}uint64_t f(uint64_t rcx, uint128_t xmm0) {{\n\
             \x20   v1 = rcx + (uint32_t)xmm0;\n\
             \x20   (*p)(?, 2);\n\
             }}"
        ),
    ] {
        let (shown, guesses) = readable(&text);
        assert_eq!(guesses.count(Candidate::PositionRegister), 0, "{shown}");
    }
    // A text that names no Microsoft x64 calls: no guess.
    for header in [
        "// assumes: sysv_amd64 at 1 call with inferred arguments\n",
        "",
    ] {
        let (shown, guesses) = readable(&format!(
            "{header}uint64_t f(uint64_t rcx) {{\n\x20   v1 = rcx;\n\x20   (*p)(?, 1);\n}}"
        ));
        assert_eq!(guesses.count(Candidate::PositionRegister), 0, "{shown}");
    }
}

#[test]
fn a_call_argument_with_only_its_low_byte_written_is_that_byte_as_a_guess() {
    let (text, guesses) = readable(
        "uint64_t f(uint64_t rcx, uint64_t rdx, uint64_t r9) {\n\
         \x20   sub_1000(&local_18, (rdx & 0xffffffffffffff00) | 1) /* arguments inferred */;\n\
         \x20   v1 = (uint32_t)sub_2000(rcx, (r9 & 0xffffffffffffff00) | (rcx[0xb2] == 0)) /* arguments inferred */;\n\
         \x20   sub_3000(rcx, (rdx & 0xffffffffffffff00) | 1);\n\
         \x20   sub_4000((sub_5000() & 0xffffffffffffff00) | 1) /* arguments inferred */;\n\
         \x20   v2 = (rdx & 0xffffffffffffff00) | 1;\n\
         \x20   if ((rdx & 0xffffffffffffff00) | 1) *rcx = v2;\n\
         \x20   return ((*g_1)(rcx, (rdx & 0xffffffffffffff00) | (*rcx > rdx), ?)); /* tail call */\n\
         }",
    );
    assert_eq!(guesses.count(Candidate::ByteArgument), 3, "{text}");
    assert_eq!(
        text.lines().skip(1).collect::<Vec<_>>(),
        [
            "uint64_t f(uint64_t rcx, uint64_t rdx, uint64_t r9) {",
            "    sub_1000(&local_18, 1 /*~ low byte; upper bits of rdx kept */) /* arguments inferred */;",
            "    v1 = (uint32_t)sub_2000(rcx, (rcx[0xb2] == 0) /*~ low byte; upper bits of r9 kept */) /* arguments inferred */;",
            // A callee with a prototype: the parameter's width is known.
            "    sub_3000(rcx, (rdx & 0xffffffffffffff00) | 1);",
            // Upper bits a call computes: its effect stays.
            "    sub_4000((sub_5000() & 0xffffffffffffff00) | 1) /* arguments inferred */;",
            // No call argument.
            "    v2 = (rdx & 0xffffffffffffff00) | 1;",
            "    if ((rdx & 0xffffffffffffff00) | 1) *rcx = v2;",
            // Arguments not known (`?`): no prototype either.
            "    return ((*g_1)(rcx, (*rcx > rdx) /*~ low byte; upper bits of rdx kept */, ?)); /* tail call */",
            "}",
        ]
    );
}

/// Names that rest on a table's form are listed by the `// assumes:` line:
/// the one the text has, or one of its own, also on a later page.
#[test]
fn assumed_vtables_are_listed_by_the_assumes_line() {
    const CLAUSE: &str = "tables of the form {offset, typeinfo of a class, code...} are the \
                          classes' vtables: Dog::vftable (g_4038), Cat::vftable (g_4060)";
    let shown = |text: &str, offset: usize| {
        let mut answer = json!({
            "offset": offset,
            "pseudocode": text,
            "classes": {"readable": {
                "virtual_target": 1,
                "assumed_vtables": ["Dog::vftable (g_4038)", "Cat::vftable (g_4060)"],
            }},
        });
        apply_answer(&mut answer);
        assert_eq!(answer["readable"]["guesses"], 1);
        answer["pseudocode"].as_str().unwrap().to_owned()
    };
    let count = "// guesses: 1 marked /*~*/ (virtual call target 1)";
    assert_eq!(
        shown("// assumes: no aliasing\nvoid f(void) {\n}\n", 0),
        format!("// assumes: no aliasing; {CLAUSE}\n{count}\nvoid f(void) {{\n}}\n")
    );
    assert_eq!(
        shown("void f(void) {\n}\n", 0),
        format!("// assumes: {CLAUSE}\n{count}\nvoid f(void) {{\n}}\n")
    );
    assert_eq!(
        shown("    g();\n}\n", 40),
        format!("// assumes: {CLAUSE}\n{count}\n    g();\n}}\n")
    );
}

/// An arm whose code only computes the result the text leaves out says so;
/// without such a `// partial:` line an empty arm stays as it is.
#[test]
fn an_arm_left_empty_with_the_result_is_marked() {
    const BODY: &str = "/*?*/ void f(uint32_t *rcx) {\n\
                        \x20   if (*rcx > 2) {\n\
                        \x20   }\n\
                        \x20   g(rcx);\n}";
    let partial = "// partial: floating-point return value is not rendered (at 0x1000); \
                   any code that only computes it is left out\n";
    let marked = BODY.replace(
        "{\n    }",
        "{\n        /* may compute the result left out, see `partial` */\n    }",
    );
    assert_eq!(
        readable(&format!("{partial}{BODY}")).0,
        format!("{partial}{marked}")
    );
    let other = "// partial: 1 unknown values are read\n";
    let text = format!("{other}{BODY}");
    assert_eq!(readable(&text).0, text);
}

/// What a call through a pointer leaves in XMM0 is likely the scalar the
/// next line reads of it; not where another line reads more of it, where
/// the default text could have joined the two, or where the line before is
/// no call.
#[test]
fn float_results_of_calls_through_pointers_join_the_call() {
    const READ: &str = "    float v2 = _mm_cvtss_f32((__m128)__result_xmm0());";
    let (text, guesses) = readable(&format!(
        "void f(uint64_t rcx) {{\n    (*p)(rcx, 1);\n{READ}\n    g(v2);\n}}"
    ));
    assert_eq!(
        text,
        "// guesses: 1 marked /*~*/ (float result 1)\n\
         void f(uint64_t rcx) {\n    float v2 = (*p)(rcx, 1) /*~*/;\n    g(v2);\n}"
    );
    assert_eq!(guesses.total(), 1);
    for stays in [
        // The callee gives a vector: a second read of the register.
        format!("    (*p)(rcx);\n{READ}\n    __m128 v3 = (__m128)__result_xmm0();"),
        // The default text looked at this callee.
        format!("    sub_1000(rcx);\n{READ}"),
        // Two results already.
        format!("    uint64_t v1 = (*p)(rcx);\n{READ}\n    h(v1);"),
        format!("    v1 += 2;\n{READ}"),
        format!("    }}\n{READ}"),
        format!("    f(1); (*p)(rcx);\n{READ}"),
    ] {
        let text = format!("void f(uint64_t rcx) {{\n{stays}\n}}");
        assert_eq!(readable(&text).0, text);
    }
}

/// What a prototype calls something else than a number is none, whatever else
/// is called by its side.
#[test]
fn a_callee_known_to_return_something_else_gives_no_float() {
    let read = "    float v2 = _mm_cvtss_f32((__m128)__result_xmm0());";
    let shown = |mark: &str| {
        let mut lines: Vec<String> = [
            "void f(uint64_t rcx) {",
            "    neg(rcx);",
            &format!("{read}{mark}"),
            "    g(v2);",
            "}",
        ]
        .map(str::to_owned)
        .to_vec();
        apply(&mut lines, true, &Guesses::default());
        lines.join("\n")
    };
    let apart = shown(OTHER_RESULT);
    assert!(
        apart.contains(&format!("    neg(rcx);\n{read}\n")),
        "{apart}"
    );
    let joined = shown("");
    assert!(
        joined.contains("    float v2 = neg(rcx) /*~*/;"),
        "{joined}"
    );
}

#[test]
fn named_leftover_arguments_move_into_a_comment() {
    let (text, guesses) = readable(&format!(
        "// assumes: microsoft_x64 at 6 calls with inferred arguments; {}: sub_10 r8 r9, sub_20 r9; {}: 0x140000000\n\
         uint64_t f(uint64_t rcx, uint64_t rdx, uint64_t r8) {{\n\
         \x20   sub_10(rcx, 2, v1, v2) /* arguments inferred */;\n\
         \x20   sub_10(rcx, 2) /* arguments inferred */;\n\
         \x20   sub_20(1, 2, 3, g(4));\n\
         \x20   sub_20(sub_10(1, 2, v3), 2, v4, v5);\n\
         \x20   sub_30(1, 2, v4, v5);\n\
         \x20   (*v6)(rcx, 0x140000000, 0x140000000);\n\
         \x20   (*v6)(rcx, 0x140000000, 5);\n\
         \x20   return sub_10(0x140000000, \"sub_10(1, 2, 3)\");\n\
         }}",
        super::guesses::UNREAD,
        super::guesses::BASES,
    ));
    assert_eq!(guesses.count(Candidate::LeftoverArgument), 4, "{text}");
    assert_eq!(
        text.lines().skip(3).collect::<Vec<_>>(),
        [
            "    sub_10(rcx, 2 /*~ not read by the callee: r8 v1, r9 v2 */) /* arguments inferred */;",
            "    sub_10(rcx, 2) /* arguments inferred */;",
            // A call has effects of its own: it stays.
            "    sub_20(1, 2, 3, g(4));",
            "    sub_20(sub_10(1, 2 /*~ not read by the callee: r8 v3 */), 2, v4 /*~ not read by the callee: r9 v5 */);",
            "    sub_30(1, 2, v4, v5);",
            "    (*v6)(rcx /*~ left over: rdx 0x140000000, r8 0x140000000 */);",
            // An argument after it makes the base one too.
            "    (*v6)(rcx, 0x140000000, 5);",
            "    return sub_10(0x140000000, \"sub_10(1, 2, 3)\");",
            "}",
        ]
    );
}

#[test]
fn the_likely_target_a_call_s_pointer_was_compared_with_is_left_over() {
    let text = |compare: &str, call: &str| {
        readable(&format!(
            "// assumes: sysv_amd64 at 1 call with inferred arguments\n\
             uint64_t f(uint64_t *rdi) {{\n\
             \x20   if ({compare}) return 1;\n\
             \x20   return {call};\n\
             }}"
        ))
        .0
    };
    assert!(
        text("v1 == sub_10", "(*v1)(rdi, sub_10)")
            .contains("(*v1)(rdi /*~ left over: rsi sub_10 */)")
    );
    // Another pointer, another function, a value behind the pointer, and a
    // function that is not last.
    for (compare, call) in [
        ("v2 == sub_10", "(*v1)(rdi, sub_10)"),
        ("v1 == sub_10", "(*v1)(rdi, sub_20)"),
        ("*v1 == sub_10", "(*v1)(rdi, sub_10)"),
        ("v1 == sub_10", "(*v1)(rdi, sub_10, 3)"),
        ("v1 == sub_10", "(*v1)(sub_10)"),
    ] {
        let text = text(compare, call);
        assert!(text.contains(&format!("return {call};")), "{text}");
    }
}

#[test]
fn a_byte_set_over_what_a_call_left_is_that_byte_as_a_guess() {
    let body = |more: &str| {
        format!(
            "uint64_t f(uint64_t rcx) {{\n\
             \x20   v5 = (unknown_rdx_1010 & 0xffffffffffffff00) | 1;\n\
             {more}\
             \x20   return sub_1000(rcx, v5) /* arguments inferred */;\n\
             }}"
        )
    };
    let (text, guesses) = readable(&body(""));
    assert_eq!(guesses.count(Candidate::ByteArgument), 1, "{text}");
    assert!(
        text.contains("v5 = 1 /*~ low byte; upper bits of unknown_rdx_1010 kept */;"),
        "{text}"
    );
    // Read for more than such a byte: a call's second result, say.
    let (text, guesses) = readable(&body("    v6 = unknown_rdx_1010 >> 8;\n"));
    assert_eq!(guesses.count(Candidate::ByteArgument), 0, "{text}");
    // What a register that passes no argument holds is no such thing.
    let (text, guesses) = readable(&body("").replace("unknown_rdx", "unknown_rbx"));
    assert_eq!(guesses.count(Candidate::ByteArgument), 0, "{text}");
}

/// The types leave the line empty that read a number they put on the line
/// of its call: it goes, and the line above the first statement stays.
#[test]
fn the_empty_line_of_a_joined_read_goes() {
    let (text, _) = readable(
        "void f(uint64_t rcx) {\n    uint32_t v1;\n\n    double v2 = atof(rcx);\n\n    g(v2);\n}",
    );
    assert!(
        text.contains("    double v2 = atof(rcx);\n    g(v2);\n}"),
        "{text}"
    );
}

/// Pointers only an address names share a line for each type they point to,
/// and keep what the lines said.
#[test]
fn pointers_only_an_address_names_are_declared_together() {
    let (text, _) = readable(
        "void f(void) {\n    extern const char *g_5010;\n    extern uint32_t *g_6000;\n    \
         extern const char *g_5028;\n    extern const char *title;\n    g_5010 = \"a\";\n    \
         g_5028 = \"b\";\n    title = \"c\";\n    *g_6000 = 1;\n}",
    );
    assert!(
        text.contains("    extern const char *g_5010, *g_5028;\n    extern uint32_t *g_6000;\n")
            && text.contains("    extern const char *title;\n    g_5010 = \"a\";\n"),
        "{text}"
    );
}

/// Code that two tests of the other arm lead to runs for them and for its own
/// arm, and then the loop goes on; it stands once, behind the `if`.
#[test]
fn code_that_several_tests_lead_to_stands_behind_the_if() {
    let (text, _) = readable(
        "void f(uint32_t a, uint32_t b) {\n    while (a < b) {\n        a += 1;\n        if (a == 7) {\n            \
         if (g(a) != 0) goto L_10;\n            h(b);\n            if (g(b) != 0) goto L_10;\n        \
         } else {\n        L_10:\n            k(a, 1);\n            k(a, 2);\n            k(a, 3);\n            k(a, 4);\n            \
         k(a, 5);\n            k(a, 6);\n            k(a, 7);\n            k(a, 8);\n        \
         }\n    }\n}",
    );
    assert!(!text.contains("goto"), "{text}");
    for call in ["g(a)", "h(b)", "g(b)", "k(a, 1)", "k(a, 5)", "k(a, 8)"] {
        assert_eq!(text.matches(call).count(), 1, "{call}: {text}");
    }
    assert!(text.contains("\n        k(a, 1);\n"), "{text}");
}

/// A mark in a tail that is written twice is there twice.
#[test]
fn marks_in_copied_lines_are_counted() {
    let mut lines: Vec<String> = "uint32_t f(uint32_t a, uint32_t b) {
    if (a == 0) {
        if (b == 0) goto L_10;
        g(1);
        h(1);
    } else {
        h(2);
    L_10:
        k(a) /*~*/;
    }
    return 0;
}"
    .lines()
    .map(str::to_owned)
    .collect();
    let mut prior = Guesses::default();
    prior.add(Candidate::LikelyVoid, 1);
    apply(&mut lines, true, &prior);
    let text = lines.join("\n");
    assert!(!text.contains("goto"), "{text}");
    assert_eq!(
        lines[0],
        "// guesses: 2 marked /*~*/ (likely void 1, in copied lines 1)"
    );
    // The count itself and the marks.
    assert_eq!(text.matches("/*~*/").count(), 1 + 2, "{text}");
}

/// The brackets of a template's arguments are part of the class's name; a
/// call, an array of functions or a value is no declaration of a type alone.
#[test]
fn declarations_of_several_types_are_a_line_each() {
    let line = "    struct Node<bool (*)(int const &),int> *v1; uint64_t v2, v3;";
    assert_eq!(
        super::guesses::several_types(line).unwrap(),
        [
            "    struct Node<bool (*)(int const &),int> *v1;",
            "    uint64_t v2, v3;",
        ]
    );
    for line in [
        "    uint64_t v2; bool (*v1)(int);",
        "    uint64_t v2; f(v2);",
        "    uint64_t v2; uint64_t v1 = v2 < f(3);",
    ] {
        assert_eq!(super::guesses::several_types(line), None, "{line}");
    }
}

/// The value of a function returning nothing, whose line declares a variable
/// other lines need; another line only loses the mark.
#[test]
fn a_call_that_gives_nothing_keeps_its_declaration() {
    for (line, shown) in [
        (
            "    uint64_t v3 = act(9) /* gives nothing */;",
            "    uint64_t v3; act(9);",
        ),
        (
            "    struct A *v3 = act(9) /* gives nothing */;",
            "    struct A *v3; act(9);",
        ),
        ("    act(9) /* gives nothing */;", "    act(9);"),
        ("    uint64_t v3 = act(9);", "    uint64_t v3 = act(9);"),
    ] {
        let mut line = line.to_owned();
        super::guesses::declare_without_value(&mut line);
        assert_eq!(line, shown);
    }
}

/// `return xmm0;` of a `uint128_t` in a function declared `double` would
/// convert the bits as a number.
#[test]
fn a_whole_register_is_not_returned_as_a_double() {
    for claim in [
        "inferred double (XMM0 may hold a double result; 1 call site reads XMM0)",
        "inferred void (XMM0 may hold a double result; no caller reads XMM0)",
    ] {
        let text = format!(
            "// return type: {claim}\n\
             /*?*/ /*xmm0*/ uint128_t f(uint64_t rdi, uint128_t xmm0) {{\n\
             \x20   *(uint32_t*)(rdi + 4) = 0;\n\
             \x20   return /*?*/ /*xmm0*/ xmm0;\n\
             }}"
        );
        assert_eq!(readable(&text).0, text);
    }
}

#[test]
fn a_catch_block_has_no_parameters_and_no_type() {
    let block = [
        "// return type: unknown (never returns)",
        "/*?*/ void sub_1000(uint64_t rcx, uint64_t rdx) {",
        "    _CxxThrowException(0, 0);",
        "    __no_fallthrough(); /* inferred after call */",
        "}",
    ];
    let mut lines: Vec<String> = block.map(str::to_owned).to_vec();
    declare_part(&mut lines, "The catch (...) block of sub_2000");
    assert_eq!(
        lines[..3],
        [
            "// never returns",
            "// The catch (...) block of sub_2000",
            "void sub_1000() {",
        ]
    );

    // The frame it works on is read, so the register stays.
    let mut lines: Vec<String> = [
        "/*?*/ uint64_t sub_1000(uint64_t rcx, uint64_t rdx) {",
        "    *(uint32_t*)(rdx + 0x20) = 1;",
        "    return /*?*/ 0x2040;",
        "}",
    ]
    .map(str::to_owned)
    .to_vec();
    declare_part(&mut lines, "The catch (...) block of sub_2000");
    assert_eq!(
        lines[..2],
        [
            "// The catch (...) block of sub_2000, whose frame is rdx",
            "/*?*/ uint64_t sub_1000(uint64_t rcx, uint64_t rdx) {",
        ]
    );
}

/// The callers read a number, and the returns show a pointer in RAX: the
/// value stays marked.
#[test]
fn a_number_whose_returns_show_rax_keeps_their_marks() {
    for ty in ["float", "double"] {
        let (shown, guesses) = readable(&format!(
            "// return type: inferred {ty} (RAX set by this function, or XMM0 from g(); 1 call site reads XMM0)\n\
             /*?*/ uint64_t f(uint64_t rdi) {{\n\
             \x20   uint64_t v2 = g_1;\n\
             \x20   return /*?*/ v2;\n\
             }}"
        ));
        assert!(
            shown.contains(&format!("\n{ty} /*~*/ f(uint64_t rdi) {{\n")),
            "{shown}"
        );
        assert!(shown.contains("return /*?*/ v2;"), "{shown}");
        assert_eq!(guesses.count(Candidate::InferredReturn), 1);
    }
}
