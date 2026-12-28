//! Stores into objects of the frame at places not known: on
//! `tests/fixtures/given_strings`, the source beside it.

use std::path::Path;
use std::process::Command;

#[path = "common/native_fixtures.rs"]
mod fixtures;

fn zword(store: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .env("ZWORD_SYMBOL_PATH", "")
        .args(args)
        .arg("--store")
        .arg(store)
        .output()
        .expect("running zword");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{args:?}: {stdout}");
    stdout
}

/// The texts of `functions`, with the PDB loaded if `typed`.
fn texts<const N: usize>(
    test: &str,
    typed: bool,
    readable: bool,
    functions: [&str; N],
) -> [String; N] {
    let scratch = fixtures::Scratch::new(&format!("given-strings-{test}-{typed}-{readable}"));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/given_strings");
    let [dll, pdb] = ["given.dll", "given.pdb"].map(|name| {
        let target = scratch.0.join(name);
        std::fs::copy(source.join(name), &target).unwrap();
        target.to_str().unwrap().to_owned()
    });
    let store = scratch.0.join("store");
    if typed {
        zword(&store, &["types-load", &dll, &pdb]);
    }
    functions.map(|function| {
        let mut args = vec!["decompile", &dll, function, "--text", "--no-pdb"];
        args.extend(readable.then_some("--readable"));
        zword(&store, &args)
    })
}

/// A store at an unknown place of an object of the frame cannot reach the
/// return address without leaving the object: what the text rests on is said,
/// and it is not partial.
#[test]
fn a_store_into_an_object_of_the_frame_leaves_the_function_complete() {
    const CLAUSE: &str = "stores through a frame address stay within the object it starts in";
    for typed in [false, true] {
        for readable in [false, true] {
            let [below, ranked, by_value] =
                texts("stores", typed, readable, ["either", "ranked", "by_value"]);
            for (text, said) in [(&below, false), (&ranked, true), (&by_value, true)] {
                assert!(!text.contains("// partial"), "{text}");
                assert_eq!(text.contains(CLAUSE), said, "{text}");
            }
        }
    }
}
