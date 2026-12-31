use super::super::equal_ends::apply_alike as apply;
use super::super::truth::Bools;

fn text(body: &str) -> Vec<String> {
    let header = "uint32_t f(uint32_t n, uint32_t want, uint32_t *p) {";
    (std::iter::once(header).chain(body.trim_matches('\n').lines()))
        .chain(["}"])
        .map(str::to_owned)
        .collect()
}

#[track_caller]
fn becomes(before: &str, after: &str) {
    let mut lines = text(before);
    apply(&mut lines, &Bools::default());
    assert_eq!(lines.join("\n"), text(after).join("\n"));
}

#[track_caller]
fn stays(body: &str) {
    becomes(body, body);
}

const DOUBLED: &str = "
    if (n != 0) {
        do {
        L_1:
            n *= 2;
        } while (want > n);
        k(n);
    } else if (want <= 4) {
        g(4);
    } else {
        n = 4;
        goto L_1;
    }
    return n;";

#[test]
fn the_start_value_goes_in_front_of_the_loop() {
    becomes(
        DOUBLED,
        "
    if (n == 0 && want <= 4) {
        g(4);
    } else {
        if (n == 0) n = 4;
        do {
            n *= 2;
        } while (want > n);
        k(n);
    }
    return n;",
    );
    // The jump in the first arm of the middle test, a loop left inside, and
    // the arm with the loop second.
    becomes(
        "
    if (n == 0) {
        if (want > 4) {
            g(1);
            n = 4;
            goto L_1;
        } else {
            g(4);
        }
    } else {
        while (true) {
        L_1:
            n *= 2;
            if (want <= n) break;
        }
    }
    return n;",
        "
    if (n != 0 || want > 4) {
        if (n == 0) {
            g(1);
            n = 4;
        }
        while (true) {
            n *= 2;
            if (want <= n) break;
        }
    } else {
        g(4);
    }
    return n;",
    );
}

#[test]
fn without_a_middle_test_the_loop_stands_behind() {
    becomes(
        "
    if (want == 9) {
        g(1);
    } else if (n != 0) {
        do {
        L_1:
            n *= 2;
        } while (want > n);
    } else {
        n = 4;
        goto L_1;
    }
    return n;",
        "
    if (want == 9) {
        g(1);
    } else {
        if (n == 0) n = 4;
        do {
            n *= 2;
        } while (want > n);
    }
    return n;",
    );
    // `v1` would come to stand in the function's own list.
    stays(
        "
    if (n != 0) {
        do {
        L_1:
            n *= 2;
        } while (want > n);
        uint32_t v1 = g(n);
        k(v1);
    } else {
        n = 4;
        goto L_1;
    }
    return n;",
    );
}

#[test]
fn a_label_with_other_jumps_stays() {
    becomes(
        "
    if (n != 0) {
        do {
        L_1:
            n *= 2;
        } while (want > n);
    } else if (want <= 4) {
        g(4);
    } else {
        n = 4;
        goto L_1;
    }
    if (g(n) == 7) goto L_1;
    return n;",
        "
    if (n == 0 && want <= 4) {
        g(4);
    } else {
        if (n == 0) n = 4;
        do {
        L_1:
            n *= 2;
        } while (want > n);
    }
    if (g(n) == 7) goto L_1;
    return n;",
    );
}

#[test]
fn a_test_that_may_come_out_other_is_made_once() {
    let other = |from: &str, to: &str| {
        assert!(DOUBLED.contains(from));
        stays(&DOUBLED.replace(from, to));
    };
    // A load, a call, a member, two variables.
    other("if (n != 0) {", "if (*p != 0) {");
    other("if (n != 0) {", "if (g(n) != 0) {");
    other("if (n != 0) {", "if (frame.n != 0) {");
    other("if (n != 0) {", "if (n != want) {");
    // The middle test changes something, or may.
    other("if (want <= 4) {", "if (g(want) <= 4) {");
    other("if (want <= 4) {", "if ((n = want) <= 4) {");
    other("if (want <= 4) {", "if (n++ <= want) {");
    // Somebody else may write `n`.
    other("    return n;", "    k(&n);\n    return n;");
}

#[test]
fn a_loop_with_a_test_at_its_head_is_not_entered_there() {
    let head = DOUBLED.replace("        do {", "        while (want > n) {");
    stays(&head.replace("        } while (want > n);", "        }"));
    // The label is behind the first statement of the loop.
    stays(&DOUBLED.replace("        L_1:\n", "            k(1);\n        L_1:\n"));
}

#[test]
fn a_test_made_once_may_be_any() {
    // Nothing stands before the jump, so no test is made again.
    becomes(
        "
    if (g(n) != 0) {
        do {
        L_1:
            n *= 2;
        } while (want > n);
    } else if (g(want) == 4) {
        g(4);
    } else {
        goto L_1;
    }
    return n;",
        "
    if (g(n) == 0 && g(want) == 4) {
        g(4);
    } else {
        do {
            n *= 2;
        } while (want > n);
    }
    return n;",
    );
}
