//! Tests of a `switch` shown as it was written.
//!
//! The expected texts are C worked out by hand from the text before: which
//! values reach which statement.

use super::*;

fn written(text: &str) -> String {
    let mut lines: Vec<String> = std::iter::once("uint32_t f(uint64_t rcx) {")
        .chain(text.lines())
        .chain(["}"])
        .map(str::to_owned)
        .collect();
    as_written(&mut lines);
    lines[1..lines.len() - 1].join("\n")
}

fn stays(text: &str) {
    assert_eq!(written(text), text);
}

#[test]
fn the_test_of_the_bounds_is_the_default_and_labels_are_the_tested_values() {
    assert_eq!(
        written(
            "    uint32_t v1 = (uint32_t)sub_1000(rcx) - 0x16;
    if (v1 > 4) return 7;
    switch (v1) {
    case 0: case 2:
        return 1;
    case 1: case 3:
        return 7;
    case 4:
        sub_2000();
    }
    return 3;"
        ),
        "    uint32_t v1 = (uint32_t)sub_1000(rcx);
    switch (v1) {
    case 0x16: case 0x18:
        return 1;
    case 0x1a:
        sub_2000();
        break;
    default:
        return 7;
    }
    return 3;"
    );
}

#[test]
fn a_switch_inside_the_test_stands_alone() {
    assert_eq!(
        written(
            "    uint32_t v1 = x->f(rcx) + 1;
    if (v1 <= 3) {
        switch (v1) {
        case 0:
            return 1;
        case 1 ... 2:
            break;
        case 3:
            sub_2000();
        }
    }
    return 3;"
        ),
        "    uint32_t v1 = x->f(rcx);
    switch (v1) {
    case 0xffffffff:
        return 1;
    case 2:
        sub_2000();
    }
    return 3;"
    );
}

#[test]
fn an_arm_of_several_lines_moves_whole() {
    assert_eq!(
        written(
            "    uint32_t v1 = v9;
    if (v1 >= 2) {
        sub_1000();
        return 7;
    }
    switch (v1) {
    case 0:
        return 1;
    case 1:
        return 2;
    }"
        ),
        "    uint32_t v1 = v9;
    switch (v1) {
    case 0:
        return 1;
    case 1:
        return 2;
    default:
        sub_1000();
        return 7;
    }"
    );
}

#[test]
fn a_value_read_again_keeps_the_labels() {
    // `v1` is the moved value where it is returned.
    stays(
        "    uint32_t v1 = v9 - 0x16;
    switch (v1) {
    case 0:
        return 1;
    case 1:
        return v1;
    }
    return 3;",
    );
    // Given a value twice.
    stays(
        "    uint32_t v1 = v9 - 0x16;
    if (rcx == 0) v1 = 4;
    switch (v1) {
    case 0:
        return 1;
    }
    return 3;",
    );
}

#[test]
fn a_range_that_wraps_and_a_signed_or_loose_difference_keep_the_labels() {
    // 0xfffffffe + 0 ..= 3 is 0xfffffffe, 0xffffffff, 0, 1.
    stays(
        "    uint32_t v1 = v9 + 2;
    switch (v1) {
    case 0 ... 3:
        return 1;
    }
    return 3;",
    );
    // A signed variable's labels would need their sign.
    stays(
        "    int32_t v1 = v9 - 0x16;
    switch (v1) {
    case 0:
        return 1;
    }
    return 3;",
    );
    // `v9 | (v8 - 0x16)` and `v9 << (3 - 1)` are no differences.
    for value in [
        "v9 | v8 - 0x16",
        "v9 & v8 - 0x16",
        "v8 > v9 - 0x16",
        "v9 << 3 - 1",
    ] {
        stays(&format!(
            "    uint32_t v1 = {value};
    switch (v1) {{
    case 0:
        return 1;
    }}
    return 3;"
        ));
    }
}

#[test]
fn a_64_bit_value_moves_only_where_32_bits_wrap_no_earlier() {
    // `(uint32_t)v9 - 0x16` wraps at 2^32 and then widens: 0x7ffffff0 + 0x16
    // is past the values both widths have in common.
    stays(
        "    uint64_t v1 = (uint32_t)v9 - 0x16;
    switch (v1) {
    case 0x7ffffff0:
        return 1;
    }
    return 3;",
    );
    stays(
        "    uint64_t v1 = v9 + 0x16;
    switch (v1) {
    case 0x20:
        return 1;
    }
    return 3;",
    );
    assert_eq!(
        written(
            "    uint64_t v1 = v9 - 0x16;
    switch (v1) {
    case 0:
        return 1;
    }
    return 3;"
        ),
        "    uint64_t v1 = v9;
    switch (v1) {
    case 0x16:
        return 1;
    }
    return 3;"
    );
}

#[test]
fn a_test_that_is_not_the_bound_of_the_rows_stays() {
    for (test, rows) in [
        // 2 is no row and does not take the other arm.
        ("v1 > 2", "0 ... 1"),
        // 0 is none.
        ("v1 > 2", "1 ... 2"),
        // 3 is a row the test keeps out.
        ("v1 > 2", "0 ... 3"),
        ("v2 > 2", "0 ... 2"),
        ("v1 > 2 && rcx", "0 ... 2"),
    ] {
        stays(&format!(
            "    uint32_t v1 = v9;
    if ({test}) return 7;
    switch (v1) {{
    case {rows}:
        return 1;
    }}
    return 3;"
        ));
    }
    // The other arm runs on.
    stays(
        "    uint32_t v1 = v9;
    if (v1 > 2) sub_1000();
    switch (v1) {
    case 0 ... 2:
        return 1;
    }
    return 3;",
    );
    // A signed value below 0 passes the test.
    stays(
        "    int32_t v1 = v9;
    if (v1 > 2) return 7;
    switch (v1) {
    case 0 ... 2:
        return 1;
    }
    return 3;",
    );
}

#[test]
fn what_stands_before_the_switch_must_run_for_every_value() {
    // A store, a call, and a value read later.
    for between in ["g_5000 = v1;", "v2 = sub_1000();", "v2 = v1 + 1;"] {
        stays(&format!(
            "    uint32_t v2;
    uint32_t v1 = v9;
    if (v1 > 1) return 7;
    {between}
    switch (v1) {{
    case 0:
        return 1;
    case 1:
        return v2;
    }}"
        ));
    }
}

#[test]
fn a_case_that_is_run_into_or_runs_on_stays() {
    // Value 0 runs into case 1, whose text is that of the default.
    assert_eq!(
        written(
            "    uint32_t v1 = v9;
    if (v1 > 2) return 7;
    switch (v1) {
    case 0:
        sub_1000();
    case 1:
        return 7;
    case 2:
        return 1;
    }"
        ),
        "    uint32_t v1 = v9;
    switch (v1) {
    case 0:
        sub_1000();
    case 1:
        return 7;
    case 2:
        return 1;
    default:
        return 7;
    }"
    );
    // Value 0 has no text of its own: it runs into case 1.
    assert_eq!(
        written(
            "    uint32_t v1 = v9;
    if (v1 <= 1) {
        switch (v1) {
        case 0:
        case 1:
            return 7;
        }
    }
    return 3;"
        ),
        "    uint32_t v1 = v9;
    switch (v1) {
    case 0:
    case 1:
        return 7;
    }
    return 3;"
    );
}
