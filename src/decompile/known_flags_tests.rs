//! Tests of the tests of a flag every way to them has set. The expected texts
//! are what the bodies compute, worked out by hand for each way.

use super::apply;

fn after(text: &str) -> Option<String> {
    let mut lines: Vec<String> = std::iter::once("void f(uint64_t rcx, uint64_t *rdx) {")
        .chain(text.lines())
        .chain(["}"])
        .map(str::to_owned)
        .collect();
    apply(&mut lines).then(|| lines[1..lines.len() - 1].join("\n"))
}

#[test]
fn a_test_of_a_flag_goes_into_the_one_arm_that_sets_it() {
    // The destructor of a temporary one arm makes.
    assert_eq!(
        after(
            "    bool v1;
    if (&frame.b != rdx) {
        v1 = 0;
    } else {
        g(&frame.a);
        v1 = 1;
    }
    if ((v1 & 1) != 0) h(&frame.a);
    k(rcx);"
        )
        .unwrap(),
        "    bool v1;
    if (&frame.b == rdx) {
        g(&frame.a);
        h(&frame.a);
    }
    k(rcx);"
    );
    // Two of them, tested in the order they go: 3 is both, 2 one.
    assert_eq!(
        after(
            "    uint32_t v1 = 0;
    if (rcx == 0) {
        g(&frame.a);
        g(&frame.b);
        v1 = 3;
    }
    if ((v1 & 2) != 0) {
        v1 = v1 & 0xfffffffd;
        h(&frame.b);
    }
    if ((v1 & 1) != 0) h(&frame.a);"
        )
        .unwrap(),
        "    if (rcx == 0) {
        g(&frame.a);
        g(&frame.b);
        h(&frame.b);
        h(&frame.a);
    }"
    );
}

#[test]
fn both_arms_of_a_test_go_where_the_constants_send_them() {
    assert_eq!(
        after(
            "    uint32_t v1;
    if (rcx == 1) {
        a(1);
        v1 = 0;
    } else {
        if (rcx == 2) return;
        v1 = 5;
    }
    if (v1 == 5) {
        b(2);
    } else {
        c(3);
    }"
        )
        .unwrap(),
        "    uint32_t v1;
    if (rcx == 1) {
        a(1);
        c(3);
    } else {
        if (rcx == 2) return;
        b(2);
    }"
    );
    // The way past an `if` without an `else` gets one, and what follows the
    // flag in the test stays a test there.
    assert_eq!(
        after(
            "    uint8_t v1 = 1;
    if (rcx == 1) {
        a(1);
        v1 = 0;
    }
    if (v1 && *rdx == 3) b(2);"
        )
        .unwrap(),
        "    if (rcx == 1) {
        a(1);
    } else {
        if (*rdx == 3) b(2);
    }"
    );
    // The end of an arm is one place for the ways that meet there.
    assert_eq!(
        after(
            "    uint8_t v1 = 0;
    if (rcx == 2) {
        v1 = 1;
    } else if (rcx == 4) {
        a(1);
    }
    if (v1) {
        c(3);
    } else {
        c(4);
    }"
        )
        .unwrap(),
        "    if (rcx == 2) {
        c(3);
    } else {
        if (rcx == 4) {
            a(1);
        }
        c(4);
    }"
    );
    // One way in an inner `if`.
    assert_eq!(
        after(
            "    uint8_t v1;
    if (a(rcx)) {
        if (b(rcx)) {
            v1 = 0;
        } else {
            v1 = 1;
        }
    } else {
        v1 = 0;
    }
    if (!(v1 == 0)) c(3);"
        )
        .unwrap(),
        "    uint8_t v1;
    if (a(rcx)) {
        if (!(b(rcx))) {
            c(3);
        }
    }"
    );
}

#[test]
fn a_flag_something_else_reads_keeps_its_values() {
    assert_eq!(
        after(
            "    bool v1;
    if (rcx != 0) {
        v1 = 0;
    } else {
        v1 = 1;
    }
    if (v1) h(1);
    k(v1);"
        )
        .unwrap(),
        "    bool v1;
    if (rcx != 0) {
        v1 = 0;
    } else {
        v1 = 1;
        h(1);
    }
    k(v1);"
    );
}

#[test]
fn nothing_is_copied_lost_or_put_where_it_did_not_run() {
    for text in [
        // Two ways would each need the call.
        "    uint8_t v1 = 0;
    if (a(rcx)) {
        v1 = 1;
    } else if (b(rcx)) {
        v1 = 1;
    }
    if (v1) c(3);",
        // Always and never: no arm to put it in.
        "    uint8_t v1 = 0;
    if (a(rcx)) b(1);
    if (v1) c(3);",
        // One arm's value is no constant, or is changed behind it.
        "    uint8_t v1 = a(rcx);
    if (rcx == 2) {
        v1 = 1;
    }
    if (v1) c(3);",
        "    uint32_t v1 = 0;
    if (rcx == 2) {
        v1 = 1;
        while (a(rcx)) {
            v1++;
        }
    }
    if (v1 == 1) c(3);",
        // Something jumps in behind the constant, or to the test.
        "    uint8_t v1 = 0;
    if (rcx == 3) goto L_1;
    if (rcx == 2) {
        v1 = 1;
L_1:
        b(1);
    }
    if (v1) c(3);",
        "    uint8_t v1 = 0;
    if (rcx == 3) goto L_1;
    if (rcx == 2) {
        v1 = 1;
    }
L_1:
    if (v1) c(3);",
        // A statement stands between.
        "    uint8_t v1 = 0;
    if (rcx == 2) {
        v1 = 1;
    }
    b(1);
    if (v1) c(3);",
        // Its address is taken; it is a number of a type with fractions; it is
        // an object of the program.
        "    uint8_t v1 = 0;
    if (rcx == 2) {
        v1 = 1;
        b(&v1);
    }
    if (v1) c(3);",
        "    float v1 = 0;
    if (rcx == 2) {
        v1 = 1;
    }
    if (v1) c(3);",
        "    if (rcx == 2) {
        v1 = 1;
    } else {
        v1 = 0;
    }
    if (v1) c(3);",
        // `||`: the rest runs on the other ways, the call on all.
        "    uint8_t v1 = 0;
    if (rcx == 2) {
        v1 = 1;
    }
    if (v1 || b(1)) c(3);",
        // The rest of the test is read on the other ways first.
        "    uint8_t v1 = 0;
    if (rcx == 2) {
        v1 = 1;
    }
    if (b(1) && v1) c(3);",
        // `else` has two ways.
        "    uint8_t v1 = 0;
    if (rcx == 2) {
        a(2);
    } else if (rcx == 4) {
        v1 = 1;
    }
    if (v1) {
        c(3);
    } else {
        c(4);
    }",
        // 0x80 of 8 bits is negative or not.
        "    int8_t v1 = 0;
    if (rcx == 2) {
        v1 = 0x80;
    }
    if (v1 == 0x80) c(3);",
    ] {
        assert_eq!(after(text), None, "{text}");
    }
}

#[test]
fn a_test_in_a_loop_asks_for_the_values_of_its_own_pass() {
    // The first pass has 0 before the `if`, the next ones 1.
    assert_eq!(
        after(
            "    uint8_t v1 = 0;
    do {
        if (a(rcx)) {
            v1 = 1;
        }
        if (v1) c(3);
    } while (b(rcx));"
        ),
        None
    );
    assert_eq!(
        after(
            "    uint8_t v1;
    do {
        v1 = 0;
        if (a(rcx)) {
            v1 = 1;
        }
        if (v1) break;
    } while (b(rcx));"
        )
        .unwrap(),
        "    uint8_t v1;
    do {
        if (a(rcx)) {
            break;
        }
    } while (b(rcx));"
    );
}

#[test]
fn code_behind_the_body_may_read_the_register_of_a_flag() {
    let text = "void f(uint64_t rcx) {
    bool v1 = 0;
    if (rcx == 0) {
        g(1);
        v1 = 1;
    }
    if (v1) h(2);
}
void landing_pad_1010() {
    if ((rbx & 1) != 0) h(2);
}";
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    assert!(!apply(&mut lines));
    assert_eq!(lines.join("\n"), text);
}
