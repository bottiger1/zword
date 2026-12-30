//! The first 4 or 8 bytes of XMM0 read after a call, on
//! `tests/fixtures/typed_call_sizes` (see its README): the call is that number
//! where the callee's prototype returns a `float` or a `double` of that size,
//! and nothing else is.

use std::path::Path;
use std::process::Command;

#[path = "common/native_fixtures.rs"]
mod fixtures;

fn zword(store: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .args(args)
        .arg("--store")
        .arg(store)
        .output()
        .expect("running zword");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{args:?}: {stdout}");
    stdout
}

/// The readable text of `functions` in the library MSVC built (its PDB
/// loaded), and in the one g++ built (its DWARF).
fn texts<const N: usize>(name: &str, functions: [&str; N]) -> [[String; N]; 2] {
    let scratch = fixtures::Scratch::new(&format!("typed-call-sizes-{name}"));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/typed_call_sizes");
    let place = |name: &str| {
        let target = scratch.0.join(name);
        std::fs::copy(source.join(name), &target).unwrap();
        target.to_str().unwrap().to_owned()
    };
    let (dll, pdb, so) = (place("sizes.dll"), place("sizes.pdb"), place("sizes.so"));
    [("dll", &dll, vec![&dll, &pdb]), ("so", &so, vec![&so])].map(|(kind, image, loaded)| {
        let store = scratch.0.join(kind);
        let mut args = vec!["types-load"];
        args.extend(loaded.iter().map(|path| path.as_str()));
        zword(&store, &args);
        functions.map(|function| {
            zword(
                &store,
                &["decompile", image, function, "--text", "--readable"],
            )
        })
    })
}

/// The callees of the fixture, and what the text calls through where g++
/// compares the virtual function with the one it expects.
const CALLEES: [&str; 13] = [
    "one(",
    "wide(",
    "two(",
    "call_one(",
    "call_long(",
    "call_two(",
    "make_one(",
    "make_long(",
    "make_two(",
    "sell_one(",
    "sell_long(",
    "sell_two(",
    "(*v2)(",
];

/// The statements of `text` that give a variable or a member what a call
/// returns.
fn joined(text: &str) -> Vec<&str> {
    (text.lines())
        .map(str::trim)
        .filter(|line| {
            line.split_once(" = ").is_some_and(|(_, value)| {
                let callee = value.split_inclusive('(').next().unwrap_or_default();
                let callee = if value.starts_with("(*v2)(") {
                    "(*v2)("
                } else {
                    callee
                };
                CALLEES.iter().any(|name| callee.ends_with(name))
            })
        })
        .collect()
}

/// `memcpy(&body->part, &value, 4)` of a `float` and `memcpy(&body->mass,
/// &value, 8)` of a `double`: all of the result.
#[test]
fn a_call_is_the_number_it_returns() {
    for texts in texts(
        "same",
        [
            "direct_float_4",
            "direct_double_8",
            "pointer_float_4",
            "pointer_double_8",
            "virtual_float_4",
            "table_float_4",
            "table_double_8",
            "virtual_double_8",
        ],
    ) {
        for text in texts {
            assert_eq!(joined(&text).len(), 1, "{text}");
            assert!(!text.contains("__result_xmm0()"), "{text}");
        }
    }
}

/// The low 4 bytes of a `double`: `float v1 = wide(body, k);` would convert it.
/// MSVC stores all of the number first, `double v1 = wide(body, k);`.
#[test]
fn the_low_half_of_a_double_is_not_the_call() {
    let [dll, so] = texts(
        "half",
        [
            "direct_double_4",
            "pointer_double_4",
            "virtual_double_4",
            "table_double_4",
        ],
    );
    for text in dll {
        for call in joined(&text) {
            assert!(call.starts_with("double "), "{text}");
        }
        assert!(!text.contains("of another type"), "{text}");
    }
    for text in so {
        assert_eq!(joined(&text), [""; 0], "{text}");
        assert!(text.contains("__result_xmm0()"), "{text}");
        assert!(!text.contains("of another type"), "{text}");
    }
}

/// Two `float`s, of which System V returns both in XMM0 (Microsoft x64 returns
/// them in RAX): neither the first nor their 8 bytes are the call.
#[test]
fn two_floats_are_not_one_number() {
    let [_, so] = texts(
        "pair",
        [
            "direct_pair_4",
            "direct_pair_8",
            "pointer_pair_4",
            "pointer_pair_8",
            "virtual_pair_4",
            "table_pair_4",
            "table_pair_8",
            "virtual_pair_8",
        ],
    );
    for text in so {
        assert_eq!(joined(&text), [""; 0], "{text}");
        assert!(text.contains("__result_xmm0()"), "{text}");
        assert!(!text.contains("of another type"), "{text}");
    }
}
