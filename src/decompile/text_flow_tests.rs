//! Tests of the order of a body's lines.

use super::{Flow, Step};

/// The lines after line `from` of `body` that a run may come to.
fn reached(body: &str, from: usize) -> Option<Vec<usize>> {
    let body: Vec<String> = body.lines().map(str::to_owned).collect();
    let flow = Flow::of(&body)?;
    let mut seen = Vec::new();
    flow.walk(from, |at| {
        seen.push(at);
        Step::On
    });
    seen.sort_unstable();
    Some(seen)
}

#[test]
fn arms_do_not_run_into_each_other() {
    let body = "a = 1;\nif (x) {\nb = 1;\n} else if (y) {\nc = 1;\n} else {\nd = 1;\n}\ne = 1;";
    assert_eq!(reached(body, 0).unwrap(), [1, 2, 3, 4, 5, 6, 8]);
    assert_eq!(reached(body, 2).unwrap(), [8]);
    assert_eq!(reached(body, 4).unwrap(), [8]);
    assert_eq!(reached(body, 3).unwrap(), [4, 5, 6, 8]);
    // Without an `else` the first test may go past both.
    let body = "if (x) {\nreturn;\n}\ne = 1;";
    assert_eq!(reached(body, 0).unwrap(), [1, 3]);
    assert_eq!(reached(body, 1).unwrap(), Vec::<usize>::new());
}

#[test]
fn loops_run_again() {
    let body = "while (x) {\nif (y) break;\nif (z) continue;\na = 1;\n}\nb = 1;";
    assert_eq!(reached(body, 3).unwrap(), [0, 1, 2, 3, 5]);
    // Only the `break` leaves it.
    let body = "while (true) {\nif (y) {\nbreak;\n}\na = 1;\n}\nb = 1;";
    assert_eq!(reached(body, 2).unwrap(), [6]);
    assert_eq!(reached(body, 4).unwrap(), [0, 1, 2, 4, 6]);
    let body = "while (true) {\na = 1;\n}\nb = 1;";
    assert_eq!(reached(body, 1).unwrap(), [0, 1]);
    // `continue` in a `do` loop goes to its test.
    let body = "do {\nif (y) continue;\na = 1;\n} while (x);\nb = 1;";
    assert_eq!(reached(body, 1).unwrap(), [0, 1, 2, 3, 4]);
    let body = "do {\nif (y) break;\na = 1;\n} while (0);\nb = 1;";
    assert_eq!(reached(body, 2).unwrap(), [3, 4]);
    assert_eq!(reached("while (f(x)) ;\nb = 1;", 0).unwrap(), [0, 1]);
}

#[test]
fn a_case_runs_into_the_next() {
    let body = "switch (x) {\ncase 1:\na = 1;\ncase 2: case 3:\nb = 1;\nbreak;\ncase 4:\nc = 1;\n}\nd = 1;";
    assert_eq!(reached(body, 2).unwrap(), [3, 4, 5, 9]);
    assert_eq!(reached(body, 7).unwrap(), [9]);
    assert_eq!(reached(body, 0).unwrap(), [1, 2, 3, 4, 5, 6, 7, 9]);
    // With a `default` every value goes to a label.
    let body = "switch (x) {\ncase 1:\nreturn;\ndefault:\nreturn;\n}\nd = 1;";
    assert_eq!(reached(body, 0).unwrap(), [1, 2, 3, 4]);
    // A `break` in it leaves the `switch`, a `continue` runs the loop again.
    let body = "while (x) {\nswitch (y) {\ncase 1:\nbreak;\ndefault:\ncontinue;\n}\na = 1;\n}";
    assert_eq!(reached(body, 5).unwrap(), [0, 1, 2, 3, 4, 5, 7]);
    let body = "do {\nswitch (y) {\ncase 1:\nbreak;\ndefault:\ncontinue;\n}\na = 1;\n} while (0);";
    assert_eq!(reached(body, 3).unwrap(), [7, 8]);
    assert_eq!(reached(body, 5).unwrap(), [8]);
}

#[test]
fn jumps_go_to_their_label() {
    let body = "if (x) goto out;\na = 1;\nreturn;\nout:\nb = 1;";
    assert_eq!(reached(body, 0).unwrap(), [1, 2, 3, 4]);
    assert_eq!(reached(body, 1).unwrap(), [2]);
}

#[test]
fn a_body_with_a_line_not_read_has_no_order() {
    for body in [
        "goto *v1;",
        "goto out;",
        "out:\na = 1;",
        "try {\na = 1;\n} catch (...) {\nb = 1;\n}",
        "if (x) {\na = 1;",
        "a = 1;\n}",
        "if (x) a = 1; else b = 1;",
        "switch (x) {\na = 1;\ncase 1:\nb = 1;\n}",
        "else a = 1;",
        "f(x,",
    ] {
        assert!(reached(body, 0).is_none(), "{body}");
    }
    // Words in a comment or a string are no statement.
    let body = "/* goto out; */\nf(\"} else {\"); // while (x) {\na = 1;";
    assert_eq!(reached(body, 0).unwrap(), [1, 2]);
}

#[test]
fn a_return_behind_a_statement_ends_the_run() {
    let body = "if (x) {\nf(x); return; /* tail call */\n}\na = 1;\ng(a); return h();\nb = 1;";
    assert_eq!(reached(body, 0).unwrap(), [1, 3, 4]);
    assert_eq!(reached(body, 1).unwrap(), Vec::<usize>::new());
    assert_eq!(reached(body, 4).unwrap(), Vec::<usize>::new());
    // A `return` in a literal is none, and one under a condition is not read
    // as one of every run, nor as one of no other.
    assert_eq!(reached("f(\"; return;\");\nb = 1;", 0).unwrap(), [1]);
    assert_eq!(reached("if (x) f(); return;\nb = 1;", 0), None);
    assert_eq!(reached("f(); if (x) return;\nb = 1;", 0), None);
    assert_eq!(reached("f(); goto L_1;\nL_1:\nb = 1;", 0), None);
}
