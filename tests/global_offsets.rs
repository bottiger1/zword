//! Loops that keep the offset of an entry in a register from 0 up and add a
//! table's address to it at each access: on `tests/fixtures/global_offsets`
//! (MSVC /O1), the source beside it.

use std::path::Path;
use std::process::Command;

fn text(function: &str) -> String {
    let image =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/global_offsets/table.dll");
    let store = std::env::temp_dir().canonicalize().unwrap().join(format!(
        "zword-global-offsets-{}-{function}",
        std::process::id()
    ));
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .env("ZWORD_SYMBOL_PATH", "")
        .args(["decompile", image.to_str().unwrap(), function])
        .args(["--readable", "--text", "--store", store.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    std::fs::remove_dir_all(store).unwrap();
    String::from_utf8(output.stdout).unwrap()
}

/// The offset is a number. As a pointer it would be null, and what C gives a
/// null pointer with an address for an index is anything.
#[test]
fn an_offset_from_a_table_is_no_null_pointer() {
    for function in ["clear", "sum"] {
        let text = text(function);
        let starts: Vec<&str> = (text.lines().map(str::trim))
            .filter(|line| line.ends_with(" = 0;") && line.contains("_t ") && !line.contains('('))
            .collect();
        assert!(!starts.is_empty(), "{function}: {text}");
        assert!(
            starts.iter().all(|line| !line.contains('*')),
            "{function}: {text}"
        );
        assert!(!text.contains("[(uint64_t)&"), "{function}: {text}");
    }
    // `table[i].flag` and `table[i].other` are bytes at offset + address.
    let sum = text("sum");
    assert_eq!(sum.matches("*(uint8_t*)(v").count(), 2, "{sum}");
}
