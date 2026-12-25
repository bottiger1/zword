//! Volatile objects of the program that are called as the readable text calls
//! its own values, registers and frame: on `tests/fixtures/volatile_names`,
//! the source beside it. Each function reads one and drops what it read.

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

const OBJECTS: [(&str, &str); 9] = [
    ("read_local", "local_20"),
    ("read_unknown", "unknown_3"),
    ("read_register", "rax"),
    ("read_frame", "frame"),
    ("read_type", "state_t"),
    ("read_intrinsic", "_mm_state"),
    ("read_value", "v7"),
    ("read_plain", "plain"),
    ("read_table", "local_table"),
];

#[test]
fn a_volatile_read_stays_whatever_the_object_is_called() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/volatile_names");
    for file in ["names.dll", "names_gcc.so"] {
        let store = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "zword-volatile-names-{}-{file}",
            std::process::id()
        ));
        let (image, debug) = (fixtures.join(file), fixtures.join("names.pdb"));
        let (image, store) = (image.to_str().unwrap(), store.to_str().unwrap());
        let mut load = vec!["types-load", image];
        if file.ends_with(".dll") {
            load.push(debug.to_str().unwrap());
        }
        load.extend(["--store", store]);
        zword(&load);
        for (function, object) in OBJECTS {
            let text = zword(&[
                "decompile",
                image,
                function,
                "--readable",
                "--text",
                "--store",
                store,
            ]);
            // `uint32_t v1 = local_20;`
            let read = |line: &str| {
                line.split_once(" = ")
                    .is_some_and(|(_, value)| value.contains(object))
            };
            assert_eq!(
                text.lines().filter(|line| read(line)).count(),
                1,
                "{file} {function}: {text}"
            );
        }
        std::fs::remove_dir_all(store).unwrap();
    }
}
