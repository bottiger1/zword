//! Parameters whose types are references behind a typedef: on
//! `tests/fixtures/reference_types`, the source beside it. Each store
//! expected here is one of the source.

use std::path::Path;
use std::process::Command;

fn zword(arguments: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .env("ZWORD_SYMBOL_PATH", "")
        .args(arguments)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{arguments:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// The functions, with the parameters each stores through and how often.
const STORES: [(&str, &[&str]); 6] = [
    ("element", &["v1"]),
    ("through_two", &["v1", "v2"]),
    ("moved_from", &["v1"]),
    ("alias", &["v1"]),
    ("of_an_enum", &["v1"]),
    ("repeated", &["v1"]),
];

/// `v1 = q * b->a[1];` through `Box<float>::reference v1` is what the
/// function does, though nothing in it reads `v1`; `v1 = p[1];` of an `int`
/// is nothing.
#[test]
fn a_store_through_a_reference_behind_a_typedef_is_shown() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/reference_types");
    for file in ["refs.dll", "refs_gcc.so"] {
        let store = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "zword-reference-types-{}-{file}",
            std::process::id()
        ));
        let (image, debug) = (fixtures.join(file), fixtures.join("refs.pdb"));
        let (image, store) = (image.to_str().unwrap(), store.to_str().unwrap());
        let mut load = vec!["types-load", image];
        if file.ends_with(".dll") {
            load.push(debug.to_str().unwrap());
        }
        load.extend(["--store", store]);
        zword(&load);
        let text = |function: &str| {
            zword(&[
                "decompile",
                image,
                function,
                "--readable",
                "--text",
                "--store",
                store,
            ])
        };
        for (function, names) in STORES {
            let text = text(function);
            for name in names {
                // MSVC's PDB may give the parameter as the pointer it is.
                let stores = [format!("{name} = "), format!("*{name} = ")];
                let count = (text.lines().map(str::trim))
                    .filter(|line| stores.iter().any(|store| line.starts_with(store)))
                    .count();
                // MSVC gives `repeated` a store at each end of its loops.
                let most = if function == "repeated" { 3 } else { 1 };
                assert!(
                    (1..=most).contains(&count),
                    "{file} {function} {name}: {text}"
                );
            }
        }
        let text = text("a_value");
        assert!(!text.contains("v1 = "), "{file}: {text}");
        std::fs::remove_dir_all(store).unwrap();
    }
}
