//! Checks on the text of the package's own Rust sources.

use std::fs;
use std::path::{Path, PathBuf};

fn rust_sources(directory: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_sources(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

/// A raw NUL byte makes text tools treat a source as binary, so searches
/// and diffs skip it: write `\0` in a literal instead.
#[test]
fn rust_sources_hold_no_nul_bytes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut sources = vec![root.join("build.rs")];
    for directory in ["src", "tests", "benches", "examples"] {
        let path = root.join(directory);
        if path.is_dir() {
            rust_sources(&path, &mut sources);
        }
    }
    assert!(sources.len() > 10);
    let holding: Vec<_> = sources
        .iter()
        .filter(|path| fs::read(path).unwrap().contains(&0))
        .collect();
    assert!(holding.is_empty(), "raw NUL bytes in {holding:?}");
}
