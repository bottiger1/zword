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

/// The caller stores `value + 11` after the call.
#[test]
fn a_name_alone_does_not_end_a_path() {
    let store = fixtures::Scratch::new("own_ends");
    for (image, more) in [("calls.dll", None), ("calls.so", Some("leave_quickly"))] {
        let callees = [
            "stop_job",
            "log_err",
            "log_error",
            "leave",
            "terminate",
            "errx",
        ];
        for callee in callees.into_iter().chain(more) {
            let text = text(&store.0, image, callee);
            assert!(
                !text.contains("__no_fallthrough()") && text.contains("return"),
                "{image} {callee}:\n{text}"
            );
        }
    }
}

/// The C library has functions of these names that do not return, and
/// `plug.so` asks for them with its version. The loader still binds the names
/// to a program that defines them, and its own may return: neither the C
/// nor the POSIX standard reserves any of them.
#[test]
fn a_versioned_name_a_program_may_define_does_not_end_a_path() {
    let store = fixtures::Scratch::new("own_ends_plug");
    for callee in [
        "err",
        "errx",
        "verr",
        "verrx",
        "error",
        "error_at_line",
        "warn_err",
    ] {
        let text = text(&store.0, "plug.so", callee);
        assert!(
            !text.contains("__no_fallthrough()")
                && text.contains(" + 0xb;")
                && text.contains(" * 3;"),
            "{callee}:\n{text}"
        );
    }
}

/// The C standard reserves the first three names, POSIX the others, so they are
/// the C library's in every program.
#[test]
fn a_reserved_name_ends_a_path() {
    let store = fixtures::Scratch::new("own_ends_reserved");
    for name in [
        "abort",
        "exit",
        "_Exit",
        "_exit",
        "pthread_exit",
        "siglongjmp",
    ] {
        let answer = exports::decompile(&store.0, "own_ends/plug.so", &format!("stop_{name}"), &[]);
        let text = exports::body(&answer);
        assert!(text.contains("__no_fallthrough()"), "{name}:\n{text}");
    }
}

/// `stop` ends in the C library's own `abort`.
#[test]
fn the_c_library_s_function_does() {
    let store = fixtures::Scratch::new("own_ends_abort");
    for image in ["calls.dll", "calls.so"] {
        let text = text(&store.0, image, "stop");
        assert!(text.contains("__no_fallthrough()"), "{image}:\n{text}");
    }
}
