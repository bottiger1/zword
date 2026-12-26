//! Expected texts are written by hand from what C runs: each use has the
//! number the one assignment before it gave.

use super::apply;

const HEADER: &str = "float f(float *a, uint32_t b) {";
const VECTORS: &str = "float f(const struct Vector &maxs, struct Vector by, struct Vector *to) {";

fn function(header: &str, body: &str) -> Vec<String> {
    let mut lines = vec![header.to_owned()];
    lines.extend(body.lines().skip(1).map(str::to_owned));
    if !lines.iter().any(|line| line == "}") {
        lines.push("}".to_owned());
    }
    lines
}

#[track_caller]
fn becomes(before: &str, after: &str) {
    reads(HEADER, before, after);
}

#[track_caller]
fn reads(header: &str, before: &str, after: &str) {
    let mut lines = function(header, before);
    apply(&mut lines);
    assert_eq!(lines.join("\n"), function(header, after).join("\n"));
}

#[track_caller]
fn stays(body: &str) {
    becomes(body, body);
}

#[test]
fn a_constant_goes_where_it_is_read() {
    becomes(
        "
    float v1 = 25.0f;
    double v2 = -1e-05;
    if (b != 0) {
        g(/*float*/ v1, v2);
        *a = v1 * *a - v1;
    }
    return a[1] - v1;
",
        "
    if (b != 0) {
        g(/*float*/ 25.0f, -1e-05);
        *a = 25.0f * *a - 25.0f;
    }
    return a[1] - 25.0f;
",
    );
}

/// A copy of the constant, a declaration of its own, and a sign before it.
#[test]
fn what_it_is_copied_to_goes_too() {
    becomes(
        "
    float v3, v4;
    float v1 = -2.0f;
    float v2 = v1;
    v3 = 0.5f;
    v4 = *a;
    while (v4 < v2) v4 = v4 + -v1 + v3;
    return v4;
",
        "
    float v4;
    v4 = *a;
    while (v4 < -2.0f) v4 = v4 + -(-2.0f) + 0.5f;
    return v4;
",
    );
}

#[test]
fn a_variable_that_changes_stays() {
    for change in ["v1 = v1 + *a;", "v1 += 1.0f;", "g(&v1);", "v1 = 3.0f;"] {
        stays(&format!(
            "
    float v1 = 25.0f;
    while (b != 0) {{
        g(v1);
        {change}
    }}
    return v1;
"
        ));
    }
}

/// Read before it is set, on one way or in the next turn of a loop.
#[test]
fn a_way_past_the_assignment_keeps_the_variable() {
    stays(
        "
    float v1;
    if (b != 0) {
        v1 = 25.0f;
        g(v1);
    }
    return v1;
",
    );
    stays(
        "
    float v1;
    do {
        if (b == 3) g(v1);
        v1 = 25.0f;
        b = h(v1);
    } while (b != 0);
",
    );
    stays(
        "
    float v1;
    if (b == 3) goto L_10;
    v1 = 25.0f;
    g(b);
L_10:
    return v1;
",
    );
    stays(
        "
    float v1;
    switch (b) {
    case 1:
        v1 = 25.0f;
        g(v1);
    case 2:
        h(v1);
        break;
    }
",
    );
}

/// The jump comes from behind the assignment.
#[test]
fn a_label_only_later_lines_jump_to_is_no_way_past() {
    becomes(
        "
    float v1 = 25.0f;
    if (b == 3) goto L_10;
    g(v1);
L_10:
    return v1;
",
        "
    if (b == 3) goto L_10;
    g(25.0f);
L_10:
    return 25.0f;
",
    );
}

/// The call may throw before the assignment.
#[test]
fn a_name_a_landing_pad_reads_stays() {
    stays(
        "
    g(b);
    float v1 = 25.0f;
    h(v1);
    return v1;
}
void landing_pad_12e1() {
    k(v1);
    _Unwind_Resume(rax);
}
",
    );
}

/// Another type than the literal's, a member, and what stands in a string.
#[test]
fn only_the_variable_and_only_its_type() {
    stays(
        "
    double v1 = 25.0f;
    return v1;
",
    );
    stays(
        "
    float v1 = 25;
    return v1;
",
    );
    stays(
        "
    float v1 = 25.0f;
    g(b->v1, v1);
",
    );
    stays(
        "
    float v1 = 25.0f;
    g(\"v1\", v1);
",
    );
    stays(
        "
    extern float v1;
    v1 = 25.0f;
    return v1;
",
    );
}

#[test]
fn a_pointer_to_a_parameter_is_the_parameter() {
    reads(
        VECTORS,
        "
    const struct Vector *v1 = &maxs;
    struct Vector *v2 = &by;
    v2->x = v1->x * v1->m[2] - -v1->y;
    if (*to == *v1) g(v1, /*?*/ v2, (uint64_t)v1);
    *to = *v2;
    h(&v2->y);
    return v1->z;
",
        "
    by.x = maxs.x * maxs.m[2] - -maxs.y;
    if (*to == maxs) g(&maxs, /*?*/ &by, (uint64_t)&maxs);
    *to = by;
    h(&by.y);
    return maxs.z;
",
    );
}

#[test]
fn a_pointer_to_a_variable_is_the_variable() {
    reads(
        VECTORS,
        "
    struct Vector sum;
    h(&sum);
    struct Vector *v1 = &sum;
    if (v1->x > 0.0f) v1->y = 2.0f;
    g(v1);
",
        "
    struct Vector sum;
    h(&sum);
    if (sum.x > 0.0f) sum.y = 2.0f;
    g(&sum);
",
    );
    for other in [
        "extern struct Vector sum;",
        "struct Vector sum[4];",
        "struct Vector *sum;",
        "struct Vector sum, by;",
    ] {
        let body = format!("\n    {other}\n    struct Vector *v1 = &sum;\n    g(v1);\n");
        reads(VECTORS, &body, &body);
    }
}

/// The object's own type, and not one it begins with or a number.
#[test]
fn a_pointer_of_another_type_stays() {
    for set in [
        "struct Base *v1 = &by;",
        "uint64_t v1 = &by;",
        "volatile struct Vector *v1 = &by;",
        "struct Vector **v1 = &by;",
        "struct Vector *v1 = &g_1000;",
        "struct Vector *v1 = &to;",
    ] {
        let body = format!("\n    {set}\n    g(v1);\n    return v1->x;\n");
        reads(VECTORS, &body, &body);
    }
}

/// Compared, stepped, indexed, changed, or its own address taken.
#[test]
fn a_pointer_that_is_more_than_read_through_stays() {
    for line in [
        "if (v1 == 0) return 0.0f;",
        "if (v1) return 0.0f;",
        "g(v1 + 1);",
        "g(v1[1].x);",
        "g(&v1);",
        "v1 = to;",
        "v1 = v1 + 1;",
        "g(*(uint64_t*)v1);",
        "g(b ? v1 : to);",
        "g(\"v1->x\");",
    ] {
        let body = format!("\n    struct Vector *v1 = &by;\n    {line}\n    return v1->x;\n");
        reads(VECTORS, &body, &body);
    }
}

/// `by` is another variable inside.
#[test]
fn a_name_declared_twice_is_not_put_in() {
    let body = "
    struct Vector *v1 = &by;
    if (to != 0) {
        struct Vector by;
        h(&by);
        g(v1);
    }
    return v1->x;
";
    reads(VECTORS, body, body);
}

/// The catch funclet runs with what the body left.
#[test]
fn a_pointer_a_funclet_reads_stays() {
    let body = "
    struct Vector *v1 = &by;
    g(v1);
    return v1->x;
}
void catch_1000() {
    h(v1);
}
";
    reads(VECTORS, body, body);
}

/// As the whole readable view has it: the literal comes with its address.
#[test]
fn the_readable_view_puts_a_constant_of_the_image_in() {
    let mut lines = function(
        HEADER,
        "
    float v1 = 25.0f /* 0x180002004 */;
    g(b);
    h(/*float*/ v1);
    return v1 * *a;
",
    );
    super::super::guesses::apply(&mut lines, true, &super::super::guesses::Guesses::default());
    let after = "
    g(b);
    h(/*float*/ 25.0f);
    return 25.0f * *a;
";
    assert_eq!(lines.join("\n"), function(HEADER, after).join("\n"));
}

/// `catch (int) { v = 3.0f; }`: the body goes on with what `xmm6` has then.
#[test]
fn a_continuation_that_sets_the_register_keeps_the_variable() {
    let number = |note: &str| {
        format!(
            "
    float v1 = 25.0f;
    th(b);
    sf(v1);
    return v1;
}}
void exception_continuation_180001024(uint64_t rcx) {{
    __continue_in_body(0x18000102f); // {note}
}}
"
        )
    };
    stays(&number("rbx = stack_40, xmm6 = (uint128_t)stack_50"));
    let general = number("rbx = stack_40");
    let put = "\n    float v1 = 25.0f;\n    th(b);\n    sf(v1);\n    return v1;";
    let done = "\n    th(b);\n    sf(25.0f);\n    return 25.0f;";
    becomes(&general, &general.replace(put, done));
    let pointer = "
    struct Vector *v1 = &by;
    g(v1);
    return v1->x;
}
void exception_continuation_180001024(uint64_t rcx) {
    __continue_in_body(0x18000102f); // rbx = stack_40
}
";
    reads(VECTORS, pointer, pointer);
}

/// The pad hands the register to another one, and no line of the body runs
/// after it.
#[test]
fn a_pad_that_never_returns_sets_no_register_of_the_body() {
    let pads = "
}
void landing_pad_1281() {
    __continue_in(landing_pad_shared_1290); // xmm6 = (uint128_t)v1
}
void landing_pad_shared_1290() {
    _Unwind_Resume(rbx);
}
";
    becomes(
        &format!("\n    float v2 = 25.0f;\n    th(b);\n    return v2;{pads}"),
        &format!("\n    th(b);\n    return 25.0f;{pads}"),
    );
}
