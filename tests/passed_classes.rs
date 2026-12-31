//! Classes passed by value under Microsoft x64, on
//! `tests/fixtures/passed_classes`: C++ built by cl, with its PDB. The caller
//! makes a copy and passes its address, but for a class of 1, 2, 4 or 8
//! bytes without a copy constructor, which is passed as its bytes.

use std::process::Command;

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

const IMAGE: &str = "passed_classes/passed_classes.dll";

/// The readable text of each function under the types of the PDB.
fn typed(functions: &[&str]) -> Vec<String> {
    let store = fixtures::Scratch::new("passed_classes");
    let loaded = Command::new(env!("CARGO_BIN_EXE_zword"))
        .env("ZWORD_SYMBOL_PATH", "")
        .arg("types-load")
        .arg(exports::fixture(IMAGE))
        .arg(exports::fixture("passed_classes/passed_classes.pdb"))
        .arg("--store")
        .arg(&store.0)
        .output()
        .unwrap();
    assert!(
        loaded.status.success(),
        "{}",
        String::from_utf8_lossy(&loaded.stdout)
    );
    functions
        .iter()
        .map(|function| {
            exports::body(&exports::decompile(
                &store.0,
                IMAGE,
                function,
                &["--readable"],
            ))
        })
        .collect()
}

#[test]
fn the_parameter_is_the_address_of_the_copy() {
    for (function, header) in [
        ("dot", "float __cdecl dot(struct Vec *a, struct Vec *b) {"),
        ("odd", "int __cdecl odd(struct Odd *o, int i) {"),
        ("six", "int __cdecl six(int i, struct Six *s) {"),
        ("big", "double __cdecl big(struct Big *b, float f) {"),
        ("made", "int __cdecl made(int i, struct Made *m) {"),
        ("changed", "int __cdecl changed(struct Made *m, int i) {"),
        (
            "scaled",
            "struct Vec *__cdecl scaled(struct Vec *__return_storage_ptr, struct Vec *v, float f) {",
        ),
        (
            "fifth",
            "int __cdecl fifth(int a, int b, int c, int d, struct Made *m, int e) {",
        ),
        // Of 8 bytes, with a copy constructor.
        ("copied", "int __cdecl copied(struct Copied *c, int i) {"),
    ] {
        let text = &typed(&[function])[0];
        assert!(text.lines().any(|line| line == header), "{text}");
    }
}

#[test]
fn the_members_are_read_through_it() {
    let texts = typed(&["dot", "made", "fifth", "copied"]);
    assert!(
        texts[0].contains("return a->y * b->y + a->x * b->x + a->z * b->z;"),
        "{}",
        texts[0]
    );
    for (text, members) in [
        (&texts[1], ["m->a", "m->c"]),
        (&texts[2], ["m->b", "m->b"]),
        (&texts[3], ["c->a", "c->b"]),
    ] {
        for member in members {
            assert!(text.contains(member), "{text}");
        }
    }
}

/// `Pair` has 8 bytes and no copy constructor: RCX holds it, not its address.
#[test]
fn a_class_passed_as_its_bytes_is_no_pointer() {
    let text = &typed(&["pair"])[0];
    assert!(!text.contains("struct Pair *"), "{text}");
}

#[test]
fn the_caller_passes_the_address_of_its_copy() {
    let texts = typed(&["use_made", "use_fifth"]);
    assert!(texts[0].contains("made(x, &local_18)"), "{}", texts[0]);
    assert!(
        texts[1].contains("fifth(x, 1, 2, 3, &frame.obj_18, 4)"),
        "{}",
        texts[1]
    );
}
