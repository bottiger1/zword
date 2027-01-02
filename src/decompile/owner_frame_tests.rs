//! The names of a function's frame in the text of its parts.

use super::owner_frame::OwnerFrame;
use super::stack_floor::StackFacts;
use super::stack_types::{ObjectType, Scalar};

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

/// `f` has 0x40 bytes below the stack pointer it is entered with, and its
/// structure starts 8 below those, as the frame is aligned.
const OWNER: &str = "struct obj_28 {\n\
    \x20   float f_0;\n\
    \x20   uint32_t f_4;\n\
    \x20   uint8_t pad_8[4];\n\
    \x20   uint32_t f_c;\n\
    } __attribute__((packed));\n\
    struct frame_f {\n\
    \x20   uint8_t pad_0[0x10];\n\
    \x20   uint64_t slot_38;\n\
    \x20   struct s_10_1 *slot_30;\n\
    \x20   struct obj_28 obj_28;\n\
    \x20   uint8_t obj_18[8];\n\
    \x20   uint32_t slot_10[2];\n\
    \x20   uint8_t pad_40[8];\n\
    } __attribute__((packed));\n\
    // guesses: 1 marked /*~*/ (stack frame 1)\n\
    void f(uint64_t rcx) {\n\
    \x20   struct frame_f frame __attribute__((aligned(16))) /*~*/; /*~ 0x48 bytes from rsp - 0x48 */\n\
    \x20   g(&frame.obj_28);\n\
    }";

const PART: &str = "// part of f: chained unwind record (observed)\n\
    void sub_1040(uint64_t rcx) {\n";

/// The body of a part with `body`, entered 0x40 bytes below.
fn named(body: &str) -> Option<String> {
    named_in(OWNER, &facts(-0x40), body, 0x40)
}

fn named_in(owner: &str, stack: &StackFacts, body: &str, depth: i64) -> Option<String> {
    let frame = OwnerFrame::read(&lines(owner), stack)?;
    let mut part = lines(&format!("{PART}{body}\n}}"));
    let before = part.clone();
    let Some(at) = frame.name_in(&mut part, depth, &facts(0), "f", &|_, _| true) else {
        assert_eq!(part, before);
        return None;
    };
    assert_eq!(at, 2);
    assert_eq!(
        part[2],
        "    struct frame_f &frame = *(struct frame_f *)(rsp - 8); /*~ the frame of f, whose text has the structure */"
    );
    Some(part[3..part.len() - 1].join("\n"))
}

/// `rsp + N` in the part is `0x40 - N` below the entry of `f`.
#[test]
fn a_part_names_the_bytes_of_its_owners_frame_as_the_owner_does() {
    for (written, shown) in [
        ("*(uint64_t*)(rsp + 8) = rcx;", "frame.slot_38 = rcx;"),
        ("*(float*)(rsp + 0x18) = 1.0f;", "frame.obj_28.f_0 = 1.0f;"),
        ("v1 = *(uint32_t*)(rsp + 0x24);", "v1 = frame.obj_28.f_c;"),
        ("g(rsp + 0x18);", "g(&frame.obj_28);"),
        ("v1 = rsp + 0x18;", "v1 = (uint64_t)&frame.obj_28;"),
        ("g(rsp + 0x28);", "g(&frame.obj_18);"),
        (
            "v1 = *(uint32_t*)(rsp + v2 * 4 + 0x30) * v3 + 1;",
            "v1 = *(uint32_t*)((uint64_t)&frame.slot_10 + v2 * 4) * v3 + 1;",
        ),
        (
            "v1 = *(uint32_t*)(rsp + 0x38 + v2 * 4 - 8);",
            "v1 = *(uint32_t*)((uint64_t)&frame.slot_10 + v2 * 4);",
        ),
        ("g(rsp + 0x30);", "g(frame.slot_10);"),
        (
            "v1 = rsp + 0x30 + rcx * 4;",
            "v1 = (uint64_t)&frame.slot_10 + rcx * 4;",
        ),
        // Other types, and bytes inside a member, keep their width.
        (
            "v1 = *(uint32_t*)(rsp + 0x18);",
            "v1 = *(uint32_t*)&frame.obj_28.f_0;",
        ),
        (
            "*(uint8_t*)(rsp + 0x25) = 1;",
            "*(uint8_t*)((uint8_t*)&frame.obj_28 + 0xd) = 1;",
        ),
        (
            "*(uint16_t*)(rsp + 0x2a) = 1;",
            "*(uint16_t*)((uint8_t*)&frame.obj_18 + 2) = 1;",
        ),
        ("v1 = *(uint32_t*)(rsp + 0x34);", "v1 = frame.slot_10[1];"),
        (
            "v1 = *(float*)(rsp + 0x18 + rcx * 4);",
            "v1 = *(float*)((uint64_t)&frame.obj_28 + rcx * 4);",
        ),
    ] {
        let text = named(&format!("    {written}"));
        assert_eq!(text.as_deref(), Some(&*format!("    {shown}")), "{written}");
    }
}

/// Bytes the owner's text has no name for stay as they are, beside others
/// that get one.
#[test]
fn what_the_owner_does_not_name_keeps_its_address() {
    for kept in [
        // Padding, the saved registers' bytes, the return address, above it.
        "*(uint32_t*)rsp = 1;",
        "*(uint32_t*)(rsp + 4) = 1;",
        "*(uint64_t*)(rsp + 0x38) = 1;",
        "*(uint64_t*)(rsp + 0x40) = 1;",
        "*(uint64_t*)(rsp + 0x50) = 1;",
        // Below the part, and an access that ends above the frame.
        "*(uint64_t*)(rsp - 0x10) = 1;",
        "*(uint128_t*)(rsp + 0x34) = 1;",
        // No member starts at `rsp + 0x10 + 4`.
        "v1 = *(uint32_t*)(rsp + 0x18 + rcx * 4 - 4);",
    ] {
        assert_eq!(named(&format!("    {kept}")), None, "{kept}");
        let both = format!("    {kept}\n    *(uint64_t*)(rsp + 8) = rcx;");
        let text = named(&both).unwrap();
        assert_eq!(text, format!("    {kept}\n    frame.slot_38 = rcx;"));
    }
}

#[test]
fn a_part_whose_place_in_the_frame_is_not_sure_keeps_its_addresses() {
    let use_it = "    *(uint64_t*)(rsp + 8) = rcx;";
    assert!(named(use_it).is_some());
    // The function's own code sets no such stack pointer.
    assert_eq!(named_in(OWNER, &facts(-0x40), use_it, 0x38), None);
    for more in ["rsp = rcx;", "rsp += 8;", "frame = 1;", "v1 = &rsp;"] {
        assert_eq!(named(&format!("{use_it}\n    {more}")), None, "{more}");
    }
    // A computed allocation, and another system.
    let moved = StackFacts {
        variable: [-0x40].into(),
        ..facts(-0x40)
    };
    assert_eq!(named_in(OWNER, &moved, use_it, 0x40), None);
    let unix = StackFacts {
        microsoft: false,
        ..facts(-0x40)
    };
    assert_eq!(named_in(OWNER, &unix, use_it, 0x40), None);
    // Members of an unknown size, and ones that do not fill the frame.
    for (member, other) in [
        ("uint64_t slot_38;", "struct Point slot_38;"),
        ("uint64_t slot_38;", "uint32_t slot_38;"),
        ("uint32_t slot_10[2];", "uint32_t slot_10 : 3;"),
        ("uint32_t slot_10[2];", "uint32_t slot_10[1][2];"),
        ("struct frame_f {", "struct frame_g {"),
    ] {
        let owner = OWNER.replace(member, other);
        assert_ne!(owner, OWNER);
        assert_eq!(
            named_in(&owner, &facts(-0x40), use_it, 0x40),
            None,
            "{other}"
        );
    }
}

/// A member of a type from the function's facts has that type's size, and the
/// names of its bytes; an array is handed on as the address of its first
/// element.
#[test]
fn a_part_names_the_members_of_a_known_type() {
    let scalar = |path: &str| Scalar {
        path: path.to_owned(),
        spelled: "float".to_owned(),
        declared: None,
        bytes: 4,
        enumeration: false,
        qualified: false,
        constants: Default::default(),
    };
    let object = |spelled: &str, bytes, scalars: &[(i64, Scalar)], name: (&str, &str)| ObjectType {
        spelled: spelled.to_owned(),
        bytes,
        scalars: scalars.iter().cloned().collect(),
        shared: Vec::new(),
        parts: Vec::new(),
        settled: true,
        variable: Some((name.0.to_owned(), name.1.to_owned())),
        sole: false,
        bounded: false,
        counted: false,
        fixed: false,
    };
    let scalars = [(0, scalar("x")), (4, scalar("y"))];
    let mut stack = facts(-0x48);
    let point = object("struct Point", 8, &scalars, ("at", "struct Point at"));
    stack.typed.insert(-0x28, point);
    let text = object("char [16]", 16, &[], ("text", "char text[16]"));
    stack.typed.insert(-0x20, text);
    let owner = "struct frame_f {\n\
        \x20   uint8_t pad_0[0x20];\n\
        \x20   struct Point at;\n\
        \x20   char text[16];\n\
        \x20   uint8_t pad_38[0x10];\n\
        } __attribute__((packed));\n\
        void f(uint64_t rcx) {\n\
        \x20   struct frame_f frame __attribute__((aligned(16))) /*~*/; /*~ 0x48 bytes from rsp - 0x48 */\n\
        \x20   g(&frame.at);\n\
        }";
    let part = |stack: &StackFacts, body: &str| {
        let frame = OwnerFrame::read(&lines(owner), stack)?;
        let mut part = lines(&format!("{PART}    {body}\n}}"));
        let at = frame.name_in(&mut part, 0x48, &facts(0), "f", &|_, _| true)?;
        assert!(part[at].contains(" = *(struct frame_f *)rsp; /*~ "));
        Some(part[at + 1].trim().to_owned())
    };
    for (written, shown) in [
        ("*(float*)(rsp + 0x24) = 1.0f;", "frame.at.y = 1.0f;"),
        ("g(rsp + 0x20);", "g(&frame.at);"),
        ("g(rsp + 0x28);", "g(frame.text);"),
        ("v1 = rsp + 0x28;", "v1 = (uint64_t)&frame.text;"),
        (
            "*(uint8_t*)(rsp + 0x2a) = 0;",
            "*(uint8_t*)((uint8_t*)&frame.text + 2) = 0;",
        ),
    ] {
        let text = part(&stack, written);
        assert_eq!(text.as_deref(), Some(shown), "{written}");
    }
    // Without its size nothing behind the first member has a place.
    stack.typed.remove(&-0x28);
    assert_eq!(part(&stack, "g(rsp + 0x28);"), None);
}
