//! Tests of the bodies of functions declared `void /*~*/`.

use super::unread_text::{divides, drop_results, drop_unread_values, unread_assignments};

fn body(text: &str) -> Option<String> {
    let mut lines: Vec<String> = std::iter::once("void /*~*/ f() {")
        .chain(text.lines())
        .chain(["}"])
        .map(str::to_owned)
        .collect();
    drop_results(&mut lines, 0).then(|| lines[1..lines.len() - 1].join("\n"))
}

#[test]
fn a_leftover_threaded_through_joins_goes_with_the_arms_that_only_set_it() {
    let text = "    uint32_t v2;
    uint64_t v3;
    uint32_t v1 = 1;
    do {
        v2 = v1;
        v3 = sub_1000(v2);
        if (v2 == 7) {
            v3 = 0;
        } else {
            sub_2000(v2);
            uint64_t v5 = sub_3000(v2) /* arguments inferred */;
            if ((uint8_t)v5 == 0) {
                v3 = v5;
            } else if (v2 == 9) {
                sub_4000();
            }
            if (v2 == 8) v3 = v5;
        }
        v1 = v2 + 1;
    } while ((int32_t)(v2 + 1) <= 0x65);
    return /*?*/ v3;";
    assert_eq!(
        body(text).unwrap(),
        "    uint32_t v2;
    uint32_t v1 = 1;
    do {
        v2 = v1;
        sub_1000(v2);
        if (v2 != 7) {
            sub_2000(v2);
            uint64_t v5 = sub_3000(v2) /* arguments inferred */;
            if ((uint8_t)v5 == 0) {
            } else if (v2 == 9) {
                sub_4000();
            }
        }
        v1 = v2 + 1;
    } while ((int32_t)(v2 + 1) <= 0x65);"
    );
}

#[test]
fn what_the_function_reads_or_stores_stays() {
    // `v1` is read by the store: the return names it in a comment.
    assert_eq!(
        body("    uint64_t v1 = sub_1000();\n    g_5000 = v1;\n    return /*?*/ (uint64_t)v1;")
            .unwrap(),
        "    uint64_t v1 = sub_1000();\n    g_5000 = v1;\n    return /*~ v1 */;"
    );
    // A load no reader is left for was made for its effect, or is the
    // result after all: it stays, and the return names it.
    assert_eq!(
        body(
            "    extern uint64_t g_5000;\n    g_5000 = 1;\n    uint64_t v1 = g_5000;\n    \
             return /*?*/ v1;"
        )
        .unwrap(),
        "    extern uint64_t g_5000;\n    g_5000 = 1;\n    uint64_t v1 = g_5000;\n    \
         return /*~ v1 */;"
    );
    // Not even where the object is called like a helper of the printer's.
    let named = "    extern uint32_t __float_bits;\n    __float_bits = 1;\n    \
                 uint64_t v1 = __float_bits;\n    return /*?*/ v1;";
    assert_eq!(
        body(named).unwrap(),
        "    extern uint32_t __float_bits;\n    __float_bits = 1;\n    \
         uint64_t v1 = __float_bits;\n    return /*~ v1 */;"
    );
    // The address of one is no load.
    assert_eq!(
        body(
            "    uint64_t v1 = (uint64_t)&g_5000 + 8;\n    if (rcx == 0) v1 = (uint64_t)sub_1000;\n    \
             return /*?*/ v1;"
        )
        .unwrap(),
        ""
    );
    // Nor are a vtable's, a cast number and a place of the frame; a field
    // of a global is, and so is a pointer's target after a cast.
    for (value, stays) in [
        ("(uint64_t)&Shape<Point<2>>::vftable", false),
        ("(void *)0x100000000", false),
        ("frame.obj_c0.f_10 + local_18", false),
        ("(uint128_t)g_5000", false),
        ("(r13 & 0xffffffffffffff00) | (rsp - 8)", false),
        ("r16 + 1", true),
        ("(uint64_t)&g_5000[rcx]", true),
        ("*(uint32_t *)rcx", true),
        ("frame.obj_c0.f_10[rcx]", true),
        ("g_5000.f_8", true),
    ] {
        let line = format!("    uint64_t v1 = {value};");
        let left = body(&format!("{line}\n    return /*?*/ v1;")).unwrap();
        assert_eq!(left.contains(&line), stays, "{left}");
    }
    // A store through a variable is no assignment of it.
    assert_eq!(
        body("    uint64_t *v1 = sub_1000();\n    *v1 = 3;\n    return /*?*/ v1;").unwrap(),
        "    uint64_t *v1 = sub_1000();\n    *v1 = 3;\n    return /*~ v1 */;"
    );
    // A condition with a call keeps the call.
    assert_eq!(
        body("    uint64_t v1 = 2;\n    if (sub_1000() != 0) v1 = 3;\n    return /*?*/ v1;")
            .unwrap(),
        "    if (sub_1000() != 0) {\n    }"
    );
    // The arm left is taken where the condition was false.
    for (condition, left) in [("!(rcx > 5)", "rcx > 5"), ("rcx > 5", "!(rcx > 5)")] {
        assert_eq!(
            body(&format!(
                "    uint64_t v1;\n    if ({condition}) {{\n        v1 = 2;\n    }} else {{\n        \
                 v1 = 3;\n        sub_1000();\n    }}\n    return /*?*/ v1;"
            ))
            .unwrap(),
            format!("    if ({left}) {{\n        sub_1000();\n    }}")
        );
    }
    // The variables of a value that goes go with it; one also read stays.
    assert_eq!(
        body(
            "    uint64_t v1, v4;\n    v1 = 2;\n    v4 = rcx[3];\n    \
             uint64_t v2 = v1 + v4;\n    sub_1000(v4);\n    return /*?*/ v2;"
        )
        .unwrap(),
        "    uint64_t v4;\n    v4 = rcx[3];\n    sub_1000(v4);"
    );
}

#[test]
fn a_returned_call_becomes_a_statement() {
    assert_eq!(
        body("    if (rcx == 0) return /*?*/ sub_1000(rdx, \"a;b\");\n    return /*?*/ (*v1[2])(v1); /* tail call */")
            .unwrap(),
        "    if (rcx == 0) {\n        sub_1000(rdx, \"a;b\");\n        return;\n    }\n    \
         (*v1[2])(v1); /* tail call */"
    );
    // A call among operators, or in a choice, is not read.
    assert_eq!(body("    return /*?*/ sub_1000() + 1;"), None);
    assert_eq!(
        body("    return /*?*/ rcx != 0 ? sub_1000() : sub_2000();"),
        None
    );
    assert_eq!(body("    return /*?*/ sub_1000()[2];"), None);
}

#[test]
fn a_label_keeps_a_statement() {
    assert_eq!(
        body("    uint64_t v1;\n    if (rcx != 0) {\n        sub_1000();\n    label_1:\n        v1 = 2;\n    }\n    return /*?*/ v1;")
            .unwrap(),
        "    if (rcx != 0) {\n        sub_1000();\n    label_1:\n        ;\n    }"
    );
    assert_eq!(
        body("    sub_1000();\nlabel_2:\n    return /*?*/ 0;").unwrap(),
        "    sub_1000();\nlabel_2:\n    return /*~ 0 */;"
    );
}

#[test]
fn a_condition_turned_round_keeps_its_meaning() {
    for (condition, other) in [
        ("v1 == 0", "v1 != 0"),
        ("(uint8_t)sub_1(a == b) != 0", "(uint8_t)sub_1(a == b) == 0"),
        ("v1 < v2", "!(v1 < v2)"),
        ("a == 1 && b == 2", "!(a == 1 && b == 2)"),
        ("a == b == c", "!(a == b == c)"),
        ("a != 0 ? b : c", "!(a != 0 ? b : c)"),
        ("v1", "!v1"),
        ("!v1", "v1"),
    ] {
        let text = format!(
            "    uint64_t v9;\n    if ({condition}) {{\n        v9 = 1;\n    }} else {{\n        \
             sub_1000();\n    }}\n    return /*?*/ v9;"
        );
        assert_eq!(
            body(&text).unwrap(),
            format!("    if ({other}) {{\n        sub_1000();\n    }}")
        );
    }
}

fn left(text: &str) -> String {
    let mut lines: Vec<String> = std::iter::once("uint64_t f(uint64_t *rcx) {")
        .chain(text.lines())
        .chain(["}"])
        .map(str::to_owned)
        .collect();
    drop_unread_values(&mut lines);
    lines[1..lines.len() - 1].join("\n")
}

#[test]
fn values_nothing_reads_go() {
    assert_eq!(
        left(
            "    uint64_t v1, v2;
    uint128_t v3 = (uint128_t)(uint32_t)_mm_cvtsi128_si32(_mm_srli_si128(_mm_castps_si128(v7), 12));
    uint128_t v4 = *(uint128_t*)&g_5000 /* 0x5000 */;
    v2 = v9 + v1 * 2;
    g_6000 = v9;
    return v1;"
        ),
        "    uint64_t v1;\n    g_6000 = v9;\n    return v1;"
    );
    // A load may be a volatile read, a call acts, a global keeps its store,
    // and a value read anywhere (its own address, a loop's step) stays.
    let kept = "    uint32_t v1 = rcx[2];
    uint32_t v2 = *(uint32_t*)rcx;
    uint32_t v3 = g_5000;
    sub_1000();
    uint32_t v5 = 0;
    sub_2000(&v5);
    uint64_t v6 = rcx->field_8;
    for (v7 = 0; v8 < 3; v7 = v7 + 1) {
    }
    v9 = v9 + 1;
    g_6000 = 1;
    uint128_t v10 = _mm_loadu_si128(v8);
    return 0;";
    assert_eq!(left(kept), kept);
    // A call without its result.
    assert_eq!(
        left("    uint64_t v1 = sub_1000(rcx);\n    return 0;"),
        "    sub_1000(rcx);\n    return 0;"
    );
}

#[test]
fn the_bits_above_a_byte_go_where_only_the_byte_is_read() {
    let text = "    uint64_t v1, v2;
    if (rcx[1] != 0) {
        v2 = 3;
        v1 = (v2 & 0xffffffffffffff00) | 1;
    } else {
        v1 = (v4 & 0xffffffffffffff00) | (rcx[2] == 0);
    }
    if ((uint8_t)v1 != 0) sub_1000();
    return 0;";
    assert_eq!(
        left(text),
        "    uint64_t v1;
    if (rcx[1] != 0) {
        v1 = 1;
    } else {
        v1 = (rcx[2] == 0);
    }
    if ((uint8_t)v1 != 0) sub_1000();
    return 0;"
    );
    // One wide reader, and nothing changes.
    let wide = text.replace("return 0;", "return v1;");
    assert_eq!(left(&wide), wide);
    // Nor where the bits above come from memory: the load has an effect.
    let loaded = text.replace("v4 &", "rcx[3] &");
    assert!(left(&loaded).contains("v1 = (rcx[3] & 0xffffffffffffff00) | (rcx[2] == 0);"));
    // An element of an array is no low byte of its address.
    let element = text.replace("(uint8_t)v1 ", "(uint8_t)v1[2] ");
    assert_eq!(left(&element), element);
}

/// The test is made on memory: it stays, with nothing left to do.
#[test]
fn a_variable_only_the_left_out_bits_name_goes() {
    assert_eq!(
        left(
            "    uint64_t v5;
    v5 = unknown_rdx_1000;
    if (rcx[1] != 0) {
        v5 = v6;
    }
    sub_1000(rcx, 1 /*~ low byte; upper bits of v5 kept */) /* arguments inferred */;
    sub_2000(v6);"
        ),
        "    if (rcx[1] != 0) {
    }
    sub_1000(rcx, 1 /*~ low byte */) /* arguments inferred */;
    sub_2000(v6);"
    );
}

/// The table entry a `switch` jumps by is read for the jump: with the
/// variable read by nothing it goes, a load that stands anywhere else does
/// not.
#[test]
fn the_entry_of_a_jump_table_is_read_for_the_jump() {
    let text = |next: &str| -> Vec<String> {
        [
            "uint64_t f(uint64_t rcx) {",
            "    uint32_t v1 = (uint32_t)rcx;",
            "    uint64_t v2 = (uint64_t)g_18019554c[(uint64_t)(int32_t)v1] + 0x180000000;",
            next,
            "    case 1:",
            "        return 7;",
            "    }",
            "    return 3;",
            "}",
        ]
        .map(str::to_owned)
        .to_vec()
    };
    let lines = |next: &str| {
        unread_assignments(&text(next), &[])
            .into_iter()
            .collect::<Vec<_>>()
    };
    assert_eq!(lines("    switch (v1) {"), [2]);
    assert_eq!(lines("    switch ((uint32_t)rcx) {"), [0; 0]);
    assert_eq!(lines("    if (v1 == 1) {"), [0; 0]);
}

/// A parameter keeps the name its prototype gives it: reading one reads no
/// memory, unless it is a reference.
#[test]
fn a_parameter_a_prototype_names_is_no_load() {
    let lines = |header: &str| {
        let text = [
            header,
            "    uint64_t v1;",
            "    if ((uint32_t)kind > 5) {",
            "        v1 = kind;",
            "    } else {",
            "        v1 = (uint64_t)g_18019554c[(uint64_t)(uint32_t)kind] + 0x180000000;",
            "        switch ((uint32_t)kind) {",
            "        }",
            "    }",
            "}",
        ]
        .map(str::to_owned);
        unread_assignments(&text, &[])
            .into_iter()
            .collect::<Vec<_>>()
    };
    assert_eq!(lines("void f(struct s *p, uint64_t kind) {"), [3, 5]);
    assert_eq!(lines("void f(struct s *p, long long &kind) {"), [0; 0]);
    assert_eq!(lines("void f(struct s *p) {"), [0; 0]);
}

/// The table of a `switch` in a code section prints by its distance from the
/// image's header.
#[test]
fn a_jump_table_in_code_is_read_to_jump() {
    let lines = |entry: &str| {
        let text = [
            "void f(uint64_t rcx) {",
            "    uint64_t v1;",
            entry,
            "    switch ((uint32_t)rcx) {",
            "    }",
            "}",
        ]
        .map(str::to_owned);
        unread_assignments(&text, &[])
            .into_iter()
            .collect::<Vec<_>>()
    };
    let entry = "    v1 = (uint64_t)*(uint32_t*)(v2 * 4 + ((uint64_t)&__ImageBase + 0x1160) \
                 /* 0x180001160 */) + (uint64_t)&__ImageBase /* 0x180000000 */;";
    let selector = entry.replace("v2", "(uint64_t)(uint32_t)rcx");
    assert_eq!(lines(&selector), [2]);
    // Another value's entry, and memory that is no table of the image.
    assert_eq!(lines(entry), [0; 0]);
    let object = selector.replace("(uint64_t)&__ImageBase + 0x1160", "v3 + 0x1160");
    assert_eq!(lines(&object), [0; 0]);
}

/// The whole text of `f` with parameters `list`, as [`left`] takes it.
fn left_with(list: &str, text: &str) -> String {
    let mut lines: Vec<String> = std::iter::once(format!("void f({list}) {{"))
        .chain(text.lines().map(str::to_owned))
        .chain(["}".to_owned()])
        .collect();
    drop_unread_values(&mut lines);
    lines.join("\n")
}

#[test]
fn a_copy_nothing_reads_goes_and_one_read_on_a_way_stays() {
    // v2 is set on both arms and read on neither.
    assert_eq!(
        left_with(
            "uint64_t rcx, uint64_t r8",
            "    if (rcx == 0) {
        v2 = r8;
        sub_1000(1);
    } else {
        v2 = rcx;
        sub_1000(2);
    }
    return;"
        ),
        "void f(uint64_t rcx) {
    if (rcx == 0) {
        sub_1000(1);
    } else {
        sub_1000(2);
    }
    return;
}"
    );
    // One converted to another pointer is a copy too.
    assert_eq!(
        left_with(
            "struct S *s, uint64_t k",
            "    uint32_t *v1 = (uint32_t *)k;
    sub_1000(v1);
    if (k > 3) {
        v1 = (uint32_t *)s;
        sub_1000(1);
    } else {
        sub_1000(v1);
    }
    return;"
        ),
        "void f(struct S *s, uint64_t k) {
    uint32_t *v1 = (uint32_t *)k;
    sub_1000(v1);
    if (k > 3) {
        sub_1000(1);
    } else {
        sub_1000(v1);
    }
    return;
}"
    );
    // The loop reads what its last round set; a variable whose address is
    // taken may be read by the call.
    for kept in [
        "    while (rcx != 0) {
        sub_1000(v2);
        v2 = r8;
    }",
        "    v2 = r8;
    sub_1000(&v2);",
    ] {
        assert_eq!(
            left_with("uint64_t rcx, uint64_t r8", kept),
            format!("void f(uint64_t rcx, uint64_t r8) {{\n{kept}\n}}")
        );
    }
}

#[test]
fn a_constant_nothing_reads_goes_and_one_read_on_a_way_stays() {
    assert_eq!(
        left_with(
            "uint64_t rcx",
            "    if (rcx == 0) {
        v2 = 0;
        v3 = 0xffffffff;
    } else {
        v2 = sub_1000(1);
        v3 = v2 + 1;
    }
    return v3;"
        ),
        "void f(uint64_t rcx) {
    if (rcx == 0) {
        v3 = 0xffffffff;
    } else {
        v2 = sub_1000(1);
        v3 = v2 + 1;
    }
    return v3;
}"
    );
    // Read behind the `if`, and by the next round of the loop.
    for kept in [
        "    if (rcx == 0) {
        v2 = 0;
    } else {
        v2 = sub_1000(1);
    }
    return v2;",
        "    while (rcx != 0) {
        sub_1000(v2);
        v2 = 0;
    }",
    ] {
        assert_eq!(
            left_with("uint64_t rcx", kept),
            format!("void f(uint64_t rcx) {{\n{kept}\n}}")
        );
    }
}

#[test]
fn a_note_names_the_register_where_only_it_names_the_value() {
    // v3 and v4 hold values for nothing but the notes.
    assert_eq!(
        left_with(
            "uint64_t rcx, uint64_t rdx, uint64_t r8",
            "    if (rcx == 0) {
        v3 = r8;
    } else {
        v3 = rdx >> 31;
    }
    sub_1000(rcx /*~ not read by the callee: rdx rcx, r8 v3 */);"
        ),
        "void f(uint64_t rcx, uint64_t rdx) {
    if (rcx == 0) {
    } else {
    }
    sub_1000(rcx /*~ not read by the callee: rdx rcx, r8 */);
}"
        .replace("    if (rcx == 0) {\n    } else {\n    }\n", "")
        .replace(", uint64_t rdx", "")
    );
    // Another call takes it: the note still says what the register holds.
    let kept = "    v3 = rcx * 2;
    sub_1000(rcx /*~ not read by the callee: rdx v3 */);
    sub_2000(v3);";
    assert_eq!(
        left_with("uint64_t rcx", kept),
        format!("void f(uint64_t rcx) {{\n{kept}\n}}")
    );
    // What a parameter's own note names is still a value of the function's.
    let kept = "    sub_1000(rcx /*~ not read by the callee: rdx */);";
    assert_eq!(
        left_with("uint64_t rcx, uint64_t rdx", kept),
        format!("void f(uint64_t rcx, uint64_t rdx) {{\n{kept}\n}}")
    );
}

#[test]
fn the_entry_of_a_jump_table_nothing_reads_goes_with_its_switch() {
    // The row of the first of two tables, of bytes or 16-bit words, read for
    // the jump alone.
    let table = "((uint64_t)&__ImageBase + 0x6000) /* 0x180006000 */)";
    let switch = "    switch (v1) {
    case 0:
        return 1;
    case 1:
        return 2;
    }
    return 3;";
    let declared = "    uint32_t v1; uint64_t v2;\n    v1 = rcx;";
    let after = left(&format!("{declared}\n{switch}"));
    for entry in [
        format!("*(uint8_t*)((uint64_t)(int32_t)v1 + {table}"),
        format!("*(uint16_t*)((uint64_t)(int32_t)v1 * 2 + {table}"),
    ] {
        assert_eq!(
            left(&format!("{declared}\n    v2 = {entry};\n{switch}")),
            after,
            "{entry}"
        );
        // Read later, of another index, or with no `switch` behind it.
        let read = switch.replace("return 3", "return v2");
        let text = format!("{declared}\n    v2 = {entry};\n{read}");
        assert_eq!(left(&text), text);
        let other = entry.replace("v1", "v3");
        let text = format!("{declared}\n    v2 = {other};\n{switch}");
        assert_eq!(left(&text), text);
        let text = format!("{declared}\n    v2 = {entry};\n    sub_1000();\n{switch}");
        assert_eq!(left(&text), text);
    }
    // Not the table alone: the load through `rcx` stays.
    let text =
        format!("{declared}\n    v2 = *(uint8_t*)((uint64_t)*(uint32_t*)v1 + {table};\n{switch}");
    assert_eq!(left(&text), text);
}

/// `v1 = x;` through `float &v1` is a store the caller sees.
#[test]
fn what_a_reference_called_as_a_value_names_stays() {
    let lines = [
        "void f(const float *rcx, float &v0, struct Pair *const &v1) {",
        "    float v2 = rcx[0];",
        "    v0 = rcx[1] * 3.0f;",
        "    v1 = v2 * rcx[2];",
        "    float v3 = v2 + v2;",
        "    return;",
        "}",
    ]
    .map(str::to_owned);
    let mut out = lines.to_vec();
    drop_unread_values(&mut out);
    // The text's own `v3` goes.
    let mut expected = lines.to_vec();
    expected.remove(4);
    assert_eq!(out, expected);
}

/// The bits of a number are a value: a variable that holds them and is not
/// read goes, one whose value a call makes keeps the call.
#[test]
fn the_unread_bits_of_a_number_go() {
    let lines = [
        "void f(float *rcx) {",
        "    uint128_t v1 = (uint128_t)__float_bits(-0.0f /* 0x2000 */);",
        "    uint32_t v2 = __float_bits(g(1.0f));",
        "    rcx[0] = 1.0f;",
        "}",
    ]
    .map(str::to_owned);
    let mut out = lines.to_vec();
    drop_unread_values(&mut out);
    assert!(!out.contains(&lines[1]), "{out:?}");
    assert!(out.iter().any(|line| line.contains("g(1.0f)")), "{out:?}");
}

/// A variable of a type that is written around its name is declared like any
/// other: the call stays without its result, and a pointer that is called or
/// handed on is read.
#[test]
fn an_unread_pointer_to_a_function_goes() {
    assert_eq!(
        left(
            "    void (__cdecl *v1)(struct T *, int) = give(rcx, 3);
    int (*v2)(void) = take(rcx);
    sub_1000();"
        ),
        "    give(rcx, 3);
    take(rcx);
    sub_1000();"
    );
    for read in [
        "    int (*v1)(int) = give(rcx);
    v1(4);",
        "    int (*v1)(int) = give(rcx);
    (*v1)(4);",
        "    int (*v1)(int) = give(rcx);
    sub_1000(v1);",
    ] {
        assert_eq!(left(read), read);
    }
}

/// `mov al, cl` before a return that shows AL alone: the byte put into the
/// register is read by nothing, though another value of the variable is.
#[test]
fn a_byte_put_into_a_register_no_line_reads_goes() {
    let text = |next: &str| {
        [
            "bool f(struct s *p, uint64_t rdx) {",
            "    uint64_t v1;",
            "    uint8_t v2 = rdx & 7;",
            "    v1 = (rdx & 0xffffffffffffff00) | v2;",
            next,
            "    v1 = p->size;",
            "    return v1 == rdx;",
            "}",
        ]
        .map(str::to_owned)
    };
    let lines = |text: &[String]| {
        unread_assignments(text, &[])
            .into_iter()
            .collect::<Vec<_>>()
    };
    assert_eq!(lines(&text("    if (v2 == 4) return true;")), [3]);
    // Read on one way, and a byte from memory, which may be a volatile read.
    assert_eq!(lines(&text("    if (v2 == 4) return v1 == rdx;")), [0; 0]);
    let mut loaded = text("    if (v2 == 4) return true;");
    loaded[3] = "    v1 = (rdx & 0xffffffffffffff00) | p->kind;".to_owned();
    assert_eq!(lines(&loaded), [0; 0]);
}

/// The types applied to a text put the variables of several types on one
/// line. Each is as unread as on a line of its own.
#[test]
fn a_variable_declared_beside_another_type_is_unread_all_the_same() {
    let text = |declared: &str, last: &str| -> Vec<String> {
        [
            "int32_t f(struct List *l, int32_t n) {",
            declared,
            "    if (n > 4) {",
            "        v6 = n >> 31;",
            "        v7 = take(n);",
            "    } else {",
            "        v6 = 0;",
            "        v7 = 0;",
            "    }",
            "    l->items = v7;",
            last,
            "}",
        ]
        .map(str::to_owned)
        .to_vec()
    };
    for declared in [
        "    uint64_t v6; struct Pair<int,Item *> **v7;",
        "    struct Item *v7, *v8; uint64_t v6;",
    ] {
        let lines = text(declared, "    return n;");
        let gone: Vec<usize> = unread_assignments(&lines, &[]).into_iter().collect();
        assert_eq!(gone, [3, 6], "{declared}");
        let lines = text(declared, "    return v6;");
        assert!(unread_assignments(&lines, &[]).is_empty(), "{declared}");
    }
}

/// What the readable view shows of such a line: a line for each type.
#[test]
fn each_type_is_declared_on_a_line_of_its_own() {
    use super::guesses::{Guesses, apply};
    let mut lines: Vec<String> = [
        "int32_t f(struct List *l, int32_t n) {",
        "    uint64_t v5, v6; struct Pair<int,Item *> **v7;",
        "    for (v5 = 0; v5 < n; v5 = v5 + 1) {",
        "        v6 = n >> 31;",
        "        v7 = take(v5);",
        "        l->items = v7; l->count = v5;",
        "        give(v7); return 1;",
        "    }",
        "    return n;",
        "}",
    ]
    .map(str::to_owned)
    .to_vec();
    apply(&mut lines, true, &Guesses::default());
    let text = lines.join("\n");
    assert!(
        text.contains("    uint64_t v5;\n    struct Pair<int,Item *> **v7;\n"),
        "{text}"
    );
    // No variable of these: statements stay as they stand.
    for kept in [
        "    for (v5 = 0; v5 < n; v5++) {",
        "        l->items = v7; l->count = v5;",
        "        give(v7); return 1;",
    ] {
        assert!(text.contains(kept), "{text}");
    }
    assert!(!text.contains("v6"), "{text}");
}

/// A name may start like a number in hexadecimal (`Count`): dividing by it
/// may trap, which a test that is left out would have shown.
#[test]
fn a_divisor_whose_name_starts_like_a_number_is_no_constant() {
    for text in ["v1 / 8", "v1 % 0x1f", "v1 / 0xffU", "v1 / 10 / 3"] {
        assert!(!divides(text), "{text}");
    }
    for text in [
        "v1 / Count",
        "v1 % F_1",
        "v1 / v2",
        "v1 / 0",
        "v1 / 0x0",
        "v1 / -1",
        "v1 / 8 / Each",
    ] {
        assert!(divides(text), "{text}");
    }
}

/// What the readable view makes of a body with calls whose results are given
/// to variables.
fn dropped(text: &str, behind: &str) -> String {
    let mut lines: Vec<String> = std::iter::once("void f(uint64_t rcx, uint64_t *rdx) {")
        .chain(text.lines())
        .chain(["}"])
        .chain(behind.lines())
        .map(str::to_owned)
        .collect();
    drop_unread_values(&mut lines);
    let end = lines.iter().position(|line| line == "}").unwrap();
    lines[1..end].join("\n")
}

#[test]
fn a_call_whose_result_nothing_reads_is_a_statement() {
    // `v4` has no reader; the notes behind the statements stay.
    assert_eq!(
        dropped(
            "    uint64_t v4;
    if (rcx != 0) {
        v4 = ns::Merge_2(rcx, *rdx); /* ns::Merge_2: void ns::Merge(int) at 0x1000 */
    } else {
        v4 = ns::Other(*rdx, rcx);
    }",
            ""
        ),
        "    if (rcx != 0) {
        ns::Merge_2(rcx, *rdx); /* ns::Merge_2: void ns::Merge(int) at 0x1000 */
    } else {
        ns::Other(*rdx, rcx);
    }"
    );
    // Another value takes its place before the read; the variable is declared
    // where it gets that.
    assert_eq!(
        dropped(
            "    uint64_t v1 = f<a::B, 2>(rcx);
    struct a::T *v2 = (struct a::T *)a::g(rcx);
    v1 = (**(uint64_t*)(*rdx + 0x18))(rdx);  // virtual
    if (rcx == 4) v1 = h(1);
    v1 = h(rcx);
    v2 = a::g(2);
    if ((uint8_t)v1 != 0) k(v2);",
            ""
        ),
        "    f<a::B, 2>(rcx);
    a::g(rcx);
    (**(uint64_t*)(*rdx + 0x18))(rdx);  // virtual
    if (rcx == 4) h(1);
    uint64_t v1 = h(rcx);
    struct a::T *v2 = a::g(2);
    if ((uint8_t)v1 != 0) k(v2);"
    );
}

#[test]
fn a_call_whose_result_something_may_read_stays_assigned() {
    for (text, behind) in [
        // The next pass of the loop reads it.
        (
            "    uint64_t v1 = 0;
    do {
        if (v1 == 3) h(0);
        v1 = f(rcx);
    } while (k(rcx));",
            "",
        ),
        // One arm keeps it.
        (
            "    uint64_t v1 = f(rcx);
    if (rcx == 2) {
        v1 = f(3);
    }
    g(v1);",
            "",
        ),
        (
            "    uint64_t v1 = f(rcx);
    if (rcx == 2) v1 = f(3);
    g(v1);",
            "",
        ),
        // So does a way through a label.
        (
            "    uint64_t v1;
    v1 = f(rcx);
    if (rcx == 2) goto L_1;
    v1 = f(3);
L_1:
    g(v1);",
            "",
        ),
        // It is read through its address, or by a note.
        (
            "    uint64_t v1;
    uint64_t *v2 = &v1;
    v1 = f(rcx);
    g(*v2);",
            "",
        ),
        (
            "    uint64_t v1;
    v1 = f(rcx);
    return /*~ v1 */;",
            "",
        ),
        // The register may be what a handler reads.
        (
            "    uint64_t v1;
    v1 = f(rcx);
    g(rcx);
    v1 = f(2);
    g(v1);",
            "void landing_pad_1010() {\n    g(rbx);\n}",
        ),
        // No call alone: a helper of the text's own, a sum, a load.
        (
            "    uint64_t v1;
    v1 = __result_rdx();
    v1 = f(rcx) + *rdx;
    v1 = *rdx;",
            "",
        ),
    ] {
        assert_eq!(dropped(text, behind), text);
    }
    // The variable is read in an inner block of the one it is declared in:
    // the declaration cannot go there.
    let text = "    uint64_t v1 = f(rcx);
    if (rcx == 2) {
        v1 = f(3);
        g(v1);
    }";
    assert_eq!(dropped(text, ""), text);
}

#[test]
fn a_function_pointer_in_brackets_is_no_cast() {
    // `(v2)(rcx)` calls `v2`.
    assert_eq!(
        dropped(
            "    uint64_t v1;
    v1 = ((uint64_t (*)(uint64_t))rcx)(rcx);
    v1 = (*v2)(rcx);
    v1 = (uint32_t)(**(uint64_t*)rcx)(rcx);",
            ""
        ),
        "    ((uint64_t (*)(uint64_t))rcx)(rcx);
    (*v2)(rcx);
    (**(uint64_t*)rcx)(rcx);"
    );
}

#[test]
fn a_line_that_ends_with_a_return_ends_the_run() {
    let text = |last: &str| {
        format!(
            "    uint64_t v1 = rcx[1];
    if (v1 == 0) {{
        sub_1000(rcx); return; /* tail call */
    }}
    uint32_t v2 = rcx[2];
    v1 = v2;
    g_6000 = v2;{last}"
        )
    };
    // The only reader stands before the copy.
    assert_eq!(left(&text("")), text("").replace("\n    v1 = v2;", ""));
    // The call before the `return;` reads it.
    let read = text("\n    sub_1100(v1); return; /* tail call */");
    assert_eq!(left(&read), read);
    let read = text("\n    if (v2 == 3) {\n        sub_1100(v1); return;\n    }");
    assert_eq!(left(&read), read);
}

#[test]
fn a_lane_of_a_vector_reads_no_memory() {
    let lines = |header: &str| {
        let text = [
            header,
            "    __m128 v1, v2;",
            "    float v3 = v1[1];",
            "    float v4 = ((__m128)xmm0)[1];",
            "    v2 = (__m128)x;",
            "}",
        ]
        .map(str::to_owned);
        unread_assignments(&text, &[])
            .into_iter()
            .collect::<Vec<_>>()
    };
    assert_eq!(lines("void f(uint128_t x) {"), [2, 3, 4]);
    // An index does, through a pointer or of an object of the program.
    let unread = |body: &str| left(&format!("    {body}\n    g_6000 = 1;"));
    for load in [
        "uint32_t v1 = v2[1];",
        "float v1 = ((__m128*)rcx)[1];",
        "float v1 = rcx->v2[1];",
    ] {
        let text = unread(&format!("__m128 v2 = rdx;\n    {load}"));
        assert_eq!(text.contains(load), !load.contains("= v2"), "{text}");
    }
    let load = "uint32_t *v2 = rcx + 1;\n    uint32_t v1 = v2[1];";
    assert!(unread(load).contains(load));
}
