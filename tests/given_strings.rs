//! Literals given to `char *` parameters, and stores into objects of the frame
//! at places not known: on `tests/fixtures/given_strings`, the source beside it.

use std::path::Path;
use std::process::Command;

#[path = "common/native_fixtures.rs"]
mod fixtures;

fn zword(store: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .env("ZWORD_SYMBOL_PATH", "")
        .args(args)
        .arg("--store")
        .arg(store)
        .output()
        .expect("running zword");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{args:?}: {stdout}");
    stdout
}

/// The texts of `functions`, with the PDB loaded if `typed`.
fn texts<const N: usize>(
    test: &str,
    typed: bool,
    readable: bool,
    functions: [&str; N],
) -> [String; N] {
    let scratch = fixtures::Scratch::new(&format!("given-strings-{test}-{typed}-{readable}"));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/given_strings");
    let [dll, pdb] = ["given.dll", "given.pdb"].map(|name| {
        let target = scratch.0.join(name);
        std::fs::copy(source.join(name), &target).unwrap();
        target.to_str().unwrap().to_owned()
    });
    let store = scratch.0.join("store");
    if typed {
        zword(&store, &["types-load", &dll, &pdb]);
    }
    functions.map(|function| {
        let mut args = vec!["decompile", &dll, function, "--text", "--no-pdb"];
        args.extend(readable.then_some("--readable"));
        zword(&store, &args)
    })
}

/// A literal of one character or none, and one behind a number's last byte.
#[test]
fn a_literal_given_to_a_parameter_is_shown() {
    for readable in [false, true] {
        let [short, default, number] = texts(
            "shown",
            true,
            readable,
            ["short_literal", "no_character", "after_a_number"],
        );
        assert_eq!(short.contains("put(\"0\", "), readable, "{short}");
        assert_eq!(default.contains(" : \"\")"), readable, "{default}");
        assert!(!default.contains("\"\" */"), "{default}");
        // The default view knows of no text there, or has it in both.
        assert!(
            !readable || number.contains("put(\"behind a number\", "),
            "{number}"
        );
    }
}

/// `between(text, text + 8)` is given the address where the literal behind
/// `text` starts, and `between(letters, letters + 4)` the end of an array.
#[test]
fn the_end_of_what_is_before_a_literal_is_no_literal() {
    for typed in [false, true] {
        for readable in [false, true] {
            let [literal, own, array] = texts(
                "ends",
                typed,
                readable,
                ["literal_end", "after_the_end", "array_end"],
            );
            assert!(literal.contains("(\"seven c\""), "{literal}");
            assert!(!literal.contains(", \"7\")"), "{literal}");
            assert!(literal.contains("&g_"), "{literal}");
            // The same address where that literal is the one meant.
            assert_eq!(own.contains("put(\"7\", "), typed && readable, "{own}");
            assert!(array.contains("&g_"), "{array}");
        }
    }
}

/// `name == none || same(name, none)`: the address is one and the same.
#[test]
fn a_literal_that_is_compared_keeps_the_address() {
    let [text] = texts("compared", true, true, ["compared"]);
    assert_eq!(text.matches("&g_").count(), 2, "{text}");
}

/// A store at an unknown place of an object of the frame cannot reach the
/// return address without leaving the object: what the text rests on is said,
/// and it is not partial.
#[test]
fn a_store_into_an_object_of_the_frame_leaves_the_function_complete() {
    const CLAUSE: &str = "stores through a frame address stay within the object it starts in";
    for typed in [false, true] {
        for readable in [false, true] {
            let [below, ranked, by_value] =
                texts("stores", typed, readable, ["either", "ranked", "by_value"]);
            for (text, said) in [(&below, false), (&ranked, true), (&by_value, true)] {
                assert!(!text.contains("// partial"), "{text}");
                assert_eq!(text.contains(CLAUSE), said, "{text}");
            }
        }
    }
}
