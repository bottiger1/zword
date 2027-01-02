//! What a call lists where registers hold values no argument put there: on
//! `tests/fixtures/possible_arguments`, built by g++ and MSVC, the source
//! beside it. Every call lists what the source passes; what it does not
//! pass stands in a note, or nowhere once the callee is known to take
//! nothing there. A header lists the source's parameters.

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
                .join("tests/fixtures/possible_arguments")
                .join(file),
            // The store refuses redirected roots.
            store: std::env::temp_dir().canonicalize().unwrap().join(format!(
                "zword-possible-arguments-{}-{}",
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
        .map(|parameter| {
            parameter
                .trim_end_matches(" /*~*/")
                .rsplit([' ', '*'])
                .next()
                .unwrap()
        })
        .collect()
}

/// `text` without its comments.
fn plain(text: &str) -> String {
    let mut plain = String::new();
    for line in text.lines().filter(|line| !line.starts_with("//")) {
        let mut rest = line;
        while let Some((before, after)) = rest.split_once("/*") {
            plain.push_str(before);
            rest = after.split_once("*/").unwrap().1;
        }
        plain.push_str(rest);
        plain.push('\n');
    }
    plain
}

/// `mixed(double, u64, float)`: XMM0, RDX and XMM2 under Microsoft x64; R8
/// is no parameter, and nothing passes it. Under System V the integer comes
/// in RDI, the numbers in XMM0 and XMM1.
#[test]
fn a_header_lists_the_register_the_text_reads() {
    let text = Fixture::of("possible.dll").text("mixed");
    assert_eq!(parameters(&text), ["xmm0", "rdx", "xmm2"], "{text}");
    assert!(!plain(&text).contains("r8"), "{text}");
    // `less(n, d)` takes no more.
    assert!(plain(&text).contains("(rdx,  xmm0)"), "{text}");
    let text = Fixture::of("possible_gcc.so").text("mixed");
    assert_eq!(parameters(&text), ["rdi", "xmm0", "xmm1"], "{text}");
    let plain = plain(&text);
    assert!(plain.contains("less(rdi,  xmm0)"), "{text}");
    assert!(!plain.contains("rsi") && !plain.contains("rdx"), "{text}");
    // The symbols of `less(u64, double)` say it takes no second number: the
    // copy of `d` in XMM2, set for `take`, is none that is missing there.
    assert!(
        !text.contains("floating-point call argument is not rendered"),
        "{text}"
    );
}

/// `any(a, b)` through a pointer: two arguments. What the third position
/// holds, the address of `state` (g++) or `b` itself (MSVC), had another
/// use; nothing proves it is no argument, so a note names it.
#[test]
fn an_argument_only_possible_stands_in_a_note() {
    for (file, rest) in [
        ("possible_gcc.so", "/* rdx=0x4000? */)"),
        ("possible.dll", "/* r8, r9=rcx? */)"),
    ] {
        let text = Fixture::of(file).text("through");
        let call = text.lines().find(|line| line.contains("return")).unwrap();
        assert!(call.contains(rest), "{text}");
        assert!(!call.contains("?)"), "{text}");
        let plain = plain(call);
        assert_eq!(plain.matches(',').count(), 1, "{text}");
    }
    let text = Fixture::of("possible_gcc.so").text("_Z8hands_onPFiiiEi");
    assert!(text.contains("(rsi, 7 /* rdx=0x4000? */)"), "{text}");
    // Its symbol lists two parameters: nothing it received is in RCX.
    assert_eq!(parameters(&text), ["rdi", "rsi"], "{text}");
    assert!(!text.contains(", ?)"), "{text}");
}

/// The symbols `nothing()` and `first(int)` say where their lists end.
#[test]
fn a_call_ends_where_the_symbol_of_the_callee_does() {
    let gcc = Fixture::of("possible_gcc.so");
    let text = gcc.text("_Z12asks_nothingii");
    assert!(text.contains("nothing() + (uint32_t)rsi"), "{text}");
    assert!(!text.contains("(?)"), "{text}");
    let text = gcc.text("_Z10asks_firstiii");
    assert!(text.contains("first(rdi)"), "{text}");
}
