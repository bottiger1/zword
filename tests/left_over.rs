//! Functions that return nothing, whose exits leave a callee's result in RAX
//! (`tests/fixtures/left_over`): the readable view guesses `void`, marked,
//! and keeps its hands off value functions of nearly the same code.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

fn shown(function: &str) -> String {
    let store = fixtures::Scratch::new(&format!("left_over_{function}"));
    exports::body(&exports::decompile(
        &store.0,
        "left_over/exits.dll",
        function,
        &["--readable"],
    ))
}

/// The null pointer or the false byte a callee returned is no result beside
/// what the last call left.
#[test]
fn a_tested_result_and_the_last_calls_are_no_result() {
    for function in ["drain_if_ready", "drain_twice"] {
        let text = shown(function);
        assert!(text.contains(&format!("void /*~*/ {function}(")), "{text}");
        assert!(!text.contains("return /*?*/"), "{text}");
        assert!(!text.contains("return drain("), "{text}");
    }
}

/// `return found ? drain(found) : 0;` leaves the null pointer as the zero,
/// and `return drain(q);` alone is the code of `drain(q); return;`.
#[test]
fn a_result_handed_on_is_not_dropped() {
    for function in ["drained", "drain_last"] {
        let text = shown(function);
        assert!(!text.contains("void /*~*/"), "{text}");
        assert!(text.contains("return drain("), "{text}");
    }
}
