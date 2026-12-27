use super::*;

/// What `void f(uint64_t rcx)` with `body` reads as.
fn left(body: &str) -> String {
    let externs = "    extern uint64_t g_5000, g_5008, g_5010;\n    \
                   extern uint32_t g_5004, g_5020;\n    extern uint64_t shared;";
    let mut lines: Vec<String> = std::iter::once("void f(uint64_t rcx) {")
        .chain(externs.lines())
        .chain(body.lines())
        .chain(["}"])
        .map(str::to_owned)
        .collect();
    apply(&mut lines);
    lines[4..lines.len() - 1].join("\n")
}

fn stays(body: &str) {
    assert_eq!(left(body), body);
}

#[test]
fn a_variable_kept_as_the_global_is_the_global() {
    let was = "    uint64_t v1 = g_5000;
    if (g_5020 != 0) {
        if (v1 != 0) {
            sub_1000(v1);
            g_5000 = 0;
            v1 = 0;
        }
        g_5020 = 0;
    }
    g_5010 = v1;";
    let now = "    if (g_5020 != 0) {
        if (g_5000 != 0) {
            sub_1000(g_5000);
            g_5000 = 0;
        }
        g_5020 = 0;
    }
    g_5010 = g_5000;";
    assert_eq!(left(was), now);
}

#[test]
fn a_result_kept_in_a_global_goes_there() {
    let was = "    uint64_t v1;
    if (g_5020 == 3) {
        v1 = g_5000;
    } else {
        v1 = sub_1000(rcx);
        g_5000 = v1;
        g_5020 = 3;
    }
    if (v1 == 0) return;
    sub_2000(v1);";
    let now = "    if (g_5020 != 3) {
        g_5000 = sub_1000(rcx);
        g_5020 = 3;
    }
    if (g_5000 == 0) return;
    sub_2000(g_5000);";
    assert_eq!(left(was), now);
}

/// `line` between the last value of the variable and its reader.
fn between(line: &str) -> String {
    format!(
        "    uint64_t v1;
    if (g_5020 == 3) {{
        v1 = g_5000;
    }} else {{
        v1 = sub_1000(rcx);
        g_5000 = v1;
    }}
{line}
    sub_2000(v1);"
    )
}

#[test]
fn what_may_change_the_global_keeps_the_variable() {
    for line in [
        "    sub_3000(rcx);",
        "    uint64_t v2 = sub_3000(rcx);",
        "    *(uint32_t*)rcx = 3;",
        "    *(uint64_t*)&g_5000 = 3;",
        "    g_5000 = 3;",
        // Its upper half.
        "    g_5004 = 3;",
        "    shared = 3;",
        "    g_5000++;",
        "    if (rcx != 0) g_5000 = 0;",
        "    if (sub_3000(rcx) != 0) return;",
        "    delete rcx;",
        "    for (g_5020 = 0; g_5020 < 3; g_5020++) sub_3000(g_5020);",
        "    while (sub_3000(rcx) != 0) {\n    }",
    ] {
        stays(&between(line));
    }
    for line in [
        "    g_5008 = 3;",
        "    uint64_t v2 = rcx + 1;",
        "    if (rcx != 0) g_5008 = 0;",
        "    frame.obj_10.f_8 = 3;",
    ] {
        assert!(!left(&between(line)).contains("v1"), "{line}");
    }
}

#[test]
fn a_reader_beside_a_call_keeps_the_variable() {
    let body = between("    g_5008 = 1;");
    for (line, stays) in [
        ("    g_5010 = v1 + sub_3000(rcx);", true),
        ("    sub_3000(v1, sub_4000());", true),
        ("    if (sub_3000(rcx) != 0 && v1 != 0) return;", true),
        ("    v1[2] = sub_3000(rcx);", true),
        ("    g_5010 = sub_3000(rcx, v1 + 1);", false),
        ("    *(uint64_t*)(v1 + 8) = rcx;", false),
        ("    if (v1 != 0 && sub_3000(rcx) != 0) return;", true),
    ] {
        let left = left(&body.replace("    sub_2000(v1);", line));
        assert_eq!(left.contains("v1"), stays, "{line}\n{left}");
    }
}

#[test]
fn a_single_copy_and_a_value_of_its_own_stay() {
    stays("    uint64_t v1 = g_5000;\n    if (v1 != 0) sub_1000(v1);");
    // The value is another one on one of the ways.
    stays(
        "    uint64_t v1 = g_5000;
    if (v1 == 0) {
        v1 = rcx;
    }
    sub_1000(v1);",
    );
    // The low half of it.
    stays(
        "    uint32_t v1;
    if (g_5020 == 3) {
        v1 = g_5000;
    } else {
        v1 = 0;
        g_5000 = 0;
    }
    sub_1000(v1);",
    );
    // A second round comes with what the call left.
    stays(
        "    uint64_t v1 = g_5000;
    if (rcx == 0) {
        v1 = 0;
        g_5000 = 0;
    }
    while (v1 != 0) {
        sub_1000(rcx);
    }",
    );
}

/// A name that tells no address may be another's for the same bytes.
#[test]
fn a_store_to_another_name_may_be_one_to_the_global() {
    let body = |line: &str| {
        format!(
            "    uint64_t v1 = shared;
    if (rcx != 0) {{
        v1 = 0;
        shared = 0;
    }}
{line}
    sub_1000(v1);"
        )
    };
    stays(&body("    g_5008 = 3;"));
    stays(&body("    other = 3;"));
    assert!(!left(&body("    frame.obj_10.f_8 = 3;")).contains("v1"));
}
