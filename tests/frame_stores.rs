//! Stores at places of the frame that are not known: on
//! `tests/fixtures/frame_stores`, the source beside it.

use std::path::Path;
use std::process::Command;

#[path = "common/native_fixtures.rs"]
mod fixtures;

/// Whether each function of both images is shown as partial, with its text.
fn partial(test: &str, functions: &[&str]) -> Vec<(String, bool, String)> {
    partial_in(&["stores.dll", "stores.so"], test, functions)
}

fn partial_in(images: &[&str], test: &str, functions: &[&str]) -> Vec<(String, bool, String)> {
    let scratch = fixtures::Scratch::new(&format!("frame-stores-{test}"));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/frame_stores");
    let mut found = Vec::new();
    for image in images {
        for function in functions {
            let output = Command::new(env!("CARGO_BIN_EXE_zword"))
                .env("ZWORD_SYMBOL_PATH", "")
                .arg("decompile")
                .arg(source.join(image))
                .args([function, "--text", "--no-pdb", "--store"])
                .arg(scratch.0.join("store"))
                .output()
                .expect("running zword");
            let text = String::from_utf8(output.stdout).unwrap();
            assert!(output.status.success(), "{image} {function}: {text}");
            let partial = text.contains("may write the return address");
            found.push((format!("{image} {function}"), partial, text));
        }
    }
    found
}

/// Either array, and each place the table has, is an object of the frame.
#[test]
fn a_store_into_an_object_of_the_frame_leaves_the_function_complete() {
    for (function, partial, text) in partial("objects", &["either", "ranked"]) {
        assert!(!partial, "{function}: {text}");
    }
}

/// The pointer is loaded through a parameter; the frame holds an array a call
/// is handed, whose result is the index.
#[test]
fn a_store_through_another_pointer_leaves_the_function_complete() {
    for (function, partial, text) in partial("pointer", &["found", "found_twice"]) {
        assert!(!partial, "{function}: {text}");
        // The stored address of `found` holds no frame address.
        let clause = "stores through an address no frame address is found in";
        if function.ends_with(" found") {
            assert!(text.contains(clause), "{function}: {text}");
        }
    }
}

/// The address of the return address, or of the saves, reaches the store in
/// parts, as a distance, or with an index that takes it back.
#[test]
fn a_store_that_may_reach_the_return_address_leaves_the_function_partial() {
    let functions = [
        "halves",
        "bytes",
        "low_half",
        "one_above",
        "by_value",
        "only_halves",
        "half_index",
        "index_of_frame",
    ];
    for (function, partial, text) in partial("return", &functions) {
        // System V passes the pair in a register and has it below the saves.
        if function == "stores.so by_value" {
            continue;
        }
        assert!(partial, "{function}: {text}");
    }
}

/// The body and a landing pad run in one frame, and each has a text of its own:
/// the address of the saves one of them keeps there is what the other stores
/// through.
#[test]
fn a_store_through_what_another_routine_left_in_the_frame_stays_partial() {
    let functions = ["kept_for_handler", "kept_by_handler", "halves_for_handler"];
    for (function, partial, text) in partial_in(&["handler.so"], "handler", &functions) {
        assert!(partial, "{function}: {text}");
    }
}
