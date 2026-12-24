//! `include/zword.h`, which users compile a text with, against the machine:
//! every SSE helper against the compiler's intrinsic for the instruction
//! (`tests/fixtures/zword_header/reference.c`), every x86 integer, flag,
//! condition and string helper against the instruction itself (`check.c`),
//! on random and special inputs with different lanes. An operation the
//! header does not model, or a name that leaves it out, must stop.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

use std::path::Path;
use std::process::Command;

fn runs(compiler: &str) -> bool {
    Command::new(compiler)
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

#[test]
fn every_helper_of_the_header_computes_what_the_machine_does() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let sources = root.join("tests/fixtures/zword_header");
    let directory = std::env::temp_dir().join(format!("zword-header-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let mut compilers = 0;
    for compiler in ["gcc", "clang"] {
        if !runs(compiler) {
            continue;
        }
        compilers += 1;
        for level in ["-O0", "-O2"] {
            let program = directory.join(format!("{compiler}{level}"));
            let built = Command::new(compiler)
                .args([level, "-w", "-std=gnu11", "-msse3", "-mno-red-zone", "-I"])
                .arg(root.join("include"))
                .arg("-I")
                .arg(root.join("benchmarks/replay/native-replay/harness"))
                .arg(sources.join("check.c"))
                .arg(sources.join("reference.c"))
                .arg("-o")
                .arg(&program)
                .output()
                .unwrap();
            assert!(
                built.status.success(),
                "{compiler} {level}:\n{}",
                String::from_utf8_lossy(&built.stderr)
            );
            let run = Command::new(&program).output().unwrap();
            assert!(
                run.status.success(),
                "{compiler} {level}:\n{}",
                String::from_utf8_lossy(&run.stdout)
            );
        }
    }
    let _ = std::fs::remove_dir_all(&directory);
    assert!(compilers > 0, "the test needs gcc or clang");
}
