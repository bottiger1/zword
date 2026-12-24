//! Copies of ranges that overlap and a switch far from its bounds check, on
//! `tests/fixtures/fresh_shapes`. What is expected follows from
//! `shapes.cpp` and the instructions the compilers made of it.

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
