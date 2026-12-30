//! Elements, chosen pointers and addresses given to callees under loaded
//! types, on `tests/fixtures/widened_index` and `tests/fixtures/handed_object`
//! (g++) and `tests/fixtures/pointer_choice` (MSVC), the source beside each.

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

/// C++ has no common type for a `Cat *` and a `Dog *`: one of them is
/// converted, to what the callee takes or to `void *`. A class and its first
/// base, and two pointers to one class, need nothing.
#[test]
fn a_choice_of_two_classes_has_a_type() {
    let scratch = fixtures::Scratch::new("typed-addresses-choice");
    let files = ["choice_o1.dll", "choice_o1.pdb"];
    let text = typed(&scratch.0, "pointer_choice", &files);
    for (function, choice) in [
        ("two_classes", " ? (void *)cats : dogs)"),
        ("two_stored", " ? (void *)cats : dogs;"),
        ("two_returned", " ? (void *)cats : dogs;"),
        ("given_as_one", " ? cats : (struct Cat *)dogs)"),
        (
            "three",
            " ? (void *)cats : (((uint8_t)k & 4) != 0 ? (void *)dogs : bases))",
        ),
        ("read_as", " ? (void *)c : d)"),
        ("first_base", " ? both : bases)"),
        ("same_class", " ? c : cats)"),
    ] {
        let text = text(function, &["--readable"]);
        assert!(
            text.contains(choice),
            "{function}: no `{choice}` in\n{text}"
        );
    }
}

/// A callee takes an `int *`, and what the frame has there is a number of its
/// own: the address is converted. Nothing is for a `void *`, and an object
/// smaller than what the callee may reach is no such thing.
#[test]
fn the_address_of_an_object_is_what_the_callee_takes() {
    let scratch = fixtures::Scratch::new("typed-addresses-object");
    let text = typed(&scratch.0, "handed_object", &["handed.so"]);
    for (function, calls) in [
        ("both", &["count((int *)&", "mix((unsigned int *)&"][..]),
        ("first", &["count((int *)&"]),
        ("word", &["step((const char **)&"]),
        ("any", &["note(&"]),
        ("less", &["whole(&"]),
    ] {
        let text = text(function, &["--readable"]);
        for call in calls {
            assert!(text.contains(call), "{function}: no `{call}` in\n{text}");
        }
    }
}

/// The pointer variable keeps the number the code reads through it.
#[test]
fn a_pointer_copied_to_one_to_a_number_has_a_cast() {
    let scratch = fixtures::Scratch::new("typed-addresses-copy");
    let text = typed(&scratch.0, "handed_object", &["handed.so"]);
    let text = text("joined", &["--readable"]);
    assert!(text.contains(" = (uint64_t *)t;"), "{text}");
}

/// `p ? p : h` where the text has `p` as a number: both are the pointer the
/// function returns.
#[test]
fn a_number_beside_a_pointer_is_one_too() {
    let scratch = fixtures::Scratch::new("typed-addresses-number");
    let text = typed(&scratch.0, "handed_object", &["handed.so"]);
    let text = text("turned", &["--readable"]);
    let returned = text.lines().rfind(|line| line.contains("return ")).unwrap();
    assert!(
        returned.contains(" h : (struct Node *)v") || returned.contains("? (struct Node *)v"),
        "{text}"
    );
}
