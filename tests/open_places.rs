//! Places of an argument list a symbol leaves open: on
//! `tests/fixtures/open_places`, built by g++ and MSVC, the source beside it.
//! Headers and calls of one function agree, and list what the ABI passes.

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
                .join("tests/fixtures/open_places")
                .join(file),
            // The store refuses redirected roots.
            store: std::env::temp_dir().canonicalize().unwrap().join(format!(
                "zword-open-places-{}-{}",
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

/// The registers the definition declares.
fn parameters(text: &str) -> Vec<&str> {
    let header = text
        .lines()
        .find(|line| line.ends_with(") {") && !line.starts_with([' ', '/', '}']))
        .or_else(|| text.lines().find(|line| line.ends_with(") {")))
        .unwrap_or_else(|| panic!("{text}"));
    let list = header.split_once('(').unwrap().1;
    list.trim_end_matches(") {")
        .split(", ")
        .map(|parameter| parameter.rsplit([' ', '*']).next().unwrap())
        .collect()
}

/// The line of `text` that calls `callee`, its closing remark cut.
fn call<'a>(text: &'a str, callee: &str) -> &'a str {
    let call = format!("{callee}(");
    let line = text
        .lines()
        .find(|line| line.starts_with(' ') && line.contains(&call))
        .unwrap_or_else(|| panic!("{text}"));
    &line[line.find(&call).unwrap()..]
}

/// `ns::one(unsigned long)` and the static `S::stat(int)` take one
/// parameter; their symbols do not say that there is no `this`. RSI holds
/// what the caller received, or a product it stored: the callees do not
/// read it.
#[test]
fn a_register_in_the_place_of_a_this_is_only_possible() {
    let gcc = Fixture::of("places_gcc.so");
    let text = gcc.text("asks_one");
    assert!(call(&text, "ns::one").starts_with("ns::one(rdi)"), "{text}");
    assert_eq!(parameters(&text), ["rdi", "xmm0"], "{text}");
    let text = gcc.text("asks_static");
    assert!(call(&text, "S::stat").starts_with("S::stat(rdi)"), "{text}");
    // `open` hands its registers to code nobody knows: RSI stays, marked.
    let text = gcc.text("asks_open");
    let list = call(&text, "ns::open");
    assert!(list.starts_with("ns::open(rdi, /*?*/ "), "{text}");
    // A member function has a `this`, and reads both.
    let text = gcc.text("asks_member");
    assert!(
        call(&text, "S::member").starts_with("S::member(rdi, rsi + 1)"),
        "{text}"
    );
}
