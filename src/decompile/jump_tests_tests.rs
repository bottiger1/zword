//! Expected texts are written by hand from what C runs: the same tests and
//! statements on every path, in the same order.

use super::super::tail_copies::apply;

const HEADER: &str = "uint32_t f(uint32_t a, uint32_t b) {";

fn function(body: &str) -> Vec<String> {
    let mut lines = vec![HEADER.to_owned()];
    lines.extend(body.lines().skip(1).map(str::to_owned));
    lines.push("}".to_owned());
    lines
}

/// `T`, too long to be written again.
const T: [&str; 7] = [
    "t(1);", "t(2);", "t(3);", "t(4);", "t(5);", "t(6);", "t(7);",
];

/// The lines of `before`, where `T` stands for [`T`].
fn text(before: &str) -> String {
    let mut out = String::new();
    for line in before.split_inclusive('\n') {
        match line.trim() {
            "T" => {
                let indent = &line[..line.len() - 2];
                out.extend(T.iter().map(|line| format!("{indent}{line}\n")));
            }
            _ => out.push_str(line),
        }
    }
    out
}

#[track_caller]
fn becomes(before: &str, after: &str) {
    let mut lines = function(&text(before));
    apply(&mut lines);
    assert_eq!(lines.join("\n"), function(&text(after)).join("\n"));
}

#[track_caller]
fn stays(body: &str) {
    becomes(body, body);
}

/// `if (a) { <statement>; if (<test>) goto L; r(); } else { L: T }`.
fn inner(statement: &str, test: &str) -> String {
    format!(
        "
    uint32_t v1, v2;
    v1 = g(a);
    if (a == 0) {{
        {statement}
        if ({test}) goto L_10;
        r(1);
    }} else {{
    L_10:
        T
    }}
    return v1;
"
    )
}

/// The same as one `if`: `before` stands in front of it.
fn joined(declared: &str, before: &str, test: &str) -> String {
    format!(
        "
    uint32_t {declared};
    v1 = g(a);
{before}    if ({test}) {{
        r(1);
    }} else {{
        T
    }}
    return v1;
"
    )
}

#[test]
fn a_test_in_the_other_arm_is_a_part_of_the_condition() {
    becomes(
        &inner("", "b == 0").replace("        \n", ""),
        &joined("v1, v2", "", "a == 0 && b != 0"),
    );
    // The label's arm first: `||`, and nothing is negated.
    becomes(
        "
    if (a != 0 && b != 0) {
    L_10:
        T
    } else {
        if (g(a) < 5) goto L_10;
        r(1);
    }
    return 0;
",
        "
    if ((a != 0 && b != 0) || g(a) < 5) {
        T
    } else {
        r(1);
    }
    return 0;
",
    );
    // The jump is the `else`, and there is no other code.
    becomes(
        "
    if (a != 0) {
        if (b == 0) {
            return 3;
        } else {
            goto L_10;
        }
    } else {
    L_10:
        T
    }
    return 0;
",
        "
    if (a != 0 && b == 0) {
        return 3;
    } else {
        T
    }
    return 0;
",
    );
}

/// `v2` is read by nothing else: the call takes its place, as what `v2` was.
#[test]
fn a_statement_only_the_test_reads_goes_into_it() {
    becomes(
        &inner("v2 = g(b);", "v2 == 0"),
        &joined("v1", "", "a == 0 && (uint32_t)g(b) != 0"),
    );
    becomes(
        &inner("uint8_t v3 = *(uint8_t*)(b + 4);", "(v3 & 4) != 0"),
        &joined(
            "v1, v2",
            "",
            "a == 0 && ((uint8_t)*(uint8_t*)(b + 4) & 4) == 0",
        ),
    );
    // An operation is one operand of the cast.
    becomes(
        &inner("uint8_t v3 = b + 4;", "v3 == 7"),
        &joined("v1, v2", "", "a == 0 && (uint8_t)(b + 4) != 7"),
    );
    // The last name of its line.
    becomes(
        "
    uint32_t v1;
    if (a == 0) goto L_10;
    v1 = h(b);
    if (v1 > 3) {
    L_10:
        T
    }
    return 0;
",
        "
    if (a == 0 || (uint32_t)h(b) > 3) {
        T
    }
    return 0;
",
    );
}

/// Something else reads what the statement assigns.
#[test]
fn a_statement_others_read_stays_an_assignment() {
    becomes(
        &inner("v1 = g(b);", "v1 == 0"),
        &joined("v1, v2", "", "a == 0 && (v1 = g(b)) != 0"),
    );
    // Twice in the test.
    becomes(
        &inner("v2 = g(b);", "v2 == 0 || v2 == 7"),
        &joined("v1, v2", "", "a == 0 && (v2 = g(b)) != 0 && v2 != 7"),
    );
    // Declared by the statement: in front of the `if` then.
    becomes(
        "
    if (a == 0) goto L_10;
    uint8_t *v3 = g(b);
    if (v3 == 0) {
    L_10:
        T
    } else {
        r(v3);
    }
    return v3;
",
        "
    uint8_t *v3;
    if (a == 0 || (v3 = g(b)) == 0) {
        T
    } else {
        r(v3);
    }
    return v3;
",
    );
    // Declared with a value: that line stays.
    becomes(
        &inner("v2 = g(b);", "v2 == 0").replace("v1, v2;", "v1;\n    uint32_t v2 = a;"),
        &joined("v1", "", "a == 0 && (v2 = g(b)) != 0")
            .replace("v1;\n    v1", "v1;\n    uint32_t v2 = a;\n    v1"),
    );
    // A remark names it.
    becomes(
        &inner("v2 = g(b);", "v2 == 0").replace("r(1);", "r(1 /* rdx=v2? */);"),
        &joined("v1, v2", "", "a == 0 && (v2 = g(b)) != 0").replace("r(1);", "r(1 /* rdx=v2? */);"),
    );
}

/// What the test does before it reads the variable, or what may be otherwise
/// after the call, keeps the statement in its place.
#[test]
fn a_statement_that_would_move_past_something_stays() {
    for test in [
        "*(uint32_t*)b == v2",
        "v2 == *(uint32_t*)b",
        "v2 == v1",
        "v2 == g_1234",
        "h(b) != 0 && v2 != 0",
        "b == 0 || v2 == 0",
        "g(v2) == 0",
        "v2 + v2 == 0",
        "*(uint32_t*)v2 == 0",
        "v2 == 0 ? a == 1 : b == 1",
    ] {
        stays(&inner("v2 = g(b);", test));
    }
    // Two statements, a store, a call alone, a remark of its own, a mark.
    for statement in [
        "v2 = g(b);\n        r(2);",
        "*(uint32_t*)b = 7;",
        "v2[1] = 7;",
        "v2 += 7;",
        "r(2);",
        "// partial: not decoded",
        "v2 = g(b); /*~*/",
        "v2 = g(b); r(3);",
        "extern uint32_t v2 = 4;",
        "uint32_t v3[2] = g(b);",
        "uint32_t (*v3)(uint32_t) = g(b);",
        "struct S v3 = g(b);",
        "pair_t v3 = g(b);",
        "static uint32_t v3 = g(b);",
        "uint32_t v3 = {0};",
        "v2 = h(b), g(b);",
        "uint32_t &v3 = g(b);",
        "const uint32_t v3 = g(b);",
    ] {
        let name = if statement.contains("v3") { "v3" } else { "v2" };
        stays(
            &inner(statement, &format!("{name} == 0"))
                .replace("return v1;", &format!("return {name};")),
        );
    }
    // A test with a remark behind the jump.
    stays(&inner("v2 = 3;", "v2 == 0").replace("goto L_10;", "goto L_10;  // note"));
}

/// `v3` is another variable around the `if`, or in the label's arm.
#[test]
fn a_declaration_does_not_leave_its_arm_for_another() {
    let text = inner("uint32_t v3 = g(b);", "v3 == 0").replace("r(1);", "r(v3);");
    stays(&text.replace("v1, v2;", "v1, v2, v3;"));
    stays(&text.replace("    return v1;", "    uint32_t v3 = 4;\n    return v3;"));
    // Two arms become one list, with one `v4` each.
    let two = inner("", "b == 0")
        .replace("        \n", "")
        .replace(" goto L_10;", " {\n            goto L_10;\n        } else {\n            uint32_t v4 = 3;\n            r(v4);\n        }");
    stays(&two.replace("        r(1);", "        uint32_t v4 = 5;\n        r(v4);"));
    stays(
        &two.replace("        r(1);", "        r(v4);")
            .replace("v1, v2;", "v1, v2, v4;"),
    );
    // Behind a label a declaration is no statement.
    stays(
        "
    while (g(b) != 0) {
        if (g(a) != 0) goto L_20;
    }
    r(9);
L_20:
    if (a == 0) goto L_10;
    uint32_t v3 = g(b);
    if (v3 == 0) {
    L_10:
        T
    }
    return v3;
",
    );
    // Behind an `else` nothing can be declared.
    stays(
        "
    if (b == 9) {
        r(2);
    } else if (a == 0) {
        uint32_t v3 = g(b);
        if (v3 == 0) goto L_10;
        r(v3);
    } else {
    L_10:
        T
    }
    return 0;
",
    );
}

#[test]
fn the_opposite_is_written_only_where_it_is_certain() {
    for (test, opposite) in [
        ("b == 0 || g(a) != 1", "a == 0 && b != 0 && g(a) == 1"),
        ("b == 0 && g(a) != 1", "a == 0 && (b != 0 || g(a) == 1)"),
        ("!(b == 0 || g(a) != 1)", "a == 0 && (b == 0 || g(a) != 1)"),
        ("(a | b) == 2", "a == 0 && (a | b) != 2"),
        ("!(uint8_t)g(a)", "a == 0 && (uint8_t)g(a)"),
        ("(uint8_t)g(a)", "a == 0 && !(uint8_t)g(a)"),
        ("!(v1 = b)", "a == 0 && (v1 = b)"),
        ("(v1 = b)", "a == 0 && !(v1 = b)"),
        ("a + b << 2 == 8", "a == 0 && a + b << 2 != 8"),
    ] {
        becomes(
            &inner("", test).replace("        \n", ""),
            &joined("v1, v2", "", opposite),
        );
    }
    for test in [
        "b | 1",
        "b, a == 0",
        "a = b == 0",
        "b == 0 ? a : b",
        "a += b",
        "a <<= b",
    ] {
        stays(&inner("", test).replace("        \n", ""));
    }
    // The first test has no certain opposite, so the second needs one.
    let ordered = |test| {
        inner("", test)
            .replace("        \n", "")
            .replace("(a == 0)", "(a > 3)")
    };
    stays(&ordered("b < 5"));
    stays(&ordered("b & 1 == 0"));
    becomes(&ordered("b != 5"), &joined("v1, v2", "", "a > 3 && b == 5"));
    for test in ["b < 5", "b & 1 == 0"] {
        becomes(
            &inner("", test).replace("        \n", ""),
            &format!(
                "
    uint32_t v1, v2;
    v1 = g(a);
    if (a != 0 || {test}) {{
        T
    }} else {{
        r(1);
    }}
    return v1;
"
            ),
        );
    }
    // Then the other one is.
    becomes(
        &inner("", "b < 5")
            .replace("        \n", "")
            .replace("        r(1);\n", ""),
        "
    uint32_t v1, v2;
    v1 = g(a);
    if (a != 0 || b < 5) {
        T
    }
    return v1;
",
    );
}

/// `!` and `||` of a class may be its own.
#[test]
fn a_test_that_may_be_of_a_class_joins_none() {
    for test in ["b->flag", "!b->flag", "*b", "g(a)", "b[2]", "v3", "a"] {
        stays(
            &inner("", test)
                .replace("        \n", "")
                .replace("    v1 = g(a);", "    struct S v3;\n    v1 = g(a);"),
        );
    }
    becomes(
        &inner("", "v3")
            .replace("        \n", "")
            .replace("    v1 = g(a);", "    bool v3 = g(a);"),
        &joined("v1, v2", "", "a == 0 && !v3").replace("    v1 = g(a);", "    bool v3 = g(a);"),
    );
}

/// Other jumps still find the label, which nothing doubles.
#[test]
fn another_jump_keeps_the_label() {
    becomes(
        "
    while (g(a) != 0) {
        if (h(a) == 4) goto L_10;
    }
    if (a == 0) goto L_10;
    if (b == 0) {
    L_10:
        T
    } else {
        r(1);
    }
    return 0;
",
        "
    while (g(a) != 0) {
        if (h(a) == 4) goto L_10;
    }
    if (a == 0 || b == 0) {
    L_10:
        T
    } else {
        r(1);
    }
    return 0;
",
    );
    // A label or a case between the two.
    stays(
        "
    if (a == 0) goto L_10;
L_20:
    if (b == 0) {
    L_10:
        T
        if (g(a) == 1) goto L_20;
    }
    return 0;
",
    );
}

/// Texts hold signs too, and a mark stays with its test.
#[test]
fn a_literal_and_a_remark_are_no_operators() {
    becomes(
        &inner("", "g(\") || (\", ')') /* a && b */ == 0").replace("        \n", ""),
        &joined(
            "v1, v2",
            "",
            "a == 0 && g(\") || (\", ')') /* a && b */ != 0",
        ),
    );
    becomes(
        &inner("v2 = g(b /*?*/);", "v2 /*~*/ == 0").replace("v2 /*~*/", "v2"),
        &joined("v1", "", "a == 0 && (uint32_t)g(b /*?*/) != 0"),
    );
}

/// `case` arms and loops around the tests, and joins of joins.
#[test]
fn joins_repeat_and_nest() {
    becomes(
        "
    switch (b) {
    case 1:
        if (a == 0) goto L_10;
        if (g(a) == 1) goto L_10;
        if (h(a) == 2) {
        L_10:
            T
        } else {
            r(1);
        }
        break;
    default:
        break;
    }
    return 0;
",
        "
    switch (b) {
    case 1:
        if (a == 0 || g(a) == 1 || h(a) == 2) {
            T
        } else {
            r(1);
        }
        break;
    default:
        break;
    }
    return 0;
",
    );
}

/// Each join looks at the whole text again.
#[test]
fn many_joins_take_no_time() {
    for (tests, lines) in [(8, 3900), (18, 3900), (64, 100)] {
        let mut body = String::from("\n");
        for at in 0..tests {
            body.push_str(&format!(
                "    if (g({at}) == 0) goto L_{at};\n    if (h({at}) == 0) {{\n    L_{at}:\n        r(1);\n    }}\n"
            ));
        }
        for line in 0..lines - 6 * tests.min(16) {
            body.push_str(&format!("    v{line} = g(v{line}, b) + 4;\n"));
        }
        let mut lines = function(&body);
        let start = std::time::Instant::now();
        apply(&mut lines);
        println!("{} lines {tests} jumps {:?}", lines.len(), start.elapsed());
        assert!(!lines.iter().any(|line| line.contains("goto")));
        assert!(start.elapsed().as_secs() < 5);
    }
}
