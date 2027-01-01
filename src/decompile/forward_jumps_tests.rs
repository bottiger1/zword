use super::*;

fn lines(header: &str, body: &str) -> Vec<String> {
    std::iter::once(header)
        .chain(body.lines())
        .chain(["}"])
        .map(str::to_owned)
        .collect()
}

fn with(header: &str, body: &str) -> String {
    let mut lines = lines(header, body);
    apply(&mut lines, &Bools::default());
    lines[1..lines.len() - 1].join("\n")
}

fn left(body: &str) -> String {
    with("void f(uint64_t rcx, uint64_t rdx) {", body)
}

fn stays(body: &str) {
    assert_eq!(left(body), body);
}

/// `sub_3000` runs for every `rcx` but where both calls give 0, and then the
/// test of the loop.
#[test]
fn the_way_past_the_other_arm_goes_on_with_the_loop() {
    let body = "    do {
        if (rcx == 1) {
            if (sub_1000(rcx) != 0) goto L_10;
            sub_1100(rdx);
            if (sub_1200(rcx) != 0) goto L_10;
        } else {
        L_10:
            sub_3000(rcx);
            sub_3100(rcx);
            sub_3200(rcx);
        }
    } while (sub_1300(rcx) < rdx);";
    let now = "    do {
        if (rcx == 1) {
            if (sub_1000(rcx) == 0) {
                sub_1100(rdx);
                if (sub_1200(rcx) == 0) continue;
            }
        }
        sub_3000(rcx);
        sub_3100(rcx);
        sub_3200(rcx);
    } while (sub_1300(rcx) < rdx);";
    assert_eq!(left(body), now);
    // A step of the loop is not printed twice.
    stays(&body.replace("    } while", "        rcx += 1;\n    } while"));
}

/// A way out of the function: `return;` where the function gives nothing, the
/// `return` behind the `if` with its value else.
#[test]
fn the_way_past_the_other_arm_returns() {
    let body = "    if (rcx == 1) {
        if (sub_1000(rcx) != 0) goto L_10;
        sub_1100(rdx);
    } else {
        rdx = 4;
    L_10:
        sub_3000(rcx);
        sub_3100(rdx);
    }";
    let now = "    if (rcx == 1) {
        if (sub_1000(rcx) == 0) {
            sub_1100(rdx);
            return;
        }
    } else {
        rdx = 4;
    }
    sub_3000(rcx);
    sub_3100(rdx);";
    assert_eq!(left(body), now);
    let value = "uint64_t f(uint64_t rcx, uint64_t rdx) {";
    assert_eq!(
        with(value, &format!("{body}\n    return rdx;")),
        now.replace("return;", "return rdx;") + "\n    return rdx;"
    );
    // (Such a text has no `return` and is none this knows.)
    assert_eq!(with(value, body), body);
}

#[test]
fn what_stands_in_front_of_the_label_goes_to_the_way_that_runs_it() {
    let body = "    if (rcx == 1) {
        if (sub_1000(rcx) != 0) goto L_10;
        sub_1100(rdx);
    }
    return sub_2000(rcx);
L_10:
    sub_3000(rcx);
    return rdx;";
    // `rcx == 1` and `sub_1000(rcx)` not 0 alone lead to `L_10`; two ways
    // run `sub_2000`.
    let now = "    if (rcx != 1) return sub_2000(rcx);
    if (sub_1000(rcx) == 0) {
        sub_1100(rdx);
        return sub_2000(rcx);
    }
    sub_3000(rcx);
    return rdx;";
    let value = "uint64_t f(uint64_t rcx, uint64_t rdx) {";
    assert_eq!(with(value, body), now);
    let longer = |text: &str| {
        text.replace(
            "    return sub_2000",
            "    sub_2100(rcx);\n    return sub_2000",
        )
    };
    assert_eq!(with(value, &longer(body)), longer(body));
}

/// The rest that the way past the arm would run again is longer than what may
/// be copied.
#[test]
fn a_long_rest_is_not_copied() {
    let body = |rest: &str| {
        format!(
            "    if (rcx == 1) {{
        if (sub_1000(rcx) != 0) goto L_10;
        sub_1100(rdx);
    }} else {{
    L_10:
        sub_3000(rcx);
        sub_3100(rcx);
        sub_3200(rcx);
    }}
{rest}"
        )
    };
    stays(&body(
        "    sub_1(rcx);\n    sub_2(rcx);\n    sub_3(rcx);\n    sub_4(rcx);",
    ));
    stays(&body("    sub_1(rcx);"));
    let now = left(&body("    return;"));
    assert!(!now.contains("goto "), "{now}");
}

/// The jump stands in a loop of the arm, where an `if` cannot leave it.
#[test]
fn a_jump_out_of_a_loop_stays() {
    stays(
        "    if (rcx == 1) {
        do {
            if (sub_1000(rcx) != 0) goto L_10;
            rcx--;
        } while (rcx != 0);
        sub_1100(rdx);
    } else {
    L_10:
        sub_3000(rcx);
        sub_3100(rcx);
        sub_3200(rcx);
        sub_3300(rcx);
    }",
    );
}

/// `v1` of the arm is another variable than the one of the function.
#[test]
fn a_name_that_would_be_another_variable_keeps_the_jump() {
    stays(
        "    uint64_t v1 = rdx;
    if (rcx == 1) {
        if (sub_1000(rcx) != 0) goto L_10;
        sub_1100(rdx);
    } else {
        uint64_t v1;
    L_10:
        v1 = 3;
        sub_3000(rcx);
        sub_3100(v1);
    }
    sub_4000(v1);",
    );
}

/// The landing pad finds in `v1` what the call that threw found there, and
/// two lines that name it would be three.
#[test]
fn a_line_with_a_variable_of_a_landing_pad_is_not_copied() {
    let text = |name: &str| {
        let mut text = lines(
            "uint64_t f(uint64_t rcx, uint64_t rdx) {",
            "    uint64_t v1 = rdx;
    if (rcx == 1) {
        if (sub_1000(rcx) != 0) goto L_10;
        sub_1100(rdx);
    } else {
    L_10:
        sub_3000(rcx);
        sub_3100(rcx);
    }
    return sub_4000(v1);",
        );
        text.extend(
            format!(
                "void landing_pad_20() {{
    sub_9000({name});
}}"
            )
            .lines()
            .map(str::to_owned),
        );
        text
    };
    let mut shared = text("v1");
    apply(&mut shared, &Bools::default());
    assert_eq!(shared, text("v1"));
    let mut apart = text("7");
    apply(&mut apart, &Bools::default());
    assert!(!apart.iter().any(|line| line.contains("goto ")));
}

/// Out of the loop there is no place behind an `if` for the code: its line
/// stands where the jump stood. The jump to the other label stays.
#[test]
fn a_last_line_stands_in_the_place_of_a_jump() {
    let value = "uint64_t f(uint64_t rcx, uint64_t rdx) {";
    let body = "    if (rdx == 1) goto L_20;
    while (rcx < rdx) {
        if (sub_1000(rcx) != 0) goto L_10;
        rcx += 1;
    L_20:
        sub_1100(rcx);
    }
    sub_1200(rdx);
    return 0;
L_10:
    return sub_1300(rcx);";
    let now = "    if (rdx == 1) goto L_20;
    while (rcx < rdx) {
        if (sub_1000(rcx) != 0) return sub_1300(rcx);
        rcx += 1;
    L_20:
        sub_1100(rcx);
    }
    sub_1200(rdx);
    return 0;";
    assert_eq!(with(value, body), now);
    // Two lines are not printed twice.
    let longer = body.replace(
        "    return sub_1300",
        "    sub_1400(rdx);\n    return sub_1300",
    );
    assert_eq!(with(value, &longer), longer);
}

/// A jump in an inner loop: `continue;` would go on with that one.
#[test]
fn an_end_of_another_loop_is_not_written_there() {
    stays(
        "    while (rcx < rdx) {
        do {
            if (sub_1000(rcx) != 0) goto L_10;
            rdx--;
        } while (rdx != 7);
        sub_1500(rdx);
        sub_1600(rdx);
        sub_1700(rdx);
        sub_1800(rdx);
    L_10:
        rcx += 1;
    }",
    );
}

/// The label stands behind the `if` around the loop, where the loop goes on
/// when it ends: a `break;`. The jump to the other label stays.
#[test]
fn a_jump_to_where_the_loop_ends_is_a_break() {
    let body = "    if (rcx != 0) {
        do {
            sub_1000(rcx);
            if (rcx == rdx) goto L_10;
            if (rcx == 3) goto L_20;
            rcx += 2;
        L_20:
            rcx += 1;
        } while (rcx < 9);
    }
L_10:
    sub_2000(rcx);
    sub_2100(rcx);
    sub_2200(rcx);
    sub_2300(rcx);";
    let now = left(body);
    assert!(now.contains("if (rcx == rdx) break;"), "{now}");
    assert!(!now.contains("goto "), "{now}");
}

/// In a `switch` a `break;` ends that one; `continue;` is still the loop's.
#[test]
fn a_jump_out_of_a_switch_to_the_end_of_the_loop_continues() {
    let body = "    while (rcx < rdx) {
        rcx += 1;
        switch (rcx) {
        case 1:
            sub_1000(rcx);
            goto L_10;
        default:
            sub_1100(rcx);
            break;
        }
        sub_1200(rcx);
        sub_1300(rcx);
        sub_1400(rcx);
        sub_1500(rcx);
    L_10:
    }";
    let now = left(body);
    assert!(
        now.contains("sub_1000(rcx);\n            continue;"),
        "{now}"
    );
}

/// The code behind the jump leaves as the copy would.
#[test]
fn a_copy_does_not_leave_twice() {
    let body = "    while (rcx < rdx) {
        if (sub_1000(rcx) != 0) goto L_10;
        sub_1100(rcx);
        while (sub_1200(rcx) != 0) {
            if (sub_1300(rcx) != 0) {
                if (sub_1400(rcx) != 0) goto L_20;
                return;
            }
            rcx += 1;
        }
    L_10:
        rcx += 2;
    }
    return;
L_20:
    sub_2000(rcx);";
    let now = left(body);
    let want = "if (sub_1400(rcx) != 0) sub_2000(rcx);
                    return;";
    assert!(now.contains(want), "{now}");
}

/// Another part of the function goes on at a label of this one: it has to be
/// there.
#[test]
fn a_label_that_a_landing_pad_names_stays() {
    let text = |label: &str| {
        let mut text = lines(
            "void f(uint64_t rcx, uint64_t rdx) {",
            "    if (rcx == 1) {
        if (sub_1000(rcx) != 0) goto L_10;
        sub_1100(rdx);
    } else {
    L_10:
        sub_3000(rcx);
    }
    return;",
        );
        text.extend(
            format!("void landing_pad_20() {{\n    goto {label};\n}}")
                .lines()
                .map(str::to_owned),
        );
        text
    };
    let mut named = text("L_10");
    apply(&mut named, &Bools::default());
    assert!(named.iter().any(|line| line.trim() == "L_10:"));
    let mut apart = text("L_30");
    apply(&mut apart, &Bools::default());
    assert!(
        !apart.iter().any(|line| line.trim() == "L_10:"),
        "{apart:?}"
    );
}

/// Two copies of a line that reads `v1`: in the arm that has a `v1` of its
/// own it would read that one.
#[test]
fn a_copied_line_reads_the_same_variable() {
    let body = |name: &str| {
        format!(
            "    uint64_t v1 = rdx;
    while (rcx < rdx) {{
        if (rcx == 7) {{
            uint64_t {name} = sub_1000(rcx);
            if (sub_1100({name}) != 0) goto L_10;
        }}
        rcx += 1;
    }}
    sub_1200(rdx);
    return 0;
L_10:
    return sub_1300(v1);"
        )
    };
    let value = "uint64_t f(uint64_t rcx, uint64_t rdx) {";
    assert_eq!(with(value, &body("v1")), body("v1"));
    assert!(!with(value, &body("v2")).contains("goto "));
}
