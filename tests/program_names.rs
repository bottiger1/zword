//! Objects of the program that are called as the readable text calls the
//! function's own frame and values: on `tests/fixtures/program_names`, the
//! source beside it. The order of the loads and the stores expected here is
//! the source's.

use std::path::Path;
use std::process::Command;

const IMAGES: [&str; 2] = ["names.dll", "names_gcc.so"];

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

/// The readable texts of `functions` with the debug information loaded.
fn texts(file: &str, functions: &[&str]) -> Vec<String> {
    let image = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/program_names")
        .join(file);
    let debug = image.with_extension("pdb");
    let store = std::env::temp_dir().canonicalize().unwrap().join(format!(
        "zword-program-names-{}-{file}-{}",
        std::process::id(),
        functions[0]
    ));
    let (image, store) = (image.to_str().unwrap(), store.to_str().unwrap());
    let mut load = vec!["types-load", image];
    if file.ends_with(".dll") {
        load.push(debug.to_str().unwrap());
    }
    load.extend(["--store", store]);
    zword(&load);
    let texts = functions
        .iter()
        .map(|function| {
            zword(&[
                "decompile",
                image,
                function,
                "--readable",
                "--text",
                "--store",
                store,
            ])
        })
        .collect();
    std::fs::remove_dir_all(store).unwrap();
    texts
}

/// Whether `line` reads what the parameter `p` points at first.
fn loads(line: &str) -> bool {
    line.match_indices("*p").any(|(at, _)| {
        !line[at + 2..].starts_with(|next: char| next.is_ascii_alphanumeric() || next == '_')
    }) || line.contains("p[0]")
}

/// `float t = p[0]; frame.x = 2.0f; return t * b[2];`: `p` may point at what
/// is stored, whatever its name is.
#[test]
fn a_load_stays_before_a_store_in_an_object_of_the_program() {
    let stores = [
        ("frame_by_reference", "frame.x = "),
        ("frame_of_the_program", "frame.x = "),
        ("number_by_reference", "v5 = "),
        ("number_of_the_program", "v41 = "),
        ("pointer_of_the_program", "*v42 = "),
    ];
    let functions = stores.map(|(function, _)| function);
    for file in IMAGES {
        for (text, (function, store)) in texts(file, &functions).iter().zip(stores) {
            let lines: Vec<&str> = text.lines().map(str::trim).collect();
            let stored = lines
                .iter()
                .position(|line| line.starts_with(store))
                .unwrap_or_else(|| panic!("{file} {function}: {text}"));
            // MSVC may multiply before the store.
            assert!(
                lines[..stored].iter().any(|line| loads(line)),
                "{file} {function}: {text}"
            );
            assert!(
                !lines[stored..].iter().any(|line| loads(line)),
                "{file} {function}: {text}"
            );
        }
    }
}

/// `v1 = t * p[2];` through `float &v1` is what the function does, though
/// nothing in it reads `v1`.
#[test]
fn a_store_through_a_reference_called_as_a_value_is_shown() {
    for file in IMAGES {
        let texts = texts(file, &["stores_by_reference", "stores_an_integer"]);
        for (text, stores) in texts.iter().zip([["v0 = ", "v1 = "], ["v1 = ", "v2 = "]]) {
            for store in stores {
                assert_eq!(
                    text.lines()
                        .filter(|line| line.trim().starts_with(store))
                        .count(),
                    1,
                    "{file}: {text}"
                );
            }
        }
    }
}
