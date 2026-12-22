//! Calls of functions that make no call and only loop, on
//! `tests/fixtures/caught_faults`: a handler that catches the fault of the
//! loop lets the function return.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

const IMAGES: [&str; 2] = ["caught_faults/faults.dll", "caught_faults/faults.so"];

#[test]
fn a_loop_whose_fault_is_caught_returns() {
    let store = fixtures::Scratch::new("caught_faults");
    for image in IMAGES {
        for function in ["use_fill", "use_fill_forward"] {
            let text = exports::body(&exports::decompile(&store.0, image, function, &[]));
            assert!(
                !text.contains("__no_fallthrough()") && text.contains("report("),
                "{image} {function}:\n{text}"
            );
        }
    }
}

#[test]
fn a_loop_nothing_catches_in_does_not() {
    let store = fixtures::Scratch::new("caught_faults_spin");
    for image in IMAGES {
        let text = exports::body(&exports::decompile(&store.0, image, "use_spin", &[]));
        let after = text.split("__no_fallthrough()").nth(1);
        // One path ends in the call, the other goes on to `report`.
        assert!(
            after.is_some_and(|after| !after.contains("__no_fallthrough()"))
                && text.contains("report("),
            "{image}:\n{text}"
        );
    }
}
