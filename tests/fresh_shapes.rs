//! A switch far from its bounds check, on
//! `tests/fixtures/fresh_shapes`. What is expected follows from
//! `shapes.cpp` and the instructions the compilers made of it.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

const BOTH: [&str; 2] = ["fresh_shapes/shapes.so", "fresh_shapes/shapes.dll"];

fn text(store: &std::path::Path, image: &str, function: &str) -> String {
    exports::body(&exports::decompile(
        store,
        image,
        function,
        &["--no-pdb", "--budget-ms", "600000"],
    ))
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
