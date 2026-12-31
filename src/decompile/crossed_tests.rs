//! Expected texts are written by hand from C++: a jump may not come into the
//! scope of a variable past its initialiser ([stmt.dcl]).

use super::{apply, names};

fn function(body: &str) -> Vec<String> {
    let mut lines = vec!["uint32_t f(uint32_t n, uint32_t *p) {".to_owned()];
    lines.extend(body.lines().skip(1).map(str::to_owned));
    lines.push("}".to_owned());
    lines
}

#[track_caller]
fn becomes(before: &str, after: &str) {
    let mut lines = function(before);
    apply(&mut lines);
    assert_eq!(lines.join("\n"), function(after).join("\n"));
    // What it makes has nothing left to do.
    let made = lines.clone();
    apply(&mut lines);
    assert_eq!(lines, made);
}

#[track_caller]
fn stays(text: &str) {
    becomes(text, text);
}

#[test]
fn only_what_the_jump_comes_past_is_declared_before_it() {
    becomes(
        "
    uint32_t v1 = g(n);
    if (v1 == 0) goto done;
    uint32_t v3 = f(v1);
    if (g(p)) {  // virtual: T::g {
        p[0] = v3;
    }
done:
    uint32_t v4 = p[1];
    return v4;",
        "
    uint32_t v1 = g(n);
    uint32_t v3;
    if (v1 == 0) goto done;
    v3 = f(v1);
    if (g(p)) {  // virtual: T::g {
        p[0] = v3;
    }
done:
    uint32_t v4 = p[1];
    return v4;",
    );
}

#[test]
fn the_first_of_several_jumps_has_the_declaration_before_it() {
    becomes(
        "
    if (n == 0) {
        p[0] = 1;
        if (p[1] == 2) goto done;
    } else if (n == 1) {
        g(p);
        goto done;
    } else {
        g(n);
    }
    uint32_t v3 = f(n);
    if (v3 == 0) goto done;
    float *v4 = h(v3), v9;
    float *v5 = h(v3);
    const struct T *v6 = t(1, 2);
    uint32_t v7 = v5[0];
    float *v8 = h<int, 2>(v7);
    float *v10 = ns::operator+<int, ns::pair<int> >(v7 << 2, v8);
    use(v5, v6, v7, v8);
done:
    return 0;",
        "
    uint32_t v3, v7;
    float *v5, *v8, *v10;
    const struct T *v6;
    if (n == 0) {
        p[0] = 1;
        if (p[1] == 2) goto done;
    } else if (n == 1) {
        g(p);
        goto done;
    } else {
        g(n);
    }
    v3 = f(n);
    if (v3 == 0) goto done;
    float *v4 = h(v3), v9;
    v5 = h(v3);
    v6 = t(1, 2);
    v7 = v5[0];
    v8 = h<int, 2>(v7);
    v10 = ns::operator+<int, ns::pair<int> >(v7 << 2, v8);
    use(v5, v6, v7, v8);
done:
    return 0;",
    );
}

#[test]
fn a_jump_out_of_a_block_or_back_comes_past_nothing() {
    stays(
        "
again:
    uint32_t v1 = g(n);
    if (v1 == 0) {
        uint32_t v2 = g(1);
        if (v2 == 0) goto done;
        uint32_t v3 = g(v2);
        p[0] = v3;
    }
    if (p[2] == 0) goto again;
    while (p[3] == 0) {
        uint32_t v5 = g(5);
        p[3] = v5;
    }
done:
    return 0;",
    );
}

#[test]
fn a_jump_into_a_block_has_the_declaration_before_the_block() {
    becomes(
        "
    p[5] = 1;
    // Once for each.
    do {
        uint32_t v2 = g(p);
        p[0] = v2;
    next:
        p[1] = 3;
    } while (p[2] != 0);
    if (p[3] != 0) goto next;
    return 0;",
        "
    p[5] = 1;
    uint32_t v2;
    // Once for each.
    do {
        v2 = g(p);
        p[0] = v2;
    next:
        p[1] = 3;
    } while (p[2] != 0);
    if (p[3] != 0) goto next;
    return 0;",
    );
}

#[test]
fn a_case_label_behind_the_variable_is_such_a_jump() {
    becomes(
        "
    switch (n) {
    case 1:
        uint32_t v2 = g(1);
        p[0] = v2;
        break;
    case 2: {
        uint32_t v3 = g(2);
        p[0] = v3;
        break;
    }
    default:
        uint32_t v4 = g(3);
        p[0] = v4;
    }
    return 0;",
        "
    uint32_t v2;
    switch (n) {
    case 1:
        v2 = g(1);
        p[0] = v2;
        break;
    case 2: {
        uint32_t v3 = g(2);
        p[0] = v3;
        break;
    }
    default:
        uint32_t v4 = g(3);
        p[0] = v4;
    }
    return 0;",
    );
}

/// Before the jump in its `case` the variable would still be one the next
/// label comes past.
#[test]
fn a_jump_in_one_case_and_the_next_label() {
    becomes(
        "
    switch (n) {
    case 1:
        if (p[0] == 0) goto last;
        uint32_t v2 = g(1);
        p[0] = v2;
    last:
        p[1] = 0;
        break;
    case 2:
        p[2] = 0;
    }
    return 0;",
        "
    uint32_t v2;
    switch (n) {
    case 1:
        if (p[0] == 0) goto last;
        v2 = g(1);
        p[0] = v2;
    last:
        p[1] = 0;
        break;
    case 2:
        p[2] = 0;
    }
    return 0;",
    );
}

/// Two variables of one name do not become one: a declaration without a
/// value may be jumped past.
#[test]
fn a_name_declared_in_two_branches() {
    becomes(
        "
    if (n == 0) {
        uint32_t i = g(0);
        p[0] = i;
    one:
        p[1] = 0;
    } else {
        uint32_t i = g(1);
        p[0] = i;
        p->i = 2;
    }
    if (p[4] == 0) goto one;
    return 0;",
        "
    if (n == 0) {
        uint32_t i;
        i = g(0);
        p[0] = i;
    one:
        p[1] = 0;
    } else {
        uint32_t i = g(1);
        p[0] = i;
        p->i = 2;
    }
    if (p[4] == 0) goto one;
    return 0;",
    );
}

/// The outermost block has an `i` and a parameter `n` already.
#[test]
fn a_name_the_outer_block_has() {
    becomes(
        "
    uint32_t i;
    if (p[0] == 0) goto one;
    if (p[1] == 0) {
        uint32_t i = g(0);
        uint32_t n = g(i);
        uint32_t v3 = g(n);
        p[0] = v3;
    one:
        p[1] = 0;
    }
    return 0;",
        "
    uint32_t i;
    uint32_t v3;
    if (p[0] == 0) goto one;
    if (p[1] == 0) {
        uint32_t i;
        i = g(0);
        uint32_t n;
        n = g(i);
        v3 = g(n);
        p[0] = v3;
    one:
        p[1] = 0;
    }
    return 0;",
    );
}

/// No declaration goes into a statement of two lines.
#[test]
fn a_jump_in_a_statement_of_two_lines() {
    stays(
        "
    if (n == 0)
        goto done;
    uint32_t v1 = p[1];
    p[0] = v1;
done:
    return 0;",
    );
}

#[test]
fn notes_and_marks_stay() {
    becomes(
        "
    if (n == 0) goto done;
    /*~*/ float count = g(\"a = b; // goto x\") /*?*/;  // virtual: T::g
    float v3 /*~*/ = count /* v9 = 1 */;
    int (__cdecl *v4)(void *, int) = p->callback;
    v4(p, count);
done:
    return 0;",
        "
    /*~*/ float count;
    float v3;
    int (__cdecl *v4)(void *, int);
    if (n == 0) goto done;
    count = g(\"a = b; // goto x\") /*?*/;  // virtual: T::g
    v3 /*~*/ = count /* v9 = 1 */;
    v4 = p->callback;
    v4(p, count);
done:
    return 0;",
    );
}

#[test]
fn what_no_assignment_can_give_its_value_stays() {
    stays(
        "
    if (n == 0) goto done;
    uint32_t &v1 = p[1];
    const uint32_t v2 = g(2);
    uint32_t *const v3 = p;
    uint32_t v4[2] = {1, 2};
    struct T v5 = {1, 2};
    struct T v6 = t(1);
    auto v7 = t(1);
    static uint32_t v8 = 0;
    uint32_t v9 = 1, v10 = 2;
    uint32_t v11 = p[1] < 2, v12 = 2;
    p[0] = 3;
    *p = 4;
done:
    return 0;",
    );
}

#[test]
fn a_label_there_twice_leaves_the_text() {
    stays(
        "
    if (n == 0) goto done;
    uint32_t v1 = p[1];
done:
    p[1] = v1;
done:
    return 0;",
    );
}

#[test]
fn the_printer_is_told_the_names() {
    let text = function(
        "
    uint64_t v9 = p[0];
    switch (n) {
    case 1:
        uint32_t v1 = p[1];
        p[2] = v1;
        break;
    default:
        uint32_t v2 = p[3];
        p[4] = v2;
        if (v2 == 0) goto done;
        break;
    }
    if (n == 7) {
        uint32_t v3 = p[5];
        p[6] = v3;
    }
    uint32_t v4 = p[7];
done:
    return v9;",
    );
    assert_eq!(names(&text[1..text.len() - 1]), ["v1", "v4"]);
    // The brace that ends the function matches none of its lines.
    assert!(names(&text[1..]).is_empty());
}
