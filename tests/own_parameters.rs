//! What a header claims: on `tests/fixtures/own_parameters`, built by g++ and MSVC,
//! the source beside it. The expected lists are the source's.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture {
    image: PathBuf,
    store: PathBuf,
}

impl Fixture {
    fn of(file: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self {
            image: Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/own_parameters")
                .join(file),
            // The store refuses redirected roots.
            store: std::env::temp_dir().canonicalize().unwrap().join(format!(
                "zword-own-parameters-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            )),
        }
    }

    fn text(&self, function: &str) -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_zword"))
            .env("ZWORD_SYMBOL_PATH", "")
            .arg("decompile")
            .arg(&self.image)
            .args([function, "--text", "--no-pdb", "--store"])
            .arg(&self.store)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{function}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.store);
    }
}

/// The definition line of a text.
fn header(text: &str) -> &str {
    text.lines()
        .find(|line| line.ends_with(") {") && !line.starts_with([' ', '}']))
        .unwrap_or_else(|| panic!("{text}"))
}

/// `float scale_of(Node *)`, whose callers ignore the number: the line above
/// the header says `void`, so the number the text shows is marked.
#[test]
fn a_number_is_marked_where_the_callers_say_void() {
    let gcc = Fixture::of("own_gcc.so");
    let text = gcc.text("_Z8scale_ofP4Node");
    assert!(text.contains("// return type: inferred void"), "{text}");
    assert!(header(&text).starts_with("/*?*/ float "), "{text}");
    assert!(text.contains("return /*?*/ "), "{text}");
}
