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
/// is handed, whose result is the index. The unwind rows of the images name no
/// handler.
#[test]
fn a_store_through_another_pointer_leaves_the_function_complete() {
    let images = ["stores.dll", "stores.so", "handler.so"];
    for (function, partial, text) in partial_in(&images, "pointer", &["found"]) {
        assert!(!partial, "{function}: {text}");
        // The stored address holds no frame address.
        let clause = "stores through an address no frame address is found in";
        assert!(text.contains(clause), "{function}: {text}");
    }
    for (function, partial, text) in partial("pointers", &["found_twice"]) {
        assert!(!partial, "{function}: {text}");
    }
}

/// `unindexed.so` has no index of its unwind rows, like a static image: nothing
/// shows that no handler runs in the frame. One does in `kept_by_handler`.
#[test]
fn a_store_through_another_pointer_without_an_index_stays_partial() {
    let functions = ["found", "kept_by_handler"];
    for (function, partial, text) in partial_in(&["unindexed.so"], "no-index", &functions) {
        assert!(partial, "{function}: {text}");
    }
}

/// `stores.dll` with an empty exception directory, and with one that ends before
/// the row of `found`: no row says that the function has no handler.
#[test]
fn a_store_through_another_pointer_without_its_unwind_row_stays_partial() {
    let scratch = fixtures::Scratch::new("frame-stores-no-row");
    let image =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/frame_stores/stores.dll");
    let bytes = std::fs::read(image).unwrap();
    let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    // The size in the PE32+ header's fourth data directory.
    let size = word(0x3c) as usize + 24 + 112 + 3 * 8 + 4;
    assert!(word(size) > 0 && word(size) % 12 == 0);
    for rows in [0, 1] {
        let damaged = scratch.0.join(format!("rows-{rows}.dll"));
        let mut bytes = bytes.clone();
        bytes[size..size + 4].copy_from_slice(&(rows * 12_u32).to_le_bytes());
        std::fs::write(&damaged, bytes).unwrap();
        let test = format!("rows-{rows}");
        for (function, _, text) in partial_in(&[damaged.to_str().unwrap()], &test, &["found"]) {
            // The first gap is that of the handler that may be there.
            assert!(text.contains("// partial: "), "{function}: {text}");
            assert!(!text.contains("no frame address is found in"), "{text}");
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
