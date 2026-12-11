//! Differential regression check of the decompiled text (tools/difftest):
//! every function of the images in tests/fixtures/difftest (C built with zig
//! cc for x86_64 Linux and Windows at -O0, -O1 and -O2) runs natively and as
//! its decompiled text compiled as C, on the same inputs: every parameter
//! walks its whole edge list (NaN, the infinities, +-0, the integer limits,
//! a zero divisor, ...), then a few seeded random values. The result and
//! every byte of the argument buffers and of the image's writable data are
//! compared.
//!
//! Each difference, each harness limit (a text that cannot run, stops on
//! every input, or returns nothing on a path) and each function's outcome on
//! every input (as a digest) must be what tests/fixtures/difftest/known.txt
//! lists, and every entry there must still occur. So a change in what a text
//! does on any of these inputs shows here, including inside a function that
//! is already known to be wrong; inputs outside the list are not checked.
//! `python3 -I tools/difftest/difftest.py fast --update --zword BIN`
//! rewrites the list once each change is checked. The `--readable` texts
//! are checked the same way against known-readable.txt (`fast --readable`).
//!
//! Needs python3 >= 3.12 and zig 0.17 (the C compiler of the text and the
//! runner; `ZIG` names another binary) on an x86-64 Linux host; elsewhere the
//! test says so and passes. zig keeps its compile cache in ~/.cache/zig (a
//! temporary directory when HOME is unset); zword's store registry goes to a
//! temporary ZWORD_STATE_DIR. `T1_JOBS` sets the number of images run at
//! once (default 2).

use std::process::Command;

fn output(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

#[test]
fn decompiled_text_agrees_with_machine_code() {
    run_fast(false);
}

/// The same check of the `--readable` texts against
/// tests/fixtures/difftest/known-readable.txt: a guess picks among
/// renderings, so it may change how a text reads but not what it computes.
#[test]
fn readable_text_agrees_with_machine_code() {
    run_fast(true);
}

/// The System V images of the fixtures marked `/* t1-raw */` with narrow
/// integer arguments not extended to 32 bits, against
/// tests/fixtures/difftest/known-raw.txt: a text that differs from the
/// machine code there must carry the assumption that callers extend them.
#[test]
fn unextended_arguments_need_the_stated_assumption() {
    run_harness(false, true);
}

fn run_fast(readable: bool) {
    run_harness(readable, false);
}

fn run_harness(readable: bool, raw: bool) {
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        eprintln!("skipped: the harness runs x86-64 code natively on Linux");
        return;
    }
    let python = "import sys; print(int(sys.version_info >= (3, 12)))";
    if output("python3", &["-c", python]).as_deref() != Some("1") {
        eprintln!("skipped: python3 3.12 or later is needed on PATH");
        return;
    }
    let zig = std::env::var("ZIG").unwrap_or_else(|_| "zig".to_owned());
    match output(&zig, &["version"]) {
        Some(v) if v.starts_with("0.17.") => {}
        other => {
            eprintln!("skipped: zig 0.17 is needed ({zig} version: {other:?})");
            return;
        }
    }
    let mut command = Command::new("python3");
    command
        .args(["-I", "tools/difftest/difftest.py", "fast", "--zword"])
        .arg(env!("CARGO_BIN_EXE_zword"))
        .args(readable.then_some("--readable"))
        .args(raw.then_some("--raw"))
        .current_dir(env!("CARGO_MANIFEST_DIR"));
    if raw {
        command.env("T1_SYSV_RAW", "1");
    }
    let cache = std::env::temp_dir().join(format!(
        "difftest-zig-cache-{}-{readable}-{raw}",
        std::process::id()
    ));
    let no_home =
        std::env::var_os("HOME").is_none() && std::env::var_os("ZIG_GLOBAL_CACHE_DIR").is_none();
    if no_home {
        command.env("ZIG_GLOBAL_CACHE_DIR", &cache);
    }
    let result = command.output().expect("python3 runs");
    if no_home {
        let _ = std::fs::remove_dir_all(&cache);
    }
    let stdout = String::from_utf8_lossy(&result.stdout);
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(result.status.success(), "{stdout}{stderr}");
}
