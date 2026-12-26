//! The `--readable` view (`guesses`).

use serde_json::json;

use super::guesses::{Candidate, Guesses, apply, apply_answer, shown_arguments, shows_fewer};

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
         \x20   for (v1 = 0; v1 < 0x2d /*~*/; v1 = v1 + 1) {\n\
         \x20       rdi[v1] = 0;\n\
         \x20       for (v2 = 3; v2 < 10 /*~*/; v2 = v2 + 1) {\n\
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
         \x20   for (int32_t v1 = 1; v1 < 8 /*~*/; v1 = v1 + 1) {\n\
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
        assert_eq!(shown, text);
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
         \x20   return /*~ rdi[1] */;\n\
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
         \x20   uint64_t v1 = sub_2000(rcx);\n\
         \x20   if ((uint8_t)v1 == 0) return (uint8_t)v1;\n\
         \x20   if (rcx[1] != 0) return 1;\n\
         \x20   if (rcx[2] != 0) return 0;\n\
         \x20   return (rcx[4] != 0);\n\
         }"
    );
    assert_eq!(guesses.count(Candidate::ByteResult), 1);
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
         \x20   uint64_t v2;\n\
         \x20   uint64_t v1 = sub_2000(this);\n\
         \x20   g_1 = v1;\n\
         \x20   if (this->field_8 == 0) return ((*v1)(this));\n\
         \x20   if (v1 != 0) {\n\
         \x20       v2 = 1;\n\
         \x20   } else {\n\
         \x20       v2 = 0;\n\
         \x20   }\n\
         \x20   return (uint8_t)v2;\n\
         }"
    );
}

#[test]
fn returns_of_more_than_a_byte_are_no_byte_result() {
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

#[test]
fn a_virtual_call_s_table_pointer_is_no_argument_as_a_guess() {
    let (text, guesses) = readable(
        "// assumes: microsoft_x64 at 10 calls with inferred arguments\n\
         uint64_t f(uint64_t *rcx, uint64_t rdx, uint64_t *r8) {\n\
         \x20   uint64_t *v1 = *(uint64_t **)rcx;\n\
         \x20   uint64_t v2 = (*v1[2])(rcx, v1) /* arguments inferred */;\n\
         \x20   (*v1[3])(rcx, 3, 7, v1, ?) /* arguments inferred */;\n\
         \x20   (*v1[1])(rcx, /*?*/ v1, r8) /* arguments inferred */;\n\
         \x20   uint64_t *v3 = *(uint64_t **)(r8[0x21]);\n\
         \x20   (*v3[0x13])(r8[0x21], 0xc80, r8, v3) /* arguments inferred */;\n\
         \x20   (*v3[4])(r8, v3) /* arguments inferred */;\n\
         \x20   (*v1)(rcx, v1) /* arguments inferred */;\n\
         \x20   (**v1)(rcx, v1, ?) /* arguments inferred */;\n\
         \x20   (*v1[1])(rcx, v1, 5) /* arguments inferred */;\n\
         \x20   (*v1[1])(rcx, v1, rdx) /* arguments inferred */;\n\
         \x20   return v2;\n\
         }",
    );
    assert_eq!(guesses.count(Candidate::TablePointer), 4);
    assert_eq!(
        text.lines().skip(2).collect::<Vec<_>>(),
        [
            "uint64_t f(uint64_t *rcx, uint64_t rdx, uint64_t *r8) {",
            "    uint64_t *v1 = *(uint64_t **)rcx;",
            "    uint64_t v2 = (*v1[2])(rcx /*~ not passed: table pointer v1 */) /* arguments inferred */;",
            "    (*v1[3])(rcx, 3, 7 /*~ not passed: table pointer v1, ? */) /* arguments inferred */;",
            "    (*v1[1])(rcx /*~ not passed: table pointer v1, r8 */) /* arguments inferred */;",
            "    uint64_t *v3 = *(uint64_t **)(r8[0x21]);",
            // An object read from memory may be read again after a store
            // or call changes it: the same text need not be the same object.
            "    (*v3[0x13])(r8[0x21], 0xc80, r8, v3) /* arguments inferred */;",
            // Not the object the table was read from; no object before it.
            "    (*v3[4])(r8, v3) /* arguments inferred */;",
            // A call of the table itself, not through one of its slots.
            "    (*v1)(rcx, v1) /* arguments inferred */;",
            "    (**v1)(rcx /*~ not passed: table pointer v1, ? */) /* arguments inferred */;",
            // A value the function set after the table: it is an argument.
            "    (*v1[1])(rcx, v1, 5) /* arguments inferred */;",
            // `t->stop(o, t, k)`: `mov r8d, edx; mov rdx, rax`. RDX's entry
            // value in R8 is a value the function set there.
            "    (*v1[1])(rcx, v1, rdx) /* arguments inferred */;",
            "    return v2;",
            "}",
        ]
    );
    assert!(
        text.lines().nth(1).unwrap().contains("table pointer 4"),
        "{text}"
    );
}

/// The note that counts the arguments shown does not count the table that
/// is no longer one of them.
#[test]
fn a_table_pointer_that_goes_is_not_counted_as_shown() {
    let (text, _) = readable(
        "// assumes: microsoft_x64 at 1 call with inferred arguments\n\
         uint64_t f(struct S *s) {\n\
         \x20   uint64_t *v1 = s->__vftable;\n\
         \x20   s->__vftable->get(s, 3, v1) /* the prototype has 4 parameters; the call shows 3 */;\n\
         \x20   return 0;\n\
         }",
    );
    assert!(
        text.contains(
            "get(s, 3 /*~ not passed: table pointer v1 */) \
             /* the prototype has 4 parameters; the call shows 2 */;"
        ),
        "{text}"
    );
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

/// With the object's type loaded the call names its function; the table in
/// its list is the same guess.
#[test]
fn a_named_virtual_call_s_table_pointer_is_no_argument_as_a_guess() {
    let (text, guesses) = readable(
        "// assumes: microsoft_x64 at 5 calls with inferred arguments\n\
         uint64_t f(struct S *s, struct S *t) {\n\
         \x20   uint64_t *v1 = s->__vftable;\n\
         \x20   uint64_t v2 = s->__vftable->get(s, v1) /* arguments inferred */;\n\
         \x20   (*v1[3])(s, 3, v1, ?) /* arguments inferred */;\n\
         \x20   t->__vftable->set(t, v1) /* arguments inferred */;\n\
         \x20   s->__vftable->set(t, v1) /* arguments inferred */;\n\
         \x20   s->__vftable->set(s, v1, 5) /* arguments inferred */;\n\
         \x20   return v2;\n\
         }",
    );
    assert_eq!(guesses.count(Candidate::TablePointer), 2, "{text}");
    assert_eq!(
        text.lines().skip(4).take(5).collect::<Vec<_>>(),
        [
            "    uint64_t v2 = s->__vftable->get(s /*~ not passed: table pointer v1 */) /* arguments inferred */;",
            "    (*v1[3])(s, 3 /*~ not passed: table pointer v1, ? */) /* arguments inferred */;",
            // Another object's call, another object passed, and a value set
            // after the table.
            "    t->__vftable->set(t, v1) /* arguments inferred */;",
            "    s->__vftable->set(t, v1) /* arguments inferred */;",
            "    s->__vftable->set(s, v1, 5) /* arguments inferred */;",
        ]
    );
}

/// The same guess however loaded types spell the object: converted to the
/// structure that names the call, a member of another object, whose address
/// is passed, and a table variable declared before its load.
#[test]
fn a_table_pointer_is_no_argument_however_the_object_is_spelled() {
    let (text, guesses) = readable(
        "// assumes: microsoft_x64 at 12 calls with inferred arguments\n\
         void f(struct T *this, struct S *s, uint64_t *v2) {\n\
         \x20   uint64_t *v9;\n\
         \x20   uint64_t *v1 = ((struct S *)v2)->__vftable;\n\
         \x20   ((struct S *)v2)->__vftable->get(v2, v1) /* arguments inferred */;\n\
         \x20   ((struct R *)v2)->__vftable->step(v2, v1 /* r8=1? */) /* arguments inferred */;\n\
         \x20   uint64_t *v3 = this->path.__vftable;\n\
         \x20   (*v3[2])(&this->path, 3, v3) /* arguments inferred */;\n\
         \x20   this->path.__vftable->go(&this->path, v3) /* arguments inferred */;\n\
         \x20   (*v3[2])(this, v3) /* arguments inferred */;\n\
         \x20   this->path.__vftable->go(&this->path, v3, 5) /* arguments inferred */;\n\
         \x20   other->path.__vftable->go(&this->path, v3) /* arguments inferred */;\n\
         \x20   uint64_t *v4 = this->ops;\n\
         \x20   (*v4[2])(this, v4) /* arguments inferred */;\n\
         \x20   v9 = s->__vftable;\n\
         \x20   (*v9[2])(s, v9) /* arguments inferred */;\n\
         \x20   v9 = this->path.__vftable;\n\
         \x20   (*v9[2])(s, v9) /* arguments inferred */;\n\
         \x20   uint64_t *v5 = *(uint64_t **)&this->vftable;\n\
         \x20   (*v5[2])(this, v5) /* arguments inferred */;\n\
         \x20   uint64_t *v6 = *(uint64_t **)(v2 + 0x248);\n\
         \x20   (*v6[2])(v2 + 0x248, v6) /* arguments inferred */;\n\
         \x20   (*v6[2])(v2 + 0x24, v6) /* arguments inferred */;\n\
         }",
    );
    assert_eq!(guesses.count(Candidate::TablePointer), 7, "{text}");
    let calls: Vec<&str> = text
        .lines()
        .filter_map(|line| line.trim().strip_suffix(" /* arguments inferred */;"))
        .collect();
    assert_eq!(
        calls,
        [
            "((struct S *)v2)->__vftable->get(v2 /*~ not passed: table pointer v1 */)",
            "((struct R *)v2)->__vftable->step(v2 /*~ not passed: table pointer v1, r8=1? */)",
            "(*v3[2])(&this->path, 3 /*~ not passed: table pointer v3 */)",
            "this->path.__vftable->go(&this->path /*~ not passed: table pointer v3 */)",
            // The object the table is from is not passed: an ops table may be.
            "(*v3[2])(this, v3)",
            // A value set after it.
            "this->path.__vftable->go(&this->path, v3, 5)",
            // Another object's function.
            "other->path.__vftable->go(&this->path, v3)",
            // `t->ops->run(t, t->ops)`.
            "(*v4[2])(this, v4)",
            "(*v9[2])(s /*~ not passed: table pointer v9 */)",
            // By then the variable holds another object's table.
            "(*v9[2])(s, v9)",
            "(*v5[2])(this /*~ not passed: table pointer v5 */)",
            "(*v6[2])(v2 + 0x248 /*~ not passed: table pointer v6 */)",
            "(*v6[2])(v2 + 0x24, v6)",
        ],
        "{text}"
    );
}

#[test]
fn a_table_pointer_guess_reads_positions_by_the_function_s_convention() {
    // System V: RDX is the third position's own register, RSI the second's.
    let (text, guesses) = readable(
        "// assumes: sysv_amd64 at 2 calls with inferred arguments\n\
         uint64_t f(uint64_t *rdi, uint64_t rsi, uint64_t rdx) {\n\
         \x20   uint64_t *v1 = *(uint64_t **)rdi;\n\
         \x20   (*v1[1])(rdi, v1, rdx) /* arguments inferred */;\n\
         \x20   return (*v1[2])(rdi, v1, rsi) /* arguments inferred */;\n\
         }",
    );
    assert_eq!(guesses.count(Candidate::TablePointer), 1, "{text}");
    assert!(
        text.contains("(*v1[1])(rdi /*~ not passed: table pointer v1, rdx */)"),
        "{text}"
    );
    assert!(text.contains("(*v1[2])(rdi, v1, rsi)"), "{text}");
    // A text that names no convention: no guess.
    let (_, guesses) = readable(
        "uint64_t f(uint64_t *rcx) {\n\
         \x20   uint64_t *v1 = *(uint64_t **)rcx;\n\
         \x20   return (*v1[2])(rcx, v1) /* arguments inferred */;\n\
         }",
    );
    assert_eq!(guesses.count(Candidate::TablePointer), 0);
}

#[test]
fn a_table_assigned_again_is_no_table_pointer_guess() {
    for assignment in ["v1 = rcx;", "rcx = v2;"] {
        let (text, guesses) = readable(&format!(
            "// assumes: microsoft_x64 at 1 call with inferred arguments\n\
             uint64_t f(uint64_t *rcx, uint64_t *v2) {{\n\
             \x20   uint64_t *v1 = *(uint64_t **)rcx;\n\
             \x20   {assignment}\n\
             \x20   return (*v1[2])(rcx, v1) /* arguments inferred */;\n\
             }}"
        ));
        assert_eq!(guesses.count(Candidate::TablePointer), 0, "{text}");
        assert!(text.contains("(*v1[2])(rcx, v1)"), "{text}");
    }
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
        format!("    v1 = v1 + 1;\n{READ}"),
        format!("    }}\n{READ}"),
        format!("    f(1); (*p)(rcx);\n{READ}"),
    ] {
        let text = format!("void f(uint64_t rcx) {{\n{stays}\n}}");
        assert_eq!(readable(&text).0, text);
    }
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

#[test]
fn an_object_replaced_after_the_table_load_has_a_table_pointer_until_then() {
    let text = |between: &str| {
        readable(&format!(
            "// assumes: microsoft_x64 at 1 call with inferred arguments\n\
             uint64_t f(uint64_t *rcx) {{\n\
             \x20   v2 = sub_1000(rcx);\n\
             \x20   uint64_t *v1 = *(uint64_t **)v2;\n\
             {between}\
             \x20   v3 = (*v1[2])(v2, v1) /* arguments inferred */;\n\
             \x20   v2 = v3;\n\
             \x20   return v2;\n\
             }}"
        ))
    };
    let (shown, guesses) = text("");
    assert_eq!(guesses.count(Candidate::TablePointer), 1, "{shown}");
    let (shown, guesses) = text("    v2 = sub_3000(rcx);\n");
    assert_eq!(guesses.count(Candidate::TablePointer), 0, "{shown}");
    // Nor does a test between them, whichever way it goes on; behind the
    // block another object may have come in.
    let (shown, guesses) = text("    if (rcx[1] == 0) sub_3000(rcx);  // checked\n");
    assert_eq!(guesses.count(Candidate::TablePointer), 1, "{shown}");
    let (shown, guesses) = text("    if (rcx[1] == 0) {\n        v2 = sub_3000(rcx);\n    }\n");
    assert_eq!(guesses.count(Candidate::TablePointer), 0, "{shown}");
    let (shown, guesses) = text("L_1010:\n");
    assert_eq!(guesses.count(Candidate::TablePointer), 0, "{shown}");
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
