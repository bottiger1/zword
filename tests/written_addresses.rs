//! A register that holds the address of an object, whose low byte, second
//! byte or low word is then written, and an address that is aligned or
//! tagged, on `tests/fixtures/written_addresses`: C++ built by g++ at -O1,
//! -O2 and -Os and by MSVC at /O1. What is then in the register is a
//! combination of the address and a number, not the address of the object
//! that lies there.

use std::process::Command;

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

const ELF: [&str; 3] = [
    "written_addresses/written_addresses_o1.so",
    "written_addresses/written_addresses_o2.so",
    "written_addresses/written_addresses_os.so",
];
const PE: &str = "written_addresses/written_addresses.dll";

/// The code of `function` without its comments, in both views, with and
/// without the types of the debug information.
fn texts(image: &str, function: &str) -> Vec<String> {
    let mut texts = Vec::new();
    for types in [false, true] {
        let store = fixtures::Scratch::new("written_addresses");
        if types {
            let mut load = Command::new(env!("CARGO_BIN_EXE_zword"));
            load.env("ZWORD_SYMBOL_PATH", "")
                .arg("types-load")
                .arg(exports::fixture(image))
                .arg("--store")
                .arg(&store.0);
            if image == PE {
                load.arg("--pdb")
                    .arg(exports::fixture("written_addresses/written_addresses.pdb"));
            }
            assert!(load.output().unwrap().status.success(), "{image}");
        }
        for view in [&[][..], &["--readable"][..]] {
            texts.push(code(&exports::body(&exports::decompile(
                &store.0, image, function, view,
            ))));
        }
    }
    texts
}

/// `text` without its comments.
fn code(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines().filter(|line| !line.starts_with("//")) {
        let mut rest = line;
        while let Some((before, comment)) = rest.split_once("/*") {
            out.push_str(before.trim_end());
            rest = comment.split_once("*/").map_or("", |(_, after)| after);
        }
        out.push_str(rest);
        out.push('\n');
    }
    out
}

/// Each function whose machine code keeps the operation on the address says
/// it as one: the mask and the number of the source.
#[test]
fn an_address_with_a_part_written_stays_one_and_its_part() {
    for image in ELF.into_iter().chain([PE]) {
        for (function, mask, number) in [
            ("byte_passed", "0xffffffffffffff00", "0x41"),
            ("byte_compared", "0xffffffffffffff00", "0x41"),
            ("word_stored", "0xffffffffffff0000", "0x1234"),
            ("second_stored", "0xffffffffffff00ff", "0x4100"),
        ] {
            // MSVC leaves the bits in the mask that the number sets.
            let merged = match function {
                "word_stored" => "0xffffffffffff1234",
                "second_stored" => "0xffffffffffff41ff",
                _ => "0xffffffffffffff41",
            };
            for text in texts(image, function) {
                // `xor al, al` before `or rax, 0x41` writes a zero.
                let text = text.replace(" | 0) | ", " | ");
                assert!(
                    text.contains(&format!("& {mask}) | {number}"))
                        || text.contains(&format!("& {merged}) | {number}")),
                    "{image} {function}\n{text}"
                );
            }
        }
    }
}

#[test]
fn a_tagged_or_aligned_address_names_no_other_object() {
    for image in ELF.into_iter().chain([PE]) {
        for (function, operation) in [
            ("tagged", " | 4"),
            ("flipped", " ^ 2"),
            ("aligned", " & 0xffffffffffffffc0"),
        ] {
            for text in texts(image, function) {
                assert!(text.contains(operation), "{image} {function}\n{text}");
            }
        }
        // An address plus a number is one of the same object.
        for text in texts(image, "inside") {
            assert!(
                !text.contains(" | ") && !text.contains(" & 0x"),
                "{image}\n{text}"
            );
        }
    }
}

/// A function that returns one byte returns the number written there: with
/// the types of the debug information, and by the byte guess without them.
#[test]
fn a_reader_of_the_low_byte_gets_the_number() {
    for image in ELF.into_iter().chain([PE]) {
        for text in &texts(image, "byte_after")[1..] {
            assert!(text.contains("return 0x7f;"), "{image}\n{text}");
        }
    }
    // The conditional of the source, whose default g++ -Os writes to AL
    // over the address of the array.
    let texts = texts("written_addresses/written_addresses_os.so", "byte_of");
    for text in &texts[1..] {
        assert!(text.contains("return 0x41;"), "{text}");
    }
    for text in &texts {
        assert!(!text.contains("letters"), "{text}");
        assert!(text.contains("0x41"), "{text}");
    }
}
