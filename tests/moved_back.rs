//! Parameters a function keeps in registers of its own over its calls and
//! moves back for the jump it ends in: on `tests/fixtures/moved_back`, the
//! source beside it. The header has every parameter the source hands on, and
//! the jump lists it, marked where the callee's code is not known.

use std::path::Path;
use std::process::Command;

fn text(image: &str, function: &str) -> String {
    // The store refuses redirected roots.
    let store = std::env::temp_dir().canonicalize().unwrap().join(format!(
        "zword-moved-back-{}-{image}-{function}",
        std::process::id()
    ));
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .env("ZWORD_SYMBOL_PATH", "")
        .arg("decompile")
        .arg(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/moved_back")
                .join(image),
        )
        .args([function, "--text", "--readable", "--no-pdb", "--store"])
        .arg(&store)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&store);
    assert!(
        output.status.success(),
        "{image} {function}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// The number of parameters in the header of `function`.
fn parameters(text: &str, function: &str) -> usize {
    let header = text
        .lines()
        .find(|line| line.contains(&format!(" {function}(")) && line.ends_with('{'))
        .unwrap_or_else(|| panic!("no header of {function}: {text}"));
    header.matches(',').count() + 1
}

/// The argument lists of the jumps of `text`.
fn jumps(text: &str) -> Vec<&str> {
    text.lines()
        .filter_map(|line| line.trim().strip_suffix("; /* tail call */"))
        .map(|call| {
            let call = call.trim_end_matches(')');
            &call[call.rfind('(').unwrap() + 1..]
        })
        .collect()
}

#[test]
fn a_parameter_handed_to_an_unknown_callee_is_listed_and_marked() {
    for image in ["moved_o1.dll", "moved_o2.dll", "moved.so"] {
        let table = text(image, "through_table");
        assert_eq!(parameters(&table, "through_table"), 2, "{image}: {table}");
        let pointer = text(image, "hands_on_unknown");
        assert_eq!(
            parameters(&pointer, "hands_on_unknown"),
            3,
            "{image}: {pointer}"
        );
    }
    assert_eq!(
        jumps(&text("moved.so", "through_table")),
        ["/*?*/ rdi, /*?*/ rsi, ?"]
    );
    assert_eq!(
        jumps(&text("moved.so", "hands_on_unknown")),
        ["/*?*/ rdi, /*?*/ rsi, ?"]
    );
    // Microsoft x64: `note` leaves XMM0 and XMM1 alone, and each may be the
    // argument of its position instead.
    for image in ["moved_o1.dll", "moved_o2.dll"] {
        assert_eq!(
            jumps(&text(image, "through_table")),
            ["/*?*/ rcx, ?, ?"],
            "{image}"
        );
        assert_eq!(
            jumps(&text(image, "hands_on_unknown")),
            ["?, ?, ?"],
            "{image}"
        );
    }
}

/// The function never touches the second register: it is as doubtful as the
/// third, which only holds again what it received. The first is the object the
/// callee was loaded from, and the fourth held the third over the division.
#[test]
fn a_register_below_one_moved_back_is_marked_too() {
    let text = text("moved.so", "divides");
    assert_eq!(parameters(&text, "divides"), 3, "{text}");
    assert_eq!(
        jumps(&text),
        ["rdi, /*?*/ rsi, /*?*/ rdx, ? /* rcx=rdx? */"]
    );
}

#[test]
fn what_the_callee_reads_is_listed_without_a_mark() {
    assert_eq!(jumps(&text("moved.so", "hands_on")), ["rdi, rsi"]);
    assert_eq!(jumps(&text("moved.so", "one_side")), ["rdi, rsi", "rdi"]);
}

/// `keeps` hands `other` to two calls and jumps to a function of one argument.
#[test]
fn a_register_the_callee_does_not_read_is_no_argument() {
    assert_eq!(jumps(&text("moved.so", "keeps")), ["rdi"]);
}
