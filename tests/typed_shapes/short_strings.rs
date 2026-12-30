//! String literals of one character or none: on `tests/fixtures/short_strings`,
//! the sources beside it.

use std::path::Path;
use std::process::Command;

use super::fixtures;

/// The texts of the functions `names`, without their comment lines, for each
/// of the two libraries. The PDB is loaded if `typed`.
fn texts(test: &str, view: (bool, bool), names: &[&str]) -> Vec<Vec<String>> {
    texts_of("strings", test, view, names)
}

/// The same for the two libraries `library`.
fn texts_of(
    library: &str,
    test: &str,
    (typed, readable): (bool, bool),
    names: &[&str],
) -> Vec<Vec<String>> {
    let scratch = fixtures::Scratch::new(&format!("short-strings-{test}-{typed}-{readable}"));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/short_strings");
    let run = |store: &Path, args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_zword"))
            .env("ZWORD_SYMBOL_PATH", "")
            .args(args)
            .arg("--store")
            .arg(store)
            .output()
            .expect("running zword");
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(output.status.success(), "{args:?}: {text}");
        text
    };
    let one = |level: &str| {
        let place = |kind: &str| {
            let name = format!("{library}_{level}.{kind}");
            let target = scratch.0.join(&name);
            std::fs::copy(source.join(&name), &target).unwrap();
            target.to_str().unwrap().to_owned()
        };
        let store = scratch.0.join(level);
        let dll = place("dll");
        if typed {
            run(&store, &["types-load", &dll, &place("pdb")]);
        }
        let text = |name: &&str| {
            let mut args = vec!["decompile", &dll, name, "--text", "--no-pdb"];
            args.extend(readable.then_some("--readable"));
            let text = run(&store, &args);
            let code = text.lines().filter(|line| !line.starts_with("//"));
            code.collect::<Vec<_>>().join("\n")
        };
        names.iter().map(text).collect()
    };
    ["o1", "o2"].map(one).into()
}

/// The literal stands apart from what is before it: its address is no end.
#[test]
fn a_literal_that_stands_apart_is_shown() {
    let shown: [(&str, &[&str]); 7] = [
        ("one_character", &["put(\"0\", "]),
        ("counted_two", &["counted(\"G\", 2)"]),
        (
            "escapes",
            &[
                "put(\"\\\"\", ",
                "put(\"\\\\\", ",
                "put(\"\\n\", ",
                "put(\"%\", ",
                "put(\"\\?\", ",
                "put(\"'\", ",
            ],
        ),
        ("in_place_of_null", &[" != 0 ? name : \"-\""]),
        ("twice", &["put(\"t\", n)", "put(\"t\", n + 1)"]),
        // It stands behind a literal of two bytes.
        ("behind_array", &["put(\"5\", "]),
        // Of the object without debug information.
        ("plain_behind", &["put(\"Z\", "]),
    ];
    let names = shown.map(|(name, _)| name);
    for library in texts("shown", (true, true), &names) {
        for ((_, parts), text) in shown.iter().zip(library) {
            for part in *parts {
                assert!(text.contains(part), "{part}:\n{text}");
            }
            assert!(!text.contains("&g_"), "{text}");
        }
    }
    // Nothing says so without the PDB, and the other view has the address.
    for view in [(false, true), (false, false), (true, false)] {
        for library in texts("kept", view, &names) {
            for text in library {
                assert!(text.contains("&g_"), "{text}");
            }
        }
    }
}

/// What has the address of a literal but is not one, or is one of another
/// kind or size.
#[test]
fn an_address_that_may_be_something_else_stays() {
    let kept = [
        // The end of a literal, where the next one starts, and that one too.
        "literal_and_end",
        "behind_it",
        "literal_end",
        "behind_that",
        // The end of an array of an object without debug information.
        "plain_end",
        // Not text, not `char`, or more bytes than up to the first NUL.
        "control",
        "not_text",
        "wide_one",
        "wide_none",
        "only_nul",
        "unsigned_bytes",
        "as_data",
        // Given back: what the caller compares it with is not known.
        "given_back",
    ];
    for library in texts("other", (true, true), &kept) {
        for (name, text) in kept.iter().zip(library) {
            assert!(text.contains("&g_"), "{name}:\n{text}");
            for literal in [
                "\"+\"", "\"7\"", "\"3\"", "\"Z\"", "\"w\"", "\"\"", "\"u\"", "\"v\"",
            ] {
                let given = [format!("({literal}"), format!(", {literal}")];
                let given = given.iter().any(|given| text.contains(given));
                assert!(!given, "{name}:\n{text}");
            }
        }
    }
    let names = ["goes_on", "number", "changed", "array_end"];
    for library in texts("others", (true, true), &names) {
        for (name, text) in names.iter().zip(library) {
            for literal in ["(\"k\"", "(\"1\"", "(\"9\"", ", \"5\"", ", \"first\""] {
                assert!(!text.contains(literal), "{name}:\n{text}");
            }
        }
    }
}

/// `name ? name : ""`: what is in place of a null pointer is no end of the
/// literal before it, if the function has no address in that one.
#[test]
fn an_empty_literal_in_place_of_null_is_shown() {
    let names = ["null_is_empty", "null_is_the_end", "null_is_array_end"];
    for library in texts("null", (true, true), &names) {
        let [empty, end, array] = library.try_into().unwrap();
        assert!(empty.contains(" != 0 ? name : \"\")"), "{empty}");
        assert!(!empty.contains("&g_"), "{empty}");
        assert!(end.contains("\"eight c\", "), "{end}");
        assert!(end.contains("&g_"), "{end}");
        assert!(array.contains("&g_"), "{array}");
        assert!(!array.contains(" : \""), "{array}");
    }
}

/// `label->name = "6"; same("6") == label->name` compares one object with
/// itself: the text does not have the address once and the literal once.
#[test]
fn an_address_that_is_a_value_too_stays() {
    for library in texts("value", (true, true), &["compared", "compared_here"]) {
        for (text, literal) in library.iter().zip(["(\"6\"", "(\"8\""]) {
            assert_eq!(text.matches("&g_").count(), 2, "{text}");
            assert!(!text.contains(literal), "{text}");
        }
    }
}

/// `between("|", "|" + 1)` and `between("H", "H" + 2)`: start and end are of
/// one object, so the start stays the address where the end is one.
#[test]
fn a_literal_whose_end_is_used_stays_an_address() {
    let kept = [
        ("view_ends", "\"|\""),
        ("begin_and_end", "\"G\""),
        ("begin_and_behind", "\"H\""),
        ("ends_and_text", "\"J\""),
        ("end_stored", "\"S\""),
        ("end_given_back", "\"K\""),
        ("end_compared", "\"E\""),
    ];
    for library in texts_of("ends", "ends", (true, true), &kept.map(|(name, _)| name)) {
        for ((name, literal), text) in kept.iter().zip(library) {
            assert!(
                text.contains(&format!("/* {literal} */")),
                "{name}:\n{text}"
            );
            let bare = text.replace(&format!("/* {literal} */"), "");
            assert!(!bare.contains(literal), "{name}:\n{text}");
        }
    }
    for library in texts_of("ends", "no-end", (true, true), &["no_end"]) {
        assert!(library[0].contains("put(\"N\", "), "{}", library[0]);
    }
}

/// `to ? to : KEY + sizeof KEY` is the address of the `""` behind it. Where the
/// constant is no argument, the text says so, whatever becomes of the value.
#[test]
fn an_end_in_place_of_null_that_is_compared_stays_an_address() {
    let kept = [
        "last_of",
        "walk_call",
        "far_from",
        "kept_end",
        "same_end",
        "equal_chosen",
        "equal_and",
        "equal_or",
        "stored_if",
        "read_before",
    ];
    for library in texts_of("ends", "compared", (true, true), &kept) {
        for (name, text) in kept.iter().zip(library) {
            assert!(text.contains("&g_"), "{name}:\n{text}");
            assert!(
                !text.replace("/* \"\" */", "").contains("\"\""),
                "{name}:\n{text}"
            );
        }
    }
    for library in texts_of("ends", "passed", (true, true), &["empty"]) {
        assert!(
            library[0].contains(" != 0 ? from : \"\")"),
            "{}",
            library[0]
        );
    }
}
