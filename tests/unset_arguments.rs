//! Arguments a callee only hands on, in the readable view without types: on
//! `tests/fixtures/unset_arguments`, whose sources have the parameters (see
//! its README).

use std::path::Path;
use std::process::Command;

#[path = "common/native_fixtures.rs"]
mod fixtures;

/// The line of the text of `function` that calls `callee`.
fn call(image: &str, function: &str, callee: &str) -> String {
    let scratch = fixtures::Scratch::new(&format!("unset-arguments-{image}-{function}"));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/unset_arguments");
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .env("ZWORD_SYMBOL_PATH", "")
        .args(["decompile", source.join(image).to_str().unwrap(), function])
        .args(["--text", "--no-pdb", "--readable", "--store"])
        .arg(scratch.0.join("store"))
        .output()
        .expect("running zword");
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{function}: {text}");
    let name = format!("{callee}(");
    let line = (text.lines())
        .find(|line| line.starts_with(' ') && line.contains(&name))
        .unwrap_or_else(|| panic!("no call of {callee}: {text}"));
    line[line.find(&name).unwrap()..].to_owned()
}

const WINDOWS: [&str; 2] = ["unset_o1.dll", "unset_o2.dll"];

#[test]
fn a_register_another_caller_leaves_unset_is_no_argument() {
    for image in WINDOWS {
        let line = call(image, "pass_one", "grab");
        assert!(line.starts_with("grab(rcx * 2)"), "{image}: {line}");
        let line = call(image, "poke_twice", "poke");
        assert!(line.starts_with("poke()"), "{image}: {line}");
    }
    let line = call("declared.so", "pass_grab", "grab");
    assert!(line.starts_with("grab(rdi * 2)"), "{line}");
}

/// A register with a value left over from other code may be shown, as one
/// that is only possible; where it is not marked, the list stays open.
#[test]
fn a_call_that_shows_a_register_left_unset_elsewhere_stays_open() {
    for image in WINDOWS {
        let line = call(image, "pass_left", "seize");
        assert!(
            line.starts_with("seize(rcx * 2, /*?*/ rdx, /*?*/ ")
                || line.starts_with("seize(rcx * 2)")
                || line.contains(", ?)"),
            "{image}: {line}"
        );
    }
}

/// Each of these takes an argument the line does not have, or may.
#[test]
fn what_no_caller_leaves_unset_stays_unknown() {
    for image in WINDOWS {
        for (function, callee) in [
            // No caller of `lone` has a call before it.
            ("pass_lone", "lone"),
            // The number is in XMM0, which the call before returned.
            ("pass_number", "emit"),
            ("emit_measured", "emit"),
            // The number of `tell_twice`, which leaves the integer
            // registers unset.
            ("tell_measured", "tell"),
            ("pass_tell", "tell"),
            ("pass_tell_at", "tell_at"),
            // The call before it does not return.
            ("pass_leave", "leave"),
            // One of two functions the code stands for takes the number.
            ("pass_merged", "merged"),
            // `kind`, as this function received it.
            ("pass_two", "grab_as"),
            // `kind`, behind a class without members.
            ("pass_tag", "tag_on"),
        ] {
            let line = call(image, function, callee);
            assert!(
                line.contains("(?)") || line.contains(", ?)"),
                "{image}: {line}"
            );
        }
    }
    // The third argument is what the function received in RDX.
    let line = call("unset.so", "pass_third", "third");
    assert!(line.contains("(?)") || line.contains("rdx"), "{line}");
    let line = call("unset.so", "pass_both", "both");
    assert!(line.contains(", ?)") || line.contains("rsi"), "{line}");
    for function in ["tell_measured", "pass_tell"] {
        let line = call("unset.so", function, "tell");
        assert!(
            line.contains("(?)") || line.contains(", ?)") || line.contains("xmm0"),
            "{function}: {line}"
        );
    }
}

/// A call of each of these callees leaves the register as another one before
/// it did, and that is no proof that it passes less.
#[test]
fn a_call_before_that_may_keep_or_return_the_register_is_no_proof() {
    for (image, function, callee) in [
        ("merged.dll", "pass_drop", "halt"),
        ("results.so", "ask_tell", "tell"),
        ("results.so", "pass_tell", "tell"),
        ("descriptor.so", "count_give", "give"),
        ("descriptor.so", "pass_give", "give"),
        ("labels.so", "pass_give", "give"),
        // What the first `grab` of `twice` returns may have a number in XMM0.
        ("unset.so", "pass_one", "grab"),
    ] {
        let line = call(image, function, callee);
        assert!(
            line.contains("(?)") || line.contains(", ?)"),
            "{image}, {function}: {line}"
        );
    }
}
