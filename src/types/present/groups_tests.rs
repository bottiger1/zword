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
