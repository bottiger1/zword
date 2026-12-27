//! Strings behind numbers: on `tests/fixtures/text_after_number`, the source
//! beside it.

use std::path::Path;
use std::process::Command;

fn text(function: &str) -> String {
    let image =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/text_after_number/text.dll");
    let store = std::env::temp_dir().canonicalize().unwrap().join(format!(
        "zword-text-after-number-{}-{function}",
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

/// The byte in front of the string is the last one of `1.0f`.
#[test]
fn a_string_right_behind_a_number_is_a_string() {
    let text = text("label");
    assert!(
        text.contains("return (uint64_t)\"settings of a window\";"),
        "{text}"
    );
}

/// Two numbers of a table, `0x64636261` and `0x67`, behind another one.
#[test]
fn numbers_that_read_as_a_few_characters_are_no_string() {
    let text = text("words");
    assert!(text.contains("return (uint64_t)&g_180002004;"), "{text}");
    assert!(!text.contains("abcdg"), "{text}");
}
