//! Values the types declare `bool` are read as truth values, and values that
//! only look like one keep their comparison, on the MSVC build of
//! `tests/fixtures/bool_truth/truth.cpp` with its PDB. What is expected
//! follows from `truth.cpp` and the instructions the compiler made of it. The
//! g++ build is read without types: nothing there says `bool`.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

use std::process::Command;

const DLL: &str = "bool_truth/truth.dll";

fn typed(name: &str) -> fixtures::Scratch {
    let store = fixtures::Scratch::new(name);
    let base = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/");
    let loaded = Command::new(env!("CARGO_BIN_EXE_zword"))
        .env("ZWORD_SYMBOL_PATH", "")
        .args(["types-load", &format!("{base}{DLL}")])
        .arg(format!("{base}bool_truth/truth.pdb"))
        .arg("--store")
        .arg(&store.0)
        .output()
        .unwrap();
    assert!(loaded.status.success());
    store
}

fn text(store: &std::path::Path, image: &str, function: &str, readable: bool) -> String {
    let mut args = vec!["--no-pdb", "--budget-ms", "600000"];
    if readable {
        args.push("--readable");
    }
    exports::body(&exports::decompile(store, image, function, &args))
}

#[track_caller]
fn has(text: &str, wanted: &[&str]) {
    for wanted in wanted {
        assert!(
            text.lines().any(|line| line.trim() == *wanted),
            "no line {wanted}\n{text}"
        );
    }
}

/// `mode` is an `unsigned char`, `wide` a `BOOL`: both hold other numbers.
/// `alarm` is volatile and read once.
#[test]
fn members_and_globals_declared_bool_are_conditions() {
    let store = typed("bool_truth_members");
    let read = text(&store.0, DLL, "members", true);
    has(
        &read,
        &[
            "if (l->on) note(1);",
            "if (!l->hot) note(2);",
            "if (l->mode != 0) note(3);",
            "if (l->wide == 0) note(4);",
            "if (!g_ready) return;",
        ],
    );
    assert_eq!(read.matches("l->alarm").count(), 1, "{read}");
    let default = text(&store.0, DLL, "members", false);
    assert!(!default.contains("!l->hot"), "{default}");
}

/// `wide` returns a `BOOL`, `shade` an `unsigned char`, `level` an `int`.
#[test]
fn results_declared_bool_are_conditions() {
    let store = typed("bool_truth_results");
    let direct = text(&store.0, DLL, "results", true);
    has(
        &direct,
        &[
            "if (warm(l, n)) note(1);",
            "if (!warm(l, 2)) note(2);",
            "if (wide(l, v1) != 0) note(3);",
            "if (shade(l, v1) != 0) return;",
        ],
    );
    let through = text(&store.0, DLL, "virtuals", true);
    has(
        &through,
        &[
            "if (l->__vftable->lit(l, n)) note(1);",
            "if (!l->__vftable->lit(l, 3)) note(2);",
            "if (l->__vftable->level(l, v1) != 0) note(3);",
            "if ((uint8_t)l->__vftable->shade(l, v1) != 0) return;",
        ],
    );
}

#[test]
fn a_bool_returned_or_kept_is_one() {
    let store = typed("bool_truth_kept");
    let returned = text(&store.0, DLL, "returned", true);
    has(&returned, &["if (n != 3) return !l->on;"]);
    let kept = text(&store.0, DLL, "kept", true);
    has(&kept, &["bool v1 = warm(l, n);", "if (v1) note(7);"]);
    let given = text(&store.0, DLL, "parameters", true);
    has(&given, &["if (state) note(n);"]);
    // The number of it: 0 or 1.
    let number = text(&store.0, DLL, "number", true);
    assert!(number.contains("+ l->mode * 2u"), "{number}");
    assert!(!number.contains("!= 0"), "{number}");
    // Equal, not both set.
    let compared = text(&store.0, DLL, "compared", true);
    assert!(compared.contains("l->on != m->on"), "{compared}");
}

/// Only the low byte of RAX is known to be the result.
#[test]
fn a_result_without_a_prototype_keeps_its_byte() {
    let store = fixtures::Scratch::new("bool_truth_untyped");
    let text = text(&store.0, "bool_truth/truth.so", "results", true);
    has(
        &text,
        &[
            "if ((uint8_t)warm(rdi, rsi) != 0) note(1);",
            "if ((uint8_t)warm(rdi, 2) == 0) note(2);",
        ],
    );
}
