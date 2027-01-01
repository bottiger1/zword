//! Expected texts are written by hand from what C runs: every path makes the
//! tests and runs the statements of the text before, in the same order.

use super::super::guesses;
use super::super::truth::Bools;
use super::apply_alike as apply;

fn function(header: &str, body: &str) -> Vec<String> {
    let mut lines = vec![header.to_owned()];
    lines.extend(body.lines().skip(1).map(str::to_owned));
    lines.push("}".to_owned());
    lines
}

#[track_caller]
fn becomes(before: &str, after: &str) {
    const HEAD: &str = "uint32_t f(uint32_t a, uint32_t b) {";
    let mut lines = function(HEAD, before);
    let bools = Bools {
        calls: ["ready".to_owned()].into(),
        ..Bools::default()
    };
    apply(&mut lines, &bools);
    assert_eq!(lines.join("\n"), function(HEAD, after).join("\n"));
}

#[track_caller]
fn stays(body: &str) {
    becomes(body, body);
}

#[test]
fn equal_arms_of_tests_in_a_row_are_one() {
    // The copy is the first arm of both, then the last of the second.
    becomes(
        "
    if (a == 0) {
        g(1);
        h(b);
    } else {
        if (b != 7) {
            g(1);
            h(b);
        } else {
            k(a);
        }
    }",
        "
    if (a == 0 || b != 7) {
        g(1);
        h(b);
    } else {
        k(a);
    }",
    );
    becomes(
        "
    if (a == 0) {
        g(1);
        h(b);
    } else {
        if (b == 7) {
            k(a);
        } else {
            g(1);
            h(b);
        }
    }",
        "
    if (a == 0 || b != 7) {
        g(1);
        h(b);
    } else {
        k(a);
    }",
    );
}

#[test]
fn an_arm_behind_two_tests_that_hold_is_one_of_and() {
    becomes(
        "
    if (a != 0) {
        if (b == 7) {
            k(a);
        } else {
            g(1);
            h(b);
        }
    } else {
        g(1);
        h(b);
    }",
        "
    if (a != 0 && b == 7) {
        k(a);
    } else {
        g(1);
        h(b);
    }",
    );
    becomes(
        "
    if (a != 0) {
        if (b == 7) {
            g(1);
            h(b);
        } else {
            k(a);
        }
    } else {
        g(1);
        h(b);
    }",
        "
    if (a != 0 && b != 7) {
        k(a);
    } else {
        g(1);
        h(b);
    }",
    );
}

#[test]
fn a_chain_of_any_length_is_one_test() {
    becomes(
        "
    if (a == 0) {
        g(1);
    } else {
        if (b == 1) {
            g(1);
        } else {
            if (b == 2 && a == 3) {
                g(1);
            } else {
                if (a == 4) {
                    k(a);
                } else {
                    g(1);
                }
            }
        }
    }",
        "
    if (a == 0 || b == 1 || (b == 2 && a == 3) || a != 4) {
        g(1);
    } else {
        k(a);
    }",
    );
}

#[test]
fn what_stands_behind_the_second_test_runs_where_the_copy_does_not() {
    becomes(
        "
    if (a == 0) {
        g(1);
        return 1;
    } else {
        if (b == 1) {
            g(1);
            return 1;
        }
        k(a);
    }
    h(b);
    return 0;",
        "
    if (a == 0 || b == 1) {
        g(1);
        return 1;
    } else {
        k(a);
    }
    h(b);
    return 0;",
    );
    // Control runs off the end of the copy to `k(a)` in one of them only.
    stays(
        "
    if (a == 0) {
        g(1);
        h(1);
    } else {
        if (b == 1) {
            g(1);
            h(1);
        }
        k(a);
    }
    return 0;",
    );
}

#[test]
fn two_ways_out_in_a_row_are_one() {
    becomes(
        "
    if (a == 0) {
        g(1);
        return 1;
    }
    if (b == 1) {
        g(1);
        return 1;
    }
    return 0;",
        "
    if (a == 0 || b == 1) {
        g(1);
        return 1;
    }
    return 0;",
    );
    // Both arms run where both tests hold.
    stays(
        "
    if (a == 0) {
        g(1);
        h(1);
    }
    if (b == 1) {
        g(1);
        h(1);
    }
    return 0;",
    );
    // Two guards of a line.
    stays(
        "
    if (a == 0) return 1;
    if (b == 1) return 1;
    return 0;",
    );
}

#[test]
fn an_assignment_goes_into_the_second_test() {
    // Something else reads `v1`, so it stays a variable, declared in front.
    becomes(
        "
    if (a == 0) {
        g(1);
        h(b);
    } else {
        uint32_t v1 = k(a);
        if (v1 == 7) {
            g(1);
            h(b);
        } else {
            m(v1);
        }
    }",
        "
    uint32_t v1;
    if (a == 0 || (v1 = k(a)) == 7) {
        g(1);
        h(b);
    } else {
        m(v1);
    }",
    );
    // In front of a label too: in C a declaration is no statement.
    becomes(
        "
    if (b == 9) goto L_1;
    k(b);
L_1:
    if (a == 0) {
        g(1);
        h(b);
    } else {
        uint32_t v1 = k(a);
        if (v1 == 7) {
            g(1);
            h(b);
        } else {
            m(v1);
        }
    }",
        "
    if (b == 9) goto L_1;
    k(b);
    uint32_t v1;
L_1:
    if (a == 0 || (v1 = k(a)) == 7) {
        g(1);
        h(b);
    } else {
        m(v1);
    }",
    );
}

#[test]
fn an_assignment_beside_another_read_has_no_call() {
    // C may read `*p` before or after `v1`: no difference for two reads.
    becomes(
        "
    if (a == 0) {
        g(1);
        h(b);
    } else {
        uint32_t v1 = s->x;
        if (v1 != t->y) {
            g(1);
            h(b);
        } else {
            m(v1);
        }
    }",
        "
    uint32_t v1;
    if (a == 0 || (v1 = s->x) != t->y) {
        g(1);
        h(b);
    } else {
        m(v1);
    }",
    );
    // `k` may write `t->y`, or `k` read what the assignment changes.
    for (value, test) in [
        ("k(a)", "v1 != t->y"),
        ("s->x", "v1 != k(a)"),
        ("k<int>(a)", "v1 != t->y"),
        ("(*s->f)(a)", "v1 != t->y"),
        ("s->f[1](a)", "v1 != t->y"),
        ("s->x++", "v1 != t->y"),
        ("s->x", "v1 != v1 >> 3"),
        ("s->x", "&v1 != t->y"),
        ("*(volatile uint32_t *)s", "v1 != t->y"),
    ] {
        stays(&format!(
            "
    if (a == 0) {{
        g(1);
        h(b);
    }} else {{
        uint32_t v1 = {value};
        if ({test}) {{
            g(1);
            h(b);
        }} else {{
            m(v1);
        }}
    }}"
        ));
    }
}

#[test]
fn another_variable_of_the_same_name_is_no_copy() {
    // The inner `v1` is not the one the first arm prints.
    stays(
        "
    uint32_t v1 = k(b);
    if (a == 0) {
        g(v1);
        h(1);
    } else {
        uint32_t v1 = k(a);
        if (v1 == 7) {
            g(v1);
            h(1);
        } else {
            m(v1);
        }
    }",
    );
    stays(
        "
    uint32_t v1 = k(b);
    if (a == 0) {
        uint32_t v1 = k(a);
        h(v1);
    } else {
        k(2);
        h(v1);
    }",
    );
}

#[test]
fn a_way_out_with_a_variable_of_its_own_keeps_it() {
    // The arm prints its own `v1`, the code behind the other: no copies. What
    // follows is one.
    becomes(
        "
    uint32_t v1 = k(b);
    if (a == 0) {
        uint32_t v1 = k(1);
        g(v1);
        h(b);
        return 0;
    }
    k(2);
    g(v1);
    h(b);
    return 0;",
        "
    uint32_t v1 = k(b);
    if (a == 0) {
        uint32_t v1 = k(1);
        g(v1);
    } else {
        k(2);
        g(v1);
    }
    h(b);
    return 0;",
    );
}

#[test]
fn a_copy_with_a_label_is_left_alone() {
    // (A test without the call, or one line, is for `tests_again`.)
    stays(
        "
    if (a == 0) {
        g(1);
        h(b);
        h(a);
    } else {
        if (r(b) == 1) {
            g(1);
        L_1:
            h(b);
            h(a);
        } else {
            k(a);
            if (a == 5) goto L_1;
            m(a);
        }
    }",
    );
}

#[test]
fn a_remark_that_differs_makes_another_line() {
    stays(
        "
    if (a == 0) {
        g(1); /* 0x10 */
        h(b);
    } else {
        if (b == 1) {
            g(1); /* 0x20 */
            h(b);
        } else {
            k(a);
        }
    }",
    );
}

#[test]
fn a_test_that_may_be_of_a_class_joins_none() {
    // `s->on` may have an `operator||`; `ready` returns a `bool`.
    stays(
        "
    if (a == 0) {
        g(1);
        h(b);
    } else {
        if (s->on) {
            g(1);
            h(b);
        } else {
            k(a);
        }
    }",
    );
    becomes(
        "
    if (a == 0) {
        g(1);
        h(b);
    } else {
        if (ready(s)) {
            k(a);
        } else {
            g(1);
            h(b);
        }
    }",
        "
    if (a == 0 || !ready(s)) {
        g(1);
        h(b);
    } else {
        k(a);
    }",
    );
}

#[test]
fn the_opposite_of_an_order_holds_for_a_nan() {
    // `s->x` may be a `float` that is no number: `!(x < y)` is not `x >= y`.
    becomes(
        "
    if (s->x < t->x) {
        g(1);
    } else {
        k(a);
        g(1);
    }",
        "
    if (!(s->x < t->x)) k(a);
    g(1);",
    );
    // Whole numbers have an order.
    becomes(
        "
    int32_t v1 = k(b);
    if (v1 < 4) {
        g(1);
    } else {
        k(a);
        g(1);
    }",
        "
    int32_t v1 = k(b);
    if (v1 >= 4) k(a);
    g(1);",
    );
    becomes(
        "
    float v1 = k(b);
    if (v1 < 4) {
        g(1);
    } else {
        k(a);
        g(1);
    }",
        "
    float v1 = k(b);
    if (!(v1 < 4)) k(a);
    g(1);",
    );
}

#[test]
fn an_order_joined_with_another_test_holds_for_a_nan() {
    // Where `v1` is no number the first text runs `g`, and so does the second.
    becomes(
        "
    float v1 = k(b);
    if (v1 < 4) {
        g(1);
        h(b);
    } else {
        if (v1 < 9) {
            k(a);
        } else {
            g(1);
            h(b);
        }
    }",
        "
    float v1 = k(b);
    if (v1 < 4 || !(v1 < 9)) {
        g(1);
        h(b);
    } else {
        k(a);
    }",
    );
}

#[test]
fn copies_that_differ_inside_an_if_are_none() {
    stays(
        "
    if (a == 0) {
        if (b == 1) {
            g(1);
        } else {
            h(1);
        }
        return 1;
    } else {
        if (b == 2) {
            if (b == 1) {
                g(2);
            } else {
                h(1);
            }
            return 1;
        } else {
            k(a);
        }
    }",
    );
    stays(
        "
    if (a == 0) {
        if (b == 1) {
            g(1);
        } else {
            h(1);
        }
        return 1;
    } else {
        if (b == 2) {
            if (b == 1) {
                g(1);
            } else {
                h(2);
            }
            return 1;
        } else {
            k(a);
        }
    }",
    );
}

#[test]
fn an_end_of_both_arms_goes_behind() {
    becomes(
        "
    if (a == 0) {
        k(1);
        g(b);
        h(b);
    } else {
        k(2);
        g(b);
        h(b);
    }
    return 0;",
        "
    if (a == 0) {
        k(1);
    } else {
        k(2);
    }
    g(b);
    h(b);
    return 0;",
    );
    // One arm leaves; the ends of the other are those of a test in it.
    becomes(
        "
    if (a == 0) {
        k(1);
        g(b);
    } else {
        if (b == 0) {
            k(2);
            return 1;
        } else {
            k(3);
            g(b);
        }
    }
    return 0;",
        "
    if (a == 0) {
        k(1);
    } else if (b == 0) {
        k(2);
        return 1;
    } else {
        k(3);
    }
    g(b);
    return 0;",
    );
    // One way runs off the end without it.
    stays(
        "
    if (a == 0) {
        k(1);
        g(b);
    } else {
        if (b == 0) {
            k(2);
        } else {
            k(3);
            g(b);
        }
    }
    return 0;",
    );
}

#[test]
fn an_end_that_leaves_goes_behind() {
    becomes(
        "
    while (true) {
        if (a == 0) {
            k(1);
            g(b);
            break;
        } else {
            k(2);
            g(b);
            break;
        }
    }
    return 0;",
        "
    while (true) {
        if (a == 0) {
            k(1);
        } else {
            k(2);
        }
        g(b);
        break;
    }
    return 0;",
    );
    // The `break` of the inner loop is another.
    stays(
        "
    while (true) {
        if (a == 0) {
            while (true) {
                k(1);
                break;
            }
        } else {
            k(2);
            break;
        }
    }
    return 0;",
    );
}

#[test]
fn a_variable_of_both_arms_is_declared_in_front() {
    becomes(
        "
    if (a == 0) {
        uint32_t v1 = k(1);
        g(v1);
        h(v1);
    } else {
        uint32_t v1 = k(2);
        g(v1);
        h(v1);
    }
    return 0;",
        "
    uint32_t v1;
    if (a == 0) {
        v1 = k(1);
    } else {
        v1 = k(2);
    }
    g(v1);
    h(v1);
    return 0;",
    );
    // Of two types.
    stays(
        "
    if (a == 0) {
        uint32_t v1 = k(1);
        g(v1);
        h(v1);
    } else {
        int32_t v1 = k(2);
        g(v1);
        h(v1);
    }
    return 0;",
    );
    // Another `v1` is declared behind.
    stays(
        "
    if (a == 0) {
        uint32_t v1 = k(1);
        g(v1);
        h(v1);
    } else {
        uint32_t v1 = k(2);
        g(v1);
        h(v1);
    }
    uint32_t v1 = k(3);
    return v1;",
    );
}

#[test]
fn a_declaration_does_not_pass_a_label() {
    stays(
        "
    if (a == 7) goto L_1;
    if (b == 0) {
        k(1);
        uint32_t v1 = k(3);
        g(v1);
    } else {
        k(2);
        uint32_t v1 = k(3);
        g(v1);
    }
    if (a == 0) {
        k(5);
    L_1:
        k(4);
    }
    return 0;",
    );
}

#[test]
fn a_declaration_does_not_pass_a_case() {
    // `case 2` would jump over the `v1 = ..` of the declaration.
    stays(
        "
    switch (a) {
    case 1:
        if (b == 0) {
            k(1);
            uint32_t v1 = k(3);
            g(v1);
        } else {
            k(2);
            uint32_t v1 = k(3);
            g(v1);
        }
        break;
    case 2:
        k(4);
        break;
    }
    return 0;",
    );
}

#[test]
fn a_block_does_not_end_in_a_label() {
    stays(
        "
    if (a == 0) {
        if (b == 0) goto L_1;
        k(1);
    L_1:
        g(b);
        h(b);
    } else {
        k(2);
        g(b);
        h(b);
    }
    return 0;",
    );
}

#[test]
fn a_way_out_that_stands_again_behind_is_one() {
    becomes(
        "
    if (a == 0) {
        k(1);
        g(b);
        h(b);
        return 0;
    }
    k(2);
    g(b);
    h(b);
    return 0;",
        "
    if (a == 0) {
        k(1);
    } else {
        k(2);
    }
    g(b);
    h(b);
    return 0;",
    );
    // Too short to move `k(2)` one level in for it.
    stays(
        "
    if (a == 0) {
        k(1);
        return 0;
    }
    k(2);
    return 0;",
    );
    // `L_1` is entered from behind, where `v1` of another block is gone.
    stays(
        "
    if (a == 0) {
        k(1);
        g(b);
        h(b);
        return 0;
    }
    uint32_t v1 = k(2);
L_1:
    k(v1);
    g(b);
    h(b);
    return 0;
L_2:
    k(5);
    goto L_1;",
    );
    // `h(v1)` reads the variable of the code that would go into the arm.
    stays(
        "
    if (a == 0) {
        k(1);
        g(b);
        h(b);
        return 0;
    }
    uint32_t v1 = k(2);
    if (v1 == 3) goto L_1;
    g(b);
    h(b);
    return 0;
L_1:
    h(v1);
    return 1;",
    );
}

#[test]
fn a_test_in_a_test_is_one_of_and() {
    becomes(
        "
    if (a == 0) {
        if (b == 1 || b == 2) {
            g(1);
        }
    }
    return 0;",
        "
    if (a == 0 && (b == 1 || b == 2)) g(1);
    return 0;",
    );
    stays(
        "
    if (a == 0) {
        if (b == 1) {
            g(1);
        } else {
            g(2);
        }
    }
    return 0;",
    );
    stays(
        "
    if (a == 0) {
        if (b == 1) {
            g(1);
        }
        h(1);
    }
    return 0;",
    );
}

#[test]
fn the_remark_of_a_test_goes_with_it() {
    becomes(
        "
    if (a == 0) {
        g(1);
        h(b);
    } else {
        if ((uint8_t)(*p)(a) == 0) {  // virtual: A::on
            g(1);
            h(b);
        } else {
            k(a);
        }
    }",
        "
    if (a == 0 || (uint8_t)(*p)(a) == 0) {  // virtual: A::on
        g(1);
        h(b);
    } else {
        k(a);
    }",
    );
}

#[test]
fn text_in_a_literal_is_no_code() {
    becomes(
        "
    if (a == 0) {
        g(\"} else {  // x\");
        h(b);
    } else {
        k(\"if (a) {  // y\");
        g(\"} else {  // x\");
        h(b);
    }",
        "
    if (a != 0) k(\"if (a) {  // y\");
    g(\"} else {  // x\");
    h(b);",
    );
}

#[test]
fn a_test_with_an_assignment_is_short() {
    let long = "x".repeat(100);
    stays(&format!(
        "
    if (a == 0) {{
        g(1);
        h(b);
    }} else {{
        uint32_t v1 = {long}->x;
        if (v1 == 7) {{
            g(1);
            h(b);
        }} else {{
            m(v1);
        }}
    }}"
    ));
}

#[test]
fn a_very_long_condition_is_not_made() {
    let long = "x".repeat(300);
    stays(&format!(
        "
    if (a == 0) {{
        g(1);
    }} else {{
        if ({long} == 1) {{
            g(1);
        }} else {{
            k(a);
        }}
    }}"
    ));
}

#[test]
fn the_assignments_of_a_copy_are_counted() {
    let mut lines = function(
        "uint32_t f(uint32_t a) {",
        "
    uint32_t v1;
    if (a == 0) {
        k(1);
        v1 = 1;
    } else {
        k(2);
        v1 = 1;
    }
    return v1;",
    );
    let joined = apply(&mut lines, &Bools::default());
    assert_eq!(joined.get("v1"), Some(&1));
}

#[test]
fn the_count_line_says_what_the_copies_had() {
    let mut lines = function(
        "void f(float *rcx, uint32_t a) {",
        "
    if (a == 0) {
        g(1);
        if (!islessgreater(rcx[0], rcx[1])) h(1);
    } else {
        g(2);
        if (!islessgreater(rcx[0], rcx[1])) h(1);
    }
    k();",
    );
    guesses::apply(&mut lines, true, &guesses::Guesses::default());
    assert_eq!(
        lines[0],
        "// guesses: 1 marked /*~*/ (compare without NaNs 2, less 1 in copies joined)"
    );
}

#[test]
fn a_call_with_its_return_keeps_the_braces() {
    // Without them the `return` would run where the test does not hold.
    becomes(
        "
    if (a != 0) {
        if (b == 7) {
            g(a); return;
        }
    }
    k(a);",
        "
    if (a != 0 && b == 7) {
        g(a); return;
    }
    k(a);",
    );
    becomes(
        "
    if (a == 0) {
        g(1);
        h(b);
        g(b); return;
    } else {
        if (b == 7) {
            g(1);
            h(b);
            g(b); return;
        } else {
            k(a); return;
        }
    }",
        "
    if (a == 0 || b == 7) {
        g(1);
        h(b);
        g(b); return;
    } else {
        k(a); return;
    }",
    );
    // The end goes behind; the call and the `return` of the other arm stay.
    becomes(
        "
    if (a == 0) {
        if (b == 1) {
            g(a); return;
        }
        k(a);
        g(1);
        h(b);
        return;
    }
    g(1);
    h(b);
    return;",
        "
    if (a == 0) {
        if (b == 1) {
            g(a); return;
        }
        k(a);
    }
    g(1);
    h(b);
    return;",
    );
}

#[test]
fn a_declaration_gets_no_label_behind_it() {
    // `L_1` stood outside of the block of `v1`: a jump to it from in front of
    // `v1` would not pass its value.
    stays(
        "
    if (a == 0) {
        g(1);
        return 1;
    } else {
        if (b == 7) {
            g(1);
            return 1;
        } else {
            if (a == 3) goto L_1;
            uint32_t v1 = k(a);
            h(v1);
        }
    L_1:
        h(b);
    }
    return 0;",
    );
}

#[test]
fn a_function_with_try_is_left_alone() {
    stays(
        "
    try {
        if (a == 0) {
            if (b == 7) {
                g(1);
            }
        }
    } catch (...) {
        h(b);
    }
    return 0;",
    );
    stays(
        "
    __try {
        if (a == 0) {
            if (b == 7) {
                g(1);
            }
        }
    } __except (1) {
        h(b);
    }
    return 0;",
    );
}

#[test]
fn a_line_with_more_than_its_arm_is_not_read() {
    // `return` runs whatever `a` is, and is no part of the arm.
    stays(
        "
    if (a == 0) {
        if (b == 7) {
            g(1);
        }
    }
    if (a == 2) g(a); return;",
    );
}

#[test]
fn a_loop_whose_test_stands_twice_has_it_once() {
    becomes(
        "
    if (a < b) {
        do {
            a = k(a);
            if (a == 3) continue;
            if (a == 4) break;
            g(a);
        } while (a < b);
    }
    return a;",
        "
    while (a < b) {
        a = k(a);
        if (a == 3) continue;
        if (a == 4) break;
        g(a);
    }
    return a;",
    );
    // A call runs as often.
    becomes(
        "
    if (a == 1) {
        g(1);
    } else if (k(a) != 0) {
        do {
            g(a);
        } while (k(a) != 0);
    }
    return a;",
        "
    if (a == 1) {
        g(1);
    } else {
        while (k(a) != 0) {
            g(a);
        }
    }
    return a;",
    );
}

#[test]
fn a_loop_with_more_around_it_keeps_its_test() {
    // `h` runs only where the first test held.
    stays(
        "
    if (a < b) {
        do {
            a = k(a);
        } while (a < b);
        h(a);
    }
    return a;",
    );
    stays(
        "
    if (a < b) {
        do {
            a = k(a);
        } while (a < b);
    } else {
        h(a);
    }
    return a;",
    );
    stays(
        "
    if (a < b) {
        do {
            a = k(a);
        } while (a <= b);
    }
    return a;",
    );
}

#[test]
fn a_loop_that_leaves_first_has_its_test_in_the_head() {
    becomes(
        "
    while (true) {
        if (a == 7 || b < 3) break;
        a = k(a);
        if (a == 3) continue;
        g(a);
    }
    return a;",
        "
    while (a != 7 && !(b < 3)) {
        a = k(a);
        if (a == 3) continue;
        g(a);
    }
    return a;",
    );
    // The test may be of a class.
    stays(
        "
    while (true) {
        if (s->on) break;
        g(a);
    }
    return a;",
    );
    // The assignment runs each time.
    stays(
        "
    while (true) {
        a = k(a);
        if (a == 7) break;
        g(a);
    }
    return a;",
    );
    stays(
        "
    while (true) {
        if (a == 7) {
            h(a);
            break;
        }
        g(a);
    }
    return a;",
    );
}

#[test]
fn values_the_next_statement_alone_reads_go_into_the_test() {
    becomes(
        "
    if (a == b) {
        g(1);
    } else {
        uint64_t v1 = _InterlockedCompareExchange64(m, a, 0);
        bool v2 = v1 == 0;
        if (v2) {
            g(1);
        } else {
            k(a);
        }
    }",
        "
    if (a == b || _InterlockedCompareExchange64(m, a, 0) == 0) {
        g(1);
    } else {
        k(a);
    }",
    );
    // `v2` is not zero where the copy runs.
    becomes(
        "
    if (a == b) {
        g(1);
    } else {
        uint32_t v1 = h(a);
        bool v2 = v1 == 0;
        if (!v2) {
            g(1);
        } else {
            k(a);
        }
    }",
        "
    if (a == b || (uint32_t)h(a) != 0) {
        g(1);
    } else {
        k(a);
    }",
    );
    // Both are read later.
    stays(
        "
    if (a == b) {
        g(1);
    } else {
        uint32_t v1 = h(a);
        uint32_t v2 = h(v1);
        if (v2 == 0) {
            g(1);
        } else {
            k(v1, v2);
        }
    }",
    );
    // The call may write what `*q` reads.
    stays(
        "
    uint32_t *q = h(9);
    if (a == b) {
        g(1);
    } else {
        uint32_t v1 = h(a);
        bool v2 = *q == v1;
        if (v2) {
            g(1);
        } else {
            k(a);
        }
    }",
    );
}

#[test]
fn a_byte_and_its_copy_are_one_name() {
    let body = |read: &str, other: &str| {
        format!(
            "
    int32_t v2;
    const unsigned char *v1 = h(a);
    if (v1 >= b) {{
        v2 = g(1);
    }} else {{
        v2 = {read};
        uint8_t v3 = v2;
        if (v3 >= 0x80) {{
            v2 = g(1);
        }} else {{
            {other}
        }}
    }}
    k(v2);"
        )
    };
    becomes(
        &body("*v1", "p[0] = v3;"),
        "
    int32_t v2;
    const unsigned char *v1 = h(a);
    if (v1 >= b || (v2 = *v1) >= 0x80) {
        v2 = g(1);
    } else {
        p[0] = v2;
    }
    k(v2);",
    );
    // Not a byte; a reader that sees another type; `v2` is another by then.
    stays(&body("v1[1] << 1", "p[0] = v3;"));
    stays(&body("*(int32_t*)v1", "p[0] = v3;"));
    stays(&body("*v1", "g(v3);"));
    stays(&body("*v1", "p[0] = v3 - 300;"));
    stays(&body("*v1", "if (v3 > 5 - a) g(2);"));
    stays(&body("*v1", "p[0] = (uint32_t)v3++;"));
    stays(&body("*v1", "v2 = h(1);\n            p[0] = v3;"));
    stays(
        &body("*v1", "while (h(2)) p[0] = v3;")
            .replace(") p[0]", ") {\n                p[0]")
            .replace(
                "v3;\n        }\n    }",
                "v3;\n            }\n        }\n    }",
            ),
    );
}

/// A program may call an object `v3`. `f3` changes it, so the text has to
/// read it behind the call; a `v3` of the function's own no call changes.
#[test]
fn an_object_named_as_a_variable_is_read_where_it_was() {
    let text = |header: &str, declared: &str, other: &str, test: &str| {
        let body = format!(
            "
    {declared}
    if (a > 3) {{
        uint32_t v1 = f3(b);
        if ({test}) goto L_10;
        c1(7);
        c1(b + 2);
    }} else {{
    L_10:
        c1(1);
        c1(55);
    }}
    return {other};"
        );
        function(header, &body)
    };
    let becomes = |before: &[String]| {
        let mut lines = before.to_vec();
        apply(&mut lines, &Bools::default());
        lines
    };
    let header = "uint32_t f(uint32_t a, uint32_t b) {";
    for test in ["v3 == v1", "v3 < v1", "v1 == (uint32_t)v3"] {
        for declared in [
            "extern short v3;",
            "g(a);",
            "a += v3;",
            "return v3;",
            "return (*v3)(a);",
            "a += b * (*v3)(a);",
            "(*v3)(a);",
        ] {
            let before = text(header, declared, "a", test);
            assert_eq!(becomes(&before), before, "{declared} {test}");
        }
        // The function's own: one condition, whichever is read first.
        let given = "uint32_t f(uint32_t a, uint32_t b, uint32_t v3) {";
        for (header, line) in [
            (header, "uint32_t v3 = g(a);"),
            (
                header,
                "node<char const *,bool (__cdecl*)(int const &)> *v3 = g(a);",
            ),
            (header, "char *(__cdecl *v3)(long) = g(a);"),
            (given, "g(a);"),
        ] {
            let own = becomes(&text(header, line, "a", test));
            let tests: Vec<&String> = own.iter().filter(|line| line.contains("if (")).collect();
            let [one] = tests[..] else {
                panic!("{own:?}");
            };
            assert!(
                one.contains("v3") && one.contains("(uint32_t)f3(b)"),
                "{one}"
            );
            assert!(!one.contains("v1"), "{one}");
        }
    }
    // `item` is the type's name, and an object's: no variable. The comma
    // runs the call first.
    let before = text(
        "uint32_t f(uint32_t a, uint32_t b, struct item *p) {",
        "extern uint32_t item;",
        "p->n",
        "item == v1",
    );
    let after = becomes(&before).join("\n");
    assert!(!after.contains("item == f3(b)"), "{after}");
    assert!(after.contains("(v1 = f3(b), item "), "{after}");
    // A call in both arms may change the `item` a test reads twice.
    let before = function(
        "uint32_t f(uint32_t a, struct item *p) {",
        "
    extern uint32_t item;
    if (item != 0) {
        c1(1);
    } else {
        c1(2);
    }
    c1(55);
    c1(a);
    if (item != 0) {
        c1(3);
    } else {
        c1(4);
    }
    return p->n;",
    );
    assert_eq!(becomes(&before), before);
}

#[test]
fn the_parameters_of_a_header_have_their_names() {
    use super::super::unread_text::parameter_names;
    for (header, names) in [
        ("void f(void) {", &[][..]),
        ("int f(int) {", &[]),
        ("int f(struct item *p, int a[4], int &r) {", &["p", "a"]),
        (
            "int f(int (*hook)(int, int), int k) const {",
            &["hook", "k"],
        ),
        (
            "int f(pair<int, int> *q /* rdi */, char c, ...) {",
            &["q", "c"],
        ),
    ] {
        assert_eq!(parameter_names(header), names, "{header}");
    }
}

/// The text of a landing pad whose code is `code`, as it stands behind a
/// function.
fn pad(code: &str) -> Vec<String> {
    let text = format!(
        "// landing pad 0x40 (cleanup): code of this function that an exception runs\n\
         // inferred: it runs in this function's frame\n\
         void landing_pad_40() {{\n{code}\n    _Unwind_Resume(rax);\n}}"
    );
    text.lines().map(str::to_owned).collect()
}

/// A function with a variable, a frame slot, a label and a parameter it
/// writes, and the same with its equal arms once.
const WITH_PAD: [&str; 2] = [
    "
    uint32_t local_40;
    uint32_t v1 = h(a);
    b = v1 + 1;
    local_40 = b;
    if (v1 == 3) goto L_30;
    if (a == 0) {
        g(1);
        h(b);
    } else {
        if (b != 7) {
            g(1);
            h(b);
        } else {
            k(local_40);
        }
    }
    k(v1);
    L_30:
    k(b);",
    "
    uint32_t local_40;
    uint32_t v1 = h(a);
    b = v1 + 1;
    local_40 = b;
    if (v1 == 3) goto L_30;
    if (a == 0 || b != 7) {
        g(1);
        h(b);
    } else {
        k(local_40);
    }
    k(v1);
    L_30:
    k(b);",
];

#[track_caller]
fn with_pads(pads: &[&str], changes: bool) {
    copies_with_pads("h(b);", pads, changes);
}

/// [`with_pads`] where `call` is the end of both arms.
#[track_caller]
fn copies_with_pads(call: &str, pads: &[&str], changes: bool) {
    const HEAD: &str = "uint32_t f(uint32_t a, uint32_t b) {";
    // A label stands one level out.
    let text = |body: &str| {
        let mut lines = function(
            HEAD,
            &body.replace("    L_30:", "L_30:").replace("h(b);", call),
        );
        lines.extend(pads.iter().flat_map(|code| pad(code)));
        lines
    };
    let mut lines = text(WITH_PAD[0]);
    apply(&mut lines, &Bools::default());
    assert_eq!(lines, text(WITH_PAD[usize::from(changes)]), "{pads:?}");
}

#[test]
fn a_landing_pad_that_names_nothing_of_the_function_stays_behind_it() {
    with_pads(&[], true);
    with_pads(&["    drop(rbx);"], true);
    // Its own `v1`, and a parameter that nothing writes.
    with_pads(&["    uint64_t v1 = rax;\n    drop(v1, a);"], true);
    with_pads(
        &["    uint64_t v1 = rax;\n    drop(v1);", "    drop(rbx);"],
        true,
    );
}

#[test]
fn a_landing_pad_that_names_what_the_copies_name_keeps_the_text() {
    // The value the function left in its variable.
    copies_with_pads("h(v1);", &["    drop(v1);"], false);
    copies_with_pads("h(v1);", &["    drop(rbx);", "    drop(v1);"], false);
    // One routine's own `v1` is none of the next, nor one in a block of the
    // code behind that.
    copies_with_pads(
        "h(v1);",
        &["    uint64_t v1 = rax;\n    drop(v1);", "    drop(v1);"],
        false,
    );
    copies_with_pads(
        "h(v1);",
        &[
            "    if (rbx != 0) {\n        uint64_t v1 = rax;\n        drop(v1);\n    }\n    drop(v1);",
        ],
        false,
    );
    copies_with_pads("h(v1);", &["    drop(v1);\n    uint64_t v1 = rax;"], false);
    // One place of the frame, though both declare it.
    copies_with_pads(
        "h(local_40);",
        &["    uint32_t local_40;\n    drop(local_40);"],
        false,
    );
    // A parameter with another value than the caller's.
    with_pads(&["    drop(b);"], false);
    // A jump back into the function.
    with_pads(&["    goto L_30;"], false);
}

/// The lines that name the variable stay as they are and where they are: at
/// each call it holds what it held.
#[test]
fn a_landing_pad_may_name_a_variable_whose_lines_stay() {
    with_pads(&["    drop(v1);"], true);
    with_pads(&["    uint32_t local_40;\n    drop(local_40);"], true);
    with_pads(&["    drop(v1);", "    drop(rbx);"], true);
}

/// Two calls whose exceptions run different cleanups stay two calls, the
/// tests that lead to them too.
#[test]
fn calls_with_different_landing_pads_are_not_joined() {
    use super::super::call_pads::Calls;
    let text = |body: &str| {
        // A label stands one level out.
        let body = body.replace("    L_30:", "L_30:");
        let mut lines = function("uint32_t f(uint32_t a, uint32_t b) {", &body);
        lines.extend(pad("    drop(rbx);"));
        lines
    };
    let calls = |alike: bool| {
        Calls::Named(
            [
                ("g".to_owned(), true),
                ("h".to_owned(), alike),
                ("k".to_owned(), true),
            ]
            .into(),
        )
    };
    let mut lines = text(WITH_PAD[0]);
    super::apply(&mut lines, &Bools::default(), &calls(false));
    assert_eq!(lines, text(WITH_PAD[0]));
    super::apply(&mut lines, &Bools::default(), &Calls::Unread);
    assert_eq!(lines, text(WITH_PAD[0]));
    super::apply(&mut lines, &Bools::default(), &calls(true));
    assert_eq!(lines, text(WITH_PAD[1]));
}

/// A routine that goes back to an address of the body needs the label that
/// stands there.
#[test]
fn a_landing_pad_that_goes_on_at_a_label_keeps_the_text() {
    with_pads(&["    __continue_in_body(0x30);"], false);
    with_pads(&["    __continue_in_body(0x34);"], true);
}

#[test]
fn a_short_tail_of_another_variable_is_no_copy() {
    // The arm stores the outer `v1`, what follows one of its own.
    stays(
        "
    uint32_t v1 = k(b);
    if (m(b) != 0) {
        if (a == 0) {
            *b = v1;
            return v1;
        }
        uint32_t v1 = k(2);
        *b = v1;
        return v1;
    }
    return 0;",
    );
}

#[test]
fn a_short_tail_of_an_arm_and_of_what_follows_stands_once() {
    // The arm is the tail alone.
    becomes(
        "
    uint32_t *v1 = k(a);
    if (v1 == 0) {
        *b = v1;
        return v1;
    }
    *v1 = 7;
    h(v1);
    v1[2] = 0;
    v1[3] = 1;
    *b = v1;
    return v1;",
        "
    uint32_t *v1 = k(a);
    if (v1 != 0) {
        *v1 = 7;
        h(v1);
        v1[2] = 0;
        v1[3] = 1;
    }
    *b = v1;
    return v1;",
    );
    // Little moves.
    becomes(
        "
    if (a > 3) {
        g(1);
        h(2);
        *b = a;
        return 1;
    }
    k(a);
    *b = a;
    return 1;",
        "
    if (a > 3) {
        g(1);
        h(2);
    } else {
        k(a);
    }
    *b = a;
    return 1;",
    );
    // Much would go one level in for two lines less.
    stays(
        "
    if (a > 3) {
        g(1);
        *b = a;
        return 1;
    }
    k(a);
    k(2);
    k(3);
    k(4);
    *b = a;
    return 1;",
    );
    // `return 0;` is as short as the block it would save.
    stays(
        "
    if (a > 3) return 0;
    k(a);
    return 0;",
    );
}
