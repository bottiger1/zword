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

/// A `goto` over the block would take the place of the one it saves.
#[test]
fn a_block_before_the_rest_of_the_body_moves_where_nothing_runs_into_it() {
    let was = LOOP.replace("L_1000:\n", "L_1000:\n        sub_1400(i);\n");
    stays(&was);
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
    stays(&LOOP.replace(last, "    L_1000:\n        sub_1400(i);\n    }\n"));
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
    stays(&LOOP.replace(
        "        if (sub_1000(i) != 0) {",
        "        uint64_t v2 = i;\n        if (v2 != 0) {",
    ));
    // `goto L_1000;` passes `v1` there.
    stays(&LOOP.replace(
        "        if (rcx == i) goto L_2000;\n",
        "        if (rcx == i) goto L_2000;\n        if (rcx == 9) goto L_1000;\n",
    ));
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
