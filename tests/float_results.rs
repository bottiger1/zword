//! Results and arguments in XMM registers, on the MSVC build of
//! `tests/fixtures/float_results`: the expected text follows from the source
//! and from what cl.exe leaves in the registers.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

const IMAGE: &str = "float_results/msvc_o2.dll";

fn text(store: &std::path::Path, function: &str) -> String {
    exports::body(&exports::decompile(store, IMAGE, function, &[]))
}

/// One path hands back the first parameter, one what a callee returned, one a
/// constant and one what the function computed: all of it is shown.
#[test]
fn a_result_only_some_paths_compute_is_returned() {
    let store = fixtures::Scratch::new("float_results_join");
    let text = text(&store.0, "join_paths");
    assert!(text.contains(" double join_paths("), "{text}");
    assert!(!text.contains("is not rendered"), "{text}");
    assert!(!text.contains("return;"), "{text}");
    assert!(text.contains("v1 = xmm0;"), "{text}");
    assert!(text.contains("xmm0 / "), "{text}");
    // Four rounds of `q * table_a[i] + 0.25`.
    assert_eq!(text.matches("+ 0.25").count(), 3, "{text}");
    assert_eq!(
        text.matches("0.25 /* 0x180002160 */ +").count(),
        1,
        "{text}"
    );
    for entry in ["g_180003000", "g_180003008", "g_180003010", "g_180003018"] {
        assert!(text.contains(&format!("* {entry}")), "{entry}\n{text}");
    }
}

/// A comparison reads the field the function also returns.
#[test]
fn a_loaded_number_that_is_compared_is_returned() {
    let store = fixtures::Scratch::new("float_results_weight");
    let text = text(&store.0, "item_weight");
    assert!(text.contains("float item_weight("), "{text}");
    assert_eq!(text.matches("return v1;").count(), 3, "{text}");
}

/// What a store or a comparison left in XMM0 is no result.
#[test]
fn a_number_made_for_a_store_is_no_result() {
    let store = fixtures::Scratch::new("float_results_none");
    let count = text(&store.0, "count_and_store");
    assert!(count.contains("uint64_t count_and_store("), "{count}");
    assert!(count.contains(") + 3;"), "{count}");
    let only = text(&store.0, "only_store");
    assert!(only.contains("void only_store("), "{only}");
    assert!(!only.contains("return"), "{only}");
}

/// A callee that keeps XMM0 leaves its argument there: no result.
#[test]
fn a_number_handed_to_a_callee_is_no_result() {
    let store = fixtures::Scratch::new("float_results_handed");
    for function in ["hand_over", "hand_over_last"] {
        let text = text(&store.0, function);
        assert!(text.contains(&format!("void {function}(")), "{text}");
        assert!(!text.contains("    return "), "{text}");
        assert!(
            text.contains("any code that only computes it is left out"),
            "{text}"
        );
    }
}
