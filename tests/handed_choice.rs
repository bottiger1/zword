//! A value chosen from two that the next statement takes whole, on
//! `tests/fixtures/handed_choice`: C++ built by MSVC (/O1, /O2) and g++ (-O1
//! to -O3), its source beside it.

use std::path::Path;
use std::process::Command;

fn readable(file: &str, function: &str) -> String {
    let image = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/handed_choice")
        .join(file);
    let store = (std::env::temp_dir().canonicalize().unwrap()).join(format!(
        "zword-handed-choice-{}-{file}-{function}",
        std::process::id()
    ));
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .env("ZWORD_SYMBOL_PATH", "")
        .arg("decompile")
        .arg(&image)
        .args([function, "--text", "--readable", "--no-pdb", "--store"])
        .arg(&store)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&store);
    assert!(
        output.status.success(),
        "{file} {function}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// The source names no variable for the index and the argument.
#[test]
fn a_chosen_index_and_argument_stand_in_their_statement() {
    // MSVC's /O1 has one store behind both ways to the index.
    let text = readable("handed_o1.dll", "set_element");
    assert!(
        text.contains("\n    rcx[*(uint32_t*)rdx != 0xffffffff ? *rdx : 0x1fff] = r8;\n"),
        "{text}"
    );
    assert!(!text.contains(" v1"), "{text}");
    for level in 1..4 {
        let text = readable(&format!("handed_o{level}.so"), "take_one");
        assert!(
            text.contains("\n    (*v1)((int32_t)rsi <= 3 ? 7 : rdi[1]"),
            "{text}"
        );
        assert!(!text.contains("v2"), "{text}");
    }
}

/// The store and the call may write what the choice reads, so it stays
/// before them.
#[test]
fn a_choice_stays_before_a_store_and_a_call() {
    let text = readable("handed_o1.dll", "behind_store");
    let choice = text.find("v1 = *(uint32_t*)rdx != 0xffffffff ? *rdx : 0x1fff;");
    let (store, index) = (text.find("*r8 = 4;"), text.find("rcx[v1]"));
    assert!(
        choice.is_some() && choice < store && store < index,
        "{text}"
    );
    for file in [
        "handed_o1.dll",
        "handed_o2.dll",
        "handed_o1.so",
        "handed_o2.so",
        "handed_o3.so",
    ] {
        let text = readable(file, "beside_call");
        let choice = text.find(" ? 7 : ").unwrap_or_else(|| panic!("{text}"));
        let call = text.find(")(5)").unwrap_or_else(|| panic!("{text}"));
        assert!(choice < call, "{file}: {text}");
    }
}
