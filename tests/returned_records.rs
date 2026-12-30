//! Structures of up to eight bytes returned by value under System V, on
//! `tests/fixtures/returned_records`: C++ built by g++ at -O1 and -O2, with
//! its DWARF.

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
