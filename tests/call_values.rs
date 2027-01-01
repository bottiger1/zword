//! What a call gives, read by the next statement, in the readable view: on
//! `tests/fixtures/call_values`, the source beside the images.

use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "common/native_fixtures.rs"]
mod fixtures;

fn zword(store: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .env("ZWORD_SYMBOL_PATH", "")
        .args(args)
        .arg("--store")
        .arg(store)
        .output()
        .expect("running zword");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{args:?}: {stdout}");
    stdout
}

/// An image, and a store that has its PDB if `typed`.
struct Image {
    _scratch: fixtures::Scratch,
    path: String,
    store: PathBuf,
}

impl Image {
    fn new(test: &str, name: &str, typed: bool) -> Self {
        let scratch = fixtures::Scratch::new(&format!("call-values-{test}-{name}-{typed}"));
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/call_values");
        let place = |name: &str| {
            let target = scratch.0.join(name);
            std::fs::copy(source.join(name), &target).unwrap();
            target.to_str().unwrap().to_owned()
        };
        let store = scratch.0.join("store");
        let path = place(name);
        if typed {
            zword(&store, &["types-load", &path, "--pdb", &place("calls.pdb")]);
        }
        Image {
            _scratch: scratch,
            path,
            store,
        }
    }

    fn text(&self, function: &str, readable: bool) -> String {
        let mut args = vec!["decompile", &self.path, function, "--text", "--no-pdb"];
        args.extend(readable.then_some("--readable"));
        zword(&self.store, &args)
    }
}

/// The source compares `(unsigned char)count(s, 7)` and `state(s)`, an
/// `unsigned char`. Without types the register of the call has 64 bits.
#[test]
fn a_condition_has_the_call_and_the_width_of_the_variable() {
    for (name, typed, narrow, state) in [
        (
            "calls.dll",
            false,
            "(uint8_t)count(rcx, 7)",
            "(uint8_t)state(rcx)",
        ),
        (
            "calls.so",
            false,
            "(uint8_t)count(rdi, 7)",
            "(uint8_t)state(rdi)",
        ),
        ("calls.dll", true, "(uint8_t)count(s, 7)", "state(s)"),
    ] {
        let image = Image::new("width", name, typed);
        let text = image.text("narrow", true);
        assert!(
            text.contains(&format!("if ({narrow} == 0)")),
            "{name}: {text}"
        );
        let text = image.text("either", true);
        let equal = format!("if ({state} == 2)");
        let differs = format!("if ({state} != 2)");
        assert!(
            text.contains(&equal) || text.contains(&differs),
            "{name}: {text}"
        );
        // The plain view keeps the line.
        let text = image.text("narrow", false);
        assert!(text.contains(" = count("), "{name}: {text}");
    }
}

/// In the source the counter is read after the call that changes it, and the
/// call of `always` runs before its condition.
#[test]
fn what_the_call_changes_and_a_call_that_always_runs_keep_the_line() {
    for (name, typed) in [
        ("calls.dll", false),
        ("calls.so", false),
        ("calls.dll", true),
    ] {
        let image = Image::new("order", name, typed);
        for function in ["reread", "always"] {
            let text = image.text(function, true);
            assert!(text.contains(" = state("), "{name} {function}: {text}");
            assert!(!text.contains("if (state("), "{name} {function}: {text}");
            assert!(!text.contains(")state("), "{name} {function}: {text}");
        }
    }
}

/// `start` is `r.fd = install(f); return on_open(r.fd);`, where `install` sets
/// the pointer `on_open`, and `beside_global` reads the program's own `v8`.
/// `on_open(install(f))` and `install(f) * v8` may read both too early.
#[test]
fn objects_of_the_program_that_the_call_sets_keep_the_line() {
    for (name, typed) in [
        ("calls.dll", false),
        ("calls.so", false),
        ("calls.dll", true),
    ] {
        let image = Image::new("objects", name, typed);
        for (function, object) in [
            ("start", "on_open"),
            ("start_member", "reader"),
            ("beside_global", "v8"),
            ("handed_global", "v8"),
        ] {
            let text = image.text(function, true);
            assert!(text.contains(" = install("), "{name} {function}: {text}");
            assert!(!typed || text.contains(object), "{name} {function}: {text}");
        }
    }
}
