use super::*;

fn left(body: &str) -> String {
    let mut lines: Vec<String> = std::iter::once("void f(uint64_t rcx) {")
        .chain(body.lines())
        .chain(["}"])
        .map(str::to_owned)
        .collect();
    apply(&mut lines);
    lines[1..lines.len() - 1].join("\n")
}

fn stays(body: &str) {
    assert_eq!(left(body), body);
}

const LOOP: &str = "    uint32_t i;
    for (i = 0; i < 9; i++) {
        if (rcx == i) goto L_2000;
        if (sub_1000(i) != 0) {
            sub_1100(i);
            goto L_2000;
        }
    L_1000:
    }
    return;
L_2000:
    uint64_t v1 = sub_1200(i);
    if (v1 != 0) {
        sub_1300(v1);
    }
    goto L_1000;";

#[test]
fn a_block_goes_back_to_the_end_of_its_loop() {
    let now = "    uint32_t i;
    for (i = 0; i < 9; i++) {
        if (rcx == i) goto L_2000;
        if (sub_1000(i) != 0) {
            sub_1100(i);
            goto L_2000;
        }
        continue;
    L_2000:
        uint64_t v1 = sub_1200(i);
        if (v1 != 0) {
            sub_1300(v1);
        }
    }
    return;";
    assert_eq!(left(LOOP), now);
}

/// A block with a label of its own in it.
const INNER: &str = "    uint32_t i;
    for (i = 0; i < 9; i++) {
        if (rcx == i) goto L_2000;
        if (sub_1000(i) != 0) goto L_2000;
        sub_1100(i);
    L_1000:
    }
    sub_1500();
    return;
L_2000:
    sub_1200(i);
L_2100:
    sub_1300(i);
    if (sub_1310(i) != 0) goto L_2100;
    goto L_1000;";

#[test]
fn a_block_stays_where_a_label_in_it_is_entered_from_outside_the_loop() {
    // Its own jump to the label moves with it, and one of the loop may stay.
    assert_ne!(left(INNER), INNER);
    let call = "        sub_1100(i);\n";
    assert!(INNER.contains(call));
    let of_loop = INNER.replace(call, "        if (sub_1100(i) != 0) goto L_2100;\n");
    assert_ne!(left(&of_loop), of_loop);

    let jump = "    if (sub_1400() != 0) goto L_2100;\n";
    let in_front = INNER.replace("    for (", &format!("{jump}    for ("));
    let behind = INNER.replace("    sub_1500();\n", jump);
    for body in [in_front, behind] {
        assert!(body.contains(jump));
        stays(&body);
    }
}

/// [`LOOP`] with a longer block.
fn long() -> String {
    LOOP.replace(
        "        sub_1300(v1);\n",
        "        sub_1300(v1);\n        sub_1310();\n        sub_1320();\n",
    )
}

/// What follows the label is not skipped, and no jump passes the value `v1`
/// starts with.
#[test]
fn a_block_before_the_rest_of_the_body_is_jumped_over() {
    let place = ("L_1000:\n", "L_1000:\n        sub_1400(i);\n");
    // A short one, which leaves as many jumps, stays.
    stays(&LOOP.replace(place.0, place.1));
    let was = long().replace(place.0, place.1);
    let now = "    uint32_t i;
    uint64_t v1;
    for (i = 0; i < 9; i++) {
        if (rcx == i) goto L_2000;
        if (sub_1000(i) != 0) {
            sub_1100(i);
            goto L_2000;
        }
        goto L_1000;
    L_2000:
        v1 = sub_1200(i);
        if (v1 != 0) {
            sub_1300(v1);
            sub_1310();
            sub_1320();
        }
    L_1000:
        sub_1400(i);
    }
    return;";
    assert_eq!(left(&was), now);
    let more = was.replace(
        "    uint32_t i;\n",
        "    uint32_t i;\n    uint64_t v8, v9;\n",
    );
    assert!(left(&more).contains("    uint64_t v8, v9, v1;\n    for"));
    let was = was.replace("    L_1000:\n", "        return;\n    L_1000:\n");
    let now = left(&was);
    assert!(
        now.contains("        return;\n    L_2000:\n        uint64_t v1 = sub_1200(i);\n"),
        "{now}"
    );
    assert!(
        now.ends_with("        }\n        sub_1400(i);\n    }\n    return;"),
        "{now}"
    );
}

/// A declaration that is not the same without its value stays, and the block.
#[test]
fn a_value_that_makes_the_variable_keeps_the_block() {
    let was = long().replace("L_1000:\n", "L_1000:\n        sub_1400(i);\n");
    for ty in [
        "const uint64_t v1",
        "uint64_t &v1",
        "struct obj v1",
        "uint64_t v1[2]",
        "uint64_t size",
        "auto v1",
    ] {
        stays(
            &was.replace("uint64_t v1", ty)
                .replace("v1 != 0", "rcx != 0")
                .replace("sub_1300(v1)", "sub_1300(rcx)"),
        );
    }
    for ty in [
        "struct obj *v1",
        "const char *v1",
        "ns::obj **v1",
        "float v1",
    ] {
        let now = left(&was.replace("uint64_t v1", ty));
        assert!(now.contains(&format!("    {ty};\n    for")), "{now}");
    }
}

/// `continue;` goes on where the end of the body does.
#[test]
fn a_block_goes_to_the_end_of_every_kind_of_loop() {
    for (head, close) in [
        ("for (i = 0; i < 9; i++) {", "}"),
        ("while (i != 9) {", "}"),
        ("while (true) {", "}"),
        ("do {", "} while (i != 9);"),
    ] {
        let was = LOOP
            .replace("for (i = 0; i < 9; i++) {", head)
            .replace("L_1000:\n    }", &format!("L_1000:\n    {close}"));
        let now = left(&was);
        assert!(now.contains("        continue;\n    L_2000:\n"), "{now}");
        assert!(
            now.ends_with(&format!("        }}\n    {close}\n    return;")),
            "{now}"
        );
    }
    // Behind the label another line of the body runs; the loop inside takes
    // a `continue;` for its own, and the block with one entry from outside it
    // stays; the end of a `switch` is none of the loop's.
    let last = "    L_1000:\n    }\n";
    stays(&LOOP.replace(
        last,
        "        while (sub_1400(i) != 0) {\n            sub_1500();\n        L_1000:\n        }\n    }\n",
    ));
    for end in [
        "        switch (i) {\n        case 1:\n            sub_1500();\n        L_1000:\n        }\n    }\n",
        "        if (i == 2) {\n            sub_1500();\n        L_1000:\n        }\n    }\n",
    ] {
        stays(&LOOP.replace(last, end));
    }
    let now = left(&long().replace(last, "    L_1000:\n        sub_1400(i);\n    }\n"));
    assert!(!now.contains("continue;"), "{now}");
    assert!(now.contains("goto L_1000;\n"), "{now}");
}

#[test]
fn a_block_stays_where_it_would_not_be_the_same() {
    for (was, now) in [
        // Another way comes to it from before the loop.
        (
            "    uint32_t i;\n",
            "    uint32_t i;\n    if (rcx == 7) goto L_2000;\n",
        ),
        // The function goes on into it.
        ("    return;\nL_2000:", "    sub_1500();\nL_2000:"),
        // Its variable is read elsewhere.
        ("    L_1000:\n", "    L_1000:\n        sub_1400(v1);\n"),
        // The name means another variable in the loop.
        (
            "        if (rcx == i)",
            "        uint64_t v1 = i;\n        if (rcx == i)",
        ),
        // What it reads is declared behind the loop.
        (
            "    return;\nL_2000:\n",
            "    uint32_t v2 = sub_1500();\n    return;\nL_2000:\n    v2 = i;\n    sub_1600(v2);\n",
        ),
        // The `break` would leave the loop.
        ("        sub_1300(v1);\n", "        break;\n"),
        // It goes on elsewhere.
        ("    goto L_1000;", "    return;"),
    ] {
        let body = LOOP.replace(was, now);
        assert_ne!(body, LOOP);
        assert_eq!(left(&body), body);
    }
}

/// A `break` of a loop the block has itself.
#[test]
fn a_block_with_a_loop_of_its_own_moves() {
    let was = LOOP.replace(
        "    goto L_1000;",
        "    while (true) {\n        if (sub_1500() == 0) break;\n    }\n    goto L_1000;",
    );
    let now = left(&was);
    assert!(
        now.contains("            if (sub_1500() == 0) break;\n        }\n    }\n    return;"),
        "{now}"
    );
}

/// C++ has no jump past what a variable starts with, a `switch` to one of its
/// labels neither.
#[test]
fn no_jump_past_a_value_is_made() {
    // `if (rcx == i) goto L_2000;` passes `v2` at the new place.
    let now = left(&LOOP.replace(
        "        if (sub_1000(i) != 0) {",
        "        uint64_t v2 = i;\n        if (v2 != 0) {",
    ));
    assert!(now.contains("    uint64_t v2;\n    for"), "{now}");
    assert!(now.contains("\n        v2 = i;\n"), "{now}");
    // `goto L_1000;` passes `v1` there.
    let now = left(&LOOP.replace(
        "        if (rcx == i) goto L_2000;\n",
        "        if (rcx == i) goto L_2000;\n        if (rcx == 9) goto L_1000;\n",
    ));
    assert!(now.contains("    uint64_t v1;\n    for"), "{now}");
    // Without a value nothing is passed.
    let plain = (LOOP.replace("uint64_t v1 = sub", "v1 = sub"))
        .replace("uint32_t i;", "uint32_t i;\n    uint64_t v1;")
        .replace(
            "        if (rcx == i) goto L_2000;\n",
            "        if (rcx == i) goto L_2000;\n        if (rcx == 9) goto L_1000;\n",
        );
    assert_ne!(left(&plain), plain);
    let body: Vec<String> = "    switch (rcx) {
    case 1:
        uint64_t v1 = 3;
        break;
    case 2:
        break;
    default:
        break;
    }"
    .lines()
    .map(str::to_owned)
    .collect();
    assert_eq!(skipped_values(&body).len(), 2);
}

/// Blocks with labels of their own, for several loops, and in a chain.
#[test]
fn a_block_moves_as_a_whole() {
    let inner = LOOP
        .replace(
            "        sub_1300(v1);\n",
            "        if (v1 == 7) goto L_2100;\n        sub_1300(v1);\n",
        )
        .replace(
            "    goto L_1000;",
            "L_2100:\n    sub_1350();\n    goto L_1000;",
        );
    let now = left(&inner);
    assert!(
        now.ends_with("        }\n    L_2100:\n        sub_1350();\n    }\n    return;"),
        "{now}"
    );
    // No jump goes into an arm from outside it.
    stays(&LOOP.replace(
        "    L_1000:\n",
        "        if (i == 2) {\n            sub_1500();\n        L_1000:\n            sub_1600();\n        }\n",
    ));
    // A second loop goes to the same block.
    stays(&LOOP.replace(
        "    return;\n",
        "    for (i = 0; i < 9; i++) {\n        if (rcx == i) goto L_2000;\n    }\n    return;\n",
    ));
    // The first block goes on to the second, not into the loop: both stay.
    let chain = LOOP.replace("    goto L_1000;", "    goto L_3000;")
        + "\nL_3000:\n    sub_1700();\n    goto L_1000;";
    let now = left(&chain);
    assert_eq!(now, chain);
    // A `case` goes to it.
    let case = LOOP.replace(
        "        if (rcx == i) goto L_2000;\n",
        "        switch (rcx) {\n        case 1:\n            goto L_2000;\n        default:\n            break;\n        }\n",
    );
    let now = left(&case);
    assert!(
        now.contains("            goto L_2000;\n        default:"),
        "{now}"
    );
    assert!(now.contains("        continue;\n    L_2000:\n"), "{now}");
}

/// Two labels stand at the place the block goes to. A jump to the first one
/// goes on behind the block.
#[test]
fn no_label_runs_on_into_the_block() {
    let was = LOOP
        .replace(
            "        if (rcx == i) goto L_2000;\n",
            "        if (rcx == i) goto L_2000;\n        if (rcx == 9) goto L_900;\n",
        )
        .replace(
            "    L_1000:\n",
            "        break;\n    L_900:\n    L_1000:\n        sub_1400(i);\n",
        );
    let now = left(&was);
    assert!(
        now.contains("        break;\n    L_2000:\n        v1 = sub_1200(i);\n"),
        "{now}"
    );
    assert!(
        now.ends_with("        }\n    L_900:\n        sub_1400(i);\n    }\n    return;"),
        "{now}"
    );
    // A label that only goes on to another place stays.
    stays(&(LOOP.replace("goto L_1000;", "goto L_900;") + "\nL_900:\n    goto L_1000;"));
}

/// Loops whose inner loop stands behind them, entered at its first line.
const INNER_LOOP: &str = "    uint32_t v1, v2;
    v1 = sub_1000(rcx);
    do {
        v2 = sub_1010(v1);
        if (v2 == 0) {
            sub_1020(v1);
            goto L_2000;
        }
        if (v2 == 1) goto L_2000;
        v1 = v2;
    L_1000:
    } while (v1 != 9);
    sub_1100(rcx);
    return;
    while (true) {
    L_2000:
        if (sub_1200(v1) != v2) goto L_1000;
        v2 = v1;
        if (v2 == 9) break;
        v1 = sub_1210(v2);
    }
    sub_1100(rcx);";

#[test]
fn a_loop_entered_at_its_first_line_goes_back() {
    let now = "    uint32_t v1, v2;
    v1 = sub_1000(rcx);
    do {
        v2 = sub_1010(v1);
        if (v2 == 0) {
            sub_1020(v1);
            goto L_2000;
        }
        if (v2 == 1) goto L_2000;
        v1 = v2;
        continue;
        while (true) {
        L_2000:
            if (sub_1200(v1) != v2) goto L_1000;
            v2 = v1;
            if (v2 == 9) break;
            v1 = sub_1210(v2);
        }
        sub_1100(rcx);
        return;
    L_1000:
    } while (v1 != 9);
    sub_1100(rcx);
    return;";
    assert_eq!(left(INNER_LOOP), now);
    // A `return;` that is there already moves with the block.
    assert_eq!(left(&format!("{INNER_LOOP}\n    return;")), now);
    // One with a value: no `return;` may be made.
    stays(&INNER_LOOP.replace("return;", "return 1;"));
}

#[test]
fn a_loop_goes_back_to_the_rest_of_the_body() {
    let was = INNER_LOOP
        .replace(
            "    } while (v1 != 9);",
            "        sub_1300(v1);\n    } while (v1 != 9);",
        )
        .replace(
            "    }\n    sub_1100(rcx);",
            "    }\n    sub_1220(v1);\n    goto L_1000;",
        );
    let now = left(&was);
    assert!(
        now.contains(
            "        v1 = v2;
        goto L_1000;
        while (true) {
        L_2000:"
        ) && now.contains(
            "        }
        sub_1220(v1);
    L_1000:
        sub_1300(v1);
    } while (v1 != 9);"
        ),
        "{now}"
    );
}

#[test]
fn a_block_that_leaves_for_two_places_of_the_loop_stays() {
    let two = INNER_LOOP
        .replace(
            "        v1 = v2;\n    L_1000:",
            "        v1 = v2;\n    L_1100:\n        sub_1300(v1);\n    L_1000:",
        )
        .replace(
            "        v2 = v1;\n",
            "        v2 = v1;\n        if (sub_1230(v2) != 0) goto L_1100;\n",
        );
    stays(&two);
}

#[test]
fn a_block_that_goes_back_to_its_own_label_moves() {
    let was = LOOP.replace(
        "    if (v1 != 0) {",
        "    if (v1 == 7) goto L_2000;\n    if (v1 != 0) {",
    );
    assert_ne!(was, LOOP);
    let now = left(&was);
    let of_loop = now.find("L_2000:\n").expect("moved");
    assert!(of_loop < now.find("    return;").unwrap(), "{now}");
    assert!(now.contains("        if (v1 == 7) goto L_2000;"), "{now}");
}

#[test]
fn no_block_stands_in_front_of_what_the_loop_does_first() {
    let first = "        if (rcx == i) goto L_2000;\n";
    let was = long()
        .replace("    L_1000:\n", "")
        .replace(first, &format!("    L_1000:\n{first}"));
    assert_ne!(was, long());
    stays(&was);
}
