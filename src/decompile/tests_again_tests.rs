//! Expected texts are written by hand from what C runs: `b` where it ran,
//! then `T` where the old text came to its label, else `W`.

use super::super::equal_ends::apply;
use super::super::truth::Bools;

const HEAD: &str = "uint32_t f(uint32_t a, uint32_t b, struct s *p) {";

fn function(body: &str) -> String {
    format!("{HEAD}{body}\n}}")
}

#[track_caller]
fn becomes(before: &str, after: &str) {
    let mut lines: Vec<String> = function(before).lines().map(str::to_owned).collect();
    apply(&mut lines, &Bools::default());
    assert_eq!(lines.join("\n"), function(after));
}

#[track_caller]
fn stays(body: &str) {
    becomes(body, body);
}

const PLAIN: &str = "
    if (a != 0) {
        g(1);
        if (h(b) == 0) goto L_1;
    } else {
    L_1:
        k(1);
        k(2);
    }
    k(3);";

#[test]
fn the_first_test_stands_twice() {
    becomes(
        PLAIN,
        "
    if (a != 0) g(1);
    if (a == 0 || h(b) == 0) {
        k(1);
        k(2);
    }
    k(3);",
    );
    // The arms the other way round, with something before the label and
    // something behind the jump.
    becomes(
        "
    if (a > 7) {
        g(2);
    L_1:
        k(1);
        k(2);
    } else {
        g(1);
        if (h(b) == 0) goto L_1;
        k(4);
    }",
        "
    if (a > 7) {
        g(2);
    } else {
        g(1);
    }
    if (a > 7 || h(b) == 0) {
        k(1);
        k(2);
    } else {
        k(4);
    }",
    );
    // Two jumps in a row.
    becomes(
        &PLAIN.replace(
            "        if (h(b) == 0) goto L_1;\n",
            "        if (h(b) == 0) goto L_1;\n        if (h(a) == 0) goto L_1;\n",
        ),
        "
    if (a != 0) g(1);
    if (a == 0 || h(b) == 0 || h(a) == 0) {
        k(1);
        k(2);
    }
    k(3);",
    );
}

#[test]
fn what_an_arm_declares_and_the_second_test_reads_goes_above() {
    becomes(
        "
    uint32_t v1;
    if (p != 0) {
        uint32_t v2 = g(1);
        struct s *v3 = p->next;
        uint32_t v4 = g(v2);
        h(v4);
        if (v2 == 0) goto L_1;
        v1 = v3->x;
    } else {
        uint32_t v5 = g(2);
    L_1:
        v1 = 2;
        k(2);
    }
    return v1;",
        "
    uint32_t v1, v2;
    struct s *v3;
    if (p != 0) {
        v2 = g(1);
        v3 = p->next;
        uint32_t v4 = g(v2);
        h(v4);
    } else {
        uint32_t v5 = g(2);
    }
    if (p == 0 || v2 == 0) {
        v1 = 2;
        k(2);
    } else {
        v1 = v3->x;
    }
    return v1;",
    );
    // An object is not made by an assignment, and two variables have one name.
    let with = |line: &str| {
        PLAIN
            .replace(
                "        g(1);\n",
                &format!("        {line}\n        g(1);\n"),
            )
            .replace("h(b) == 0", "h(v2) == 0")
    };
    stays(&with("struct s v2 = g(1);"));
    stays(&with("uint32_t v2[4];"));
    stays(&with("uint32_t &v2 = b;"));
    stays(
        &(with("uint32_t v2 = g(1);")
            + "\n    if (b != 0) {\n        uint32_t v2 = g(7);\n        k(v2);\n    }"),
    );
}

/// A short `T` is written twice instead, whatever `a` is.
#[test]
fn one_short_statement_stands_in_both_arms() {
    let short = |test: &str| {
        PLAIN
            .replace("a != 0", test)
            .replace("        k(1);\n        k(2);\n", "        k(1);\n")
    };
    for test in ["a != 0", "h(a) != 0"] {
        becomes(
            &short(test),
            &format!(
                "
    if ({test}) {{
        g(1);
        if (h(b) == 0) k(1);
    }} else {{
        k(1);
    }}
    k(3);"
            ),
        );
    }
    becomes(
        "
    if (a > 7) {
        g(2);
    L_1:
        return 3;
    } else {
        g(1);
        if (h(b) == 0) goto L_1;
        k(4);
        k(5);
    }
    return 4;",
        "
    if (a > 7) {
        g(2);
        return 3;
    } else {
        g(1);
        if (h(b) == 0) return 3;
        k(4);
        k(5);
    }
    return 4;",
    );
    // `v2` of the statement is another variable in the first arm.
    let two = short("h(a) != 0").replace("k(1);", "k(v2);").replace(
        "        g(1);",
        "        uint32_t v2 = g(1);\n        g(v2);",
    );
    stays(&format!("\n    uint32_t v2 = g(8);{two}"));
}

/// Behind a `W` that leaves, `T` can follow the `if`.
#[test]
fn a_rest_that_leaves_needs_no_second_test() {
    let text = PLAIN
        .replace("a != 0", "h(a) != 0")
        .replace("goto L_1;\n", "goto L_1;\n        return 7;\n");
    becomes(
        &text,
        "
    if (h(a) != 0) {
        g(1);
        if (h(b) != 0) return 7;
    }
    k(1);
    k(2);
    k(3);",
    );
    // What `T` declares is another variable behind the `if`.
    stays(&format!(
        "\n    uint32_t v2 = g(8);{}\n    k(v2);",
        text.replace(
            "        k(1);",
            "        uint32_t v2 = k(1);\n        k(v2);"
        )
    ));
}

/// Two names, two tests and a long one are not repeated.
#[test]
fn a_long_first_test_keeps_the_jump() {
    for test in [
        "a != b",
        "a != 0 && a != 7",
        "((uint32_t)(uint16_t)a & 0x1234567) == 0x1234567",
    ] {
        stays(&PLAIN.replace("a != 0", test));
    }
}

/// The second test of `a` could come out otherwise, or does something.
#[test]
fn a_test_that_may_change_is_not_made_twice() {
    for line in [
        "a = g(1);",
        "a++;",
        "--a;",
        "a += b;",
        "a <<= 1;",
        "if ((a = b) != 0) g(1);",
        "g(&a);",
    ] {
        stays(&PLAIN.replace("g(1);", line));
    }
    // It is written in the other arm.
    stays(&PLAIN.replace("    L_1:", "        a = 3;\n    L_1:"));
    for test in [
        "p->x != 0",
        "*p != 0",
        "h(a) != 0",
        "total != 0",
        "a++ != 0",
        "p[1] != 0",
        "(a = b) != 0",
        "v7 != 0",
    ] {
        stays(&PLAIN.replace("a != 0", test));
    }
    // Its address is taken elsewhere, and a global has a declaration here.
    stays(&format!("{}\n    g(&a);", PLAIN));
    stays(&format!(
        "\n    extern uint32_t a1;{}",
        PLAIN.replace("a != 0", "a1 != 0")
    ));
    // Comparisons are no writes, and neither is a member of the same name.
    for line in [
        "if (a == 3) g(1);",
        "if (a <= 3) g(1);",
        "p->a = 3;",
        "g(a & b);",
    ] {
        let now = {
            let mut lines: Vec<String> = function(&PLAIN.replace("g(1);", line))
                .lines()
                .map(str::to_owned)
                .collect();
            apply(&mut lines, &Bools::default());
            lines.join("\n")
        };
        assert!(!now.contains("goto"), "{now}");
    }
}

/// Another way comes to `T`, `A` or `C`, or none falls into `T`.
#[test]
fn other_ways_in_keep_the_jump() {
    stays(&format!("\n    if (b == 9) goto L_1;{PLAIN}"));
    stays(&format!(
        "\n    if (b == 9) goto L_2;{}",
        PLAIN.replace("        g(1);\n", "    L_2:\n        g(1);\n")
    ));
    stays(&format!(
        "\n    if (b == 9) goto L_2;{}",
        PLAIN.replace(
            "    L_1:\n",
            "        g(4);\n    L_2:\n        g(5);\n    L_1:\n"
        )
    ));
    stays(&PLAIN.replace("    L_1:\n", "        return 4;\n    L_1:\n"));
    // A jump from a loop of the arm.
    stays(&PLAIN.replace(
        "        if (h(b) == 0) goto L_1;\n",
        "        while (h(1) != 0) {\n            if (h(b) == 0) goto L_1;\n        }\n",
    ));
}

/// For a number that is none, `a < b` and `a >= b` are both false.
#[test]
fn a_float_test_is_negated_as_a_whole() {
    let float = PLAIN
        .replace(
            "    if (a != 0)",
            "    float v1 = r(1);\n    if (v1 < 2.0f)",
        )
        .replacen("\n    float", "\n    float", 1);
    becomes(
        &float,
        "
    float v1 = r(1);
    if (v1 < 2.0f) g(1);
    if (!(v1 < 2.0f) || h(b) == 0) {
        k(1);
        k(2);
    }
    k(3);",
    );
}

/// What one `if` declares above moves the ones in front of it.
#[test]
fn several_ifs_of_one_function() {
    let one = |test: &str, name: &str| {
        PLAIN
            .replace("a != 0", test)
            .replace("L_1", &format!("L_{name}"))
            .replace("g(1);", &format!("struct s *{name} = g(1);\n        g(2);"))
            .replace("h(b) == 0", &format!("{name}->x == 0"))
    };
    let now = |test: &str, not: &str, name: &str| {
        format!(
            "
    if ({test}) {{
        {name} = g(1);
        g(2);
    }}
    if ({not} || {name}->x == 0) {{
        k(1);
        k(2);
    }}
    k(3);"
        )
    };
    becomes(
        &format!(
            "{}{}{}",
            one("a != 0", "v1"),
            one("b != 0", "v2"),
            one("a != 4", "v3")
        ),
        &format!(
            "\n    struct s *v3;\n    struct s *v2;\n    struct s *v1;{}{}{}",
            now("a != 0", "a == 0", "v1"),
            now("b != 0", "b == 0", "v2"),
            now("a != 4", "a == 4", "v3")
        ),
    );
}
