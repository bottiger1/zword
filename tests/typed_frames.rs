//! Parameters on the stack in the readable view of a library with its PDB: on
//! `tests/fixtures/typed_arguments`, the source beside it.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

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

/// The library `name`, and a store that has its PDB.
fn library(name: &str) -> Library {
    let scratch = fixtures::Scratch::new(&format!("typed-frames-{name}"));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/typed_{name}"));
    let place = |file: String| {
        let target = scratch.0.join(&file);
        std::fs::copy(source.join(&file), &target).unwrap();
        target.to_str().unwrap().to_owned()
    };
    let store = scratch.0.join("store");
    let dll = place(format!("{name}.dll"));
    let pdb = place(format!("{name}.pdb"));
    zword(&store, &["types-load", &dll, &pdb]);
    Library {
        _scratch: scratch,
        dll,
        store,
    }
}

impl Library {
    fn text(&self, function: &str) -> String {
        let args = ["decompile", &self.dll, function, "--no-pdb", "--readable"];
        let answer: Value = serde_json::from_str(&zword(&self.store, &args)).unwrap();
        answer["pseudocode"].as_str().unwrap().to_owned()
    }
}

fn has(text: &str, wanted: &str) {
    assert!(text.contains(wanted), "no `{wanted}` in\n{text}");
}

/// `scale`, `side`, `list`, `origin` and `only` arrive on the stack, and the
/// slot of `scale` has another value later.
#[test]
fn parameters_on_the_stack_have_their_names() {
    let library = library("arguments");
    let text = library.text("all_kinds");
    has(&text, "weigh(scale, ");
    has(&text, "stack_28 = ");
    has(&text, "(uint32_t)side == 2");
    has(&text, "*(float*)((uint64_t)list + 4)");
    has(&text, "*(float*)((uint64_t)&origin + 4)");
    has(&text, "if (only");
    let body = text.split_once(") {\n").unwrap().1;
    assert!(!body.contains("(rsp + "), "{text}");
}

/// Its value after the call is what the callee stored.
#[test]
fn a_parameter_whose_address_a_callee_has_is_not_read_as_passed() {
    let library = library("arguments");
    let text = library.text("changed_by_callee");
    let body = text.split_once(") {\n").unwrap().1;
    assert!(!body.contains("count"), "{text}");
}

#[test]
fn a_parameter_set_in_the_function_is_not_read_as_passed_after() {
    let library = library("arguments");
    // `int number = count; ... count = number * d; ... count + ...`
    let text = library.text("set_later");
    let (before, after) = text.split_once("stack_28 = ").unwrap();
    has(before, "count;");
    has(after, "stack_28");
    assert!(!after.contains("count"), "{text}");
    // `if (a > b) count = c; return d + count;`
    let text = library.text("set_on_one_way");
    has(&text, "uint32_t stack_28 = (uint32_t)count;");
    let after = text
        .split_once("uint32_t stack_28 = (uint32_t)count;")
        .unwrap()
        .1;
    has(after, "stack_28 = ");
    assert!(!after.contains("count"), "{text}");
}

/// `seen.digit[*text++ - '0'] = 1` adds the character to an address below the
/// return address and stores in the argument: `digits` gets what is there
/// after the loop. Nothing in the text tells this index from one that stays
/// in an array of the frame, or in one whose size the function computes.
#[test]
fn an_argument_beside_an_index_keeps_its_address() {
    let library = library("arguments");
    let text = library.text("mark");
    has(&text, "return digits(*(uint64_t*)(rsp + 0x28), ");
    let text = library.text("beside_an_array");
    has(&text, "(rsp + 0x28) = ");
    let text = library.text("computed_size");
    has(&text, "weigh(*(float*)(rsp + 0x28), ");
}
