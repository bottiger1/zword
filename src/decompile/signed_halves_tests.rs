//! Tests of complements and of signed 16-bit variables.

use super::{apply, complements};

fn lines(text: &str) -> Vec<String> {
    std::iter::once("uint64_t f(uint16_t *rcx, uint32_t rdx) {")
        .chain(text.lines())
        .chain(["}"])
        .map(str::to_owned)
        .collect()
}

fn body(lines: &[String]) -> String {
    lines[1..lines.len() - 1].join("\n")
}

fn signed(text: &str) -> String {
    let mut lines = lines(text);
    apply(&mut lines);
    body(&lines)
}

fn flipped(text: &str) -> String {
    let mut lines = lines(text);
    complements(&mut lines);
    body(&lines)
}

#[test]
fn all_ones_and_a_number_of_that_size_are_its_complement() {
    assert_eq!(
        flipped(
            "    uint32_t v1, v3;
    uint64_t v2 = g(1);
    v1 = v3 ^ 0xffffffff;
    v3 = (v1 ^ 0xffffffff) + (v3 ^ 0xffffffff);
    g(v1 ^ 0xffffffff, (uint64_t)(v1 ^ 0xffffffff), h(v1 ^ 0xffffffff));
    return v2 ^ 0xffffffffffffffff;"
        ),
        "    uint32_t v1, v3;
    uint64_t v2 = g(1);
    v1 = ~v3;
    v3 = ~v1 + ~v3;
    g(~v1, (uint64_t)~v1, h(~v1));
    return ~v2;"
    );
}

#[test]
fn a_number_of_another_size_or_sign_is_not() {
    for text in [
        // `~v1` is an `int`, and `>> 31` of it 0 or -1.
        "    int32_t v1 = g(1);
    return (v1 ^ 0xffffffff) >> 0x1f;",
        // The low half alone changes.
        "    uint64_t v1 = g(1);
    return v1 ^ 0xffffffff;",
        "    uint16_t v1 = g(1);
    return v1 ^ 0xffffffff;",
        "    uint32_t v1 = g(1);
    return v1 ^ 0xffffffffffffffff;",
        // Another operator takes a part.
        "    uint32_t v1 = g(1);
    return rdx == v1 ^ 0xffffffff;",
        "    uint32_t v1 = g(1);
    return v1 ^ 0xffffffff & rdx;",
        "    uint32_t v1 = g(1);
    return v1 ^ 0xfffffffff;",
        // Not one variable.
        "    uint32_t v1[2];
    return (v1[0] ^ 0xffffffff);",
        "    g(\"v1 ^ 0xffffffff\");
    uint32_t v1 = g(1);",
        "    if (a) {
        uint32_t v1 = g(1);
    } else {
        int32_t v1 = g(1);
        g(v1 ^ 0xffffffff);
    }",
    ] {
        assert_eq!(flipped(text), text);
    }
}

#[test]
fn the_parentheses_of_a_call_stay() {
    for (from, to) in [
        ("(*g_5000)(v1 ^ 0xffffffff);", "(*g_5000)(~v1);"),
        ("(*rdx[1])(v1 ^ 0xffffffff);", "(*rdx[1])(~v1);"),
        (
            "(**(uint64_t*)(rdx + 8))(v1 ^ 0xffffffff);",
            "(**(uint64_t*)(rdx + 8))(~v1);",
        ),
        (
            "return ((*rdx->f)(v1 ^ 0xffffffff)) + v1;",
            "return ((*rdx->f)(~v1)) + v1;",
        ),
        (
            "((void (*)(uint32_t))rdx)(v1 ^ 0xffffffff);",
            "((void (*)(uint32_t))rdx)(~v1);",
        ),
        ("(g_5000)(v1 ^ 0xffffffff);", "(g_5000)(~v1);"),
        ("rdx[2](v1 ^ 0xffffffff);", "rdx[2](~v1);"),
        ("f<int>(v1 ^ 0xffffffff);", "f<int>(~v1);"),
        ("if (v1 ^ 0xffffffff) g(1);", "if (~v1) g(1);"),
        ("while (v1 ^ 0xffffffff) g(1);", "while (~v1) g(1);"),
        ("switch (v1 ^ 0xffffffff) {", "switch (~v1) {"),
        ("g(sizeof(v1 ^ 0xffffffff));", "g(sizeof(~v1));"),
        // These group.
        ("g((v1 ^ 0xffffffff) + 1);", "g(~v1 + 1);"),
        ("g(v2[(v1 ^ 0xffffffff)]);", "g(v2[~v1]);"),
        ("return (v1 ^ 0xffffffff);", "return ~v1;"),
        (
            "g((int32_t)(uint8_t)(v1 ^ 0xffffffff));",
            "g((int32_t)(uint8_t)~v1);",
        ),
        (
            "(*g_5000)((int32_t)(v1 ^ 0xffffffff));",
            "(*g_5000)((int32_t)~v1);",
        ),
    ] {
        let head = "    uint32_t v1 = g(1);\n    ";
        assert_eq!(flipped(&format!("{head}{from}")), format!("{head}{to}"));
    }
}

#[test]
fn a_variable_read_as_signed_is_signed() {
    assert_eq!(
        signed(
            "    uint16_t v1, v2;
    uint16_t v3 = rcx[2];
    v1 = rcx[0];
    v2 = rcx[1];
    if ((int16_t)v1 < 3 && v1 != 0) v1 = g((uint32_t)(int16_t)v3);
    return (uint64_t)(int16_t)v1 + v2;"
        ),
        "    uint16_t v2;
    int16_t v1;
    int16_t v3 = rcx[2];
    v1 = rcx[0];
    v2 = rcx[1];
    if (v1 < 3 && v1 != 0) v1 = g((uint32_t)v3);
    return (uint64_t)v1 + v2;"
    );
}

#[test]
fn variables_declared_together_stay_together() {
    assert_eq!(
        signed(
            "    uint16_t v1, v2, v3;
    v1 = v2 = v3 = rcx[0];
    v1 = rcx[0];
    v2 = rcx[1];
    v3 = rcx[1];
    g((int16_t)v3, (int16_t)v2, v1);"
        ),
        "    uint16_t v1, v2, v3;
    v1 = v2 = v3 = rcx[0];
    v1 = rcx[0];
    v2 = rcx[1];
    v3 = rcx[1];
    g((int16_t)v3, (int16_t)v2, v1);"
    );
    assert_eq!(
        signed(
            "    uint16_t v1, v2, v3;
    v1 = rcx[0];
    v2 = rcx[1];
    v3 = rcx[1];
    g((int16_t)v3, (int16_t)v2, v1);"
        ),
        "    uint16_t v1;
    int16_t v2, v3;
    v1 = rcx[0];
    v2 = rcx[1];
    v3 = rcx[1];
    g(v3, v2, v1);"
    );
    assert_eq!(
        signed(
            "    uint16_t *v1, *v2;
    v2 = (uint16_t *)rdx;
    g((int16_t)v2[0]);"
        ),
        "    uint16_t *v1, *v2;
    v2 = (uint16_t *)rdx;
    g((int16_t)v2[0]);"
    );
}

#[test]
fn a_pointer_to_numbers_read_as_signed_points_to_signed_ones() {
    assert_eq!(
        signed(
            "    uint16_t *v1;
    uint16_t *v2 = (uint16_t *)g(1);
    if (v2 == 0) return 0;
    v1 = (uint16_t *)(rdx + 8);
    do {
        v2[3] = 7;
        h((int16_t)v2[(int16_t)v1[0] + 1], (int16_t)*v1);
        v1 = v1 + 2;
    } while ((uint64_t)v1 != 0);
    return (uint64_t)v2;"
        ),
        "    int16_t *v1;
    int16_t *v2 = (int16_t *)g(1);
    if (v2 == 0) return 0;
    v1 = (int16_t *)(rdx + 8);
    do {
        v2[3] = 7;
        h(v2[v1[0] + 1], *v1);
        v1 = v1 + 2;
    } while ((uint64_t)v1 != 0);
    return (uint64_t)v2;"
    );
}

#[test]
fn a_variable_something_reads_as_unsigned_stays() {
    for text in [
        // The upper bits of 0x8000 are 0 to the second reader.
        "    uint16_t v1 = rcx[0];
    g((int16_t)v1);
    return v1;",
        "    uint16_t v1 = rcx[0];
    g((int16_t)v1);
    if (v1 == 0xffff) h();",
        "    uint16_t v1 = rcx[0];
    g((int16_t)v1);
    if (v1 == 0x8000) h();",
        "    uint16_t v1 = rcx[0];
    v1 = v1 / 2;
    g((int16_t)v1);",
        // Its address is taken: read as anything.
        "    uint16_t v1 = rcx[0];
    h(&v1);
    g((int16_t)v1);",
        // No reader asks for the sign.
        "    uint16_t v1 = rcx[0];
    v1 = 3;",
        // Elements read both ways; the pointer handed on as one of its type.
        "    uint16_t *v1 = (uint16_t *)rdx;
    g((int16_t)v1[0], v1[1]);",
        "    uint16_t *v1 = (uint16_t *)rdx;
    g((int16_t)v1[0], v1);",
        "    uint16_t *v1 = rcx;
    g((int16_t)v1[0]);",
        "    uint16_t *v1 = (uint16_t *)rdx;
    g((int16_t)(*v1 + 1), (int16_t)v1[1]);",
        "    uint16_t *v1 = (uint16_t *)rdx;
    v1[0] = v1[1];
    g((int16_t)v1[1]);",
        // An array.
        "    uint16_t v1[4];
    g((int16_t)v1[0]);",
        // A parameter.
        "    return (int16_t)rdx;",
    ] {
        assert_eq!(signed(text), text);
    }
}
