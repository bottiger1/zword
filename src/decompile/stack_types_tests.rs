use super::*;

/// `struct Hit { int state; float at; void *what; };`
fn hit() -> ObjectType {
    let scalar = |path: &str, spelled: &str, bytes| Scalar {
        path: path.to_owned(),
        spelled: spelled.to_owned(),
        declared: None,
        bytes,
        enumeration: false,
        qualified: false,
        constants: Default::default(),
    };
    ObjectType {
        spelled: "struct Hit".to_owned(),
        bytes: 16,
        scalars: BTreeMap::from([
            (0, scalar("state", "int32_t", 4)),
            (4, scalar("at", "float", 4)),
            (8, scalar("what", "void *", 8)),
        ]),
        parts: Vec::new(),
        shared: Vec::new(),
        settled: true,
        variable: None,
        sole: false,
        bounded: false,
        counted: false,
        fixed: false,
    }
}

fn retyped(body: &[&str]) -> Vec<String> {
    retyped_in(body, "    uint64_t field_8;", hit())
}

/// `rest`: what the inferred structure has after its first 8 bytes.
fn retyped_in(body: &[&str], rest: &str, object: ObjectType) -> Vec<String> {
    let mut lines: Vec<String> = [
        "struct s_1000_1 {",
        "    uint32_t field_0;",
        "    uint8_t pad_4[4];",
        rest,
        "};",
        "uint64_t f(uint64_t rdi) {",
        "    struct s_1000_1 local_28;",
    ]
    .iter()
    .chain(body)
    .chain(&["}"])
    .map(|line| (*line).to_owned())
    .collect();
    retype_locals(&mut lines, &BTreeMap::from([(-0x28, object)]));
    lines
}

/// A variable for the bytes a callee takes a `Hit` at is one, and a member
/// read as another sign keeps its value.
#[test]
fn a_local_is_the_object_its_callee_takes() {
    let lines = retyped(&[
        "    g(&local_28);",
        "    local_28.field_0 = 3;",
        "    return local_28.field_0;",
    ]);
    assert_eq!(
        lines,
        [
            "uint64_t f(uint64_t rdi) {",
            "    struct Hit local_28 /*~*/;",
            "    g(&local_28);",
            "    local_28.state = 3;",
            "    return (uint32_t)local_28.state;",
            "}",
        ]
    );
}

/// A callee may use every byte up to the next object: the type is the whole
/// variable only where it has them all, or where padding explains the rest
/// and every callee takes the type. Else the bytes after it stay.
#[test]
fn a_type_smaller_than_the_room_keeps_the_bytes_after_it() {
    let body = ["    g(&local_28, 0x40);", "    local_28.field_0 = 3;"];
    let padded = |settled| ObjectType { settled, ..hit() };
    let plain = "    struct Hit local_28 /*~*/;".to_owned();
    // 8 bytes after the type.
    let lines = retyped_in(&body, "    uint8_t pad_8[0x10];", padded(true));
    assert!(lines.contains(&plain), "{lines:?}");
    for (rest, object, after) in [
        ("    uint8_t pad_8[0x10];", padded(false), "8"),
        ("    uint8_t pad_8[0x38];", padded(true), "0x30"),
    ] {
        let lines = retyped_in(&body, rest, object);
        assert_eq!(
            lines[..8],
            [
                "struct s_1000_1 {",
                "    struct Hit obj;",
                &format!("    uint8_t pad_10[{after}];"),
                "};",
                "uint64_t f(uint64_t rdi) {",
                "    struct s_1000_1 local_28 /*~*/;",
                "    g(&local_28.obj, 0x40);",
                "    local_28.obj.state = 3;",
            ]
        );
    }
    // The next object starts inside the type.
    let lines = retyped_in(&body, "    uint8_t pad_8[4];", padded(true));
    assert!(lines.contains(&"    struct s_1000_1 local_28;".to_owned()));
}

/// `h.what = p;` stores the address the text keeps as an integer. A pointer
/// of another type C++ would step to the base there; where something takes
/// the value of the store or it is an update, the address would be converted
/// or stepped by what it points to: these stay a cast.
#[test]
fn a_pointer_member_is_given_an_address_as_it_is() {
    let shown = |line: &str, spelled: &str, qualified: bool| {
        let mut object = hit();
        let what = object.scalars.get_mut(&8).unwrap();
        what.spelled = spelled.to_owned();
        what.qualified = qualified;
        let body = [
            "    int32_t v1;",
            "    struct Two *v2 = make(rdi);",
            "    bool v3 = rdi != 0;",
            "    g(&local_28);",
            line,
        ];
        let lines = retyped_in(&body, "    uint64_t field_8;", object);
        lines[lines.len() - 2].trim().to_owned()
    };
    for value in ["rdi", "v1", "v2", "0", "0x2000"] {
        assert_eq!(
            shown(
                &format!("    local_28.field_8 = {value};"),
                "struct Two *",
                false
            ),
            format!("local_28.what = {value};")
        );
    }
    // The conversion written is the only one.
    assert_eq!(
        shown(
            "    local_28.field_8 = (uint64_t)v2;",
            "struct Tag *",
            false
        ),
        "local_28.what = (uint64_t)v2;"
    );
    let cast = "*(uint64_t*)&local_28.what";
    for (value, spelled, qualified) in [
        // `Tag` is a base of `Two`, as far as is known.
        ("v2", "struct Tag *", false),
        ("v2", "const struct Two *", false),
        ("v2", "void *", false),
        ("v3", "void *", false),
        ("rdi + 8", "void *", false),
        ("make(rdi)", "struct Two *", false),
        ("(uint64_t)v2 + 8", "void *", false),
        ("*(uint64_t*)(rcx + 8) = rdi", "void *", false),
        // `T *const what;`
        ("rdi", "void *", true),
    ] {
        assert_eq!(
            shown(
                &format!("    local_28.field_8 = {value};"),
                spelled,
                qualified
            ),
            format!("{cast} = {value};"),
            "{spelled}"
        );
    }
    assert_eq!(
        shown("    local_28.field_8 += 8;", "void *", false),
        format!("{cast} += 8;")
    );
    assert_eq!(
        shown("    return (local_28.field_8 = rdi) + 8;", "void *", false),
        format!("return ({cast} = rdi) + 8;")
    );
}

/// `int n = hit.state;`: 32 bits given to a variable of 32 bits, whatever the
/// sign of either. One of 64 bits gets them zero-extended, which the `int` does
/// not give; what no `int` is converts otherwise, or may.
#[test]
fn an_integer_member_is_given_to_a_variable_of_its_width() {
    let shown = |line: &str, spelled: &str, enumeration: bool, qualified: bool| {
        let mut object = hit();
        let state = object.scalars.get_mut(&0).unwrap();
        state.spelled = spelled.to_owned();
        (state.enumeration, state.qualified) = (enumeration, qualified);
        let body = [
            "    uint32_t v1;",
            "    int32_t v2;",
            "    uint64_t v3;",
            "    struct Id v4;",
            "    g(&local_28);",
            line,
        ];
        let lines = retyped_in(&body, "    uint64_t field_8;", object);
        lines[lines.len() - 2].trim().to_owned()
    };
    let read = "local_28.field_0;";
    for (target, bare) in [
        ("v1", true),
        ("v2", true),
        ("uint32_t v5", true),
        ("int32_t v5", true),
        ("v3", false),
        ("v4", false),
        ("v9", false),
        ("*v1", false),
        ("v3 = v1", false),
    ] {
        let cast = if bare { "" } else { "(uint32_t)" };
        assert_eq!(
            shown(&format!("    {target} = {read}"), "int32_t", false, false),
            format!("{target} = {cast}local_28.state;")
        );
    }
    for (line, now) in [
        (
            "    v1 = local_28.field_0 + 1;",
            "v1 = (uint32_t)local_28.state + 1;",
        ),
        (
            "    if ((v1 = local_28.field_0) == 0) return 1;",
            "if ((v1 = (uint32_t)local_28.state) == 0) return 1;",
        ),
    ] {
        assert_eq!(shown(line, "int32_t", false, false), now);
    }
    for (spelled, enumeration, qualified) in [
        ("enum Level", true, false),
        ("int32_t", false, true),
        ("Handle", false, false),
    ] {
        let line = shown(
            "    v1 = local_28.field_0;",
            spelled,
            enumeration,
            qualified,
        );
        assert_ne!(line, "v1 = local_28.state;", "{spelled}");
    }
}

/// Bytes past the type are of another object, and a copy of the whole is of
/// the inferred structure: the variable stays.
#[test]
fn a_local_that_does_not_fit_keeps_its_declaration() {
    for line in ["    v1 = local_28;", "    v1 = &local_28.field_0;"] {
        let lines = retyped(&["    g(&local_28);", line]);
        assert!(lines.contains(&"    struct s_1000_1 local_28;".to_owned()));
        assert!(lines.contains(&line.to_owned()), "{lines:?}");
    }
}

/// What a callee takes by reference is the place itself: it may write it. The
/// prototype has the pointer in a declaration's spelling, whatever it is to;
/// the text's own load of a number, `int64_t*`, is a value.
#[test]
fn a_reference_is_given_the_place() {
    let place = |line: &str| {
        let start = line.find("*(").unwrap();
        let end = line.rfind(')').unwrap();
        super::super::stack_locals::needs_place(line, &(start..end))
    };
    for taken in [
        // `T &` for `int64_t`, `int *`, `int **` and `int ***`.
        "int64_t *",
        "int **",
        "int ***",
        "int ****",
        "struct Node ***",
        // `const char **&`, `T *const &` and qualifiers between the stars.
        "const char ***",
        "int *const *",
        "int *const **",
        "int **const *",
        "const int *volatile *const *",
        "int *const volatile *",
        // A pointer to a function, to one that takes one, and a pointer to
        // that.
        "int (**)(int)",
        "void (**)(int (*)(char *), int)",
        "int (***)(int)",
        // A pointer to a member and to an array.
        "int (Node::**)(int)",
        "int (*)[4]",
        "int *(*)[4]",
    ] {
        assert!(place(&format!("    f(*({taken})(rsp - 0x10));")), "{taken}");
        assert!(
            place(&format!("    f(a, *({taken})&frame.slot_10);")),
            "{taken}"
        );
    }
    for value in ["int64_t*", "uint32_t*", "float*"] {
        assert!(
            !place(&format!("    f(*({value})(rsp - 0x10));")),
            "{value}"
        );
        // Written, it is a place under any spelling.
        let written = format!("    *({value})(rsp - 0x10) = f(1);");
        let end = written.find(" = ").unwrap();
        assert!(super::super::stack_locals::needs_place(&written, &(4..end)));
    }
    // A star that is no part of the cast.
    assert!(!place("    f(*(uint64_t*)(rsp - 0x10 + 2 *(1)));"));
}

/// `struct Mix { int n; float at; bool a, b, c, d; short lo, hi; void *p;
/// void *q; enum Kind kind; char tag; int last; };`, 3 bytes of padding after
/// `tag`.
fn mix() -> ObjectType {
    let scalars = [
        (0, "n", "int32_t", 4),
        (4, "at", "float", 4),
        (8, "a", "bool", 1),
        (9, "b", "bool", 1),
        (10, "c", "bool", 1),
        (11, "d", "bool", 1),
        (12, "lo", "int16_t", 2),
        (14, "hi", "int16_t", 2),
        (16, "p", "void *", 8),
        (24, "q", "void *", 8),
        (32, "kind", "enum Kind", 4),
        (36, "tag", "int8_t", 1),
        (40, "last", "int32_t", 4),
    ];
    ObjectType {
        spelled: "struct Mix".to_owned(),
        bytes: 44,
        scalars: scalars
            .into_iter()
            .map(|(at, path, spelled, bytes)| {
                let scalar = Scalar {
                    path: path.to_owned(),
                    spelled: spelled.to_owned(),
                    declared: None,
                    bytes,
                    enumeration: spelled.starts_with("enum"),
                    qualified: false,
                    constants: match spelled {
                        "enum Kind" => [("KIND_UNSET", -1), ("KIND_ONE", 1), ("v1", 2)]
                            .map(|(name, value)| (name.to_owned(), value))
                            .into(),
                        _ => Default::default(),
                    },
                };
                (at, scalar)
            })
            .collect(),
        parts: Vec::new(),
        shared: Vec::new(),
        settled: true,
        variable: None,
        sole: false,
        bounded: false,
        counted: false,
        fixed: false,
    }
}

fn split(line: &str) -> Vec<String> {
    let mut lines = vec![line.to_owned()];
    split_constants(&mut lines, &[("frame.obj_40".to_owned(), mix())]);
    lines
}

/// A constant over whole members is one constant for each: the bytes it has
/// there. A pointer takes its zero alone, `n = p = 0` is no C.
#[test]
fn a_constant_over_members_is_stored_to_each() {
    for (line, expected) in [
        (
            "    *(uint64_t*)&frame.obj_40.n = 0;",
            &["    frame.obj_40.n = frame.obj_40.at = 0;"][..],
        ),
        (
            "    *(uint32_t*)&frame.obj_40.a = 0;",
            &["    frame.obj_40.a = frame.obj_40.b = frame.obj_40.c = frame.obj_40.d = 0;"],
        ),
        (
            "    *(uint32_t*)&frame.obj_40.lo = 0xffff;",
            &["    frame.obj_40.lo = 0xffff;", "    frame.obj_40.hi = 0;"],
        ),
        (
            "    *(uint16_t*)&frame.obj_40.a = 0x100;",
            &["    frame.obj_40.a = 0;", "    frame.obj_40.b = 1;"],
        ),
        (
            "    *(uint128_t*)&frame.obj_40.p = *(uint32_t*)(rcx + 8) = 0;",
            &[
                "    frame.obj_40.p = 0;",
                "    frame.obj_40.q = 0;",
                "    *(uint32_t*)(rcx + 8) = 0;",
            ],
        ),
        (
            "    if (v1 != 0) *(uint64_t*)&frame.obj_40.p = 0;",
            &["    if (v1 != 0) frame.obj_40.p = 0;"],
        ),
        (
            "    *(uint128_t*)&frame.obj_40.n = 0;",
            &[
                "    frame.obj_40.n = frame.obj_40.at = frame.obj_40.a = frame.obj_40.b = frame.obj_40.c = 0;",
                "    frame.obj_40.d = frame.obj_40.lo = frame.obj_40.hi = 0;",
            ],
        ),
    ] {
        assert_eq!(split(line), expected, "{line}");
    }
}

/// A constant that is no zero is written as each member has it, also where
/// it is the only one. The name `v1` of the enumeration is a variable's too.
#[test]
fn a_constant_is_written_as_its_member_has_it() {
    for (stored, expected) in [
        (
            "uint64_t*)&frame.obj_40.n = 0x3f80000000000000",
            &["n = 0", "at = 1.0f"][..],
        ),
        (
            "uint64_t*)&frame.obj_40.n = 0xbf0000000000000c",
            &["n = 0xc", "at = -0.5f"],
        ),
        ("uint32_t*)&frame.obj_40.at = 0x3f266666", &["at = 0.65f"]),
        ("uint32_t*)&frame.obj_40.at = 0x80000000", &["at = -0.0f"]),
        (
            "uint32_t*)&frame.obj_40.a = 0x10001",
            &["a = 1", "b = 0", "c = 1", "d = 0"],
        ),
        (
            "uint8_t*)&frame.obj_40.a = *(uint8_t*)&frame.obj_40.c = 1",
            &["a = frame.obj_40.c = 1"],
        ),
        (
            "uint16_t*)&frame.obj_40.c = 0x101",
            &["c = frame.obj_40.d = 1"],
        ),
        (
            "uint32_t*)&frame.obj_40.at = *(uint32_t*)&frame.obj_40.kind = 1",
            &[],
        ),
        ("uint32_t*)&frame.obj_40.kind = 1", &["kind = KIND_ONE"]),
        (
            "uint32_t*)&frame.obj_40.kind = 0xffffffff",
            &["kind = KIND_UNSET"],
        ),
        ("uint32_t*)&frame.obj_40.kind = 2", &["kind = (enum Kind)2"]),
        ("uint32_t*)&frame.obj_40.kind = 0", &["kind = (enum Kind)0"]),
    ] {
        let mut lines = vec![
            "uint64_t f(uint64_t rcx) {".to_owned(),
            "    uint32_t v1 = 0;".to_owned(),
            format!("    *({stored};"),
        ];
        split_constants(&mut lines, &[("frame.obj_40".to_owned(), mix())]);
        let mut expected: Vec<String> = (expected.iter())
            .map(|part| format!("    frame.obj_40.{part};"))
            .collect();
        // 1 is the bits of no `float` written here.
        if expected.is_empty() {
            expected.push(format!("    *({stored};"));
        }
        assert_eq!(lines[2..], expected, "{stored}");
    }
    // What is `const` or `volatile`, or may be, by itself or as a part of the
    // variable: only whole numbers and zeros are written apart.
    for whole in [false, true] {
        let mut object = mix();
        object.fixed = whole;
        for scalar in object.scalars.values_mut() {
            scalar.qualified = !whole;
        }
        for (stored, expected) in [
            ("uint64_t*)&frame.obj_40.n = 0x3f80000000000000", None),
            ("uint32_t*)&frame.obj_40.at = 0x3f800000", None),
            ("uint32_t*)&frame.obj_40.kind = 1", None),
            ("uint32_t*)&frame.obj_40.kind = 0", None),
            (
                "uint16_t*)&frame.obj_40.c = 0x101",
                Some(&["frame.obj_40.c = 1", "frame.obj_40.d = 1"][..]),
            ),
            (
                "uint64_t*)&frame.obj_40.n = 0",
                Some(&["frame.obj_40.n = frame.obj_40.at = 0"][..]),
            ),
        ] {
            let mut lines = vec![format!("    *({stored};")];
            let expected: Vec<String> = match expected {
                Some(parts) => parts.iter().map(|part| format!("    {part};")).collect(),
                None => lines.clone(),
            };
            split_constants(&mut lines, &[("frame.obj_40".to_owned(), object.clone())]);
            assert_eq!(lines, expected, "{stored} {whole}");
        }
    }
    // In a chain of zeros with places shown by their names.
    let cast = "*(uint32_t*)&frame.obj_40.kind";
    let mut held = mix();
    held.scalars.get_mut(&4).unwrap().qualified = true;
    for (object, first, typed) in [
        (mix(), "frame.obj_40.at", true),
        (mix(), "frame.slot_8", true),
        (mix(), "v1", true),
        (held, "frame.obj_40.at", false),
        (mix(), "v2", false),
        (mix(), "frame.obj_40.u.x", false),
        (mix(), "p->x", false),
    ] {
        let line = format!("    {first} = {cast} = 0;");
        let mut lines = vec![
            "uint64_t f(struct Mix *p) {".to_owned(),
            "    uint32_t v1;".to_owned(),
            "    volatile uint32_t v2;".to_owned(),
            line.clone(),
        ];
        split_constants(&mut lines, &[("frame.obj_40".to_owned(), object)]);
        let expected = match typed {
            true => vec![
                format!("    {first} = 0;"),
                "    frame.obj_40.kind = (enum Kind)0;".to_owned(),
            ],
            false => vec![line],
        };
        let mut shown = lines.split_off(3);
        shown.sort_by_key(|line| line.contains("kind"));
        assert_eq!(shown, expected);
    }
}

/// Padding, a part of a member, bits that are no number of the member's type,
/// a value that is no constant, and two statements where one stands.
#[test]
fn a_store_that_is_no_whole_members_stays() {
    for line in [
        "    *(uint64_t*)&frame.obj_40.kind = 0;",
        "    *(uint32_t*)&frame.obj_40.tag = 0;",
        "    *(uint64_t*)&frame.obj_40.last = 0;",
        "    *(uint16_t*)&frame.obj_40.n = 0;",
        "    *(uint32_t*)&frame.obj_40.a = 2;",
        // The slot may be narrower than the number.
        "    *(uint8_t*)&frame.obj_40.a = frame.slot_8 = 1;",
        // A NaN and a subnormal.
        "    *(uint32_t*)&frame.obj_40.at = 0x7fc00000;",
        "    *(uint64_t*)&frame.obj_40.n = 0x100000000;",
        "    *(uint64_t*)&frame.obj_40.p = 0x10;",
        "    *(uint32_t*)&frame.obj_40.kind = 0x80000000;",
        "    *(uint64_t*)&frame.obj_40.n = v1;",
        "    *(uint64_t*)&frame.obj_40.n += 0;",
        "    *(uint64_t*)&frame.obj_40.n = v1 = v2 + 0;",
        "    if (v1 != 0) *(uint32_t*)&frame.obj_40.lo = 0xffff;",
        "    *(uint64_t*)&frame.obj_400.n = 0;",
        "// *(uint64_t*)&frame.obj_40.n = 0;",
    ] {
        assert_eq!(split(line), [line], "{line}");
    }
}

/// `*(uint64_t*)&frame.obj_40.n = 0;` where a union or bits lie among the
/// bytes: before, after or over the members they are listed with. A store
/// beside them is split as ever.
#[test]
fn a_store_that_touches_shared_bytes_stays() {
    let split = |shared: (i64, i64)| {
        let mut object = mix();
        object.shared = vec![shared];
        let mut lines = vec!["    *(uint64_t*)&frame.obj_40.n = 0;".to_owned()];
        split_constants(&mut lines, &[("frame.obj_40".to_owned(), object)]);
        lines
    };
    for shared in [(0, 1), (0, 4), (7, 12), (0, 40)] {
        assert_eq!(
            split(shared),
            ["    *(uint64_t*)&frame.obj_40.n = 0;"],
            "{shared:?}"
        );
    }
    assert_eq!(
        split((8, 12)),
        ["    frame.obj_40.n = frame.obj_40.at = 0;"]
    );
}

/// Zeros over a string and a number spread over many bytes say more as one
/// store than as one statement for each element.
#[test]
fn a_store_over_many_characters_stays() {
    let mut object = mix();
    for at in 0..8 {
        let scalar = Scalar {
            path: format!("text[{at}]"),
            spelled: "int8_t".to_owned(),
            declared: None,
            bytes: 1,
            enumeration: false,
            qualified: false,
            constants: Default::default(),
        };
        object.scalars.insert(48 + at, scalar);
    }
    for (line, stays) in [
        ("    *(uint64_t*)&frame.obj_40.text[0] = 0;", true),
        ("    *(uint32_t*)&frame.obj_40.text[0] = 0x64636261;", true),
        ("    *(uint32_t*)&frame.obj_40.a = 0x1000100;", false),
        ("    *(uint16_t*)&frame.obj_40.text[0] = 0;", false),
    ] {
        let mut lines = vec![line.to_owned()];
        split_constants(&mut lines, &[("frame.obj_40".to_owned(), object.clone())]);
        assert_eq!(lines == [line], stays, "{line}: {lines:?}");
    }
}

/// An enumeration read as a number of the other kind is its bits, as the load
/// of the code is: C converts the value of `(float)kind`. As an integer it is
/// converted, which keeps the bits.
#[test]
fn an_enumeration_read_as_a_float_keeps_its_bits() {
    let object = mix();
    let access = |spelling, before, after, stored| {
        object.access(
            "frame.obj_40",
            32,
            (spelling, Some(4)),
            (before, after),
            stored,
        )
    };
    assert_eq!(
        access("float", "    v1 = ", ";", false),
        "*(float*)&frame.obj_40.kind"
    );
    assert_eq!(
        access("float", "    ", " = v1;", true),
        "*(float*)&frame.obj_40.kind"
    );
    assert_eq!(
        access("uint32_t", "    v1 = ", ";", false),
        "(uint32_t)frame.obj_40.kind"
    );
}

/// `struct Hit { int state; float at; void *what; }` begins
/// `struct Seen : Hit { char mark; const int kept; Hit next; }`: which
/// pointers C++ makes of `&seen` and of the address of a member by itself.
#[test]
fn a_pointer_converts_to_the_same_type_a_first_base_or_void() {
    let mut seen = hit();
    seen.spelled = "struct Seen".to_owned();
    seen.bytes = 48;
    let extra = |path: &str, spelled: &str, declared: &str, qualified| Scalar {
        path: path.to_owned(),
        spelled: spelled.to_owned(),
        declared: Some(declared.to_owned()),
        bytes: 4,
        enumeration: false,
        qualified,
        constants: Default::default(),
    };
    seen.scalars
        .insert(16, extra("mark", "int8_t", "char", false));
    seen.scalars
        .insert(20, extra("kept", "int32_t", "int", true));
    seen.parts = vec![
        (0, "struct Hit".to_owned(), "__base_0".to_owned()),
        (24, "struct Hit".to_owned(), "next".to_owned()),
    ];
    let to = |spelled: &str, exact| Pointee {
        spelled: spelled.to_owned(),
        exact,
        constant: false,
        bytes: None,
    };
    let taken = |object: &ObjectType, at, spelled| object.taken_by(at, &to(spelled, None));
    for (at, spelled, converts) in [
        (0, "struct Seen", true),
        (0, "struct Hit", true),
        (0, "void", true),
        (0, "int", false),
        (0, "struct Other", false),
        (16, "char", true),
        (16, "signed char", false),
        (20, "int", false),
        (24, "struct Hit", true),
        (24, "struct Seen", false),
        // `(uint8_t*)&seen + 0x11`.
        (17, "void", true),
        (17, "char", false),
    ] {
        assert_eq!(taken(&seen, at, spelled), converts, "{at} {spelled}");
    }
    assert!(!seen.taken_by(16, &to("signed char", Some("int8_t"))));
    assert!(seen.taken_by(17, &to("unsigned char", Some("uint8_t"))));
    // Two bases of one class: which one is ambiguous.
    seen.parts[1].2 = "__base_1".to_owned();
    assert!(!taken(&seen, 0, "struct Hit"));
    // The class is no first base: `&seen` is moved.
    seen.parts.remove(0);
    assert!(!taken(&seen, 0, "struct Hit"));
    // `const`, by itself and as a whole: only to a pointer to `const`.
    let constant = |spelled| Pointee {
        constant: true,
        ..to(spelled, None)
    };
    assert!(seen.taken_by(20, &constant("int")));
    seen.fixed = true;
    assert!(!taken(&seen, 0, "struct Seen"));
    assert!(seen.taken_by(0, &constant("struct Seen")));
    // `char **` is no `const char **`.
    assert!(!to("const char *", None).takes("char *"));
    assert!(to("char *", None).takes("char*"));
    let mut row = hit();
    row.spelled = "union Bits [4]".to_owned();
    row.scalars.clear();
    assert!(taken(&row, 0, "union Bits"));
    assert!(!row.taken_by(0, &to("unsigned char", Some("uint8_t"))));
    row.spelled = "Count [4]".to_owned();
    row.scalars = BTreeMap::from([(0, extra("[0]", "int32_t", "int", false))]);
    assert!(taken(&row, 0, "int"));
    assert!(!taken(&row, 0, "struct Hit"));
    row.spelled = "int [4][2]".to_owned();
    assert!(!taken(&row, 0, "int"));
    assert!(taken(&row, 0, "int [2]"));
    assert!(taken(&row, 0, "void"));
    row.spelled = "struct Seen [2]".to_owned();
    row.parts = vec![
        (0, "struct Seen".to_owned(), "[0]".to_owned()),
        (0, "struct Hit".to_owned(), "[0].__base_0".to_owned()),
        (48, "struct Seen".to_owned(), "[1]".to_owned()),
        (48, "struct Hit".to_owned(), "[1].__base_0".to_owned()),
    ];
    for at in [0, 48] {
        assert!(taken(&row, at, "struct Seen") && taken(&row, at, "struct Hit"));
    }
}

/// A pointer member converted to an address and back to its own type is that
/// member: not to another type, and not a member that is a number.
#[test]
fn a_pointer_member_is_read_without_a_way_round() {
    let mut object = hit();
    object.scalars.get_mut(&8).unwrap().spelled = "struct Item *".to_owned();
    let mut lines: Vec<String> = [
        "    struct Item *v1 = (struct Item *)(uint64_t)hit.what;",
        "    v1 = (struct Item *)(void *)hit.what;",
        "    struct Other *v2 = (struct Other *)(uint64_t)hit.what;",
        "    uint64_t v3 = (uint64_t)hit.what;",
        "    struct Item *v4 = (struct Item *)(uint64_t)hit.state;",
        "    struct Item *v5 = (struct Item *)(uint64_t)hit.what + 1;",
        "    struct Item *v6 = (struct Item *)(uint32_t)hit.what;",
    ]
    .map(str::to_owned)
    .to_vec();
    let mut expected = lines.clone();
    expected[0] = "    struct Item *v1 = hit.what;".to_owned();
    expected[1] = "    v1 = hit.what;".to_owned();
    bare_loads(&mut lines, &[("hit".to_owned(), object)]);
    assert_eq!(lines, expected);
}
