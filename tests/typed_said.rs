//! Strings compared with and passed to a `const char *`, and zeros passed as
//! numbers, in the readable view with a PDB loaded: on
//! `tests/fixtures/typed_said`, the source beside it.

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
    _scratch: fixtures::Scratch,
    dll: String,
    store: PathBuf,
}

/// The library `typed_said`, and a store that has its PDB.
fn library(test: &str) -> Library {
    library_of("said", test)
}

fn library_of(name: &str, test: &str) -> Library {
    let scratch = fixtures::Scratch::new(&format!("typed-said-{test}"));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/typed_{name}"));
    let place = |name: &str| {
        let target = scratch.0.join(name);
        std::fs::copy(source.join(name), &target).unwrap();
        target.to_str().unwrap().to_owned()
    };
    let store = scratch.0.join("store");
    let dll = place(&format!("{name}.dll"));
    zword(
        &store,
        &["types-load", &dll, &place(&format!("{name}.pdb"))],
    );
    Library {
        _scratch: scratch,
        dll,
        store,
    }
}

impl Library {
    /// The text of `function`, without its comment lines.
    fn text(&self, function: &str, readable: bool) -> String {
        let mut args = vec!["decompile", &self.dll, function, "--text", "--no-pdb"];
        args.extend(readable.then_some("--readable"));
        zword(&self.store, &args)
            .lines()
            .filter(|line| !line.starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// `p == "window" || same(p, "window")` of the source has one literal, which
/// the function reads as one.
#[test]
fn a_string_is_the_literal_it_is_compared_with_and_read_as() {
    let library = library("literal");
    let member = library.text("member", true);
    assert!(
        member.contains("item->name == \"door_rotating\""),
        "{member}"
    );
    assert!(member.contains("is_a(item, \"door_rotating\")"), "{member}");
    let copied = library.text("copied", true);
    for literal in [r#""window""#, r#""say \"hi\" \\ %s\n""#] {
        assert!(copied.contains(&format!("(v1, {literal})")), "{copied}");
        assert!(
            copied.contains(&format!("== (uint64_t){literal}")),
            "{copied}"
        );
    }
    assert!(!copied.contains("/* \"window\" */"), "{copied}");
    // The default view keeps the addresses.
    for function in ["member", "copied"] {
        let text = library.text(function, false);
        assert!(
            !text.contains("(item, \"") && !text.contains("(v1, \""),
            "{text}"
        );
        assert!(
            !text.contains("== \"") && !text.contains("== (uint64_t)\""),
            "{text}"
        );
    }
}

/// None of these is the literal that the bytes there would make: one that is
/// compared alone, the end of an array or of a string, an array, bytes that go
/// on behind a NUL, and what a callee may write to.
#[test]
fn an_address_that_may_be_another_object_stays() {
    let library = library("address");
    for (function, literal) in [
        ("alone", "lonely"),
        ("beside", "beside"),
        ("ends", "beside"),
        ("walks", "beside"),
        ("is_none", "none at all"),
        ("goes_on", "abc"),
        ("some_of", "abcd"),
        ("writes", "brush"),
    ] {
        let text = library.text(function, true);
        assert!(!text.contains(&format!("(\"{literal}\"")), "{text}");
        for before in ["== ", "!= ", ", ", "(uint64_t)"] {
            assert!(!text.contains(&format!("{before}\"{literal}\"")), "{text}");
        }
    }
    let steps = library.text("steps", true);
    for sign in ["==", "!="] {
        assert!(!steps.contains(&format!("{sign} (uint64_t)\"")), "{steps}");
        assert!(!steps.contains(&format!("{sign} \"")), "{steps}");
    }
}

/// A zeroed register is 0.0 of the type its parameter has.
#[test]
fn a_zero_passed_as_a_number_is_one() {
    let library = library("zeros");
    let text = library.text("zeros", true);
    for call in [
        "mix(0, 0.0f, 0.0, -0.0f, 0.0f)",
        "first(/*float*/ 0.0f, 0, /*double*/ 0.0)",
        "bits(0, 0)",
        "grow(item, 0, /*float*/ 0.0f, /*double*/ 0.0)",
    ] {
        assert!(text.contains(call), "{call}:\n{text}");
    }
    let text = library.text("zeros", false);
    // By default only where the callee's own code says what it reads.
    assert!(text.contains("mix(0, 0.0f, 0.0, -0.0f"), "{text}");
    assert!(
        text.contains("grow(item, 0, /*xmm2*/ 0, /*xmm3*/ 0)"),
        "{text}"
    );
}

/// The program goes on behind the `catch` with 3.0f or -1.0 in the
/// register, which the text says of `xmm6` and of no variable.
#[test]
fn what_a_catch_changes_keeps_its_variable() {
    let library = library_of("caught", "caught");
    for (function, set) in [("changed", " = 25.0f;"), ("changed_wide", " = 0.5;")] {
        let text = library.text(function, true);
        assert!(text.contains("__continue_in_body("), "{text}");
        assert!(text.contains(set), "{text}");
        assert!(!text.contains("put(25.0f)"), "{text}");
    }
    let text = library.text("unchanged", true);
    assert_eq!(text.matches("put(25.0f)").count(), 2, "{text}");
}
