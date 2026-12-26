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
    bare_selectors(&mut lines);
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

/// `switch (kind(rcx)) { case 2: case 5: ..; case 3: .. }` with other reads
/// of the difference the table is entered with: the test of the bounds takes
/// the difference, and a copy nothing reads goes.
#[test]
fn a_difference_the_bounds_test_reads_too_is_taken_there() {
    assert_eq!(
        written(
            "    uint64_t v5;
    uint32_t v1 = kind(rcx) - 2;
    uint64_t v2 = v1;
    if (v1 > 8) return 0;
    v2 = (int32_t)v1;
    switch (v1) {
    case 5: case 7:
        v2 = sub_2000(rcx);
        return v2;
    case 0 ... 4: case 6: case 8:
        return 1;
    }"
        ),
        "    uint64_t v5;
    uint32_t v1 = kind(rcx);
    uint64_t v2;
    switch (v1) {
    case 7: case 9:
        v2 = sub_2000(rcx);
        return v2;
    case 2 ... 6: case 8: case 0xa:
        return 1;
    default:
        return 0;
    }"
    );
    // What follows the `switch` runs for its values alone.
    assert_eq!(
        written(
            "    uint32_t v1 = (v9 >> 3) - 1;
    if (v1 <= 1 && rcx != 0) {
        v5 = (int32_t)v1;
        switch (v1) {
        case 0:
            return 1;
        case 1:
            sub_2000();
        }
        v5 = 3;
        sub_3000(v5);
    }
    return 2;"
        ),
        "    uint32_t v1 = v9 >> 3;
    if (v1 - 1 <= 1 && rcx != 0) {
        switch (v1) {
        case 1:
            return 1;
        case 2:
            sub_2000();
        }
        v5 = 3;
        sub_3000(v5);
    }
    return 2;"
    );
}

/// A read of the difference that is no test of it keeps it, and so does one
/// of a copy, a comment that says a register holds it, and an address.
#[test]
fn a_difference_the_code_uses_stays() {
    for read in [
        "sub_3000(v1);",
        "v2 = v1;\n    sub_3000(v2);",
        "sub_3000(rcx /* r8=v1? */);",
        "sub_3000(&v1);",
        "if (rcx + v1 > 8) return 2;",
    ] {
        stays(&format!(
            "    uint32_t v1 = kind(rcx) - 2;
    {read}
    switch (v1) {{
    case 0:
        return 4;
    case 1:
        return 5;
    }}
    return 3;"
        ));
    }
    // 64 bits may hold a difference that wrapped at 32.
    stays(
        "    uint64_t v1 = kind(rcx) - 2;
    if (v1 > 8) return 2;
    sub_2000();
    switch (v1) {
    case 0:
        return 4;
    }
    return 3;",
    );
}

/// `switch (kind - 1u)` is one on `kind`, whose labels are `int`s: a label
/// below the constant added to it, or past `INT_MAX`, has none.
#[test]
fn a_difference_in_the_switch_itself_is_moved_too() {
    assert_eq!(
        written(
            "    if ((kind - 1u) > 2) return 0;
    switch (kind - 1u) {
    case 0:
        return 4;
    case 1 ... 2:
        return 5;
    }"
        ),
        "    switch (kind) {
    case 1:
        return 4;
    case 2 ... 3:
        return 5;
    default:
        return 0;
    }"
    );
    assert_eq!(
        written(
            "    switch ((uint32_t)(rdx - 0xab)) {
    case 0:
        return 4;
    default:
        return 5;
    }"
        ),
        "    switch ((uint32_t)rdx) {
    case 0xab:
        return 4;
    default:
        return 5;
    }"
    );
    for (sum, label) in [("kind + 1", "0"), ("kind - 1u", "0x7fffffff")] {
        stays(&format!(
            "    switch ({sum}) {{
    case {label}:
        return 4;
    }}
    return 3;"
        ));
    }
}

/// The names the types give the moved values replace the numbers
/// (`types::present`).
#[test]
fn noted_names_are_the_labels() {
    let red = label_note("RED", 5);
    let blue = label_note("ns::BLUE", 9);
    assert_eq!(
        written(&format!(
            "    uint32_t v1 = kind(rcx) - 5u;
    switch (v1) {{
    case 0{red}: case 1:
        return 1;
    case 2 ... 4{blue}:
        return 2;
    }}
    return 3;"
        )),
        "    uint32_t v1 = kind(rcx);
    switch (v1) {
    case RED: case 6:
        return 1;
    case 7 ... ns::BLUE:
        return 2;
    }
    return 3;"
    );
}

/// The label of a `goto` stands where a case does, and belongs to the arm.
#[test]
fn a_label_in_an_arm_does_not_hide_the_switch() {
    assert_eq!(
        written(
            "    uint32_t v1 = kind(rcx) - 2;
    if (v1 > 1) return 0;
    switch (v1) {
    case 0:
        if (rdx != 0) goto L_1000;
        return 4;
    case 1:
        sub_2000();
    L_1000:
        sub_3000();
        return 5;
    }"
        ),
        "    uint32_t v1 = kind(rcx);
    switch (v1) {
    case 2:
        if (rdx != 0) goto L_1000;
        return 4;
    case 3:
        sub_2000();
    L_1000:
        sub_3000();
        return 5;
    default:
        return 0;
    }"
    );
}

/// `switch (kind)` of an `int` the code sign-extends for its table. A label
/// above an `int` is a value the extended number has and the `int` has not; a
/// variable of another width is another number.
#[test]
fn the_extended_value_of_an_int_needs_no_conversion() {
    let text = |declared: &str, selector: &str, label: &str| {
        format!(
            "    {declared} v1 = sub_1000(rcx);
    switch ({selector}) {{
    case 0: case 2:
        return 1;
    case {label}:
        return 7;
    }}
    return 3;"
        )
    };
    for declared in ["int32_t", "uint32_t"] {
        for selector in ["(uint64_t)(int32_t)v1", "(uint64_t)v1", "(int64_t)v1"] {
            for label in ["5", "8 ... 0x7fffffff"] {
                assert_eq!(
                    written(&text(declared, selector, label)),
                    text(declared, "v1", label)
                );
            }
            stays(&text(declared, selector, "0xffffffff"));
            stays(&text(declared, selector, "8 ... 0x80000000"));
        }
    }
    for declared in ["uint64_t", "uint8_t", "struct Id"] {
        stays(&text(declared, "(uint64_t)(int32_t)v1", "5"));
    }
    stays(&text("int32_t", "(uint64_t)(int32_t)(v1 + 1)", "5"));
    stays(&text("int32_t", "(uint64_t)(uint8_t)v1", "5"));
}
