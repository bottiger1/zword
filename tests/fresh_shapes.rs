//! Copies of ranges that overlap, a switch far from its bounds check, the
//! strings of comparisons and pointer tables, and the type descriptors of a
//! cast, on `tests/fixtures/fresh_shapes`. What is expected follows from
//! `shapes.cpp`, `cast.cpp`, `sentinel.cpp` and the instructions the compilers
//! made of them.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

const DLL: &str = "fresh_shapes/shapes.dll";
const BOTH: [&str; 2] = ["fresh_shapes/shapes.so", DLL];

fn text(store: &std::path::Path, image: &str, function: &str) -> String {
    exports::body(&exports::decompile(
        store,
        image,
        function,
        &["--no-pdb", "--budget-ms", "600000"],
    ))
}

/// `rep movs` copies element after element. With a destination above the
/// source and inside the range each element read is one it wrote: neither
/// `memcpy` nor `memmove` gives that. One element down, every element is read
/// before it is written: `memmove`.
#[test]
fn a_copy_over_its_own_source_is_not_a_memcpy() {
    let store = fixtures::Scratch::new("fresh_copies");
    for (function, wanted) in [
        ("filled", "__movsq(v1 + 0x10, v1, "),
        ("smeared", "__movsb(rcx + 1, rcx, rdx);"),
        ("lowered", "memmove(rcx, rcx + 8, rdx * 8);"),
    ] {
        let text = text(&store.0, DLL, function);
        assert!(text.contains(wanted), "{function}:\n{text}");
        assert!(!text.contains("memcpy("), "{function}:\n{text}");
    }
}

/// Between the bounds check and the jump stand 40 and more instructions, many
/// of them with a mandatory F3 prefix (`mulss`).
#[test]
fn a_switch_far_from_its_bounds_check_has_its_cases() {
    let store = fixtures::Scratch::new("fresh_switch");
    for image in BOTH {
        let text = text(&store.0, image, "far_switch");
        assert!(!text.contains("__jump_indirect"), "{image}:\n{text}");
        for case in 0..8 {
            assert!(
                text.contains(&format!("case {case}:")),
                "{image} case {case}:\n{text}"
            );
        }
    }
}

/// `name == "..." || differ(name, "...") == 0`: the compilers keep one object
/// for identical literals, and no other of the image has these characters
/// (`a_string_whose_address_is_a_value_prints_as_the_address` has two). The
/// text says that it takes them for one.
#[test]
fn a_string_only_one_object_has_is_compared_as_its_literal() {
    let store = fixtures::Scratch::new("fresh_compared");
    for image in BOTH {
        let text = text(&store.0, image, "command");
        let code = without_comments(&text);
        // In the ELF the first follows a jump table without a NUL between:
        // nothing says that a string starts there, and it stays an address.
        let known = if image == DLL {
            assert!(!code.contains("&g_"), "{image}:\n{text}");
            &["\"first command\"", "\"second command\""][..]
        } else {
            &["\"second command\""]
        };
        for literal in known {
            // Compared, and given to the call.
            assert_eq!(code.matches(*literal).count(), 2, "{image}:\n{text}");
        }
        assert!(
            text.contains("identical string literals are one object"),
            "{image}:\n{text}"
        );
    }
}

/// A text without its block comments.
fn without_comments(text: &str) -> String {
    let mut parts = text.split("/*");
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        out.push_str(part.split_once("*/").map_or("", |(_, rest)| rest));
    }
    out
}

/// Two arrays of the same characters are two objects. Where a function
/// compares, orders or subtracts the address of one, no literal stands for it
/// anywhere: what is compared may be what a call was given, at once
/// (`missing`), a round of a loop later (`rounds`) or a recursion deeper
/// (`levels`).
#[test]
fn a_string_whose_address_is_a_value_prints_as_the_address() {
    let store = fixtures::Scratch::new("fresh_sentinel");
    for image in ["fresh_shapes/sentinel.so", "fresh_shapes/sentinel.dll"] {
        for function in [
            "tells_apart",
            "replaces",
            "chosen",
            "distance",
            "above",
            "stored",
            "missing",
            "rounds",
            "levels",
        ] {
            let text = text(&store.0, image, function);
            assert!(
                !without_comments(&text).contains("\"none\""),
                "{image} {function}:\n{text}"
            );
            assert!(text.contains("\"none\" */"), "{image} {function}:\n{text}");
        }
        // Two objects, two addresses.
        let apart = text(&store.0, image, "tells_apart");
        let objects: std::collections::BTreeSet<&str> = (apart.split("(uint64_t)&").skip(1))
            .filter_map(|rest| rest.split(' ').next())
            .collect();
        assert_eq!(objects.len(), 2, "{image}:\n{apart}");
        // Nothing reads an address: the strings.
        let plain = text(&store.0, image, "plain");
        for literal in ["? \"none\"", ": \"second\"", "\"third\""] {
            assert!(plain.contains(literal), "{image}:\n{plain}");
        }
        // The empty string as a mark, for a prototype that takes a `char *`.
        let marked = text(&store.0, image, "marked");
        assert!(marked.contains(" == (uint64_t)&"), "{image}:\n{marked}");
        assert!(
            !without_comments(&marked).contains('"'),
            "{image}:\n{marked}"
        );
    }
}

/// A table in writable data held its strings when the image was loaded; one in
/// read-only data holds them. The three words end each table: a number
/// follows the first.
#[test]
fn pointers_to_strings_say_what_they_point_to() {
    let store = fixtures::Scratch::new("fresh_pointers");
    for image in BOTH {
        for (function, wanted) in [
            (
                "writable_name",
                ": initially \"alpha text\", \"beta text\", \"gamma text\"\n",
            ),
            (
                "rename",
                ": initially \"alpha text\", \"beta text\", \"gamma text\"\n",
            ),
            // One pointer is read, not a table.
            ("second_name", ": initially \"beta text\"\n"),
        ] {
            let text = text(&store.0, image, function);
            assert!(text.contains(wanted), "{image} {function}:\n{text}");
        }
        let numbers = text(&store.0, image, "numbers");
        assert!(!numbers.contains('"'), "{image}:\n{numbers}");
    }
    let constant = text(&store.0, DLL, "constant_name");
    assert!(
        constant.contains(": points to \"delta text\", \"epsilon text\", \"zeta text\""),
        "{constant}"
    );
}

/// `dynamic_cast<Square *>(shape)` passes the descriptors of both classes:
/// the source class first.
#[test]
fn type_descriptors_of_a_cast_name_their_classes() {
    let store = fixtures::Scratch::new("fresh_cast");
    for image in ["fresh_shapes/cast.dll", "fresh_shapes/cast.so"] {
        let text = text(&store.0, image, "edge_of");
        assert!(
            text.contains(", &typeid(Shape), &typeid(Square), "),
            "{image}:\n{text}"
        );
    }
}
