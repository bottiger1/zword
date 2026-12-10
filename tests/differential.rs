//! Differential testing of the decompiled text (tools/difftest): every
//! function of the images in tests/fixtures/difftest (C built with zig cc for
//! x86_64 Linux and Windows at -O0, -O1 and -O2) runs natively and as its
//! decompiled text compiled as C, on the same edge and seeded inputs; the
//! results and every byte of memory the function can reach must agree.
//!
//! A disagreement, or a text the harness cannot run, must be one
//! tests/fixtures/difftest/known.txt lists, and every entry there must still
//! occur, so a change that breaks a text or fixes a listed one shows here.
//! `python3 -I tools/difftest/difftest.py fast --update --zword BIN`
//! rewrites the list once each change is checked.
//!
//! Needs python3 and zig (the C compiler of the text and the runner) on an
//! x86-64 Linux host; elsewhere the test says so and passes.

use std::process::Command;

fn available(program: &str, arg: &str) -> bool {
    Command::new(program)
        .arg(arg)
        .output()
        .is_ok_and(|o| o.status.success())
}

#[test]
fn decompiled_text_agrees_with_machine_code() {
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        eprintln!("skipped: the harness runs x86-64 code natively on Linux");
        return;
    }
    if !available("python3", "--version") || !available("zig", "version") {
        eprintln!("skipped: python3 and zig are needed on PATH");
        return;
    }
    let output = Command::new("python3")
        .args(["-I", "tools/difftest/difftest.py", "fast", "--zword"])
        .arg(env!("CARGO_BIN_EXE_zword"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stdout}{stderr}");
}
