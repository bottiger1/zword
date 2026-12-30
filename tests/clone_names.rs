//! The names of the copies g++ makes of a function (`.constprop`, `.isra`), on
//! `tests/fixtures/clone_names`. A copy takes other arguments than its
//! function and may rely on what its callers did before, so a call of it does
//! not print as a call of the function. The expected results are the source's
//! and the symbols'.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

fn image(level: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/clone_names")
        .join(format!("clone_names_{level}.so"))
}

/// A store of its own, gone with it.
struct Store(PathBuf);

impl Store {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(std::env::temp_dir().canonicalize().unwrap().join(format!(
            "zword-clone-names-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )))
    }

    /// What `zword` answers for the fixture built at `level`.
    fn run(&self, level: &str, arguments: &[&str]) -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_zword"))
            .env("ZWORD_SYMBOL_PATH", "")
            .args(&arguments[..1])
            .arg(image(level))
            .args(&arguments[1..])
            .arg("--store")
            .arg(&self.0)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{level} {arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The readable text of `function`, with the types of the DWARF or without.
fn text(level: &str, function: &str, typed: bool) -> String {
    let store = Store::new();
    if typed {
        store.run(level, &["types-load"]);
    }
    store.run(level, &["decompile", function, "--text", "--readable"])
}

/// `-O1` makes no copies; every call is one of the function in the source.
#[test]
fn a_function_without_a_copy_keeps_its_name() {
    for typed in [false, true] {
        for (function, call) in [
            ("calls_take", " take("),
            ("calls_blend", "blend("),
            ("calls_steps", "part::steps"),
            ("calls_scaled", "scaled("),
        ] {
            let text = text("o1", function, typed);
            let body = text.split_once("{\n").unwrap().1;
            assert!(body.contains(call), "{typed}\n{text}");
            assert!(!text.contains("constprop"), "{typed}\n{text}");
        }
        for level in ["o1", "o2", "o3", "os"] {
            let text = text(level, "calls_read", typed);
            assert!(text.contains("Meter::read("), "{level} {typed}\n{text}");
        }
    }
}

/// The constant argument is gone from the call, and the name says why.
#[test]
fn a_call_of_a_copy_says_so() {
    for level in ["o2", "o3", "os"] {
        for typed in [false, true] {
            let show = |function| text(level, function, typed);
            let blend = show("calls_blend");
            let call = ["blend_constprop_0(rdi, rsi)", "blend_constprop_0(a, n)"];
            assert!(
                blend.contains(call[usize::from(typed)]),
                "{level} {typed}\n{blend}"
            );
            let steps = show("calls_steps");
            assert!(
                steps.contains("part::steps_int_constprop_0("),
                "{level} {typed}\n{steps}"
            );
            // The member of the pool, not the pool.
            let scaled = show("calls_scaled");
            assert!(
                scaled.contains("scaled_constprop_0_isra_0("),
                "{level} {typed}\n{scaled}"
            );
        }
    }
}

/// The copy stores to the first place without looking at `count`, which its
/// caller has just cleared: it is another function than the one called after it.
#[test]
fn a_copy_and_its_function_have_two_names() {
    for typed in [false, true] {
        let text = text("o3", "calls_take", typed);
        assert!(text.contains(" take_constprop_0("), "{typed}\n{text}");
        assert!(text.contains(" take("), "{typed}\n{text}");
    }
}

/// The name a text prints finds the copy.
#[test]
fn the_printed_name_finds_the_copy() {
    let store = Store::new();
    for (name, caller) in [
        ("take_constprop_0", "calls_take"),
        ("blend_constprop_0", "calls_blend"),
        ("part::steps_int_constprop_0", "calls_steps"),
        ("scaled_constprop_0_isra_0", "calls_scaled"),
    ] {
        let text = store.run("o3", &["decompile", name, "--text"]);
        assert!(text.contains(&format!(" {name}(")), "{name}\n{text}");
        let callers = store.run("o3", &["callers", name]);
        assert!(callers.contains(caller), "{name}\n{callers}");
        let found = store.run("o3", &["find-function", name]);
        assert!(found.contains(".constprop.0"), "{name}\n{found}");
    }

    let other = image("o2");
    let pair = store.run(
        "o3",
        &[
            "diff",
            other.to_str().unwrap(),
            "--view",
            "pair",
            "--function",
            "blend_constprop_0",
        ],
    );
    let pair: serde_json::Value = serde_json::from_str(&pair).unwrap();
    for side in ["old", "new"] {
        assert_eq!(
            pair["decompilation"][side]["status"], "complete",
            "{side} {pair}"
        );
    }
}

/// A name given to a function without symbols: the copy is found by its printed
/// name, and by the function's, which is the only one of that name.
#[test]
fn a_copy_named_by_hand_is_found_by_both_names() {
    let store = Store::new();
    let found: serde_json::Value =
        serde_json::from_str(&store.run("o1", &["find-function", "calls_read"])).unwrap();
    let address = found["matches"][0]["address"].as_str().unwrap();
    store.run(
        "o1",
        &[
            "annotate",
            "--kind",
            "function_name",
            "--address",
            address,
            "--value",
            "_ZN5Meter5writeEii.constprop.0",
        ],
    );
    for name in ["Meter::write", "Meter::write_constprop_0"] {
        let text = store.run("o1", &["decompile", name, "--text"]);
        assert!(
            text.contains("_ZN5Meter5writeEii.constprop.0("),
            "{name}\n{text}"
        );
    }
}
