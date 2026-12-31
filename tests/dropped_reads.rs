//! A volatile read whose value the source uses for nothing, on
//! `tests/fixtures/dropped_reads`: C++ built by g++ at -O2 and -Os and by MSVC
//! at /O2. The value is left in the register whose low byte or word then holds
//! the result, and the text may leave out the bits above the result only where
//! that leaves out no read.

use std::process::Command;

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

const PE: &str = "dropped_reads/dropped_reads.dll";

#[test]
fn a_function_of_a_narrow_result_keeps_the_reads_of_its_source() {
    for image in [
        "dropped_reads/dropped_reads_o2.so",
        "dropped_reads/dropped_reads_os.so",
        PE,
    ] {
        let store = fixtures::Scratch::new("dropped_reads");
        let mut load = Command::new(env!("CARGO_BIN_EXE_zword"));
        load.env("ZWORD_SYMBOL_PATH", "")
            .arg("types-load")
            .arg(exports::fixture(image))
            .arg("--store")
            .arg(&store.0);
        if image == PE {
            load.arg("--pdb")
                .arg(exports::fixture("dropped_reads/dropped_reads.pdb"));
        }
        assert!(load.output().unwrap().status.success(), "{image}");
        for (function, read) in [
            ("less", "*status"),
            ("one", "*status"),
            ("yes", "*status"),
            ("word", "*status"),
            ("through", "*status"),
            ("member", "port->data"),
            ("element", "status["),
            ("global", "armed"),
            ("global_yes", "armed"),
            ("global_element", "armed_twice"),
        ] {
            for view in [&[][..], &["--readable"][..]] {
                let text = exports::body(&exports::decompile(&store.0, image, function, view));
                // The statements, without the header and the declarations.
                let reads = text
                    .lines()
                    .filter(|line| line.starts_with(' ') && !line.contains("extern "))
                    .any(|line| line.contains(read));
                assert!(reads, "{image} {function} {view:?}\n{text}");
            }
        }
    }
}
