//! Pseudocode of the exports of a checked-in image, through the CLI.
#![allow(dead_code)]

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use serde_json::Value;

pub fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// The `decompile` answer for `function` (a name or an address) of `image`.
pub fn decompile(store: &Path, image: &str, function: &str, more: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .arg("decompile")
        .arg(fixture(image))
        .arg(function)
        .args(more)
        .arg("--store")
        .arg(store)
        .output()
        .expect("running zword");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{image} {function}: {stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_str(stdout.trim())
        .unwrap_or_else(|error| panic!("{image} {function}: invalid JSON ({error}): {stdout}"))
}

/// The function's own text, without the landing pads shown after it.
pub fn body(answer: &Value) -> String {
    let text = answer["pseudocode"].as_str().expect("pseudocode");
    text.split("// landing pad ").next().unwrap().to_owned()
}
