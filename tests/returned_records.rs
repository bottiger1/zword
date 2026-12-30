//! Structures of up to eight bytes returned by value under System V, on
//! `tests/fixtures/returned_records`: C++ built by g++ at -O1 and -O2, with
//! its DWARF. C converts no integer to a structure, so a function whose
//! header returns one returns the structure of the bits, not the bits.

use std::process::Command;

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

const IMAGES: [&str; 2] = [
    "returned_records/returned_records_o1.so",
    "returned_records/returned_records_o2.so",
];

/// The readable text of each function under the types of the DWARF.
fn typed(image: &str, functions: &[&str]) -> Vec<String> {
    let store = fixtures::Scratch::new("returned_records");
    let loaded = Command::new(env!("CARGO_BIN_EXE_zword"))
        .env("ZWORD_SYMBOL_PATH", "")
        .arg("types-load")
        .arg(exports::fixture(image))
        .arg("--store")
        .arg(&store.0)
        .output()
        .unwrap();
    assert!(loaded.status.success(), "{image}");
    functions
        .iter()
        .map(|function| {
            exports::body(&exports::decompile(
                &store.0,
                image,
                function,
                &["--readable"],
            ))
        })
        .collect()
}

#[test]
fn a_structure_in_rax_is_returned_as_one() {
    for image in IMAGES {
        for (function, record, returns) in [
            ("swapped", "Pair", 1),
            ("picked", "Pair", 1),
            ("chosen", "Pair", 2),
            ("cut", "Small", 1),
            ("mixed", "Mixed", 1),
            ("made", "Mixed", 1),
        ] {
            let text = &typed(image, &[function])[0];
            assert!(
                text.contains(&format!("struct {record} {function}(")),
                "{image}\n{text}"
            );
            let form = format!("__builtin_bit_cast(struct {record}, ");
            let values: Vec<&str> = text
                .lines()
                .filter(|line| !line.starts_with("//"))
                .filter_map(|line| line.split_once("return "))
                .map(|(_, value)| value.strip_prefix("/*?*/ ").unwrap_or(value))
                .collect();
            assert_eq!(values.len(), returns, "{image}\n{text}");
            for value in values {
                assert!(value.starts_with(&form), "{image}\n{text}");
            }
        }
        // `{-1, 0}`: the bits of `-1` as an `int`, and nothing above them.
        let text = &typed(image, &["chosen"])[0];
        assert!(
            text.contains("__builtin_bit_cast(struct Pair, (uint64_t)(0xffffffff));"),
            "{image}\n{text}"
        );
    }
}

/// `return swapped(a, a + 1);` gives what the callee returns, and two floats
/// come back in XMM0, whose text says so.
#[test]
fn what_is_no_integer_is_not_converted() {
    for image in IMAGES {
        for text in typed(image, &["handed_on", "both"]) {
            assert!(!text.contains("__builtin_bit_cast"), "{image}\n{text}");
        }
    }
}

/// `raised(halved(number, count), 1)`: the result of the inner call is the
/// `float` the outer one takes, whatever variable holds it.
#[test]
fn a_float_handed_from_call_to_call_stays_one() {
    for image in IMAGES {
        let text = &typed(image, &["chained"])[0];
        assert!(text.contains("float chained("), "{image}\n{text}");
        assert_eq!(
            text.matches('(').count(),
            text.matches(')').count(),
            "{image}\n{text}"
        );
        let call = text.split_once("raised(").expect("the call").1;
        // `?`: whether `count` is handed on is not known.
        let call = call.strip_prefix("?, ").unwrap_or(call);
        let first = call.split_once(',').expect("two arguments").0;
        let first = first.strip_prefix("/*float*/ ").unwrap_or(first);
        assert!(
            text.contains(&format!("float {first} = halved("))
                || first.starts_with("_mm_cvtss_f32((__m128)")
                || first.starts_with("halved("),
            "{image}\n{text}"
        );
    }
}

/// `made(count, number)`: the header's `number` is the register, of which
/// `made` takes the `float`.
#[test]
fn a_stated_float_parameter_takes_the_low_lane() {
    for image in IMAGES {
        let text = &typed(image, &["made_again"])[0];
        assert!(
            text.contains("made(count, /*float*/ _mm_cvtss_f32((__m128)number));")
                || text.contains("float number") && text.contains("made(count, number);"),
            "{image}\n{text}"
        );
    }
}
