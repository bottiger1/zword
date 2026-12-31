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

const HANDED: &str = "    int32_t i;\n    uint32_t u;\n    uint16_t h;\n    uint64_t w;\n    \
                      struct s *p, *q;\n    struct t *r;\n    float f;\n    double d;\n    uint16_t *e;";

/// Whether the choice `ty v1 = rcx == 0 ? a : b;` went into `reader`, the
/// statement behind it; the lines are otherwise as they were.
fn hands_with(ty: &str, value: &str, reader: &str, rest: &str) -> bool {
    let mut lines: Vec<String> = std::iter::once("int f(uint32_t rcx, int32_t rdx) {")
        .chain(HANDED.lines())
        .map(str::to_owned)
        .chain([format!("    {ty}v1 = {value};"), format!("    {reader}")])
        .chain(rest.lines().map(str::to_owned))
        .chain(["}".to_owned()])
        .collect();
    let old = lines.clone();
    super::chosen::hand_on(&mut lines, |name| name == "v9");
    if lines == old {
        return false;
    }
    let at = HANDED.lines().count() + 1;
    let mut new = old.clone();
    new.remove(at);
    new[at] = format!("    {}", reader.replace("v1", value));
    assert_eq!(lines, new);
    true
}

fn hands(ty: &str, a: &str, b: &str, reader: &str) -> bool {
    hands_with(ty, &format!("rcx == 0 ? {a} : {b}"), reader, "")
}

/// The next statement takes the value as a whole, once and always.
#[test]
fn a_choice_goes_into_the_statement_behind_it() {
    for reader in [
        "g_1 = e[v1];",
        "e[v1] = 3;",
        "struct s *v2 = &q->field_8[v1];",
        "g_1 = v1;",
        "uint64_t v2 = v1;",
        "return v1;",
        "return /*?*/ v1;",
        "f(v1);",
        "f(rdx, v1, 2);",
        "g_1 = f(v1 /* rsi? */);",
        "if (f(v1)) {",
        "if (f(v1) && g_1) {",
    ] {
        assert!(
            hands("uint32_t ", "0x1fff", "(uint16_t)u", reader),
            "{reader}"
        );
    }
}

#[test]
fn a_choice_stays_where_the_statement_does_other_things_with_it() {
    for reader in [
        // Not always, or in an operation the choice would need brackets in.
        "if (g_1 && f(v1)) {",
        "if (g_1) f(v1);",
        "while (f(v1)) {",
        "for (v2 = v1; v2; v2--) {",
        "g_1 = v1 + 1;",
        "g_1 = (uint16_t)v1;",
        "g_1 = -v1;",
        "f(&v1);",
        "g_1 = rdx ? v1 : 3;",
        // Another call, which may write what the choice reads.
        "g_1 = f(2) + e[v1];",
        "f(g(), v1);",
        "f(v1)(g());",
        // Another step or assignment.
        "e[v1] = u++;",
        "e[v1] = g_1 = 2;",
        "v1 = 3;",
        "g_1 += v1;",
        // Twice, or named in a comment.
        "e[v1] = v1;",
        "e[v1] = 3; // v1",
        "f(v1 /* v1? */);",
        "g_1 = 3;",
    ] {
        assert!(
            !hands("uint32_t ", "0x1fff", "(uint16_t)u", reader),
            "{reader}"
        );
    }
    let value = "rcx == 0 ? 0x1fff : (uint16_t)u";
    assert!(!hands_with("uint32_t ", value, "f(v1);", "    g(v1);"));
    assert!(!hands_with(
        "uint32_t ",
        value,
        "f(v1);",
        "    // v1 is one"
    ));
    assert!(!hands_with("uint32_t ", value, "g_1 = 1;", "    f(v1);"));
    // It calls, or steps; a comment ends its line.
    for value in [
        "g(rcx) ? 0x1fff : (uint16_t)u",
        "rcx == 0 ? 0x1fff : (uint16_t)g()",
        "rcx++ == 0 ? 0x1fff : (uint16_t)u",
        "(rcx ? 1 : 2) ? 0x1fff : (uint16_t)u",
    ] {
        assert!(!hands_with("uint32_t ", value, "f(v1);", ""), "{value}");
    }
    // Longer than a line is to be.
    let long = "field_".repeat(15);
    assert!(hands("uint32_t ", "0x1fff", "(uint16_t)u", "f(v1);"));
    assert!(!hands(
        "uint32_t ",
        "0x1fff",
        "(uint16_t)u",
        &format!("p->{long}[v1] = 1;")
    ));
}

/// What `?:` gives is the number the variable had: neither the one type of
/// both arms nor the variable's own type changed it. An argument is passed in
/// the width of its type.
#[test]
fn a_choice_goes_on_as_the_same_number() {
    let index = "g_1 = e[v1];";
    let argument = "f(v1);";
    for (ty, a, b, indexes, passes) in [
        ("uint32_t ", "h", "0x1fff", true, true),
        ("uint32_t ", "u", "7", true, true),
        ("int32_t ", "i", "7", true, true),
        // 32 bits are passed where the variable had 64.
        ("uint64_t ", "u", "7", true, false),
        ("uint64_t ", "h", "0x1fff", true, false),
        ("uint64_t ", "w", "7", true, true),
        // `u` as an `int`, and `i` as a large number.
        ("int32_t ", "u", "7", false, false),
        ("uint32_t ", "i", "7", false, false),
        ("uint64_t ", "i", "7", false, false),
        ("int64_t ", "i", "u", false, false),
        // The variable took the low bits, or whether there is one.
        ("uint16_t ", "u", "7", false, false),
        ("uint8_t ", "0x100", "7", false, false),
        ("bool ", "u", "0", false, false),
        // What it is does not stand in the text.
        ("uint32_t ", "p->field_8", "0", false, false),
        ("uint64_t ", "p", "0", false, false),
    ] {
        assert_eq!(hands(ty, a, b, index), indexes, "{ty}{a} {b}");
        assert_eq!(hands(ty, a, b, argument), passes, "{ty}{a} {b}");
    }
    for (ty, a, b, passes) in [
        ("struct s *", "p", "0", true),
        ("struct s *", "p", "q", true),
        ("struct s *", "r", "0", false),
        ("void *", "p", "0", false),
        ("float ", "f", "1.5f", true),
        ("double ", "f", "1.5f", false),
        ("float ", "d", "1.5f", false),
        ("double ", "d", "1.5", true),
    ] {
        assert_eq!(hands(ty, a, b, argument), passes, "{ty}{a} {b}");
    }
}

/// A variable the records name waits for its name.
#[test]
fn a_choice_with_a_name_to_come_keeps_its_line() {
    let of = |name: &str| {
        let mut lines: Vec<String> = [
            "int f(uint32_t rcx) {".to_owned(),
            format!("    uint32_t {name} = rcx == 0 ? 1 : 2;"),
            format!("    f({name});"),
            "}".to_owned(),
        ]
        .into();
        super::chosen::hand_on(&mut lines, |name| name == "v9");
        lines.len()
    };
    assert_eq!((of("v8"), of("v9"), of("index")), (3, 4, 4));
}
