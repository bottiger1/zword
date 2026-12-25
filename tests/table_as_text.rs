//! The address of a table of functions whose first word reads as text: on
//! `tests/fixtures/table_as_text`, the source beside it.

use std::path::Path;
use std::process::Command;

fn text(function: &str) -> String {
    let image =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/table_as_text/shape.dll");
    let store = std::env::temp_dir().canonicalize().unwrap().join(format!(
        "zword-table-as-text-{}-{function}",
        std::process::id()
    ));
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .env("ZWORD_SYMBOL_PATH", "")
        .args(["decompile", image.to_str().unwrap(), function])
        .args(["--readable", "--text", "--store", store.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    std::fs::remove_dir_all(store).unwrap();
    String::from_utf8(output.stdout).unwrap()
}

/// `new (at) Shape(width)` stores the table's address. A string of the same
/// bytes is another object, and the loader changes the bytes besides.
#[test]
fn a_table_of_functions_is_no_string() {
    let text = text("make");
    assert!(text.contains("= (uint64_t)&g_180004000;"), "{text}");
    assert!(text.contains("= (uint64_t)\"square\";"), "{text}");
    assert!(!text.contains("\"0 \""), "{text}");
}
