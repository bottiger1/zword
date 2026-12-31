//! Classes of one to eight bytes returned by free functions under Microsoft
//! x64, on `tests/fixtures/returned_classes`: C++ built by cl, with its PDB.
//! One with a constructor, a private member or a base comes back at an
//! address the caller passes first; one as C has it in RAX.

use std::process::Command;

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

const IMAGE: &str = "returned_classes/returned_classes.dll";

/// The readable text of each function under the types of `pdb`.
fn typed(pdb: &std::path::Path, functions: &[&str]) -> Vec<String> {
    let store = fixtures::Scratch::new("returned_classes");
    let loaded = Command::new(env!("CARGO_BIN_EXE_zword"))
        .env("ZWORD_SYMBOL_PATH", "")
        .arg("types-load")
        .arg(exports::fixture(IMAGE))
        .arg(pdb)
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

fn pdb() -> std::path::PathBuf {
    exports::fixture("returned_classes/returned_classes.pdb")
}

#[test]
fn the_caller_passes_the_address_of_the_result() {
    for (function, record, parameters) in [
        ("make_id", "struct Id", "int x"),
        ("make_pair", "struct Pair", "int x, int y"),
        ("make_hidden", "struct Hidden", "int x"),
        ("make_under", "struct Under", "int x"),
        ("make_dist", "struct Dist", "float x"),
        ("make_mixed", "struct Mixed", "float x, int y"),
        ("make_num", "union Num", "double x"),
        ("make_small", "struct Small", "int x"),
        ("make_flag", "struct Flag", "int x"),
        // `const Mixed`, which the function writes all the same.
        ("make_const", "struct Mixed", "float x"),
        ("pass_on", "struct Pair", "int x"),
        ("chosen", "struct Pair", "int x"),
    ] {
        let text = &typed(&pdb(), &[function])[0];
        let header = format!(
            "{record} *__cdecl {function}({record} *__return_storage_ptr, {parameters}) {{"
        );
        assert!(text.lines().any(|line| line == header), "{text}");
        assert!(text.contains("return __return_storage_ptr;"), "{text}");
    }
}

#[test]
fn a_caller_reads_the_result_as_the_class() {
    let texts = typed(&pdb(), &["use_id", "use_dist", "store_pair", "use_pair"]);
    assert!(
        texts[0].contains("return v2->a + v3->a * 2u;"),
        "{}",
        texts[0]
    );
    assert!(texts[1].contains("return v1->v + 1.5f;"), "{}", texts[1]);
    assert!(texts[2].contains("struct Pair *v1 = "), "{}", texts[2]);
    assert!(
        texts[3].contains("make_pair(&home.home_10, x, 4);"),
        "{}",
        texts[3]
    );
}

/// The record of `make_later` was made where the class was not complete, and
/// has the attribute clear as that of `make_plain`, though its result does
/// not come back in RAX: neither shows how.
#[test]
fn a_clear_attribute_proves_nothing() {
    for text in typed(
        &pdb(),
        &["make_later", "make_plain", "make_reals", "make_word"],
    ) {
        assert!(!text.contains("__return_storage_ptr"), "{text}");
        assert!(
            !text.lines().any(|line| line.starts_with("struct ")),
            "{text}"
        );
    }
}

/// Another compiler sets the attribute by rules of its own.
#[test]
fn another_compiler_proves_nothing() {
    let mut bytes = std::fs::read(pdb()).unwrap();
    let name = b"Microsoft (R) Optimizing Compiler";
    let mut named = 0;
    for at in 0..bytes.len() - name.len() {
        if bytes[at..].starts_with(name) {
            bytes[at..at + 5].copy_from_slice(b"clang");
            named += 1;
        }
    }
    assert!(named > 0);
    let directory = fixtures::Scratch::new("returned_classes_pdb");
    std::fs::create_dir_all(&directory.0).unwrap();
    let other = directory.0.join("returned_classes.pdb");
    std::fs::write(&other, bytes).unwrap();
    let text = &typed(&other, &["make_id"])[0];
    assert!(!text.contains("__return_storage_ptr"), "{text}");
}
