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

/// Without types `--readable` guesses the byte result, and that a function
/// returning nothing on one path has none: the read is there all the same,
/// and in no comment.
#[test]
fn a_guessed_result_keeps_the_reads_of_the_source() {
    for image in ["dropped_reads/dropped_reads_os.so", PE] {
        let store = fixtures::Scratch::new("dropped_reads_untyped");
        for function in [
            "less",
            "one",
            "yes",
            "word",
            "through",
            "member",
            "element",
            "global",
            "global_yes",
            "global_element",
            "leave",
        ] {
            let text = exports::body(&exports::decompile(
                &store.0,
                image,
                function,
                &["--readable"],
            ));
            let reads = text
                .lines()
                .filter(|line| line.starts_with(' ') && !line.contains("extern "))
                .map(without_comments)
                .any(|line| match function {
                    // The store of the other path names `armed`.
                    "leave" => line.contains("[3]") || line.contains("+ 0xc)"),
                    _ => line.contains('*') || line.contains('[') || line.contains("g_"),
                });
            assert!(reads, "{image} {function}\n{text}");
        }
    }
}

/// `mov al, [rdi]` leaves the other bits of RAX alone. They are no part of the
/// read, and nothing in the text declares them.
#[test]
fn a_read_of_a_byte_left_in_the_result_names_no_register_beside_it() {
    for image in ["dropped_reads/dropped_reads_os.so", PE] {
        let store = fixtures::Scratch::new("dropped_reads_byte");
        let text = exports::body(&exports::decompile(
            &store.0,
            image,
            "leave_byte",
            &["--readable"],
        ));
        let code: Vec<String> = text
            .lines()
            .filter(|line| !line.starts_with("//"))
            .map(without_comments)
            .collect();
        let read = code.iter().any(|line| {
            let line = line.trim();
            line.starts_with("(void)*") && line.ends_with(';')
        });
        assert!(read, "{image}\n{text}");
        assert!(
            !code.iter().any(|line| line.contains("rax")),
            "{image}\n{text}"
        );
    }
}

fn without_comments(line: &str) -> String {
    let mut code = String::new();
    let mut rest = line;
    while let Some((before, after)) = rest.split_once("/*") {
        code.push_str(before);
        rest = after.split_once("*/").map_or("", |(_, after)| after);
    }
    code + rest
}
