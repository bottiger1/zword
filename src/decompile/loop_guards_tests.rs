//! Expected texts are written by hand from what C runs. A `uint32_t` compared
//! with an `int32_t` is compared without a sign, so there `n > 0` and
//! `0 < n` of the loop are not the same test.

use super::super::equal_ends::apply_alike as apply;
use super::super::truth::Bools;

const HEAD: &str = "uint32_t f(uint64_t *a, int32_t n) {";

#[track_caller]
fn becomes(before: &str, after: &str) {
    let function = |body: &str| -> Vec<String> {
        let body = body.lines().skip(1).map(str::to_owned);
        (std::iter::once(HEAD.to_owned()).chain(body))
            .chain(["}".to_owned()])
            .collect()
    };
    let mut lines = function(before);
    apply(&mut lines, &Bools::default());
    assert_eq!(lines.join("\n"), function(after).join("\n"));
}

#[track_caller]
fn stays(body: &str) {
    becomes(body, body);
}

/// The loop of a counter of type `kind`, guarded by `guard` and tested by
/// `test`.
fn loop_of(kind: &str, guard: &str, start: &str, test: &str) -> String {
    format!(
        "
    {kind} v1;
    if ({guard}) {{
        v1 = {start};
        do {{
            g(v1);
            v1 = v1 + 1;
        }} while ({test});
    }}
    return 0;"
    )
}

#[test]
fn a_guard_that_is_the_first_test_goes() {
    for (kind, guard, start, test) in [
        ("int32_t", "n > 0", "0", "v1 < n"),
        ("uint32_t", "n > 0", "0", "(int32_t)v1 < n"),
        ("uint16_t", "n > 0", "0", "v1 < n"),
        ("uint64_t", "n > 1", "1", "n > (int32_t)v1"),
        // A load made once by the guard is made once by the first test.
        (
            "int32_t",
            "(int32_t)*(uint32_t*)a > 0",
            "0",
            "v1 < (int32_t)*(uint32_t*)a",
        ),
        ("uint32_t", "*(uint32_t*)a > 0", "0", "v1 < *(uint32_t*)a"),
        ("uint32_t", "n != 0", "0", "v1 != n"),
        ("int32_t", "n != 7", "n", "v1 != 7"),
    ] {
        becomes(
            &loop_of(kind, guard, start, test),
            &format!(
                "
    {kind} v1;
    for (v1 = {start}; {test}; v1 = v1 + 1) {{
        g(v1);
    }}
    return 0;"
            ),
        );
    }
}

#[test]
fn a_guard_that_may_come_out_otherwise_stays() {
    for (kind, guard, start, test) in [
        // -1 is no number above 0, but `v1 < n` takes it for the largest.
        ("uint32_t", "n > 0", "0", "v1 < n"),
        ("uint64_t", "n > 0", "0", "v1 < n"),
        // The type of the member is not known.
        ("uint32_t", "a->field_8 > 0", "0", "v1 < a->field_8"),
        ("int32_t", "n > 0", "1", "v1 < n"),
        ("int32_t", "n > 0", "0", "v1 <= n"),
        ("int32_t", "n >= 0", "0", "v1 < n"),
        // 300 is 44 in the counter.
        ("uint8_t", "n > 300", "300", "v1 < n"),
        // The low half of `n` may be 0 where `n` is not.
        ("uint16_t", "n != 0", "n", "v1 != 0"),
        // The guard ran `k` before the counter was set, which is not known to
        // be of no matter here.
        ("int32_t", "k(a) > 0", "0", "v1 < k(a)"),
        // A start that is loaded, though no loop runs.
        ("int32_t", "n != 7", "*(uint32_t*)a", "v1 != 7"),
    ] {
        stays(&loop_of(kind, guard, start, test));
    }
}

#[test]
fn a_counter_something_else_reads_keeps_the_guard() {
    stays(
        "
    int32_t v1;
    v1 = 5;
    if (n > 0) {
        v1 = 0;
        do {
            g(v1);
            v1 = v1 + 1;
        } while (v1 < n);
    }
    return v1;",
    );
    // `k` may change the counter, and keep its address.
    stays(
        "
    int32_t v1;
    if (n > 0) {
        v1 = 0;
        do {
            k(&v1);
            v1 = v1 + 1;
        } while (v1 < n);
    }
    return 0;",
    );
}

#[test]
fn a_start_with_a_global_stays_behind_the_guard() {
    // A load of memory, which the code makes only where the loop runs.
    stays(
        "
    extern uint32_t g_1;
    uint32_t v1;
    if (n != 7) {
        v1 = g_1;
        do {
            n = k(v1);
        } while (n != 7);
    }
    return 0;",
    );
    // `k` and other functions see the store.
    stays(
        "
    extern uint64_t *g_1;
    if (n != 7) {
        g_1 = a;
        do {
            n = k(g_1);
        } while (n != 7);
    }
    return 0;",
    );
}

#[test]
fn a_loop_whose_step_is_not_its_end_is_a_while() {
    // `continue` would run the step of a `for`.
    becomes(
        "
    int32_t v1;
    if (n > 0) {
        v1 = 0;
        do {
            if (k(v1) != 0) {
                v1 = v1 + 2;
                continue;
            }
            v1 = v1 + 1;
        } while (v1 < n);
    }
    return 0;",
        "
    int32_t v1;
    v1 = 0;
    while (v1 < n) {
        if (k(v1) != 0) {
            v1 = v1 + 2;
            continue;
        }
        v1 = v1 + 1;
    }
    return 0;",
    );
    // `g` reads what the step wrote.
    becomes(
        "
    int32_t v1;
    if (n > 0) {
        v1 = 0;
        do {
            v1 = v1 + 1;
            g(v1);
        } while (v1 < n);
    }
    return 0;",
        "
    int32_t v1;
    v1 = 0;
    while (v1 < n) {
        v1 = v1 + 1;
        g(v1);
    }
    return 0;",
    );
}

#[test]
fn a_step_trades_places_only_with_steps_of_others() {
    becomes(
        "
    int32_t v1;
    uint64_t v2;
    if (n > 0) {
        v1 = 0;
        v2 = 0;
        do {
            g(v1, v2);
            v1 = v1 + 1;
            v2 = v2 + 8;
        } while (v1 < n);
    }
    return 0;",
        "
    int32_t v1;
    uint64_t v2;
    v2 = 0;
    for (v1 = 0; v1 < n; v1 = v1 + 1) {
        g(v1, v2);
        v2 = v2 + 8;
    }
    return 0;",
    );
    // `v2` is made of the stepped counter.
    becomes(
        "
    int32_t v1;
    int32_t v2;
    if (n > 0) {
        v1 = 0;
        v2 = 0;
        do {
            g(v1, v2);
            v1 = v1 + 1;
            v2 = v1 + 8;
        } while (v1 < n);
    }
    return 0;",
        "
    int32_t v1;
    int32_t v2;
    v1 = 0;
    v2 = 0;
    while (v1 < n) {
        g(v1, v2);
        v1 = v1 + 1;
        v2 = v1 + 8;
    }
    return 0;",
    );
}

/// A loop over `body`, whose lines end with the step, behind the lines `front`.
#[track_caller]
fn is_a_while(front: &str, body: &[&str]) {
    let lines = |indent: &str| -> String {
        (body.iter())
            .map(|line| format!("{indent}{line}\n"))
            .collect()
    };
    becomes(
        &format!(
            "\n{front}    int32_t v1;\n    if (n > 0) {{\n        v1 = 0;\n        do {{\n{}        }} while (v1 < n);\n    }}\n    return 0;",
            lines("            ")
        ),
        &format!(
            "\n{front}    int32_t v1;\n    v1 = 0;\n    while (v1 < n) {{\n{}    }}\n    return 0;",
            lines("        ")
        ),
    );
}

#[test]
fn a_step_that_reads_a_variable_of_the_body_stays_in_it() {
    // The life of `v2` ends with the body: the head of a `for` does not know
    // it. With another `v2` outside it would compile, and add that one.
    for front in ["", "    uint32_t v2 = k(7);\n    g(v2);\n"] {
        is_a_while(front, &["uint32_t v2 = k(v1);", "h(v2);", "v1 = v1 + v2;"]);
        is_a_while(
            front,
            &[
                "uint32_t v2;",
                "uint32_t v3 = k(v1);",
                "v2 = m(v1);",
                "h(v2);",
                "v1 = v1 + v3 * v2;",
            ],
        );
        // Another step behind it.
        is_a_while(
            front,
            &[
                "uint32_t v2 = k(v1);",
                "h(v2);",
                "v1 = v1 + v2;",
                "n = n - 1;",
            ],
        );
    }
}

#[test]
fn a_step_may_read_what_an_inner_block_has_too() {
    // The `v2` of the `if` is dead where the step runs: the step reads the
    // outer one, in the body as in the head.
    becomes(
        "
    int32_t v1;
    uint32_t v2 = k(7);
    if (n > 0) {
        v1 = 0;
        do {
            if (m(v1) != 0) {
                uint32_t v2 = r(a);
                g(v2);
                h(v2);
            }
            v1 = v1 + v2;
        } while (v1 < n);
    }
    return 0;",
        "
    int32_t v1;
    uint32_t v2 = k(7);
    for (v1 = 0; v1 < n; v1 = v1 + v2) {
        if (m(v1) != 0) {
            uint32_t v2 = r(a);
            g(v2);
            h(v2);
        }
    }
    return 0;",
    );
}

#[test]
fn a_declared_start_goes_to_no_other_variable_of_its_name() {
    // Two `v2` in one list do not compile.
    for (front, behind) in [("    uint64_t v2;\n", ""), ("", "    uint64_t v2;\n")] {
        stays(&format!(
            "
{front}    if (n > 0) {{
        uint64_t v2 = (uint64_t)n * 8;
        do {{
            n = k(v2);
        }} while (n > 0);
    }}
{behind}    return 0;"
        ));
    }
}

#[test]
fn a_declared_start_goes_out_where_no_jump_comes_by() {
    becomes(
        "
    if (n > 0) {
        uint64_t v2 = (uint64_t)n * 8;
        do {
            n = k(v2);
        } while (n > 0);
    }
    return 0;",
        "
    uint64_t v2 = (uint64_t)n * 8;
    while (n > 0) {
        n = k(v2);
    }
    return 0;",
    );
    // `goto` would jump into the life of `v2`.
    stays(
        "
    if (k(n) == 3) goto L_1;
    if (n > 0) {
        uint64_t v2 = (uint64_t)n * 8;
        do {
            n = k(v2);
        } while (n > 0);
    }
    g(1);
L_1:
    return 0;",
    );
}

#[test]
fn a_start_that_reads_what_an_earlier_round_left_stays() {
    // With `k(a)` 0 in the first round, `v1` would be one more in the second.
    stays(
        "
    int32_t v1 = 0;
    do {
        n = k(a);
        if (n > 7) {
            v1 = v1 + 1;
            do {
                n = m(v1);
            } while (n > 7);
        }
    } while (r(a) != 0);
    return 0;",
    );
    stays(
        "
    int32_t v1 = 0;
    int32_t v2 = 0;
    do {
        n = k(a);
        if (n > 7) {
            v2 = v1;
            v1 = 5;
            do {
                v1 = m(v1, v2);
                n = v1;
            } while (n > 7);
        }
    } while (r(a) != 0);
    return 0;",
    );
}

#[test]
fn a_loop_something_jumps_into_keeps_its_starts() {
    // The jump finds the `v1` of an earlier round.
    stays(
        "
    int32_t v1;
    do {
        if (k(a) == 3) goto L_1;
        if (n > 0) {
            v1 = 0;
            do {
                g(v1);
            L_1:
                h(v1);
                v1 = v1 + 1;
            } while (v1 < n);
        }
    } while (r(a) != 0);
    return 0;",
    );
}
