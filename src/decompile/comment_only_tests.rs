//! Expected texts are written by hand: a doubt names the register as before,
//! every load the program does stands in the text, and no other line changes.

use super::comment_only::apply;

const HEADER: &str = "uint64_t f(struct dog *a, uint64_t rdx) {";

#[track_caller]
fn becomes(before: &str, after: &str) {
    let function = |body: &str| {
        let mut lines = vec![HEADER.to_owned()];
        lines.extend(body.lines().skip(1).map(str::to_owned));
        lines.push("}".to_owned());
        lines
    };
    let mut lines = function(before);
    apply(&mut lines);
    assert_eq!(lines.join("\n"), function(after).join("\n"));
}

#[track_caller]
fn stays(body: &str) {
    becomes(body, body);
}

#[test]
fn a_table_the_next_statement_loads_is_loaded_once() {
    becomes(
        "
    uint64_t *v2 = a->__vftable;
    a->__vftable->bark(a, 3 /* r8=v2? */);
    g(a /* rdx=v2? */);",
        "
    a->__vftable->bark(a, 3 /* r8=a->__vftable? */);
    g(a /* rdx? */);",
    );
    becomes(
        "
    uint64_t *v2 = a->next->__vftable;
    uint32_t v3 = (uint32_t)a->next->__vftable->bark(a->next /* rdx=0, r8=v2, r9=v1? */);
    return v3;",
        "
    uint32_t v3 = (uint32_t)a->next->__vftable->bark(a->next /* rdx=0, r8=a->next->__vftable, r9=v1? */);
    return v3;",
    );
    becomes(
        "
    struct table *v2 = ((struct cat *)a)->__base_0.__vftable;
    if (!((struct cat *)a)->__base_0.__vftable->bark(a)) {
        g(\"rdx=v3? */\");
    }",
        "
    if (!((struct cat *)a)->__base_0.__vftable->bark(a)) {
        g(\"rdx=v3? */\");
    }",
    );
}

/// The one load the text shows, one under a condition, behind a call or a
/// store, or of another object.
#[test]
fn a_table_loaded_otherwise_stays() {
    for next in [
        "g(a /* rdx=v2? */);",
        "if (v1 && a->__vftable->bark(a)) {",
        "if (v1) a->__vftable->bark(a);",
        "if (v1 < 3) a->__vftable->bark(a);",
        "while (g(v1)) a->__vftable->bark(a);",
        "v1 = v3 ? a->__vftable->bark(a) : 0;",
        "g(h(a), a->__vftable->bark(a));",
        "v1 = h(a) + a->__vftable->bark(a);",
        "if ((a = v1) != a->__vftable->bark(a)) {",
        "for (v1 = 0; a->__vftable->bark(a) < v1; v1++) {",
        "a->next->__vftable->bark(a);",
        "b->a->__vftable->bark(a);",
        "aa->__vftable->bark(a);",
        "a->__vftables->bark(a);",
        "/* a->__vftable->bark(a) */ g(a);",
        "g(\"a->__vftable->bark(a)\");",
        "} else if (a->__vftable->bark(a)) {",
        "    a->__vftable->bark(a);",
        "L_1:",
    ] {
        stays(&format!("\n    uint64_t *v2 = a->__vftable;\n    {next}"));
    }
    stays(
        "
    uint64_t *v2 = h(a)->__vftable;
    h(a)->__vftable->bark(a);",
    );
    stays(
        "
    uint64_t *v2 = a->__vftable;  // the kennel's
    a->__vftable->bark(a);",
    );
}

/// Read by the program, or named by a comment that says more.
#[test]
fn a_variable_with_another_reader_stays() {
    for reader in [
        "(*v2)(a);",
        "g(a, 1 /*~ low byte; upper bits of v2 kept */);",
        "return /*~ v2 */;",
        "g(a /* v2=rdx? */);",
        "g(\"/* rdx=v2? */\");",
        "g(a);  // v2",
        "g(a /* rdx=v2 */);",
        "g(a /* rdx=v2 + 1? */);",
        "g(a /* rdx=*v2? */);",
        "g(a /* rdx=h(v2, 1)? */);",
    ] {
        stays(&format!(
            "\n    uint64_t *v2 = a->__vftable;\n    a->__vftable->bark(a);\n    {reader}"
        ));
    }
}

#[test]
fn a_computed_value_stands_in_the_doubt() {
    becomes(
        "
    uint64_t v1 = g(a);
    uint64_t v2 = (uint64_t)(uint32_t)v1 << 5;
    g(a /* rdx=v2, r8=v1? */);",
        "
    uint64_t v1 = g(a);
    g(a /* rdx=(uint64_t)(uint32_t)v1 << 5, r8=v1? */);",
    );
    for (first, value) in [
        ("uint64_t v1 = g(a);", "*(uint64_t*)v1"),
        ("uint64_t v1 = g(a);", "*v1 + 2"),
        ("uint64_t v1 = g(a);", "v1->x"),
        ("uint64_t v1 = g(a);", "v1[2]"),
        ("uint64_t v1 = g(a);", "g(v1)"),
        ("uint64_t v1 = g(a);", "g_1000 + v1"),
        ("uint64_t v1 = g(a);", "100 / v1"),
        ("uint64_t v1 = g(a);", "100 % v1"),
        ("uint64_t v1 = g(a);", "&v1"),
        ("uint64_t v1;", "v1 + 1"),
        ("uint64_t v1 = 0;\n    v1 += 2;", "v1 + 1"),
        ("uint64_t v1 = 0;\n    v1++;", "v1 + 1"),
        ("uint64_t v1 = 0;\n    g(&v1);", "v1 + 1"),
    ] {
        stays(&format!(
            "\n    {first}\n    uint64_t v2 = {value};\n    g(a /* rdx=v2? */);\n    g(v1);"
        ));
    }
}

/// The address of a member reads no memory but the pointer, which has another
/// value where the last doubt stands.
#[test]
fn the_address_of_a_member_is_no_load() {
    becomes(
        "
    struct cat *v1 = g(a);
    float *v2 = &v1->paw.left /* 0x5c bytes */;
    enum fur *v3 = &v1->fur;
    v1->paw.left = 0.0f;
    g(a /* rdx=v2? */);",
        "
    struct cat *v1 = g(a);
    v1->paw.left = 0.0f;
    g(a /* rdx=&v1->paw.left? */);",
    );
    becomes(
        "
    struct cat *v1 = g(a);
    enum fur *v3 = &v1->fur;
    v1 = 0;",
        "
    struct cat *v1 = g(a);
    v1 = 0;",
    );
    for value in [
        "&v1->paws[2]",
        "&v1->next->fur",
        "&g_cat->fur",
        "&v1->fur + v1->fur",
        "&v1->*fur",
        "&v1",
    ] {
        stays(&format!(
            "\n    struct cat *v1 = g(a);\n    float *v2 = {value};\n    g(a, v1 /* rdx=v2? */);"
        ));
    }
    stays(
        "
    struct cat *v1 = g(a);
    float *v2 = &v1->paw.left;
    v1 = g(a);
    g(a /* rdx=v2? */);",
    );
}

/// A program may name its own objects like the text its variables.
#[test]
fn an_object_of_the_program_named_like_a_variable_is_loaded() {
    stays(
        "
    extern volatile int v7;
    extern struct cat *v8;
    uint32_t v2 = v7;
    int *v3 = &v8->fur;
    g(a);",
    );
    stays(
        "
    extern volatile int v7;
    uint32_t v2;
    v2 = v7;
    g(a /* rdx=v2? */);",
    );
}

/// A note behind the header.
#[test]
fn a_header_with_a_note_opens_the_body() {
    let mut lines: Vec<String> = [
        "void `made for 'dog''(void) { /* dog: 0x1000; also the end of cat */",
        "    uint64_t *v2 = v1->__vftable;",
        "    v1->__vftable->bark(v1); /* tail call */",
        "}",
    ]
    .map(str::to_owned)
    .into();
    apply(&mut lines);
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert_eq!(lines[1], "    v1->__vftable->bark(v1); /* tail call */");
}

#[test]
fn a_variable_given_several_values_leaves_the_register() {
    becomes(
        "
    uint64_t v2, *v3, v4;
    v2 = v1;
    v4 = v2;
    if (a != 0) {
        v4 = 3;
        g(a);
    }
    g(a /* rdx=v4, r8=v3? */);
    v3 = v1;
    g(*v3);",
        "
    uint64_t *v3;
    if (a != 0) {
        g(a);
    }
    g(a /* rdx, r8=v3? */);
    v3 = v1;
    g(*v3);",
    );
    becomes(
        "
    uint64_t v2;
    v2 = v1 + 1;
    g(a /* rdx=v2? */);",
        "
    g(a /* rdx? */);",
    );
    for given in [
        "v2 = a->x;",
        "v2 = g(a);",
        "v2 = v1 / v3;",
        "if (a != 0) v2 = v1;",
        "if (a != 0) {\n        v2 = v1;\n    }",
        "if (a != 0) {\n        v2 = v1;\n        v2 = v3;\n    }",
        "v2 += 1;",
        "v2 = v1;\n    g(v2);",
        "L_1:\n    v2 = v1;",
        "v3 = v2 = v1;",
        "while ((v2 = v1) != 0) {",
        "v2 = v1; g(a);",
    ] {
        stays(&format!(
            "\n    uint64_t v2;\n    {given}\n    g(a /* rdx=v2? */);"
        ));
    }
}
