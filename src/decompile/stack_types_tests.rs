use super::*;

/// `struct Hit { int state; float at; void *what; };`
fn hit() -> ObjectType {
    let scalar = |path: &str, spelled: &str, bytes| Scalar {
        path: path.to_owned(),
        spelled: spelled.to_owned(),
        bytes,
        enumeration: false,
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
        settled: true,
        variable: None,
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

/// What a callee takes by reference is the place itself: it may write it.
#[test]
fn a_reference_is_given_the_place() {
    let place = |line: &str| {
        let start = line.find("*(int").unwrap();
        let end = line.rfind(')').unwrap();
        super::super::stack_locals::needs_place(line, &(start..end))
    };
    assert!(place("    f(*(int64_t *)(rsp - 0x10));"));
    assert!(!place("    f(*(int64_t*)(rsp - 0x10));"));
}
