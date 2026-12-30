//! Elements under loaded types, on `tests/fixtures/widened_index` (g++), the
//! source beside it.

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

/// What the function `name` of an image prints, with `flags`.
type Text<'store> = Box<dyn Fn(&str, &[&str]) -> String + 'store>;

/// The texts of the first of `files` of the fixture `directory`, with the
/// types of the last one loaded into `store`.
fn typed<'store>(store: &'store Path, directory: &str, files: &[&str]) -> Text<'store> {
    let from = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(directory);
    let files: Vec<String> = (files.iter())
        .map(|name| from.join(name).to_str().expect("a UTF-8 path").to_owned())
        .collect();
    let mut args = vec!["types-load"];
    args.extend(files.iter().map(String::as_str));
    zword(store, &args);
    let image = files[0].clone();
    Box::new(move |name, flags| {
        let args = [&["decompile", image.as_str(), name, "--text"], flags].concat();
        zword(store, &args)
    })
}

/// `unsigned n = j; s->in[n]` of an `int j`: the code fills the upper half of
/// the register with zeros, and `s->in[j]` would fill it with the sign.
#[test]
fn an_index_is_extended_as_the_code_does() {
    let scratch = fixtures::Scratch::new("typed-addresses-index");
    let text = typed(&scratch.0, "widened_index", &["index.so"]);
    for (function, index) in [
        ("widened", "(uint32_t)j"),
        ("widened_side", "(uint32_t)j"),
        ("widened_short", "(uint16_t)j"),
        ("signed_of_unsigned", "(int32_t)j"),
        ("kept_unsigned", "j"),
    ] {
        for flags in [&[][..], &["--readable"]] {
            let text = text(function, flags);
            for store in ["a = 1;", "c = 2;"] {
                let store = format!("s->in[{index}].{store}");
                assert!(text.contains(&store), "{function}: no `{store}` in\n{text}");
            }
        }
    }
    let kept = text("kept_sign", &["--readable"]);
    assert!(kept.contains("s->in[j].a = 1;"), "{kept}");
}
