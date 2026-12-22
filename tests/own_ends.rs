//! Functions named like ones that never return, on `tests/fixtures/own_ends`:
//! a library of the program's own defines them, or the program itself, and
//! its source says that they return.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

fn text(store: &std::path::Path, image: &str, callee: &str) -> String {
    let image = format!("own_ends/{image}");
    exports::body(&exports::decompile(
        store,
        &image,
        &format!("use_{callee}"),
        &[],
    ))
}

/// Each function ends in a jump to an import that returns.
#[test]
fn a_name_alone_does_not_end_a_path() {
    let store = fixtures::Scratch::new("own_ends");
    for callee in ["stop_job", "log_err", "leave"] {
        let text = text(&store.0, "calls.dll", callee);
        assert!(
            !text.contains("__no_fallthrough()") && text.contains("return"),
            "calls.dll {callee}:\n{text}"
        );
    }
}

/// `stop` ends in the C library's own `abort`.
#[test]
fn the_c_library_s_function_does() {
    let store = fixtures::Scratch::new("own_ends_abort");
    let text = text(&store.0, "calls.dll", "stop");
    assert!(text.contains("__no_fallthrough()"), "{text}");
}
