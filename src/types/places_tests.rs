//! See the parent module.

use super::*;

#[test]
fn a_line_runs_whole_where_no_part_of_it_hangs_on_a_condition() {
    for line in [
        "f(v1);",
        "    v2 = f(v1);",
        "if (f(v1) != 0) {",
        "while (f(v1) != 0) {",
    ] {
        assert!(runs_whole(line), "{line}");
    }
    for line in [
        "if (a) f(v1);",
        "if (a && f(v1)) {",
        "if (a || f(v1)) {",
        "v2 = a ? f(v1) : 0;",
        "for (v2 = 0; v2 < 3; f(v1)) {",
        "while (a) f(v1);",
    ] {
        assert!(!runs_whole(line), "{line}");
    }
}

#[test]
fn a_test_for_null_alone_says_where_the_variable_is_null() {
    let null = |taken, block| Some(Event::Null { taken, block });
    for (line, expected) in [
        ("if (v1 == 0) {", null(true, true)),
        ("if (v1 != 0) {", null(false, true)),
        ("if (v1) {", null(false, true)),
        ("if (!v1) {", null(true, true)),
        ("while (v1 != 0) {", null(false, true)),
        ("if (v1 == 0) return;", null(true, false)),
        ("if (v1 == 0 || a) {", None),
        ("if (v1 == 0x10) {", None),
        ("if (v12 == 0) {", None),
        ("} else if (v1 == 0) {", null(true, true)),
        ("} while (v1 == 0);", None),
    ] {
        assert_eq!(null_branch(line, "v1"), expected, "{line}");
    }
}

#[test]
fn a_call_with_the_return_after_it_ends_the_run() {
    let lines = |last: &str| {
        let text = [
            "void f(uint64_t rdi) {",
            "    if (rdi != 0) {",
            last,
            "    }",
            "    g();",
            "}",
        ];
        Lines::read(&text, 0)
    };
    let read = lines("        g(rdi); return; /* tail call */").unwrap();
    assert_eq!(read.next[1], [] as [usize; 0]);
    assert!(read.ends[1] && !read.ends[0]);
    // Whether the condition is one of the return is not said.
    assert!(lines("        if (rdi != 1) g(rdi); return;").is_none());
    assert!(lines("        try {").is_none());
}
