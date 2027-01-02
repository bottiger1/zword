//! The object of a call through its table, in the readable view without
//! types: on `tests/fixtures/received_object`, whose source has the
//! parameters (see its README).

use std::path::Path;
use std::process::Command;

#[path = "common/native_fixtures.rs"]
mod fixtures;

/// The arguments of the call through a table in the text of `function`.
fn arguments(image: &str, function: &str) -> String {
    let scratch = fixtures::Scratch::new(&format!("received-object-{image}-{function}"));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/received_object");
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .env("ZWORD_SYMBOL_PATH", "")
        .args(["decompile", source.join(image).to_str().unwrap(), function])
        .args(["--text", "--no-pdb", "--readable", "--store"])
        .arg(scratch.0.join("store"))
        .output()
        .expect("running zword");
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{function}: {text}");
    let line = (text.lines())
        .find(|line| line.starts_with("    return ((**("))
        .unwrap_or_else(|| panic!("no call: {text}"));
    let arguments = line.rsplit_once("))(").expect("a call").1;
    let end = arguments.find("));").expect("its end");
    arguments[..end].to_owned()
}

/// `start` looks the same as `count`, and passes nothing: the object is only
/// possible, and more may follow.
#[test]
fn the_received_object_of_a_call_is_a_possible_argument() {
    for (image, first) in [("object.dll", "rcx"), ("object.so", "rdi")] {
        for function in ["count", "start"] {
            assert_eq!(
                arguments(image, function),
                format!("/*?*/ {first}, ?"),
                "{image} {function}"
            );
        }
        assert_eq!(arguments(image, "fit_one"), format!("{first}, 1, ?"));
    }
    // System V: the number says nothing of the integers before it.
    for function in ["twist", "start_at"] {
        assert_eq!(
            arguments("object.so", function),
            "/*?*/ rdi, ?, /*double*/ 2.5"
        );
    }
}

/// Microsoft x64: a number in XMM0 is the first argument, in XMM1 the second.
#[test]
fn a_number_in_the_first_place_leaves_none_for_the_object() {
    assert_eq!(arguments("object.dll", "start_at"), "/*double*/ 2.5, ?");
    assert_eq!(arguments("object.dll", "twist"), "rcx, /*double*/ 2.5, ?");
}

#[test]
fn a_register_that_is_not_the_object_is_not_shown() {
    for image in ["object.dll", "object.so"] {
        for function in ["start_second", "start_kept"] {
            assert_eq!(arguments(image, function), "?", "{image} {function}");
        }
    }
}
