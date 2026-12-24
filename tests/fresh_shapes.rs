//! Copies of ranges that overlap, a switch far from its bounds check, the
//! strings of comparisons and pointer tables, and the type descriptors of a
//! cast, on `tests/fixtures/fresh_shapes`. What is expected follows from
//! `shapes.cpp`, `cast.cpp` and the instructions the compilers made of it.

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

/// `name == "..." || differ(name, "...") == 0`: the address compared is the
/// string's that the call takes. The comparison is of two numbers.
#[test]
fn a_string_compared_by_address_and_passed_prints_as_the_string() {
    let store = fixtures::Scratch::new("fresh_compared");
    for image in BOTH {
        let text = text(&store.0, image, "command");
        assert!(
            text.contains(" == (uint64_t)\"second command\"")
                && text.contains("differ(\"second command\""),
            "{image}:\n{text}"
        );
    }
    let text = text(&store.0, DLL, "command");
    assert!(
        text.contains(" == (uint64_t)\"first command\"")
            && text.contains(", \"first command\"")
            && !text.contains("&g_"),
        "{text}"
    );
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
