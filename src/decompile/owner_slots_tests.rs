//! The names of a function's variables in the text of its parts.

use super::*;
use crate::decompile::stack_types::Scalar;

fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::to_owned).collect()
}

fn facts(lowest: i64) -> StackFacts {
    StackFacts {
        lowest,
        microsoft: true,
        ..StackFacts::default()
    }
}

/// `f` has 0x40 bytes below the stack pointer it is entered with.
const OWNER: &str = "struct obj_28 {\n\
    \x20   float f_0;\n\
    \x20   uint32_t f_4;\n\
    } __attribute__((packed));\n\
    uint64_t f(uint64_t rcx, uint64_t stack_28) {\n\
    \x20   uint32_t home_10[2];\n\
    \x20   uint64_t *home_18, home_20;\n\
    \x20   struct obj_28 local_28 __attribute__((aligned(16))) /*~*/;\n\
    \x20   uint8_t local_18[0x10] __attribute__((aligned(16))) /*~*/; /*~ its size is not proven */\n\
    \x20   g(&local_28, local_18);\n\
    }";

const PART: &str = "// part of f: chained unwind record (observed)\n\
    void sub_1040(uint64_t rcx) {\n";

fn named_at(owner: &str, stack: &StackFacts, body: &str, depth: i64) -> Option<(String, String)> {
    let slots = OwnerSlots::read(&lines(owner), stack)?;
    let mut part = lines(&format!("{PART}{body}\n}}"));
    let before = part.clone();
    if !slots.name_in(&mut part, depth, &facts(0), "f") {
        assert_eq!(part, before);
        return None;
    }
    // The structures stand before the line that declares the part.
    let head = part.iter().position(|line| *line == before[1]).unwrap();
    part.drain(1..head);
    let declared = (part[2..].iter())
        .take_while(|line| line.contains(" = *("))
        .filter(|line| line.contains('&'))
        .count();
    let text = |lines: &[String]| lines.join("\n");
    Some((
        text(&part[2..2 + declared]),
        text(&part[2 + declared..part.len() - 1]),
    ))
}

/// The references and the body of a part with `body`, entered 0x40 bytes below.
fn named(body: &str) -> Option<(String, String)> {
    named_at(OWNER, &facts(-0x40), body, 0x40)
}

/// `rsp + N` in the part is `N - 0x40` from where `f` is entered: the home
/// slots of `f` start at `rsp + 0x48`, its return address is at `rsp + 0x40`.
#[test]
fn a_part_names_the_variables_of_its_owner() {
    for (written, shown, reference) in [
        (
            "*(uint32_t*)(rsp + 0x50) = 1;",
            "home_10[0] = 1;",
            "uint32_t (&home_10)[2] = *(uint32_t (*)[2])(rsp + 0x50)",
        ),
        (
            "g(rsp + 0x50);",
            "g(home_10);",
            "uint32_t (&home_10)[2] = *(uint32_t (*)[2])(rsp + 0x50)",
        ),
        (
            "v1 = *(uint32_t*)(rsp + v2 * 4 + 0x50);",
            "v1 = *(uint32_t*)((uint64_t)home_10 + v2 * 4);",
            "uint32_t (&home_10)[2] = *(uint32_t (*)[2])(rsp + 0x50)",
        ),
        (
            "v1 = *(uint64_t*)(rsp + 0x58);",
            "v1 = (uint64_t)home_18;",
            "uint64_t *&home_18 = *(uint64_t **)(rsp + 0x58)",
        ),
        (
            "v1 = *(float*)(rsp + 0x18);",
            "v1 = local_28.f_0;",
            "struct obj_28 &local_28 = *(struct obj_28 *)(rsp + 0x18)",
        ),
        (
            "g(rsp + 0x18);",
            "g(&local_28);",
            "struct obj_28 &local_28 = *(struct obj_28 *)(rsp + 0x18)",
        ),
        (
            "*(uint16_t*)(rsp + 0x2a) = 1;",
            "*(uint16_t*)((uint8_t*)local_18 + 2) = 1;",
            "uint8_t (&local_18)[0x10] = *(uint8_t (*)[0x10])(rsp + 0x28)",
        ),
    ] {
        let (declared, text) = named(&format!("    {written}")).expect(written);
        assert_eq!(text, format!("    {shown}"), "{written}");
        assert_eq!(
            declared,
            format!("    {reference}; /*~ {NOTE} f is entered with */")
        );
    }
}

/// Bytes the function's text has no variable for have the type of the part's
/// accesses, and those of overlapping accesses are one variable.
#[test]
fn other_bytes_are_named_by_their_place() {
    let body = "    *(uint64_t*)(rsp + 0x48) = rcx;\n\
        \x20   *(float*)rsp = 1.0f;\n\
        \x20   *(uint32_t*)(rsp + 0x10) = 0;\n\
        \x20   *(uint8_t*)(rsp + 0x12) = 1;\n\
        \x20   v1 = *(float*)rsp + *(uint64_t*)(rsp + 0x68);";
    let (declared, text) = named(body).unwrap();
    assert_eq!(
        declared,
        format!(
            "    float &local_40 = *(float *)rsp; /*~ {NOTE} f is entered with */\n\
             \x20   uint32_t &local_30 = *(uint32_t *)(rsp + 0x10);\n\
             \x20   uint64_t &home_8 = *(uint64_t *)(rsp + 0x48), &stack_28 = *(uint64_t *)(rsp + 0x68);"
        )
    );
    assert_eq!(
        text,
        "    home_8 = rcx;\n\
         \x20   local_40 = 1.0f;\n\
         \x20   local_30 = 0;\n\
         \x20   *(uint8_t*)((uint8_t*)&local_30 + 2) = 1;\n\
         \x20   v1 = local_40 + stack_28;"
    );
}

#[test]
fn what_has_no_sure_name_keeps_its_address() {
    for kept in [
        // The return address, across its ends, and a slot named once.
        "v1 = *(uint64_t*)(rsp + 0x40);",
        "*(uint128_t*)(rsp + 0x38) = v1;",
        "*(uint64_t*)(rsp + 0x44) = v1;",
        "*(uint64_t*)(rsp + 8) = v1;",
        // An address of bytes nothing tells of, and across two variables.
        "g(rsp + 8);",
        "*(uint64_t*)(rsp + 0x54) = v1;",
    ] {
        assert_eq!(named(&format!("    {kept}")), None, "{kept}");
    }
    let use_it = "    *(uint32_t*)(rsp + 0x50) = 1;";
    assert!(named(use_it).is_some());
    // The function's own code sets no such stack pointer.
    assert_eq!(named_at(OWNER, &facts(-0x48), use_it, 0x40), None);
    for more in ["rsp = rcx;", "rsp += 8;", "home_8 = 1;", "v1 = &rsp;"] {
        assert_eq!(named(&format!("{use_it}\n    {more}")), None, "{more}");
    }
    // `stack_30` of a part is the slot at its own `rsp + 0x30`.
    let both = format!("{use_it}\n    stack_30 = *(uint64_t*)(rsp + 0x68);");
    assert!(
        named(&both)
            .unwrap()
            .1
            .ends_with("= *(uint64_t*)(rsp + 0x68);")
    );
    // And what it has the other name for is `home_10`.
    let same = format!("{use_it}\n    v1 = stack_50;");
    assert_eq!(named(&same), None);
    let moved = StackFacts {
        variable: [-0x40].into(),
        ..facts(-0x40)
    };
    assert_eq!(named_at(OWNER, &moved, use_it, 0x40), None);
    let other = StackFacts {
        microsoft: false,
        ..facts(-0x40)
    };
    assert_eq!(named_at(OWNER, &other, use_it, 0x40), None);
}

#[test]
fn a_store_of_a_preserved_register_is_told() {
    for (line, register, slot) in [
        ("*(uint64_t*)(rsp + 0x48) = rbx;", "rbx", 0x48..0x50),
        ("*(uint64_t*)rsp = rdi;", "rdi", 0..8),
        ("*(uint128_t*)(rsp + 0x20) = xmm6;", "xmm6", 0x20..0x30),
        ("stack_30 = r14;", "r14", 0x30..0x38),
    ] {
        assert_eq!(register_store(line), Some((register, slot)), "{line}");
    }
    for line in [
        "*(uint64_t*)(rsp + 0x48) = rcx;",
        "*(uint32_t*)(rsp + 0x48) = rbx;",
        "*(uint64_t*)(rsp + 0x48) = rbx + 1;",
        "*(uint64_t*)(rax + 0x10) = rbx;",
        "*(uint64_t*)(rsp + v1 * 8 + 0x10) = rbx;",
        "v1 = rbx;",
    ] {
        assert_eq!(register_store(line), None, "{line}");
    }
}

/// `mov [rsp+80h], rbx`, `mov [rsp+50h], r12`, `movaps [rsp+20h], xmm6`, and
/// what is none of them.
#[test]
fn only_a_mov_of_the_register_to_the_slot_stores_it() {
    assert!(stores("48899c2480000000", "rbx", 0x80));
    assert!(stores("4c89642450", "r12", 0x50));
    assert!(stores("0f29742420", "xmm6", 0x20));
    for (bytes, register, at) in [
        ("48899c2480000000", "rbx", 0x78),
        ("48899c2480000000", "rdi", 0x80),
        // `mov [rsp+80h], ebx`, `mov [rax+10h], rbx`, `mov rbx, [rsp+80h]`,
        // `mov [rsp+rax+10h], rbx`, a cut instruction, and nothing.
        ("899c2480000000", "rbx", 0x80),
        ("48895810", "rbx", 0x10),
        ("488b9c2480000000", "rbx", 0x80),
        ("48895c0410", "rbx", 0x10),
        ("48899c24", "rbx", 0x80),
        ("", "rbx", 0),
    ] {
        assert!(!stores(bytes, register, at), "{bytes}");
    }
}

/// The body without the saves, where the unwind data tells of a save of RBX
/// at `rsp + 0x48` and of RDI at `rsp + 0x30`.
fn without_saves(body: &str) -> Option<Vec<String>> {
    let mut part = lines(&format!("{PART}{body}\n}}"));
    let saved =
        |_: &str, register: &str, at: i64| matches!((register, at), ("rbx", 0x48) | ("rdi", 0x30));
    let changed = leave_out_saves(&mut part, &saved);
    changed.then(|| part[1..].to_vec())
}

#[test]
fn a_save_the_unwind_data_names_is_left_out() {
    let body = "    *(uint64_t*)(rsp + 0x48) = rbx;\n\
        \x20   stack_30 = rdi;\n\
        \x20   g(rsp + 0x38);\n\
        \x20   *(uint64_t*)(rsp + 0x50) = rsi;";
    let text = without_saves(body).unwrap();
    assert!(
        text[0].starts_with("// assumes: saves of rbx, rdi not shown, as the unwind data"),
        "{text:?}"
    );
    assert_eq!(
        text[2..4],
        ["    g(rsp + 0x38);", "    *(uint64_t*)(rsp + 0x50) = rsi;"]
    );
}

#[test]
fn a_save_stays_where_other_code_names_the_slot() {
    let save = "    *(uint64_t*)(rsp + 0x48) = rbx;";
    assert!(without_saves(save).is_some());
    for more in [
        "v1 = *(uint64_t*)(rsp + 0x48);",
        "v1 = *(uint8_t*)(rsp + 0x4f);",
        "v1 = *(uint128_t*)(rsp + 0x40);",
        "v1 = *(struct T*)(rsp + 0x20);",
        "g(rsp + 0x48);",
        "g(rsp + 0x4c);",
        "v1 = *(uint64_t*)(rsp + v2 * 8 + 0x48);",
        "v1 = *(uint64_t*)(rsp + 0x60 + v2 * 8 - 0x18);",
        "v1 = stack_48;",
        "__opaque(\"fxsave\", memory);",
    ] {
        assert_eq!(
            without_saves(&format!("{save}\n    {more}")),
            None,
            "{more}"
        );
    }
    // Not the save of another register.
    assert_eq!(without_saves("    *(uint64_t*)(rsp + 0x48) = rsi;"), None);
}

/// `home_18` is a pointer and `local_28` a structure in `f`; the part's own
/// accesses do not say so.
#[test]
fn without_the_variables_only_place_and_accesses_count() {
    let slots = OwnerSlots::read(&lines(OWNER), &facts(-0x40)).unwrap();
    let mut part = lines(&format!(
        "{PART}    *(float*)(rsp + 0x18) = 1.0f;\n\
         \x20   v1 = *(uint64_t*)(rsp + 0x58);\n}}"
    ));
    assert!(
        slots
            .without_variables()
            .name_in(&mut part, 0x40, &facts(0), "f")
    );
    assert_eq!(
        part[2..].join("\n"),
        format!(
            "    float &local_28 = *(float *)(rsp + 0x18); /*~ {NOTE} f is entered with */\n\
             \x20   uint64_t &home_18 = *(uint64_t *)(rsp + 0x58);\n\
             \x20   local_28 = 1.0f;\n\
             \x20   v1 = home_18;\n}}"
        )
    );
}

/// What a part of `f` with the line `body` and the structures `own` in its
/// text has before the line that declares it.
fn structures_at(owner: &str, own: &str, body: &str) -> (Vec<String>, String) {
    let slots = OwnerSlots::read(&lines(owner), &facts(-0x40)).unwrap();
    let (head, declared) = PART.split_once('\n').unwrap();
    let mut part = lines(&format!("{head}\n{own}{declared}    {body}\n}}"));
    slots.name_in(&mut part, 0x40, &facts(0), "f");
    let at = (part.iter().position(|line| line.starts_with("void "))).unwrap();
    (
        part[1..at].to_vec(),
        part[at + 1..part.len() - 1].join("\n"),
    )
}

const OBJ: &str = "struct obj_28 {\n\
    \x20   float f_0;\n\
    \x20   uint32_t f_4;\n\
    } __attribute__((packed));\n";

/// A `struct obj_28` that a part's text names is defined in it, once and as in
/// the function's text.
#[test]
fn a_part_defines_the_structures_it_names() {
    let (read, other) = (
        "v1 = *(float*)(rsp + 0x18);",
        "g(*(uint32_t*)(rsp + 0x50));",
    );
    let (defined, text) = structures_at(OWNER, "", read);
    assert_eq!(defined, lines(OBJ));
    assert!(text.ends_with("    v1 = local_28.f_0;"), "{text}");
    // It has the same one already, or names none.
    assert_eq!(structures_at(OWNER, OBJ, read), (lines(OBJ), text));
    assert_eq!(structures_at(OWNER, "", other).0, [""; 0]);

    // A structure a pointer is to, and the one that one needs.
    let inner = "struct s_1 {\n    uint64_t field_0;\n};\n";
    let outer = "struct s_2 {\n    struct s_1 *field_0;\n};\n";
    let pointer = OWNER.replace("uint64_t *home_18", "struct s_2 *home_18");
    let pointer = pointer.replace(", home_20;", ";");
    let pointer = format!("{inner}{outer}struct s_3 {{\n    float field_0;\n}};\n{pointer}");
    let (defined, text) = structures_at(&pointer, "", "v1 = *(uint64_t*)(rsp + 0x58);");
    assert!(text.contains("struct s_2 *&home_18 = "), "{text}");
    assert_eq!(defined, lines(&format!("{inner}{outer}")));
}

/// Where the part's text cannot have the definition, the bytes of the object
/// keep their address.
#[test]
fn an_object_with_another_definition_in_the_part_keeps_its_address() {
    let read = "v1 = *(float*)(rsp + 0x18) + *(float*)(rsp + 0x18);";
    // The part has another structure of that name.
    let own = OBJ.replace("float", "uint32_t");
    let (defined, text) = structures_at(OWNER, &own, read);
    assert_eq!((defined, text), (lines(&own), format!("    {read}")));
}

/// A loaded type is in no text, the function's neither: only its name is. A
/// part that reads a member no structure of its text has needs such a type
/// anyway; in another one a name of the object stands only for its address,
/// for which C++ needs no definition.
#[test]
fn a_part_that_needs_no_loaded_type_gets_none() {
    let read = "v1 = *(float*)(rsp + 0x18) + *(float*)(rsp + 0x18);";
    let scalar = |path: &str| Scalar {
        path: path.to_owned(),
        spelled: "float".to_owned(),
        declared: None,
        bytes: 4,
        enumeration: false,
        qualified: false,
        constants: Default::default(),
    };
    let point = ObjectType {
        spelled: "struct Point".to_owned(),
        bytes: 8,
        scalars: [(0, scalar("x")), (4, scalar("y"))].into(),
        shared: Vec::new(),
        parts: Vec::new(),
        settled: true,
        variable: Some(("at".to_owned(), "struct Point at".to_owned())),
        sole: false,
        bounded: false,
        counted: false,
        fixed: false,
    };
    let mut stack = facts(-0x40);
    stack.typed.insert(-0x28, point);
    let owner = "void f() {\n    struct Point at;\n    g(&at);\n}";
    let part = |body: &str| named_at(owner, &stack, body, 0x40);
    let other = "    v2 = v3->m_count;\n";
    let (declared, text) = part(&format!("{other}    {read}")).unwrap();
    assert!(declared.starts_with("    struct Point &at = *(struct Point *)(rsp + 0x18);"));
    assert_eq!(text, format!("{other}    v1 = at.x + at.x;"));
    // No other type is needed: by a number, a string, or a member that is
    // defined in the text.
    for own in ["    v2 = 1.5f;\n", "    g(\"a.b->c\");\n", ""] {
        assert_eq!(part(&format!("{own}    {read}")), None);
    }
    let (_, text) = structures_at(owner, OBJ, "v2 = v3->f_4 + *(float*)(rsp + 0x18);");
    assert_eq!(text, "    v2 = v3->f_4 + *(float*)(rsp + 0x18);");
    let (_, text) = part("    g(rsp + 0x18);").unwrap();
    assert_eq!(text, "    g(&at);");
    assert_eq!(part(&format!("    g(rsp + 0x18);\n    {read}")), None);
}

/// The note is a sentence about names: it stands where names tell a distance
/// and not of those the debug information gives.
#[test]
fn the_note_is_said_of_names_that_tell_a_distance() {
    let object = |spelled: &str, bytes, name: &str| ObjectType {
        spelled: spelled.to_owned(),
        bytes,
        scalars: Default::default(),
        shared: Vec::new(),
        parts: Vec::new(),
        settled: true,
        variable: Some((name.to_owned(), format!("{spelled} {name}"))),
        sole: false,
        bounded: false,
        counted: false,
        fixed: false,
    };
    let mut stack = facts(-0x40);
    stack.typed.insert(-0x38, object("struct Point", 8, "low"));
    stack.typed.insert(-0x28, object("struct Point", 8, "high"));
    let owner = "void f() {\n    struct Point low;\n    struct Point high;\n    g(&low, &high);\n}";
    let declared = |body: &str| named_at(owner, &stack, body, 0x40).unwrap().0;
    let points = "    struct Point &low = *(struct Point *)(rsp + 8), &high = *(struct Point *)(rsp + 0x18);";
    let both = "    g(rsp + 8, rsp + 0x18);";
    assert_eq!(declared(both), points);
    assert_eq!(
        declared(&format!("{both}\n    *(uint32_t*)(rsp + 0x30) = 1;")),
        format!(
            "{points}\n    uint32_t &local_10 = *(uint32_t *)(rsp + 0x30); /*~ {NOTE} f is entered with */"
        )
    );

    // Names of both kinds on the one line.
    stack.typed.insert(-0x28, object("uint64_t", 8, "high"));
    let owner = owner.replace("struct Point high", "uint64_t high");
    let body = "    g(rsp + 0x18);\n    *(uint64_t*)(rsp + 0x30) = 1;";
    assert_eq!(
        named_at(&owner, &stack, body, 0x40).unwrap().0,
        format!(
            "    uint64_t &high = *(uint64_t *)(rsp + 0x18), &local_10 = *(uint64_t *)(rsp + 0x30); /*~ {NOTE} f is entered with: local_10 */"
        )
    );
}
