//! Strings and records behind numbers: on
//! `tests/fixtures/text_after_number`, the source beside it.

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

/// Whether every `"text"` of `shown` stands in a comment behind an address.
fn beside_an_address(shown: &str, text: &str) -> bool {
    let quoted = format!("\"{text}\"");
    let mut places = shown.match_indices(&quoted).peekable();
    places.peek().is_some()
        && places.all(|(at, _)| {
            let before = &shown[..at];
            let comment = before.rfind("/* ");
            comment.is_some_and(|open| {
                !before[open..].contains("*/")
                    && before[..open]
                        .trim_end()
                        .rsplit("&g_")
                        .next()
                        .is_some_and(|digits| digits.bytes().all(|byte| byte.is_ascii_hexdigit()))
            })
        })
}

/// The byte in front of the string is the last one of `1.0f`. The bytes do
/// not say that nothing belongs to it behind its end.
#[test]
fn a_text_right_behind_a_number_is_said_beside_its_address() {
    let text = text("label");
    assert!(beside_an_address(&text, "settings of a window"), "{text}");
}

/// Two numbers of a table, `0x64636261` and `0x67`, behind another one.
#[test]
fn numbers_that_read_as_a_few_characters_are_no_string() {
    let text = text("words");
    assert!(text.contains("return (uint64_t)&g_180002004;"), "{text}");
    assert!(!text.contains("abcdg"), "{text}");
}

/// The callee reads the number behind the name, and so may who gets the
/// pointer from a return or a store.
#[test]
fn a_record_that_starts_with_a_name_is_no_string() {
    for (function, names) in [
        ("second", &["settings", "textures"][..]),
        ("third", &["textures"]),
        ("choose", &["settings"]),
    ] {
        let text = text(function);
        for name in names {
            assert!(beside_an_address(&text, name), "{text}");
        }
    }
}
