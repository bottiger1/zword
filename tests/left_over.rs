//! Functions that end in a call, on `tests/fixtures/left_over`: the readable
//! view guesses `void`, marked, on evidence, and keeps its hands off value
//! functions of nearly the same code. The source beside the image says which
//! is which.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

fn shown(function: &str) -> String {
    shown_of("exits", function)
}

fn shown_of(image: &str, function: &str) -> String {
    let store = fixtures::Scratch::new(&format!("left_over_{function}"));
    exports::body(&exports::decompile(
        &store.0,
        &format!("left_over/{image}.dll"),
        function,
        &["--readable"],
    ))
}

fn is_void(text: &str, function: &str) -> bool {
    text.contains(&format!("void /*~*/ {function}("))
}

/// Another exit leaves a value made for other work, or no call reads what
/// the function and the one it jumps to leave.
#[test]
fn a_function_that_ends_in_a_call_and_returns_nothing() {
    for function in [
        "drain_unless_last",
        "drain_one",
        "reset_next",
        "drain_and_note",
    ] {
        let text = shown(function);
        assert!(is_void(&text, function), "{text}");
        assert!(!text.contains("return /*?*/"), "{text}");
    }
}

/// `if (error != 0) return error;` hands the callee's result on, and nothing
/// says of `return drain(q);` alone that it returns nothing.
#[test]
fn a_result_handed_on_is_a_result() {
    for function in ["parse_twice", "parse_negative", "drain_last"] {
        let text = shown(function);
        assert!(!is_void(&text, function), "{text}");
        let last = if function == "drain_last" {
            "drain"
        } else {
            "parse"
        };
        assert!(
            text.lines()
                .any(|line| line.contains("return ") && line.contains(&format!("{last}("))),
            "{text}"
        );
    }
}

/// The code of `drain_or_last` is that of `drain_unless_last`, that of `drained`
/// is `drain_and_note`'s. A caller in the image reads each result, although
/// both are exported.
#[test]
fn a_result_a_caller_reads_is_a_result() {
    for (function, caller) in [("drain_or_last", "uses_last"), ("drained", "uses_drained")] {
        let text = shown(function);
        assert!(!is_void(&text, function), "{text}");
        let text = shown(caller);
        assert!(text.contains(&format!("{function}(")), "{text}");
    }
}

/// `return 0;` where RAX holds the zero the function stored is the code of a
/// function that returns nothing: unknown for both, unless calls exist and
/// ignore the result.
#[test]
fn a_zero_used_elsewhere_may_be_the_result() {
    for function in ["clear", "forget"] {
        let text = shown(function);
        assert!(!is_void(&text, function), "{text}");
        assert!(text.contains("return /*?*/ "), "{text}");
    }
    let text = shown("drop");
    assert!(is_void(&text, "drop"), "{text}");
}

/// The result of the call nothing follows on one way is lost on the way over
/// the next call. A function whose result that is would keep it.
#[test]
fn a_result_the_next_call_overwrites_is_no_result() {
    let text = shown_of("calls", "announce");
    assert!(is_void(&text, "announce"), "{text}");
    assert!(!text.contains("return /*?*/"), "{text}");
}

/// Nearly the same code: a caller reads the result, the function tests what
/// one of two calls gave it, or no call is followed by another.
#[test]
fn a_result_of_one_of_several_calls_is_a_result() {
    for function in ["latest", "check_all", "one_of"] {
        let text = shown_of("calls", function);
        assert!(!is_void(&text, function), "{text}");
        assert!(text.contains("return "), "{text}");
    }
}
