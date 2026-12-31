//! Expected texts are written by hand from what C runs: every path has the
//! statements of the text with the jump, in the same order.

use super::super::guesses;
use super::{apply, declared, drop_jumps_to_next, one_statement};

/// `body` as a function; the lines with their indentation.
fn function(header: &str, body: &str) -> Vec<String> {
    let mut lines = vec![header.to_owned()];
    lines.extend(body.lines().skip(1).map(str::to_owned));
    lines.push("}".to_owned());
    lines
}

#[track_caller]
fn becomes(header: &str, before: &str, after: &str) {
    let mut lines = function(header, before);
    apply(&mut lines);
    assert_eq!(lines.join("\n"), function(header, after).join("\n"));
}

#[track_caller]
fn stays(header: &str, body: &str) {
    becomes(header, body, body);
}

const INT: &str = "uint32_t f(uint32_t a, uint32_t b) {";
const VOID: &str = "void f(uint32_t a, uint32_t b) {";

#[test]
fn the_end_of_the_other_arm_is_written_again() {
    becomes(
        INT,
        "
    uint32_t v1, v2;
    if (a != 0) {
        v1 = g(a);
        if (v1 == 0xffff) goto L_10;
        h(v1);
        v2 = 1;
    } else {
        v1 = 7;
    L_10:
        k(v1);
        v2 = 2;
    }
    return v2;
",
        "
    uint32_t v1, v2;
    if (a != 0) {
        v1 = g(a);
        if (v1 == 0xffff) {
            k(v1);
            v2 = 2;
        } else {
            h(v1);
            v2 = 1;
        }
    } else {
        v1 = 7;
        k(v1);
        v2 = 2;
    }
    return v2;
",
    );
}

#[test]
fn the_end_up_to_a_return_is_written_again() {
    becomes(
        INT,
        "
    uint32_t v1 = 0;
    while (true) {
        if (a == 3) goto L_10;
        if (a == b) {
            v1 = 2;
            goto L_10;
        }
        a = g(a);
    }
L_10:
    h(v1);
    return v1;
",
        "
    uint32_t v1 = 0;
    while (true) {
        if (a == 3) {
            h(v1);
            return v1;
        }
        if (a == b) {
            v1 = 2;
            h(v1);
            return v1;
        }
        a = g(a);
    }
",
    );
}

/// Behind the label's arm the function goes on; the copy takes that along.
/// A function that gives nothing has to say where it ends.
#[test]
fn the_end_behind_the_arm_comes_along() {
    becomes(
        VOID,
        "
    if (a == 1) {
        if (b == 1) goto L_10;
        g(a);
        if (b == 9) {
            k(9);
        } else {
            k(8);
        }
        m(1);
        m(2);
        while (g(b) != 0) {
            if (h(b) != 0) goto L_10;
        }
        return;
    } else if (a == 2) {
    L_10:
        g(b);
    } else {
        k(1);
    }
    h(a);
",
        "
    if (a == 1) {
        if (b == 1) {
            g(b);
        } else {
            g(a);
            if (b == 9) {
                k(9);
            } else {
                k(8);
            }
            m(1);
            m(2);
            while (g(b) != 0) {
                if (h(b) != 0) {
                    g(b);
                    h(a);
                    return;
                }
            }
            return;
        }
    } else if (a == 2) {
        g(b);
    } else {
        k(1);
    }
    h(a);
",
    );
}

/// The same `break` in the same `switch`.
#[test]
fn a_break_of_the_same_switch_is_written_again() {
    becomes(
        INT,
        "
    uint32_t v1;
    switch (a) {
    case 1:
        if (b == 0) goto L_10;
        v1 = 4;
        break;
    case 2:
        g(a);
    L_10:
        v1 = 5;
        break;
    default:
        v1 = 6;
        break;
    }
    return v1;
",
        "
    uint32_t v1;
    switch (a) {
    case 1:
        if (b == 0) {
            v1 = 5;
            break;
        }
        v1 = 4;
        break;
    case 2:
        g(a);
        v1 = 5;
        break;
    default:
        v1 = 6;
        break;
    }
    return v1;
",
    );
}

/// The `break` of the tail would leave the inner loop only.
#[test]
fn a_break_of_another_loop_stays_behind_its_jump() {
    stays(
        INT,
        "
    while (true) {
        while (g(a) != 0) {
            if (b == 0) goto L_10;
            b = h(b);
        }
        if (a == 0) {
        L_10:
            k(a);
            break;
        }
    }
    return b;
",
    );
    stays(
        INT,
        "
    while (true) {
        do {
            if (b == 0) goto L_10;
            b = h(b);
        } while (g(b) != 0);
        if (a == 0) {
        L_10:
            k(a);
            continue;
        }
        a = g(a);
    }
",
    );
}

/// Behind the label's arm other code runs than behind the jump's.
#[test]
fn a_tail_that_runs_on_elsewhere_stays() {
    stays(
        INT,
        "
    if (a == 0) {
        if (b == 0) goto L_10;
        g(1);
    } else {
        if (b == 1) {
            g(2);
        L_10:
            g(3);
        }
        g(4);
        g(5);
        g(6);
        g(7);
        g(8);
        g(9);
    }
    return g(a);
",
    );
    // To the end of a loop's body and to the end of the function.
    stays(
        VOID,
        "
    while (g(a) != 0) {
        if (b == 0) goto L_10;
        g(1);
    }
    if (b == 1) {
        while (g(b) != 0) {
        L_10:
            g(3);
        }
    }
",
    );
}

/// `v3` at the label is not one the place of the jump can name; `v4` there is
/// another variable than here.
#[test]
fn a_name_that_is_another_variable_keeps_the_jump() {
    stays(
        INT,
        "
    if (a == 0) {
        if (b == 0) goto L_10;
        g(1);
    } else {
        uint32_t v3 = g(2);
        h(v3);
    L_10:
        k(v3);
    }
    return 0;
",
    );
    stays(
        INT,
        "
    uint32_t v4 = g(b);
    if (a == 0) {
        uint32_t v4 = g(2);
        if (v4 == 0) goto L_10;
        g(1);
    } else {
        h(1);
    L_10:
        k(v4);
    }
    return 0;
",
    );
    // A pointer to a function, and a second name of one line.
    for declaration in [
        "uint64_t (*v3)(uint64_t) = g(2);",
        "uint64_t v2 = g(1, 2), *v3;",
        "struct T<int, char> *v3 = g(2);",
        "uint32_t v1; struct T *v3 = g(2);",
    ] {
        stays(
            INT,
            &format!(
                "
    if (a == 0) {{
        if (b == 0) goto L_10;
        g(1);
    }} else {{
        {declaration}
        h(v3);
    L_10:
        k(v3);
    }}
    return 0;
"
            ),
        );
    }
}

/// A variable of the tail is one of the copy.
#[test]
fn a_variable_of_the_tail_is_declared_in_each_copy() {
    becomes(
        INT,
        "
    if (a == 0) {
        if (b == 0) goto L_10;
        g(1);
    } else {
        h(1);
    L_10:
        uint32_t v3 = g(2);
        k(v3, \"goto L_10; }\");
    }
    return 0;
",
        "
    if (a == 0) {
        if (b == 0) {
            uint32_t v3 = g(2);
            k(v3, \"goto L_10; }\");
        } else {
            g(1);
        }
    } else {
        h(1);
        uint32_t v3 = g(2);
        k(v3, \"goto L_10; }\");
    }
    return 0;
",
    );
}

/// The list the copy goes to has a variable of that name further down.
#[test]
fn a_variable_is_not_declared_twice_in_a_list() {
    stays(
        INT,
        "
    switch (a) {
    case 1:
        g(1);
        goto L_10;
    case 2:
        uint32_t v3 = g(4);
        return v3;
    default:
        break;
    }
    h(1);
L_10:
    uint32_t v3 = g(2);
    return k(v3);
",
    );
}

/// `default` would jump past what `v3` starts with, which C++ refuses.
#[test]
fn a_variable_is_not_declared_before_a_case() {
    let text = |arm: &str| {
        format!(
            "
    switch (a) {{
    case 1:
        g(1);
{arm}    default:
        break;
    }}
    h(1);
"
        )
    };
    let end = "    uint32_t v3 = g(2);\n    return k(v3);\n";
    stays(
        INT,
        &format!("{}L_10:\n{end}", text("        goto L_10;\n")),
    );
    // In a block of its own it may stand there.
    becomes(
        INT,
        &format!("{}L_10:\n{end}", text("        if (b == 0) goto L_10;\n")),
        &format!(
            "{}{end}",
            text(
                "        if (b == 0) {
            uint32_t v3 = g(2);
            return k(v3);
        }
"
            )
        ),
    );
}

/// One jump that stays keeps them all; so do seven lines, a loop, a label an
/// indirect jump may go to, and a line of no known form.
#[test]
fn what_a_text_keeps_leaves_it_alone() {
    let around = |tail: &str| {
        format!(
            "
    if (a == 0) {{
        if (b == 0) goto L_10;
        g(1);
    }} else {{
        h(1);
    L_10:
{tail}    }}
    return 0;
"
        )
    };
    let line = |count: usize| "        k(a);\n".repeat(count);
    let mut lines = function(INT, &around(&line(6)));
    apply(&mut lines);
    assert!(!lines.iter().any(|line| line.contains("goto")));
    stays(INT, &around(&line(7)));
    stays(INT, &around("        while (g(a) != 0) h(a);\n"));
    stays(
        INT,
        &around("        while (g(a) != 0) {\n            h(a);\n        }\n"),
    );
    stays(INT, &around("    L_20:\n        k(a);\n"));
    stays(INT, &around("        k(a);\n    L_20:\n        k(a);\n"));
    stays(
        INT,
        &around("        __asm {\n            nop;\n        }\n"),
    );
    stays(INT, &around("        // a remark\n        k(a);\n"));
    stays(
        INT,
        &around("        __jump_indirect(*(uint64_t*)(b + a * 8));\n"),
    );
    // Two jumps up into a loop.
    stays(
        INT,
        "
    while (g(a) != 0) {
    L_20:
        if (b == 0) goto L_10;
        h(a);
    }
    if (h(b) != 0) goto L_20;
    return 1;
L_10:
    return 2;
",
    );
}

/// The declaration's count line and the text without a jump stay.
#[test]
fn a_text_without_a_jump_is_the_same() {
    let text = "
    if (a == 0) {
        g(\"goto L_1;\");
    }
    return 0;
";
    stays(INT, text);
    let mut lines = function(INT, text);
    guesses::apply(&mut lines, true, &guesses::Guesses::default());
    assert_eq!(lines, function(INT, text));
}

/// `void *` is a value, and a call that does not come back ends a path.
#[test]
fn a_function_that_gives_a_pointer_has_no_bare_return() {
    let body = "
    if (a == 1) {
        g(1);
        while (g(b) != 0) {
            if (h(b) != 0) goto L_10;
        }
        return 4;
    } else {
        g(2);
    L_10:
        k(b);
    }
    TAIL
";
    for header in [
        "void *f(uint32_t a, uint32_t b) {",
        "void **__fastcall f(uint32_t a, uint32_t b) {",
        "void (*f(uint32_t a, uint32_t b))(int) {",
    ] {
        stays(header, &body.replace("TAIL", "h(a);"));
    }
    for (end, copy) in [
        ("__no_fallthrough();", "__no_fallthrough();"),
        ("h(a); return;", "h(a); return;"),
        ("h(a);", "h(a);\n                return;"),
    ] {
        becomes(
            "void /*~*/ f(uint32_t a, uint32_t b) {",
            &body.replace("TAIL", end),
            &body
                .replace("TAIL", end)
                .replace("    L_10:\n", "")
                .replace(
                    " goto L_10;",
                    &format!(" {{\n                k(b);\n                {copy}\n            }}"),
                ),
        );
    }
}

/// The longest texts with the most jumps the rule looks at.
#[test]
fn the_worst_texts_take_no_time() {
    for jumps in [8, 19, 29, 64] {
        let lines = (super::MAX_WORK / jumps / jumps).min(super::MAX_LINES);
        let lines = lines.saturating_sub(4 * jumps + 16);
        let mut body = String::from("\n");
        for at in 0..jumps {
            body.push_str(&format!("    if (g({at}) == 0) goto L_{at};\n"));
        }
        for line in 0..lines {
            body.push_str(&format!("    v{line} = g(v{line}, b) + 4;\n"));
        }
        body.push_str("    return 1;\n");
        for at in 0..jumps {
            // Only the first stays, which is found out last.
            let tail = if at == 0 { 7 } else { 1 };
            body.push_str(&format!("L_{at}:\n"));
            body.push_str(&"    k(a);\n".repeat(tail));
            body.push_str("    return 2;\n");
        }
        let mut text = function(INT, &body);
        let start = std::time::Instant::now();
        apply(&mut text);
        println!("{} lines {jumps} jumps {:?}", text.len(), start.elapsed());
        assert!(start.elapsed().as_secs() < 5);
    }
}

#[track_caller]
fn next_dropped(header: &str, before: &str, after: &str) {
    let mut lines = function(header, before);
    drop_jumps_to_next(&mut lines);
    assert_eq!(lines.join("\n"), function(header, after).join("\n"));
}

#[test]
fn a_jump_to_what_follows_goes() {
    // Over a `case`, and out of the arm of an `if`.
    next_dropped(
        VOID,
        "
    switch (a) {
    case 1:
        g(1);
        goto L_10;
    case 2:
    L_10:
        h(b);
        break;
    default:
        if (b != 0) {
            g(2);
            goto L_20;
        } else {
            g(3);
        }
    }
L_20:
    k(b);
",
        "
    switch (a) {
    case 1:
        g(1);
    case 2:
        h(b);
        break;
    default:
        if (b != 0) {
            g(2);
        } else {
            g(3);
        }
    }
    k(b);
",
    );
    // Another jump still needs the label.
    next_dropped(
        VOID,
        "
    if (a != 0) goto L_10;
    g(1);
    goto L_10;
L_10:
    h(b);
",
        "
    if (a != 0) goto L_10;
    g(1);
L_10:
    h(b);
",
    );
}

#[test]
fn a_jump_over_something_stays() {
    for body in [
        // A statement, the head of a loop, the next turn of a loop.
        "
    g(1);
    goto L_10;
    g(2);
L_10:
    h(b);
",
        "
    g(1);
    goto L_10;
    while (a != 0) {
    L_10:
        a = h(a);
    }
",
        "
    while (a != 0) {
        a = h(a);
        goto L_10;
    }
L_10:
    h(b);
",
        "
    do {
        a = h(a);
        goto L_10;
    } while (a != 0);
L_10:
    h(b);
",
        // Backwards, and all that an `if` has.
        "
L_10:
    g(1);
    goto L_10;
",
        "
    if (g(1) != 0) goto L_10;
L_10:
    h(b);
",
    ] {
        next_dropped(VOID, body, body);
    }
}

/// What a condition compares is declared nowhere.
#[test]
fn a_comparison_declares_nothing() {
    for (line, names) in [
        ("for (i = 0; i < v1; i++) {", vec![]),
        ("for (i = 0; i & v1; i++) {", vec![]),
        ("for (uint32_t i = 0, j = 1; i < v1; i++) {", vec!["i", "j"]),
        ("while (v1 * v2) {", vec![]),
        ("if (*v1) return;", vec![]),
        ("std::pair<int, int> *v1 = v2;", vec!["v1"]),
        ("int (__cdecl *f)(int) = v1;", vec!["f"]),
        ("uint64_t v1 = a < v2;", vec!["v1"]),
    ] {
        assert_eq!(declared(line), names, "{line}");
    }
}

#[test]
fn two_statements_need_braces() {
    for one in [
        "f(x);",
        "v1 = \"a;b\"; // c;",
        "return f(x); /* ; */",
        "f([] { a; b; });",
        "goto L_1;",
    ] {
        assert!(one_statement(one), "{one}");
    }
    for more in [
        "f(x); return;",
        "a; b",
        "f(x); return; /* tail call */",
        "a; else b;",
        "// a",
    ] {
        assert!(!one_statement(more), "{more}");
    }
}

#[test]
fn a_call_with_its_return_stands_in_braces_at_the_place_of_a_jump() {
    becomes(
        "void f(uint32_t a, uint32_t b) {",
        "
    if (a == 1) goto L_10;
    g(1);
    if (b == 1) goto L_10;
    g(2);
    return;
L_10:
    h(b); return;",
        "
    if (a == 1) {
        h(b); return;
    }
    g(1);
    if (b == 1) {
        h(b); return;
    }
    g(2);
    return;",
    );
}

#[test]
fn a_line_with_more_than_its_arm_is_not_read() {
    // C runs `return` in the first and `h` in the second whatever `a` is, and
    // the text of the other passes has no such line.
    for line in [
        "if (a == 2) g(1); return;",
        "if (a == 2) g(1); else h(1);",
        "L_7: g(1);",
        "g(1); break;",
        "return; g(1);",
    ] {
        stays(
            "void f(uint32_t a, uint32_t b) {",
            &format!(
                "
    if (a == 1) goto L_10;
    {line}
    if (b == 1) goto L_10;
    g(2);
    return;
L_10:
    h(b);
    return;"
            ),
        );
    }
}

/// A function with landing pads: the texts behind it stay, and a tail is not
/// written again where they name a variable of it or the label.
#[test]
fn a_tail_is_written_again_in_front_of_landing_pads() {
    const BEFORE: &str = "
    uint32_t v1, v2;
    if (a != 0) {
        v1 = g(a);
        if (v1 == 0xffff) goto L_10;
        h(v1);
        v2 = 1;
    } else {
        v1 = 7;
    L_10:
        k(b);
        v2 = 2;
    }
    return v2;
";
    const AFTER: &str = "
    uint32_t v1, v2;
    if (a != 0) {
        v1 = g(a);
        if (v1 == 0xffff) {
            k(b);
            v2 = 2;
        } else {
            h(v1);
            v2 = 1;
        }
    } else {
        v1 = 7;
        k(b);
        v2 = 2;
    }
    return v2;
";
    let with = |body: &str, code: &str| {
        let mut lines = function(INT, body);
        lines.push("// landing pad 0x40 (cleanup)".to_owned());
        lines.extend(function(
            "void landing_pad_40() {",
            &format!("\n    {code}"),
        ));
        lines
    };
    let check = |code: &str, after: &str| {
        let mut lines = with(BEFORE, code);
        apply(&mut lines);
        assert_eq!(lines, with(after, code), "{code}");
    };
    check("drop(rbx);", AFTER);
    // Its own `v2`.
    check("uint64_t v2 = drop(rbx);", AFTER);
    // What `v2 = 2;` writes, twice then.
    check("drop(v2);", BEFORE);
    // `if (v1 == 0xffff) {` is another line than the one with the jump.
    check("drop(v1);", BEFORE);
    check("goto L_10;", BEFORE);
    check("__continue_in_body(0x10);", BEFORE);
}
