use super::super::tests::flagged_texts;
use super::*;

struct Readable;
impl flow::World for Readable {
    fn text(&self, _entry: u64) -> Option<flow::Text> {
        None
    }

    fn callers(&self, _entry: u64) -> Option<Vec<(u64, u64)>> {
        None
    }

    fn readable(&self) -> bool {
        true
    }
}

/// `body` of `int f(struct conn *c, int n)` where `sub_3000` returns a
/// `struct inner *`, one line after another.
fn shown_as(body: &[&str], world: Option<&dyn flow::World>) -> String {
    let mut texts = vec!["uint32_t sub_2000(uint64_t rcx, uint32_t rdx) {"];
    texts.extend(body);
    texts.push("}");
    let prototypes = [
        ("0x2000", "int f(struct conn *c, int n)"),
        ("0x3000", "struct inner *pick(int n)"),
    ];
    flagged_texts(Abi::WIN64, &prototypes, &[], 0x2000, &[], &texts, world)[1..].join("\n")
}

/// `body` as that of `struct inner *f(struct conn *c, int n)`.
fn returning(body: &[&str]) -> String {
    let mut texts = vec!["uint64_t sub_2000(uint64_t rcx, uint32_t rdx) {"];
    texts.extend(body);
    texts.push("}");
    let prototypes = [
        ("0x2000", "struct inner *f(struct conn *c, int n)"),
        ("0x3000", "struct inner *pick(int n)"),
        ("0x4000", "int take(struct inner *p)"),
        ("0x5000", "void *raw(int n)"),
        ("0x6000", "const char *name(int n)"),
    ];
    let world = Some(&Readable as &dyn flow::World);
    flagged_texts(Abi::WIN64, &prototypes, &[], 0x2000, &[], &texts, world)[1..].join("\n")
}

fn shown(body: &[&str]) -> String {
    shown_as(body, Some(&Readable))
}

/// Whether every value of `v1` keeps that one name.
fn whole(body: &[&str]) -> bool {
    let shown = shown(body);
    shown.contains("uint64_t v1") && !shown.contains("v2") && !shown.contains("*v1")
}

const TWO: [&str; 6] = [
    "    uint64_t v1;",
    "    v1 = *(uint64_t*)(rcx + 8);",
    "    if (*(uint32_t*)(v1 + 4) != 0) return 1;",
    "    v1 = sub_3000(rdx);",
    "    if (v1 == 0) return 2;",
    "    return (uint32_t)*(uint16_t*)v1;",
];

#[test]
fn two_types_in_one_register_are_two_variables() {
    let text = shown(&TWO);
    for expected in [
        "struct conn *v1",
        "    if (v1->state != 0) return 1;",
        "    struct inner *v2 = ",
        "    if (v2 == 0) return 2;",
        "v2->a",
    ] {
        assert!(text.contains(expected), "{expected}\n{text}");
    }
    // The other view shows the stored variable.
    let other = shown_as(&TWO, None);
    assert!(
        other.contains("uint64_t v1;") && !other.contains("v2"),
        "{other}"
    );
}

#[test]
fn a_reader_of_both_values_keeps_the_variable() {
    // Over the loop's back edge.
    assert!(whole(&[
        "    uint64_t v1;",
        "    v1 = *(uint64_t*)(rcx + 8);",
        "    do {",
        "        if (*(uint32_t*)(v1 + 4) != 0) return 1;",
        "        v1 = sub_3000(rdx);",
        "    } while (v1 != 0);",
        "    return 0;",
    ]));
    // At a label.
    assert!(whole(&[
        "    uint64_t v1;",
        "    v1 = *(uint64_t*)(rcx + 8);",
        "    if (*(uint32_t*)(v1 + 4) != 0) goto L_2010;",
        "    v1 = sub_3000(rdx);",
        "    if (*(uint16_t*)v1 == 0) return 1;",
        "L_2010:",
        "    return (uint32_t)v1;",
    ]));
    // One way comes to the second reader without a value.
    assert!(whole(&[
        "    uint64_t v1;",
        "    if (rdx == 0) goto L_2010;",
        "    v1 = *(uint64_t*)(rcx + 8);",
        "    if (*(uint32_t*)(v1 + 4) != 0) return 1;",
        "    v1 = sub_3000(rdx);",
        "L_2010:",
        "    return (uint32_t)*(uint16_t*)v1;",
    ]));
}

#[test]
fn a_value_returned_as_null_is_no_result() {
    // Told by a line that a null may come to, or by a `return`.
    let at = |lines: &[&str]| {
        let mut texts = vec!["uint64_t sub_2000(uint64_t rcx) {".to_owned()];
        texts.push("    uint64_t v1 = sub_9000();".to_owned());
        texts.extend(lines.iter().map(|line| format!("    {line}")));
        texts.push("}".to_owned());
        let at = (texts.iter().position(|line| line.contains("use(v1)"))).unwrap();
        let on = flow::Rests {
            uses: vec![at],
            ..Default::default()
        };
        rests(&texts, &on, "v1")
    };
    for null in [
        &["if (v1 == 0) use(v1);"][..],
        &["if (!v1) use(v1);"],
        &["if (rcx != 0 && v1 == 0) use(v1);"],
        &["if (v1 == 0 || rcx == 0) use(v1);"],
        &["if (v1 == 0) {", "    f(rcx);", "    use(v1);", "}"],
        &["if (v1 == 0) {", "    f(rcx);", "}", "use(v1);"],
        &[
            "if (v1 != 0) {",
            "    f(rcx);",
            "} else {",
            "    use(v1);",
            "}",
        ],
        &["if (v1 != 0) {", "    f(rcx);", "}", "use(v1);"],
        &["if (v1 != 0) return 1;", "f(rcx);", "use(v1);"],
        &["if (v1 == 0 && f(rcx)) return 1;", "use(v1);"],
        &["if (v1 == 0) goto l_1;", "l_2:", "use(v1);"],
        &["if (v1 != 0) {", "    v1 = f(rcx);", "    use(v1);", "}"],
        // The loop ends on a null.
        &[
            "while (true) {",
            "    if (v1 == 0) break;",
            "    f(rcx);",
            "}",
            "use(v1);",
        ],
        &["while (v1 != 0) {", "    f(rcx);", "}", "use(v1);"],
        &["do {", "    f(rcx);", "} while (v1 != 0);", "use(v1);"],
        // Another variable is tested.
        &["uint64_t v2 = v1;", "if (v2 == 0) use(v1);"],
        &["v2 = (uint64_t)v1;", "if (v2 != 0) return 1;", "use(v1);"],
        &["bool v2 = v1 == 0;", "if (v2) use(v1);"],
        &["if (v1 == rcx) use(v1);"],
        &["bool v2 = !v1;", "if (v2) use(v1);"],
        &["switch (v1) {", "case 0:", "    use(v1);"],
        // What it is a copy of is.
        &["if (v2 == 0) {", "    v1 = v2;", "    use(v1);", "}"],
        &[
            "if (v3 == 0) goto l_1;",
            "v2 = v3;",
            "v1 = (uint64_t)v2;",
            "use(v1);",
        ],
        &[
            "if (*(uint64_t*)rcx == 0) {",
            "    v1 = *(uint64_t*)rcx;",
            "    use(v1);",
            "}",
        ],
        &["v2 = v1 == 0 ? 1 : 2;", "use(v1);"],
    ] {
        assert!(!at(null), "{null:?}");
    }
    for value in [
        &["use(v1);"][..],
        &["if (rcx == 0) use(v1);"],
        &["v1 = *(uint64_t*)rcx;", "use(v1);"],
        &["v1 = v2;", "use(v1);"],
        &["if (v10 == 0) use(v1);"],
        &["if (v1 != 0) use(v1);"],
        &["if (v1 != 0 && rcx == 0) use(v1);"],
        &["if (v1) {", "    f(rcx);", "    use(v1);", "}"],
        &["if (v1 == 0) return 1;", "use(v1);"],
        &["if (v1 == 0 || f(rcx)) goto l_1;", "use(v1);"],
        &[
            "if (v1 == 0) {",
            "    f(rcx);",
            "    return 1;",
            "}",
            "use(v1);",
        ],
        &[
            "if (v1 == 0) {",
            "    f(rcx);",
            "} else {",
            "    use(v1);",
            "}",
        ],
        &[
            "while (true) {",
            "    if (v1 == 0) break;",
            "    use(v1);",
            "}",
        ],
    ] {
        assert!(at(value), "{value:?}");
    }

    // One value has a type of its own, the other only the function's.
    let text = returning(&[
        "    uint64_t v1;",
        "    v1 = (*(uint64_t(**)(uint32_t))rcx)(rdx);",
        "    if (v1 == 0) return v1;",
        "    v1 = *(uint64_t*)(rcx + 8);",
        "    if (*(uint32_t*)(v1 + 4) != 0) return 0;",
        "    return 0;",
    ]);
    assert!(
        text.contains("uint64_t v1;") && !text.contains("struct inner *v"),
        "{text}"
    );
}

#[test]
fn a_type_rests_on_the_value_or_a_use_of_it() {
    // `take` has a `struct inner *`, `raw` returns a `void *`, `name` a
    // `const char *`, `pick` a `struct inner *`; 0x9000 is not known.
    let split = |value: &str, reader: &str| {
        let set = format!("    v1 = {value};");
        let body = [
            "    uint64_t v1;",
            &set,
            reader,
            "    v1 = *(uint64_t*)(rcx + 8);",
            "    if (*(uint32_t*)(v1 + 4) != 0) return 0;",
            "    return 0;",
        ];
        returning(&body).contains("struct inner *v")
    };
    let named = |reader: &str| {
        let body = [
            "    uint64_t v1;",
            "    v1 = sub_6000(rdx);",
            reader,
            "    v1 = *(uint64_t*)(rcx + 8);",
            "    if (*(uint32_t*)(v1 + 4) != 0) return 0;",
            "    return 0;",
        ];
        returning(&body)
    };
    let takes = "    if (rdx != 0) sub_4000(v1);";
    let returns = "    if (rdx != 0) return v1;";
    let null = "    if (v1 == 0) return v1;";
    assert!(split("sub_9000(rdx)", takes));
    assert!(split("sub_3000(rdx)", takes));
    assert!(split("sub_3000(rdx)", null));
    for other in ["sub_9000(rdx)", "sub_5000(rdx)", "sub_6000(rdx)"] {
        assert!(!split(other, null), "{other}");
        assert!(!split(other, returns), "{other}");
        assert!(!split(other, "    if (v1 == 0) sub_4000(v1);"), "{other}");
    }
    // Without a use as anything else it is what the call returns.
    let text = named("    if (v1 == 0 || *(uint8_t*)v1 == 0) return 0;");
    assert!(text.contains("const char *v"), "{text}");
    assert!(!named(null).contains("const char *v"));
    // What the call is stated to return is not declared as something else.
    assert!(!split("sub_5000(rdx)", takes));
    assert!(!split("sub_6000(rdx)", takes));
}

/// What a call that decides how the run goes on takes is that also where a test
/// may find it null, if no place takes it as anything else.
#[test]
fn a_value_only_a_deciding_call_takes_has_a_variable() {
    let body = |test: &'static str| {
        [
            "    uint64_t v1;",
            "    v1 = *(uint64_t*)(rcx + 8);",
            "    if (*(uint32_t*)(v1 + 4) != 0) return 0;",
            "    v1 = *(uint64_t*)(rdx + 8);",
            "    if ((uint32_t)sub_4000(v1) == 0) return 0;",
            test,
            "    return sub_3000(1);",
        ]
    };
    let text = returning(&body("    if (v1 == 0) return 0;"));
    assert!(
        text.contains("struct conn *v1") && text.contains("struct inner *v2 = "),
        "{text}"
    );
    let same = returning(&[
        "    uint64_t v1;",
        "    v1 = sub_3000(1);",
        "    if (v1 == 0) return 0;",
        "    if ((uint32_t)sub_4000(v1) == 0) return 0;",
        "    v1 = *(uint64_t*)(rdx + 8);",
        "    if ((uint32_t)sub_4000(v1) == 0) return 0;",
        "    v1 = *(uint64_t*)(rdx + 16);",
        "    if ((uint32_t)sub_4000(v1) == 0) return 0;",
        "    return sub_3000(1);",
    ]);
    assert!(
        ["v1", "v2", "v3"]
            .iter()
            .all(|name| same.contains(&format!("struct inner *{name}"))),
        "{same}"
    );
    let text = returning(&body("    if ((uint32_t)sub_7000(v1) == 0) return 0;"));
    assert!(!text.contains("struct inner *v"), "{text}");
}

#[test]
fn a_value_given_another_way_keeps_the_variable() {
    let mut body = TWO;
    for line in [
        "    if ((v1 = sub_3000(rdx)) == 0) return 2;",
        "    v1 += 8;",
        "    if (v1++ == 0) return 2;",
        "    sub_4000(&v1);",
    ] {
        body[4] = line;
        assert!(whole(&body), "{line}\n{}", shown(&body));
    }
}

#[test]
fn a_value_nothing_reads_has_no_variable_of_its_own() {
    // `v1` is given a `struct inner *` last.
    let mut body = TWO[..4].to_vec();
    body.push("    sub_4000(rdx);");
    body.push("    return 0;");
    assert!(whole(&body), "{}", shown(&body));
}

#[test]
fn a_statement_may_read_one_variable_and_set_the_other() {
    let text = shown(&[
        "    uint64_t v1;",
        "    v1 = *(uint64_t*)(rcx + 8);",
        "    v1 = *(uint64_t*)(v1 + 8);",
        "    if (*(uint32_t*)(v1 + 4) != 0) return 1;",
        "    v1 = sub_3000(*(uint32_t*)v1);",
        "    if (v1 == 0) return 2;",
        "    return (uint32_t)*(uint16_t*)v1;",
    ]);
    for expected in [
        "v1 = v1->next;",
        "struct inner *v2 = ",
        "(v1->fd);",
        "v2->a",
    ] {
        assert!(text.contains(expected), "{expected}\n{text}");
    }
}

#[test]
fn a_note_follows_the_value_it_names() {
    let mut body = TWO;
    body[4] = "    sub_4000(rdx /* rcx=v1? */);";
    let text = shown(&body);
    assert!(text.contains("/* rcx=v2? */"), "{text}");
    // Beside a new value it does not say which it means.
    body[4] = "    v1 = sub_3000(rdx /* rcx=v1? */);";
    assert!(whole(&body), "{}", shown(&body));
}

#[test]
fn a_new_name_is_no_other_variables() {
    let mut body = TWO.to_vec();
    body.insert(1, "    uint32_t v7 = rdx * 3;");
    body[6] = "    return (uint32_t)*(uint16_t*)v1 + v7;";
    let text = shown(&body);
    assert!(
        text.contains("struct inner *v8") && text.contains("uint32_t v7 = "),
        "{text}"
    );
}

#[test]
fn a_new_variable_is_declared_where_no_jump_goes_past_its_value() {
    let mut body = vec![
        "    uint64_t v1, v5;",
        "    v1 = *(uint64_t*)(rcx + 8);",
        "    v5 = rdx;",
        "    if (*(uint32_t*)(v1 + 4) != 0) goto L_2010;",
        "    v1 = sub_3000(rdx);",
        "    if (*(uint16_t*)v1 == 0) return 1;",
        "    v5 = 2;",
        "L_2010:",
        "    return (uint32_t)v5;",
    ];
    let text = shown(&body);
    let above = text.find("struct inner *v6;");
    assert!(above.is_some() && above < text.find("v6 = "), "{text}");
    // No line above declares variables alone.
    body.remove(0);
    body[0] = "    uint64_t v1 = *(uint64_t*)(rcx + 8);";
    body[1] = "    uint32_t v5 = rdx;";
    let text = shown(&body);
    assert!(
        text.contains("uint64_t v1 = ") && !text.contains("v6"),
        "{text}"
    );
}

#[test]
fn edits_of_a_changed_line_are_edits_of_the_stored_one() {
    let stored = "    v1 = g(v1, v3);";
    let change = |start: usize, end: usize, text: &str| Change {
        start,
        end,
        text: text.to_owned(),
    };
    let edit = |start: usize, end: usize, text: &str| LineEdit {
        start,
        end,
        text: text.to_owned(),
        kind: "k",
        was: String::new(),
    };
    let changes = [
        change(4, 4, "uint64_t "),
        change(4, 6, "v12"),
        change(11, 13, "v9"),
    ];
    let line = SourceLine {
        text: stored.to_owned(),
        source: None,
        call_sites: Vec::new(),
        stack_accesses: Vec::new(),
        tokens: Vec::new(),
        frame_store: None,
    };
    let new = changed(std::slice::from_ref(&line), &[changes.to_vec()]).remove(0);
    assert_eq!(new.text, "    uint64_t v12 = g(v9, v3);");
    for edits in [
        vec![],
        vec![edit(4, 13, "struct a *")],
        vec![
            edit(19, 20, "h"),
            edit(21, 23, "(long)v9"),
            edit(25, 27, "x"),
        ],
        vec![edit(4, 29, "return;")],
        vec![edit(29, 29, " // note")],
    ] {
        let joined = joined(&changes, &edits, &new.text);
        assert_eq!(edited_line(&line, &joined), edited_line(&new, &edits));
        assert!(joined.windows(2).all(|two| two[0].end <= two[1].start));
    }
}

/// `v1` holds a `struct conn *` first, then what `line` gives it.
fn beside(lines: &[&str]) -> String {
    let mut body = TWO[..3].to_vec();
    body[0] = "    uint64_t v1, v5;";
    body.push("    if (*(uint32_t*)v1 == 7) return 4;");
    body.extend(lines);
    body.push("    if (v1 == rdx) return 2;");
    body.push("    return 3;");
    shown(&body)
}

#[test]
fn a_type_beside_a_value_without_one_has_a_variable() {
    for value in [
        "    v1 = sub_9000(rdx);",
        "    v1 = *(uint64_t*)(rdx + 0x20);",
        "    v1 = rdx;",
        // Loaded or returned: another number than the one it takes.
        "    v1 = *(uint64_t*)(v1 + 0x20);",
        "    v1 = sub_9000(v1);",
        "    v1 = (*(uint64_t(**)(uint64_t))rdx)(v1);",
    ] {
        let text = beside(&[value]);
        for expected in [
            "uint64_t v1, v5;",
            "struct conn *v6 = ",
            "if (v6->state != 0) return 1;",
            "    v1 = ",
            "if (v1 == (uint32_t)n) return 2;",
        ] {
            assert!(text.contains(expected), "{expected}\n{text}");
        }
    }
}

/// What is loaded through a value has a type once that value has one.
#[test]
fn a_type_found_by_the_split_gives_the_next_one() {
    let text = shown(&[
        "    uint64_t v1, v5;",
        "    v1 = sub_9000(rdx);",
        "    if (v1 == rdx) return 1;",
        "    v5 = sub_9000(5);",
        "    if (v5 == rdx) return 1;",
        "    v1 = *(uint64_t*)(rcx + 8);",
        "    if (*(uint32_t*)(v1 + 4) != 0) return 2;",
        "    v5 = *(uint64_t*)(v1 + 8);",
        "    if (*(uint32_t*)(v5 + 4) != 0) return 3;",
        "    return *(uint32_t*)v5;",
    ]);
    assert_eq!(text.matches("struct conn *v").count(), 2, "{text}");
}

/// A byte result is found by what stands above it.
#[test]
fn what_is_left_above_a_byte_keeps_the_variable() {
    let body = |last: &str| {
        shown(&[
            "    uint64_t v1;",
            "    v1 = sub_9000(rdx);",
            "    if (v1 == rdx) return 1;",
            "    v1 = *(uint64_t*)(rcx + 8);",
            "    if (*(uint32_t*)(v1 + 4) != 0) return 0;",
            "    if (*(uint32_t*)v1 == 7) return 1;",
            last,
        ])
    };
    let merged = body("    return (v1 & 0xffffffffffffff00) | 1;");
    assert!(!merged.contains("struct conn *v"), "{merged}");
    let plain = body("    return 1;");
    assert!(plain.contains("struct conn *v2 = "), "{plain}");
}

/// `mov al, 1; ret` of a `bool` function: no caller reads what RAX held above
/// the byte, and the text leaves it out.
#[test]
fn what_a_byte_result_leaves_out_does_not_keep_the_variable() {
    let body = |result: &str| {
        let texts = [
            "uint64_t sub_2000(uint64_t rcx, uint32_t rdx) {",
            "    uint64_t v1;",
            "    v1 = *(uint64_t*)(rcx + 8);",
            "    if (*(uint32_t*)(v1 + 4) != 0) return (v1 & 0xffffffffffffff00) | 0;",
            "    if (*(uint32_t*)v1 == 7) return (v1 & 0xffffffffffffff00) | 1;",
            "    v1 = sub_9000(rdx);",
            "    if (v1 == rdx) return (v1 & 0xffffffffffffff00) | 0;",
            "    return (v1 & 0xffffffffffffff00) | 1;",
            "}",
        ];
        let prototype = format!("{result} f(struct conn *c, int n)");
        let prototypes = [("0x2000", prototype.as_str())];
        let world = Some(&Readable as &dyn flow::World);
        flagged_texts(Abi::WIN64, &prototypes, &[], 0x2000, &[], &texts, world)[1..].join("\n")
    };
    let text = body("bool");
    for expected in [
        "    struct conn *v2 = ",
        "if (v2->state != 0) return false;",
        " = sub_9000(",
        "    return true;",
    ] {
        assert!(text.contains(expected), "{expected}\n{text}");
    }
    assert!(!text.contains("(struct conn *)"), "{text}");
    // All 64 bits are the result: the text shows the pointer's.
    let text = body("unsigned long long");
    assert!(text.contains("(v1 & 0xffffffffffffff00) | 1"), "{text}");
    assert!(!text.contains("struct conn *v"), "{text}");
}

#[test]
fn a_number_made_of_the_pointer_stays_with_it() {
    for lines in [
        &["    v1 = v1 & 0xfffffffffffffff8;"][..],
        &["    v1 = (uint64_t)(uint32_t)v1;"],
        &["    v1 = v1 - rdx;"],
        &["    v1 = (rdx - v1) >> 3;"],
        &["    v1 &= 0xfffffffffffffff8;"],
        &["    v1 = *(uint64_t*)(rdx + 0x20) ^ v1;"],
        &["    v1 = __rol8(v1, 3);"],
        &["    v5 = v1 | 1;", "    v1 = v5;"],
        &["    v5 = rdx;", "    v5 += v1;", "    v1 = v5 + 8;"],
    ] {
        let text = beside(lines);
        assert!(!text.contains("struct conn *v"), "{lines:?}\n{text}");
    }
}

/// As [`Readable`], where each call overwrites RAX.
struct Lossy;
impl flow::World for Lossy {
    fn text(&self, _entry: u64) -> Option<flow::Text> {
        None
    }

    fn callers(&self, _entry: u64) -> Option<Vec<(u64, u64)>> {
        None
    }

    fn readable(&self) -> bool {
        true
    }

    fn lost_over_call(&self, _entry: u64, _abi: &str) -> u32 {
        crate::decompile::argument_losses::ALL
    }
}

/// The declaration of a variable may give it what a `void` function left in
/// RAX. `v1 = act();` is no C, so that value keeps no variable, whatever holds
/// the others.
#[test]
fn what_a_void_call_leaves_keeps_no_variable() {
    let body = |last: &[&str]| {
        let mut texts = vec![
            "uint64_t sub_2000(uint64_t rcx, uint32_t rdx) {",
            "    uint64_t v5;",
            "    uint64_t v1 = sub_7000(rdx);",
            "    if (*(uint32_t*)(rcx + 4) != 0) return v1;",
            "    v1 = *(uint64_t*)(rcx + 8);",
            "    if (*(uint32_t*)(v1 + 4) != 0) return v1;",
            "    if (*(uint32_t*)v1 == 7) return v1;",
        ];
        texts.extend(last);
        texts.push("}");
        let prototypes = [
            ("0x2000", "void f(struct conn *c, int n)"),
            ("0x7000", "void act(int n)"),
            ("0x9000", "uint64_t number(int n)"),
        ];
        let world = Some(&Lossy as &dyn flow::World);
        flagged_texts(Abi::WIN64, &prototypes, &[], 0x2000, &[], &texts, world).join("\n")
    };
    let number: &[&str] = &[
        "    if (rdx == 5) {",
        "        v1 = sub_9000(rdx);",
        "        *(uint32_t*)rcx = v1;",
        "    }",
        "    return;",
    ];
    for last in [number, &["    return v1;"]] {
        let text = body(last);
        assert!(text.contains("struct conn *v"), "{text}");
        assert!(text.contains("\n    act(n);"), "{text}");
        assert!(!text.contains("v1"), "{text}");
    }
}

/// `if (v1->flag) v1 = act();`: the condition reads the variable before the
/// call, and in a loop the next round after it.
#[test]
fn a_test_before_a_void_call_reads_nothing_it_leaves() {
    let body = |around: [&str; 2]| {
        let texts = [
            "void sub_2000(uint64_t rcx, uint32_t rdx) {",
            "    uint64_t v1 = *(uint64_t*)(rcx + 8);",
            around[0],
            "    if (*(uint32_t*)(v1 + 0x58) != 0) v1 = sub_7000(rdx);",
            around[1],
            "    *(uint32_t*)rcx = 0;",
            "}",
        ];
        let prototypes = [
            ("0x2000", "void f(struct conn *c, int n)"),
            ("0x7000", "void act(int n)"),
        ];
        let world = Some(&Lossy as &dyn flow::World);
        flagged_texts(Abi::WIN64, &prototypes, &[], 0x2000, &[], &texts, world).join("\n")
    };
    let text = body(["    if (rdx > 2) {", "    }"]);
    assert!(text.contains(" != 0) act(n);"), "{text}");
    for around in [
        ["    while (rdx != 0) {", "    }"],
        ["    label_1:", "    if (rdx > 2) goto label_1;"],
    ] {
        let text = body(around);
        assert!(text.contains("= act(n);"), "{text}");
    }
    // The call takes what the variable held.
    let text = body(["    v1 = sub_7000(v1);", "    if (rdx > 2) return;"]);
    assert!(text.contains(" != 0) act(n);"), "{text}");
}

/// `uint64_t v3 = act(9);` where a later value of the variable needs it
/// declared: the call gives it nothing.
#[test]
fn a_void_call_that_declares_a_variable_stands_alone() {
    let texts = [
        "/*?*/ uint64_t sub_2000(float *rcx, uint64_t rdx, uint64_t r8) {",
        "    uint64_t v3 = sub_7000(9) /* arguments inferred */;",
        "    if ((r8 >> 8) & 1) return /*?*/ v3;",
        "    v3 = (uint32_t)rdx & 3;",
        "    *(uint32_t*)((uint64_t)(rcx + v3) + 0x28) = 0;",
        "    return /*?*/ v3;",
        "}",
    ];
    let prototypes = [
        ("0x2000", "void f(int *c, int n, int k)"),
        ("0x7000", "void act(int n)"),
    ];
    let world = Some(&Lossy as &dyn flow::World);
    let mut lines = flagged_texts(Abi::WIN64, &prototypes, &[], 0x2000, &[], &texts, world);
    let marked = (lines.iter())
        .position(|line| line.contains("uint64_t v3 = act(9)") && line.contains(GIVES_NOTHING))
        .unwrap_or_else(|| panic!("{lines:#?}"));
    // A loop keeps the readable view from giving the later value a variable
    // of its own.
    let value = (lines.iter().rposition(|line| line.contains("v3 = "))).unwrap();
    assert!(value > marked, "{lines:#?}");
    lines.splice(
        value..value,
        [
            "    do {",
            "        *c = *c + g(n);",
            "    } while (*c < k);",
        ]
        .map(str::to_owned),
    );
    crate::decompile::guesses::apply(&mut lines, true, &Default::default());
    let text = lines.join("\n");
    assert!(!text.contains("gives nothing"), "{text}");
    assert!(!text.contains("= act("), "{text}");
}

/// `v1` holds the name of the object in one block and a text in the other,
/// where nothing reads it: split or not, it is as without the text.
#[test]
fn a_text_nothing_reads_does_not_keep_a_variable_whole() {
    let body = |text: &'static str| {
        shown(&[
            "    uint64_t v1;",
            "    if (rdx <= 3) {",
            "        v1 = *(uint64_t*)(rcx + 8);",
            "        sub_3000(*(uint32_t*)(v1 + 4));",
            "    } else {",
            "        sub_3000(4);",
            text,
            "    }",
            "    return 3;",
        ])
    };
    let text = body("        v1 = (uint64_t)\"text\";");
    let number = body("        v1 = 0x1234;");
    assert!(text.contains("pick(c->next->state);"), "{text}");
    assert_eq!(text.replace("(uint64_t)\"text\"", "0x1234"), number);
}

/// `body` as that of `void f(struct conn *c, int n)`.
fn handing_nothing(body: &[&str]) -> String {
    under("void f(struct conn *c, int n)", body)
}

/// `body` as that of a function with `prototype`.
fn under(prototype: &str, body: &[&str]) -> String {
    let mut texts = vec!["uint64_t sub_2000(uint64_t rcx, uint32_t rdx) {"];
    texts.extend(body);
    texts.push("}");
    let prototypes = [
        ("0x2000", prototype),
        ("0x3000", "struct inner *pick(int n)"),
    ];
    let world = Some(&Readable as &dyn flow::World);
    flagged_texts(Abi::WIN64, &prototypes, &[], 0x2000, &[], &texts, world)[1..].join("\n")
}

/// What the last call leaves is returned by the stored text only.
#[test]
fn a_function_returning_nothing_reads_nothing_at_its_end() {
    let text = handing_nothing(&[
        "    uint64_t v1 = sub_3000(rdx);",
        "    if (v1 == 0) return v1;",
        "    sub_9001(*(uint16_t*)v1);",
        "    if (rdx > 3) {",
        "        v1 = sub_9000(rdx);",
        "    }",
        "    return v1;",
    ]);
    assert!(text.contains("struct inner *v1 = pick("), "{text}");
    assert!(text.contains("sub_9001((uint16_t)v1->a);"), "{text}");
    assert!(!text.contains("return v1"), "{text}");
}

/// The two results of `pick` are one variable, and no line can declare it
/// but for both branches: the pointer in front of them gets its own anyway.
#[test]
fn what_cannot_be_declared_apart_keeps_no_other_value_from_it() {
    let text = handing_nothing(&[
        "    uint64_t v1 = sub_9000(rdx);",
        "    if (v1 == 5) return v1;",
        "    v1 = *(uint64_t*)(rcx + 8);",
        "    if (*(uint32_t*)(v1 + 4) == 0) return v1;",
        "    sub_9001(*(uint32_t*)(v1 + 4));",
        "    if (rdx == 1) {",
        "        v1 = sub_3000(1);",
        "    } else {",
        "        v1 = sub_3000(2);",
        "    }",
        "    sub_9001(*(uint16_t*)v1);",
        "    if (rdx == 3) v1 = sub_9000(7);",
        "    return v1;",
    ]);
    assert!(text.contains("uint64_t v1 = "), "{text}");
    let gets = text.lines().find(|line| line.ends_with("= c->next;"));
    assert!(
        gets.is_some_and(|line| line.trim_start().starts_with("struct conn *v")),
        "{text}"
    );
}

/// The pointer the first `return` has gets another name. The `return` then
/// reads nothing under the old one, which holds a count times 2 by then: the
/// store behind it is one into an element.
#[test]
fn a_return_shown_without_its_value_reads_no_other_of_the_variable() {
    let text = handing_nothing(&[
        "    uint64_t v1, v2;",
        "    v1 = *(uint64_t*)(rcx + 8);",
        "    if (*(uint32_t*)(v1 + 4) == 0) return v1;",
        "    sub_9001(*(uint32_t*)(v1 + 4));",
        "    v2 = rdx & 3;",
        "    if (rdx > 8) v2 = 2;",
        "    v1 = v2 << 1;",
        "    *(uint16_t*)(rcx + 18 + v1) = 3;",
        "    return v1;",
    ]);
    assert!(text.contains("c->in.b[v2] = 3;"), "{text}");
    assert!(text.contains(" = c->next;"), "{text}");
}

/// A `float` is returned in XMM0, and no value shown says so: the mark stays.
#[test]
fn a_float_the_text_does_not_show_stays_marked_as_missing() {
    let body = [
        "    uint64_t v1 = sub_3000(rdx);",
        "    if (v1 == 0) return v1;",
        "    sub_9001(*(uint16_t*)v1);",
        "    if (rdx > 3) {",
        "        v1 = sub_9000(rdx);",
        "    }",
        "    return v1;",
    ];
    for kind in ["float", "double"] {
        let text = under(&format!("{kind} f(struct conn *c, int n)"), &body);
        assert_eq!(text.matches("return /*?*/;").count(), 2, "{text}");
        assert!(!text.contains("return;"), "{text}");
    }
}
