//! The types of local variables in registers, as a PDB has them, in the
//! readable view: on `tests/fixtures/local_types`, the source beside it.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

#[path = "common/native_fixtures.rs"]
mod fixtures;

struct Library {
    _scratch: fixtures::Scratch,
    dll: String,
    store: PathBuf,
}

fn zword(store: &Path, args: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .env("ZWORD_SYMBOL_PATH", "")
        .args(args)
        .arg("--store")
        .arg(store)
        .output()
        .expect("running zword");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{args:?}: {stdout}");
    serde_json::from_str(&stdout).unwrap()
}

/// The library, and a store that has its PDB.
fn library(test: &str) -> Library {
    let scratch = fixtures::Scratch::new(&format!("local-types-{test}"));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/local_types");
    let place = |name: &str| {
        let target = scratch.0.join(name);
        std::fs::copy(source.join(name), &target).unwrap();
        target.to_str().unwrap().to_owned()
    };
    let store = scratch.0.join("store");
    let dll = place("local_types.dll");
    zword(&store, &["types-load", &dll, &place("local_types.pdb")]);
    Library {
        _scratch: scratch,
        dll,
        store,
    }
}

impl Library {
    fn answer(&self, function: &str) -> Value {
        let args = ["decompile", &self.dll, function, "--no-pdb", "--readable"];
        zword(&self.store, &args)
    }

    fn text(&self, function: &str) -> String {
        let answer = self.answer(function);
        answer["pseudocode"].as_str().unwrap().to_owned()
    }
}

fn has(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(text.contains(part), "no `{part}` in\n{text}");
    }
}

/// `void *` and a base class by the calls that give the values.
#[test]
fn a_local_has_the_type_it_is_declared_with() {
    let library = library("declared");
    has(
        &library.text("made"),
        &["    struct Shape *shape = make(count);"],
    );
    let found = library.text("found");
    has(
        &found,
        &[
            "    struct Square *square = (struct Square *)find(count);",
            "square->height",
            "sides",
        ],
    );
    assert!(!found.contains("field_"), "{found}");
}

/// Of two structures of one size, the record's is the variable's, and the
/// call that takes the other one has a cast.
#[test]
fn a_type_of_the_same_size_is_another_one() {
    let text = library("taken").text("taken");
    has(
        &text,
        &[
            "    struct Point *point = make(count);",
            "drawn((const struct Shape *)point)",
        ],
    );
}

/// A number the source declares stays one.
#[test]
fn a_number_is_no_pointer() {
    let text = library("numbered").text("numbered");
    assert!(!text.contains("struct "), "{text}");
}

/// The type a user states for the variable stays.
#[test]
fn a_type_of_the_user_wins() {
    let library = library("user");
    let answer = library.answer("made");
    let rows = answer["names"]["debug_info"].as_array().unwrap();
    let row = rows.iter().find(|row| row["name"] == "shape").unwrap();
    let address = answer["address"].as_str().unwrap();
    let variable = row["was"].as_str().unwrap();
    let args = [
        "types-apply",
        &library.dll,
        "--address",
        address,
        "--variable",
        variable,
        "--type",
        "struct Point *",
    ];
    assert_eq!(zword(&library.store, &args)["status"], "applied");
    let text = library.text("made");
    has(&text, &["    struct Point *shape = "]);
}

/// The source casts the `const` of its local away before it stores through it.
/// The text has no such cast, so the variable is not declared `const` either.
#[test]
fn what_is_written_through_is_not_const() {
    let text = library("written").text("looked");
    has(&text, &[" = make(count);", " + 4) = 3;"]);
    assert!(!text.contains("const "), "{text}");
}

/// C++ converts no pointer to a number by itself.
#[test]
fn a_pointer_kept_as_a_number_is_converted() {
    let text = library("converted").text("counted");
    let parts = [
        "    struct Shape *shape = make(count);",
        "limit = (uint64_t)shape;",
    ];
    has(&text, &parts);
}

/// `drawn` takes a Shape. That says nothing of a local the PDB has with
/// another type: in a register of the function, in one of a part of it with an
/// unwind record of its own, and on the stack.
#[test]
fn a_call_types_no_local_of_another_type() {
    let library = library("another");
    has(&library.text("second"), &["    struct Crate *box = make("]);
    let handle = library.text("unoptimized");
    assert!(!handle.contains("struct Shape *handle"), "{handle}");
    let out = library.store.with_extension("tsv");
    let args = [
        "sweep-export",
        &library.dll,
        "--readable",
        "--output",
        out.to_str().unwrap(),
    ];
    zword(&library.store, &args);
    for row in std::fs::read_to_string(out).unwrap().lines() {
        use base64::Engine;
        let text = row.split('\t').nth(2).unwrap_or_default();
        let text = base64::engine::general_purpose::STANDARD.decode(text);
        let text = String::from_utf8(text.unwrap()).unwrap();
        let declarations = |line: &&str| line.contains("struct Shape *") && !line.ends_with('{');
        for line in text.lines().filter(declarations) {
            let declares = line.trim_start().trim_start_matches("const ");
            assert!(
                !declares.starts_with("struct Shape *") || line.contains(" *shape"),
                "{line} in\n{text}"
            );
        }
    }
}
