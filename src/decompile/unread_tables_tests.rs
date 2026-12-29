use super::super::unread_text::drop_unread_values;
use super::*;

fn own() -> Vec<String> {
    vec!["rcx".to_owned(), "this".to_owned()]
}

#[test]
fn addresses_read_nothing() {
    for (value, address) in [
        ("&v1->list.head", true),
        ("(int *)&((struct Outer<int,4> *)v1)->list.head", true),
        ("&this->a", true),
        ("&v1[v2 & 1]", true),
        ("&v1[v2 + 3].z", true),
        // The member may be a pointer, and is read then.
        ("&v1->items[2]", false),
        ("&v1->owner->name", false),
        ("&v1[2].items[3]", false),
        ("&v1[*v2]", false),
        // An object of the program that may be a pointer.
        ("&table[2]", false),
        ("&table->a", false),
        ("v1->a", false),
        ("&v1->a + 1", false),
        ("&Text::operator=(&v1->a, v2)", false),
    ] {
        assert_eq!(address_only(value, &own()), address, "{value}");
    }
}

/// `body` of `void f(struct T *this, uint64_t rcx)` in the readable view.
fn left(body: &str) -> String {
    let mut lines: Vec<String> = std::iter::once("void f(struct T *this, uint64_t rcx) {")
        .chain(body.lines())
        .chain(["}"])
        .map(str::to_owned)
        .collect();
    drop_unread_values(&mut lines);
    lines[1..lines.len() - 1].join("\n")
}

/// What stays of `before`, the table's read, and `after`.
fn read_goes(before: &str, after: &str) -> bool {
    let read = "    uint64_t *v3 = v1->__vftable;\n";
    let first = "    struct T *v1 = (struct T *)find(rcx);\n";
    let (with, without) = (
        format!("{first}{before}{read}{after}"),
        format!("{first}{before}{after}"),
    );
    let got = left(&with);
    if got == without.trim_end() {
        return true;
    }
    assert_eq!(got, with.trim_end());
    false
}

/// The table of an object kept in the frame has a cast.
#[test]
fn a_table_read_with_a_cast_goes_as_well() {
    let text = "    struct T *v1 = (struct T *)find(rcx);\n\
                \x20   uint64_t *v3 = (uint64_t *)v1->__vftable;\n\
                \x20   v1->__vftable->Open(v1);";
    assert!(!left(text).contains("v3"), "{}", left(text));
}

#[test]
fn a_table_read_again_before_anything_is_seen_goes() {
    let call = "    v1->__vftable->Open(v1);";
    for after in [
        "",
        "    uint32_t v4 = (uint32_t)rcx + 1;\n    frame.obj_20.f_8 = v4;\n",
        "    if ((uint32_t)rcx != 0) {\n        frame.a = 1;\n    }\n",
        "    *(uint32_t*)&frame.obj_20.f_8 = 1;\n    home_8[0] = 2;\n    local_38.f_8 = frame.a = 0;\n",
    ] {
        assert!(read_goes("", &format!("{after}{call}")), "{after}");
    }
    assert!(read_goes(
        "",
        "    uint32_t v5 = take(v1->__vftable->Open(v1), 3);\n    use(v5);"
    ));
    assert!(read_goes(
        "",
        "    if (!v1->__vftable->Open(v1) && note(rcx)) use(rcx);"
    ));
    assert!(read_goes(
        "    struct Point spot;\n",
        "    spot.a.x = 1;\n    v1->__vftable->Open(v1);"
    ));
    assert!(!read_goes(
        "    extern struct Point spot;\n",
        "    spot.a.x = 1;\n    v1->__vftable->Open(v1);"
    ));
    for after in [
        "    if (note(rcx) || v1->__vftable->Open(v1)) use(rcx);",
        "    frame.items[rcx] = 1;\n    v1->__vftable->Open(v1);",
        "    *(uint32_t*)(frame.next) = 1;\n    v1->__vftable->Open(v1);",
        "    info.kind = 1;\n    v1->__vftable->Open(v1);",
        "    *(uint32_t*)&this->kind = 1;\n    v1->__vftable->Open(v1);",
        // Where `v1` is null these were not run, or something else was.
        "    g_5000 = 1;\n    v1->__vftable->Open(v1);",
        "    this->count = 1;\n    v1->__vftable->Open(v1);",
        "    note(rcx);\n    v1->__vftable->Open(v1);",
        "    v1->__vftable->Open(v1, note(rcx));",
        "    v1->count = note(rcx);",
        "    if (rcx != 0) {\n        v1->__vftable->Open(v1);\n    }",
        "    if (rcx != 0 && v1->__vftable->Open(v1)) use(rcx);",
        "    if (rcx != 0) v1->__vftable->Open(v1);",
        "    if (rcx != 0) return;\n    v1->__vftable->Open(v1);",
        "    while (rcx != 0) {\n        rcx = rcx - 1;\n    }\n    v1->__vftable->Open(v1);",
        "    use(&v1->__vftable);",
        "    use(v1->name);",
        "    use(this->v1->__vftable);",
        "    uint32_t v4 = 5 / (uint32_t)rcx;\n    v1->__vftable->Open(v1);",
        // Another object.
        "    v1 = this->next;\n    v1->__vftable->Open(v1);",
        // Read after all.
        "    use(v3);\n    v1->__vftable->Open(v1);",
        "    v1->__vftable->Open(v1 /* rdx=v3? */);",
        "",
    ] {
        assert!(!read_goes("", after), "{after}");
    }
}

#[test]
fn a_value_nothing_reads_goes_whatever_pointer_it_is_cast_to() {
    let read = "    use(rcx);";
    for value in [
        "    struct s_1 *v5 = (struct s_1 *)((uint64_t)this + rcx * 0x50);\n",
        "    int *v5 = (int *)&((struct Node<int (__cdecl*)(int),2> *)this)->count;\n",
    ] {
        assert_eq!(left(&format!("{value}{read}")), read);
    }
    for value in [
        "    struct s_1 *v5 = (struct s_1 *)(*(uint64_t*)rcx + 8);\n",
        "    struct s_1 *v5 = (struct s_1 *)this->next;\n",
    ] {
        assert_eq!(left(&format!("{value}{read}")), format!("{value}{read}"));
    }
}

#[test]
fn a_table_of_an_object_used_before_goes() {
    let after = "    g_5000 = 1;\n    use(rcx);";
    for before in [
        "    v1->count = 3;\n",
        "    if ((uint32_t)v1->count != 0) return;\n",
        "    v1->__vftable->Open(v1);\n",
        "    ((struct U *)v1)->base.count = 3;\n",
        "    uint32_t v5 = v1->count;\n    use(v5);\n",
        "    uint32_t v5 = v1->count ^ (uint32_t)rcx;\n    use(v5);\n",
        "    if (rcx != 0) {\n        v1->count = 3;\n    } else {\n        v1->count = 4;\n    }\n",
    ] {
        assert!(read_goes(before, after), "{before}");
    }
    for before in [
        "    if (rcx != 0) {\n        v1->count = 3;\n    }\n",
        "    if (rcx != 0) v1->count = 3;\n",
        "    use(&v1->count);\n",
        "    use(v1->name);\n",
        "    char *v5 = v1->name;\n    use(v5);\n",
        "    uint64_t v5 = v1->name + 1;\n    use(v5);\n",
        "    uint32_t v5 = rcx != 0 ? (uint32_t)v1->count : 0;\n    use(v5);\n",
        "    v1->count = 3;\n    v1 = (struct T *)find(rcx);\n",
        "    v1->count = 3;\n    find(&v1);\n",
        "    this->v1->count = 3;\n",
    ] {
        assert!(!read_goes(before, after), "{before}");
    }
}

#[test]
fn a_variable_read_elsewhere_stays_declared() {
    assert_eq!(
        left(
            "    this->count = 1;
    uint64_t *v3 = this->__vftable;
    use(rcx);
    v3 = this->table;
    use(v3);"
        ),
        "    this->count = 1;
    uint64_t *v3;
    use(rcx);
    v3 = this->table;
    use(v3);"
    );
}

#[test]
fn one_of_two_reads_stays() {
    assert_eq!(
        left(
            "    use(rcx);
    uint64_t *v3 = this->__vftable;
    uint64_t *v4 = this->__vftable;
    note(rcx);"
        ),
        "    use(rcx);
    uint64_t *v4 = this->__vftable;
    note(rcx);"
    );
}
