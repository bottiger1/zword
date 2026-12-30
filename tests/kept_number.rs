//! A caller that keeps its own number in XMM0 over a call, the callee leaving
//! the register alone (g++ -O2, `-fipa-ra`): on `tests/fixtures/kept_number`,
//! the source beside it.

use std::path::Path;
use std::process::Command;

fn text(image: &str, function: &str) -> String {
    let image = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/kept_number")
        .join(image);
    let store = std::env::temp_dir().canonicalize().unwrap().join(format!(
        "zword-kept-number-{}-{function}",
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

/// `return b[5];` of an `int` function. As a `double` it would be converted.
#[test]
fn a_number_the_caller_keeps_is_no_result() {
    let text = text("record.so", "0x1000");
    assert!(text.contains("uint64_t sub_1000("), "{text}");
    assert!(text.contains("return rdi[5];"), "{text}");
    assert!(!text.contains("double"), "{text}");
}

/// The same of functions that never name XMM0: `s` of `sum`, `a[1]` of `second`.
#[test]
fn a_function_that_never_names_the_register_returns_its_integer() {
    for (function, name) in [("_ZL3sumPKi", "sum"), ("_ZL6secondPKi", "second")] {
        let text = text("sum.so", function);
        let integer = ["uint64_t", "uint32_t"].map(|ty| format!("{ty} {name}("));
        assert!(integer.iter().any(|head| text.contains(head)), "{text}");
        assert!(!text.contains("double"), "{text}");
    }
}

/// `return x;` of a `double` function that never names XMM0 either: its caller
/// reads the register alone.
#[test]
fn a_double_handed_back_stays_one() {
    let text = text("sum.so", "_ZL7counteddPl");
    assert!(text.contains("double /*~*/ counted("), "{text}");
}
