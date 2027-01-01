use super::*;

fn body(text: &str) -> Vec<String> {
    text.lines().map(str::to_owned).collect()
}

const OLD: &str = "    for (i = 0; i < 9; i++) {
        if (a) goto L_1;
        f(1);
    L_2:
        f(2);
    }
    return;
L_1:
    g();
    goto L_2;";

/// The lines of `new`, each with its place in `OLD`.
fn check(new: &str) -> bool {
    let (old, new) = (body(OLD), body(new));
    let from: Vec<Option<usize>> = (new.iter())
        .map(|line| old.iter().position(|other| other.trim() == line.trim()))
        .collect();
    same(&old, &new, &from)
}

#[test]
fn a_block_at_another_place_is_the_same() {
    assert!(check(OLD));
    assert!(check(
        "    for (i = 0; i < 9; i++) {
        if (a) goto L_1;
        f(1);
        goto L_2;
    L_1:
        g();
    L_2:
        f(2);
    }
    return;"
    ));
}

#[test]
fn another_order_is_not() {
    // The loop runs on into the block.
    assert!(!check(
        "    for (i = 0; i < 9; i++) {
        if (a) goto L_1;
        f(1);
    L_1:
        g();
    L_2:
        f(2);
    }
    return;"
    ));
    // `continue;` passes `f(2);`.
    assert!(!check(
        "    for (i = 0; i < 9; i++) {
        if (a) goto L_1;
        f(1);
        continue;
    L_1:
        g();
    L_2:
        f(2);
    }
    return;"
    ));
    // A line less.
    assert!(!check(
        "    for (i = 0; i < 9; i++) {
        if (a) goto L_1;
        f(1);
    L_1:
        f(2);
    }
    return;"
    ));
    // The jump of a test goes elsewhere.
    assert!(!check(&OLD.replace(
        "        f(1);\n    L_2:\n        f(2);",
        "    L_2:\n        f(1);\n        f(2);"
    )));
    // The first line is another.
    let (old, new) = (body("    f(1);\n    f(2);"), body("    f(2);\n    f(1);"));
    assert!(!same(&old, &new, &[Some(1), Some(0)]));
    // A new line that runs something.
    let new = body("    f(1);\n    f(3);\n    f(2);");
    assert!(!same(&old, &new, &[Some(0), None, Some(1)]));
}

#[test]
fn a_return_is_the_end_of_the_body() {
    let body = |text: &str| text.lines().map(str::to_owned).collect::<Vec<_>>();
    let was = body("if (a) goto L_1;\nf();\nreturn;\nL_1:\ng();");
    let now = body("if (a) {\ng();\nreturn;\n}\nf();");
    // The `if` is a new line that runs something: the same line has to stay.
    assert!(!same(&was, &now, &[None, Some(4), None, None, Some(1)]));
    let now = body("if (a) goto L_1;\ngoto L_2;\nL_1:\ng();\nreturn;\nL_2:\nf();");
    let from = [Some(0), None, Some(3), Some(4), None, None, Some(1)];
    assert!(same(&was, &now, &from));
    // Without the `return;` one runs on into the other.
    let now = body("if (a) goto L_1;\ngoto L_2;\nL_1:\ng();\nL_2:\nf();");
    let from = [Some(0), None, Some(3), Some(4), None, Some(1)];
    assert!(!same(&was, &now, &from));
}

/// `h();` runs behind `g();` and behind the jump: two of it run what one ran,
/// each with its own way on.
#[test]
fn a_copied_line_runs_on_as_the_old_one() {
    let body = |text: &str| text.lines().map(str::to_owned).collect::<Vec<_>>();
    let was = body("if (a) goto L_1;\ng();\nL_1:\nh();\nk();");
    let now = body("if (a) goto L_1;\ng();\nh();\ngoto L_2;\nL_1:\nh();\nL_2:\nk();");
    let from = [
        Some(0),
        Some(1),
        Some(3),
        None,
        None,
        Some(3),
        None,
        Some(4),
    ];
    assert!(same_with_copies(&was, &now, &from));
    assert!(!same(&was, &now, &from));
    assert!(!same_statements(&was, &now, &from));
    // The first of them leaves `k();` out.
    let now = body("if (a) goto L_1;\ng();\nh();\nreturn;\nL_1:\nh();\nk();");
    let from = [Some(0), Some(1), Some(3), None, None, Some(3), Some(4)];
    assert!(!same_with_copies(&was, &now, &from));
}
