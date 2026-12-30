//! `if`/`else` that chooses a value as `?:`. What must stay is worked out from
//! C's conversions: `?:` gives both arms one type before the assignment does.

fn shown(declarations: &str, body: &str) -> Vec<String> {
    let mut lines: Vec<String> = std::iter::once("int f(uint32_t rcx, int32_t rdx) {")
        .chain(declarations.lines())
        .chain(body.lines())
        .chain(["}"])
        .map(str::to_owned)
        .collect();
    super::chosen::apply(&mut lines, &mut Default::default());
    lines[1..lines.len() - 1].to_vec()
}

/// `v1`, of `ty`, chosen between `a` and `b`; whether it became one line.
fn chooses(ty: &str, a: &str, b: &str) -> bool {
    let body = format!(
        "    g_1 = 0;\n    if (rcx == 0) {{\n        v1 = {a};\n    }} else {{\n        v1 = \
         {b};\n    }}\n    return v1;"
    );
    let declarations = format!(
        "    {ty}v1;\n    int32_t i;\n    uint32_t u;\n    uint16_t h;\n    uint64_t w;\n    \
         struct s *p, *q;\n    struct t *r;\n    float f;\n    double d;\n    const char *n;\n    uint16_t *e;"
    );
    let lines = shown(&declarations, &body);
    let line = format!("    {ty}v1 = rcx == 0 ? {a} : {b};");
    let one = lines.contains(&line);
    assert!(one || lines.join("\n").contains(&body), "{lines:#?}");
    one
}

/// What is known of a variable by the number of its assignments still holds
/// where two of them are one line: each such line is counted.
#[test]
fn assignments_that_became_one_are_counted() {
    let choice = |name: &str, value: &str| {
        format!(
            "    if (rcx == 0) {{\n        {name} = {value};\n    }} else {{\n        {name} = 1;\n    }}"
        )
    };
    let body = [
        choice("v1", "0"),
        "    g_1 = v1;".to_owned(),
        choice("v1", "2"),
        "    g_2 = v1;".to_owned(),
        choice("v2", "2 /* kept */"),
    ]
    .join("\n");
    let mut lines: Vec<String> = std::iter::once("int f(uint32_t rcx) {")
        .chain(["    uint32_t v1;", "    uint32_t v2;"])
        .chain(body.lines())
        .chain(["    return v1 + v2;", "}"])
        .map(str::to_owned)
        .collect();
    let mut joined = [("v1".to_owned(), 1)].into();
    super::chosen::apply(&mut lines, &mut joined);
    let text = lines.join("\n");
    assert_eq!(text.matches("? ").count(), 2, "{text}");
    assert_eq!(joined, [("v1".to_owned(), 3)].into());
}

#[test]
fn arms_of_one_type_are_one_line() {
    for (ty, a, b) in [
        ("uint32_t ", "u", "rcx"),
        ("uint64_t ", "i", "rdx"),
        ("uint32_t ", "0x1fff", "(uint16_t)u"),
        ("uint64_t ", "0x1fff", "(uint16_t)u"),
        ("uint64_t ", "0", "p->next"),
        ("struct s *", "0", "p->next"),
        ("struct s *", "p", "q"),
        ("struct s *", "(struct s *)w", "0"),
        ("uint32_t ", "size(p, q) + 1", "0"), // type not shown, yet 0 is 0
        ("uint32_t ", "1", "size(p)"),
        ("uint32_t ", "0xffffffff", "*(uint32_t*)p->get(p)"),
        ("uint32_t ", "0xffffffff", "i"),
        ("float ", "0.0f", "p->x"),
        ("float ", "f", "1.0f"),
        ("const char *", "\"a ? b\"", "\"c\""),
        ("const char *", "n", "\"\""),
        ("uint32_t ", "h + 1", "i"),
        ("uint64_t ", "w - 1", "w * 2"),
        ("uint64_t ", "e[u + 1]", "0xffff"),
        ("uint64_t ", "*e", "h"),
    ] {
        assert!(chooses(ty, a, b), "{ty}{a} : {b}");
        assert!(chooses(ty, b, a), "{ty}{b} : {a}");
    }
}

#[test]
fn arms_that_would_be_converted_stay_apart() {
    for (ty, a, b) in [
        // A negative `i` would come out as a large number.
        ("uint64_t ", "i", "u"),
        ("int64_t ", "i", "0xffffffff"),
        // One of a sign and one without, in one width.
        ("uint32_t ", "i", "u"),
        ("float ", "f", "i"),
        ("double ", "d", "0"),
        ("float ", "0", "p->x"),
        ("float ", "f", "p->x"),
        // A pointer and a number.
        ("uint64_t ", "p", "w"),
        ("uint64_t ", "1", "p->next"),
        ("bool ", "1", "p->next"),
        ("uint64_t ", "p", "r"),
        ("uint64_t ", "e[2]", "i"),
        // The member may be an `int`, which `0u` would make unsigned.
        ("uint64_t ", "0u", "p->next"),
        // A call to the left of the brackets, or something behind them.
        ("uint64_t ", "e[2]->x", "e[2]"),
        // Nothing says what either is.
        ("uint64_t ", "p->next", "size(p)"),
        // `float` would lose some of the bits, if the member is one.
        ("uint32_t ", "0x7fffffff", "p->x"),
        ("uint32_t ", "u == 1 ? 2 : 3", "u"),
        ("uint32_t ", "u = 2", "u"),
        ("uint32_t ", "u /* a note */", "rcx"),
    ] {
        assert!(!chooses(ty, a, b), "{ty}{a} : {b}");
        assert!(!chooses(ty, b, a), "{ty}{b} : {a}");
    }
}

#[test]
fn other_shapes_stay() {
    let declared = "    uint32_t v1, v2;";
    let stays = |body: &str| {
        let lines = shown(declared, body).join("\n");
        assert_eq!(lines, format!("{declared}\n{body}"));
    };
    let arms = "        v1 = 1;\n    } else {\n        v1 = 2;\n    }";
    stays(&format!(
        "    if (rcx == 0) {{\n        v1 = 3;\n    }} else if (rdx == 0) {{\n{arms}"
    ));
    stays(&format!("    if ((v2 = rcx) == 0) {{\n{arms}"));
    stays(&format!("    if (rcx == 0 ? rdx : rcx) {{\n{arms}"));
    stays(&format!("    if (rcx == 0) {{ // why\n{arms}"));
    stays("    if (rcx == 0) {\n        v1 = 1;\n    } else {\n        v2 = 2;\n    }");
    stays("    if (rcx == 0) {\n        g_1 = 1;\n    } else {\n        g_1 = 2;\n    }");
    stays("    if (rcx == 0) {\n        v1 += 1;\n    } else {\n        v1 += 2;\n    }");
    stays("    if (rcx == 0) {\n    L_10:\n        v1 = 1;\n    } else {\n        v1 = 2;\n    }");
    stays("    if (rcx == 0) {\n        v1 = 1;\n    } else {\n        v1 = 1;\n    }");
    // Two values for one test.
    let other = arms.replace("v1", "v2");
    stays(&format!(
        "    if (rcx == 0) {{\n{arms}\n    if (rcx == 0) {{\n{other}"
    ));
    let long = "rdx".repeat(30);
    stays(&format!("    if ({long} == 0) {{\n{arms}"));
}

#[test]
fn the_variable_is_declared_there_only_where_its_block_ends_with_it() {
    let choice = |deep: &str, name: &str| {
        format!(
            "{deep}if (rcx > 1) {{\n{deep}    {name} = 1;\n{deep}}} else {{\n{deep}    {name} = \
             2;\n{deep}}}"
        )
    };
    let of = |body: String| shown("    uint32_t v1, v2;\n    uint32_t *v3;", &body);
    assert_eq!(
        of(format!("{}\n    return v1 + v2;", choice("    ", "v1"))),
        [
            "    uint32_t v2;",
            "    uint32_t *v3;",
            "    uint32_t v1 = rcx > 1 ? 1 : 2;",
            "    return v1 + v2;",
        ]
    );
    // Read before, after the block, by the loop's test, or behind a label.
    for body in [
        format!("    v1 = 7;\n{}\n    return v1;", choice("    ", "v1")),
        format!(
            "    if (rdx) {{\n{}\n    }}\n    return v1;",
            choice("        ", "v1")
        ),
        format!(
            "    do {{\n{}\n    }} while (v1 < rcx);",
            choice("        ", "v1")
        ),
        format!("{}\nL_10:\n    return v1;", choice("    ", "v1")),
        format!(
            "    switch (rdx) {{\n    case 1:\n{}\n        f(v1);\n    }}",
            choice("        ", "v1")
        ),
        format!(
            "    switch (rdx) {{\n    case 1:\n        f(0);\n{}\n        f(v1);\n    case 2: case 3:\n        \
             f(1);\n    }}",
            choice("        ", "v1")
        ),
    ] {
        let lines = of(body);
        assert_eq!(lines[0], "    uint32_t v1, v2;", "{lines:#?}");
        assert!(
            lines
                .iter()
                .any(|line| line.trim_start() == "v1 = rcx > 1 ? 1 : 2;")
        );
    }
    // Both of the line, one after the other.
    let lines = of(format!(
        "{}\n    f(v1);\n    if (rdx > 1) {{\n        v2 = 3;\n    }} else {{\n        v2 = v1;\n    }}\n    f(v2);",
        choice("    ", "v1")
    ));
    assert_eq!(
        lines[1..],
        [
            "    uint32_t v1 = rcx > 1 ? 1 : 2;",
            "    f(v1);",
            "    uint32_t v2 = rdx > 1 ? 3 : v1;",
            "    f(v2);",
        ]
    );
}
