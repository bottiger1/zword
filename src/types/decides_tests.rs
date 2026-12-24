use super::Flows;

/// Whether the call `is_dog(v1)` in `lines` decides.
fn decides(lines: &[&str]) -> bool {
    let at = lines
        .iter()
        .position(|line| line.contains("is_dog("))
        .unwrap();
    let line = lines[at];
    let open = line.find("is_dog(").unwrap() + "is_dog(".len();
    let args = &line[open..open + line[open..].find(')').unwrap()];
    let alone = line.trim().starts_with("is_dog(");
    Flows::read(lines.iter().copied()).decides(at, args, alone)
}

#[test]
fn a_result_that_reaches_a_condition_or_memory_decides() {
    for lines in [
        &["if (is_dog(v1) != 0) {"][..],
        &["} while (is_dog(v1));"],
        &["v2 = is_dog(v1) ? 1 : 2;"],
        &["return v3 != 0 && is_dog(v1);"],
        &["uint32_t v2 = is_dog(v1);", "if (v2 == 0) return;"],
        // The condition may stand before it, in a loop.
        &["while (v2 != 0) {", "    v2 = is_dog(v1);", "}"],
        // Steps between.
        &[
            "uint32_t v2 = is_dog(v1);",
            "v3 = v2 ^ 1;",
            "v4 |= v3;",
            "switch (v4) {",
        ],
        &["v2 = (v3 = is_dog(v1)) + 1;", "if (v3) {"],
        &["*v2 = is_dog(v1);"],
        &["v2->field_8 = is_dog(v1);"],
        &["v2[3] = is_dog(v1);"],
        &["frame.found = is_dog(v1);"],
        &["uint32_t v2 = is_dog(v1);", "else *v3 = v2;"],
        // What it is given to write to.
        &["is_dog(v1, &v2);", "if (v2 != 0) {"],
        &[
            "is_dog(v1, &frame.obj_18);",
            "v2 = frame.obj_18;",
            "if (v2) {",
        ],
        &[
            "uint32_t home_8[2];",
            "is_dog(v1, home_8);",
            "if (home_8[0]) {",
        ],
        &[
            "is_dog(v1, rsp - 0x1c);",
            "if (*(uint32_t*)(rsp - 0x1c) == 0) {",
        ],
        &[
            "is_dog(v1, rsp + 8);",
            "v2 = *(uint8_t*)(rsp + 0xc);",
            "if (v2 == 0) {",
            "f(rsp + 0x10);",
        ],
    ] {
        assert!(decides(lines), "{lines:?}");
    }
}

#[test]
fn a_result_that_only_goes_into_the_result_decides_nothing() {
    for lines in [
        &["is_dog(v1);", "if (v2 != 0) {"][..],
        &["return is_dog(v1);"],
        &["return is_dog(v1) + v2;"],
        &["uint32_t v2 = is_dog(v1);", "return v2 + v3;"],
        &["struct Dog *v2 = is_dog(v1);", "f(v2);", "if (v3 <= 4) {"],
        &["v2 = is_dog(v1);", "v3 = v2 == 4;", "return v3;"],
        &["is_dog(v1, &v2);", "return v2;"],
        // What decides is another object's.
        &[
            "is_dog(v1, rsp + 8);",
            "f(rsp + 0x10);",
            "if (*(uint32_t*)(rsp + 0x10) == 0) {",
        ],
        &["if (v2 != 0) is_dog(v1);"],
    ] {
        let at = lines
            .iter()
            .position(|line| line.contains("is_dog("))
            .unwrap();
        // The last one is a statement after a condition.
        let alone = lines[at].starts_with("if (") || lines[at].starts_with("is_dog(");
        let args = if lines[at].contains("&v2") {
            "v1, &v2"
        } else {
            "v1"
        };
        let flows = Flows::read(lines.iter().copied());
        assert!(!flows.decides(at, args, alone), "{lines:?}");
    }
}
