//! Statements as the source has them, with a PDB loaded: on
//! `tests/fixtures/typed_shapes`, the source beside it.

use std::path::{Path, PathBuf};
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

struct Library {
    scratch: fixtures::Scratch,
    dll: String,
    store: PathBuf,
}

/// The library, and a store that has its PDB if `typed`.
fn library(test: &str, typed: bool) -> Library {
    let scratch = fixtures::Scratch::new(&format!("typed-shapes-{test}"));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/typed_shapes");
    let place = |name: &str| {
        let target = scratch.0.join(name);
        std::fs::copy(source.join(name), &target).unwrap();
        target.to_str().unwrap().to_owned()
    };
    let store = scratch.0.join("store");
    let dll = place("shapes.dll");
    if typed {
        zword(&store, &["types-load", &dll, &place("shapes.pdb")]);
    }
    Library {
        scratch,
        dll,
        store,
    }
}

impl Library {
    /// The text of `function`, without its comment lines.
    fn text(&self, function: &str, readable: bool) -> String {
        assert!(self.scratch.0.exists());
        let mut args = vec!["decompile", &self.dll, function, "--text", "--no-pdb"];
        args.extend(readable.then_some("--readable"));
        zword(&self.store, &args)
            .lines()
            .filter(|line| !line.starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// The table is entered with `kind_of(item) - 12`, which the code has a dead
/// copy of. The cases are the enumerators, and the values below the lowest go
/// where they go in the source, to the end.
#[test]
fn the_cases_of_a_switch_are_the_enumerators() {
    let text = library("cases", true).text("starts", true);
    for part in [
        "uint32_t v1 = kind_of(item);",
        "switch (v1) {",
        "case KIND_FIRST:",
        "case KIND_SECOND: case KIND_FIFTH:",
        "case KIND_THIRD:",
        "case KIND_FOURTH:",
        "default:\n        return false;",
    ] {
        assert!(text.contains(part), "{part}:\n{text}");
    }
    assert!(!text.contains("- 0xc"), "{text}");
    // Without types, by number.
    let text = library("cases-untyped", false).text("starts", true);
    for part in ["case 0xc:", "case 0xd: case 0x10:", "case 0xe:"] {
        assert!(text.contains(part), "{part}:\n{text}");
    }
    assert!(!text.contains("- 0xc"), "{text}");
}

/// A `char *` parameter takes a string, of one character and none too, from a
/// direct call and one through a member.
#[test]
fn a_parameter_of_characters_takes_the_string() {
    let library = library("strings", true);
    for readable in [false, true] {
        let text = library.text("short_strings", readable);
        for part in [
            "put(\"0\", 1",
            "put(\"\", 2",
            "put(\"%d\"",
            "item->print(\"1\", 4",
        ] {
            assert!(text.contains(part), "{part}:\n{text}");
        }
        // Its bytes are a number's, `0x32`, and it has a name.
        let text = library.text("no_strings", readable);
        assert!(text.contains("keep(&number_table[1], 4"), "{text}");
    }
}

/// What stands for a null string is one, also where a `void *` takes it. The
/// same bytes without a PDB may be anything's.
#[test]
fn what_stands_for_a_null_string_is_one() {
    let default = ": (uint64_t)\"\"";
    let text = library("default", true).text("default_string", true);
    assert_eq!(text.matches(default).count(), 2, "{text}");
    let text = library("default-untyped", false).text("default_string", true);
    assert!(text.matches(default).count() < 2, "{text}");
}
