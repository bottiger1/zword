//! Which calls end their path, on `tests/fixtures/call_ends`: each caller
//! there calls one function of `callees.cpp`, then goes on. The source says
//! which of them return; see its README.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

/// The line that calls the callee of `use_<name>` where the value is below
/// zero, and the line after it.
fn call_and_next(text: &str) -> (String, String) {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    // Only the callee takes the caller's parameter as it came.
    let at = lines
        .iter()
        .position(|line| {
            line.contains("sub_") && (line.contains("(rcx)") || line.contains("(rdi)"))
                || line.contains("sub_") && line.contains("(?)")
        })
        .unwrap_or_else(|| panic!("no call of the callee:\n{text}"));
    (
        lines[at].to_owned(),
        lines.get(at + 1).copied().unwrap_or("").to_owned(),
    )
}

/// `fail`, `fail_twice`, `quit` and `fail_runtime` have no path back, seen
/// through one and two calls, an import that ends the process, and the C
/// runtime's own throw and failure functions (`ends_mt.dll` contains them).
#[test]
fn a_call_that_never_returns_ends_its_path() {
    let store = fixtures::Scratch::new("call_ends_never");
    for (image, callees) in [
        (
            "ends_md.dll",
            &["fail", "fail_twice", "quit", "fail_runtime"][..],
        ),
        (
            "ends_mt.dll",
            &["fail", "fail_twice", "quit", "fail_runtime"],
        ),
        (
            "ends_mingw.dll",
            &["fail", "fail_twice", "quit", "fail_runtime"],
        ),
        ("ends.so", &["fail", "fail_twice", "quit", "fail_guarded"]),
    ] {
        for callee in callees {
            let answer = exports::decompile(
                &store.0,
                &format!("call_ends/{image}"),
                &format!("use_{callee}"),
                &[],
            );
            let text = exports::body(&answer);
            let (_, next) = call_and_next(&text);
            assert!(
                next.starts_with("__no_fallthrough()"),
                "{image} {callee}:\n{text}"
            );
        }
    }
}

/// The others return, at least on one path: a throw that is caught in the
/// function or in one it calls or jumps to, an exception a handler may
/// continue, another process ended. The code after the call stays.
#[test]
fn a_call_that_may_return_keeps_the_code_after_it() {
    let store = fixtures::Scratch::new("call_ends_returns");
    let everywhere = [
        "fail_if",
        "caught",
        "caught_forward",
        "caught_call",
        "caught_call_forward",
    ];
    let windows = ["raise_continuable", "raise_other", "kill"];
    for image in ["ends_md.dll", "ends_mt.dll", "ends_mingw.dll", "ends.so"] {
        let more: &[&str] = if image == "ends.so" { &[] } else { &windows };
        for callee in everywhere.iter().chain(more) {
            let answer = exports::decompile(
                &store.0,
                &format!("call_ends/{image}"),
                &format!("use_{callee}"),
                &[],
            );
            let text = exports::body(&answer);
            assert!(
                !text.contains("__no_fallthrough()") && !text.contains("__trap"),
                "{image} {callee}:\n{text}"
            );
            assert!(text.contains("report("), "{image} {callee}:\n{text}");
        }
    }
}
