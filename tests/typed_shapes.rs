//! Statements as the source has them, with a PDB loaded: on
//! `tests/fixtures/typed_shapes`, the source beside it.

use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "common/native_fixtures.rs"]
mod fixtures;
#[path = "typed_shapes/short_strings.rs"]
mod short_strings;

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

struct Library {
    scratch: fixtures::Scratch,
    dll: String,
    store: PathBuf,
}

/// The library, and a store that has its PDB if `typed`.
fn library(test: &str, typed: bool) -> Library {
    let scratch = fixtures::Scratch::new(&format!("typed-shapes-{test}"));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/typed_shapes");
    let place = |name: &str| {
        let target = scratch.0.join(name);
        std::fs::copy(source.join(name), &target).unwrap();
        target.to_str().unwrap().to_owned()
    };
    let store = scratch.0.join("store");
    let dll = place("shapes.dll");
    if typed {
        zword(&store, &["types-load", &dll, &place("shapes.pdb")]);
    }
    Library {
        scratch,
        dll,
        store,
    }
}

impl Library {
    /// The text of `function`, without its comment lines.
    fn text(&self, function: &str, readable: bool) -> String {
        assert!(self.scratch.0.exists());
        let mut args = vec!["decompile", &self.dll, function, "--text", "--no-pdb"];
        args.extend(readable.then_some("--readable"));
        zword(&self.store, &args)
            .lines()
            .filter(|line| !line.starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// The table is entered with `kind_of(item) - 12`, which the code has a dead
/// copy of. The cases are the enumerators, and the values below the lowest go
/// where they go in the source, to the end.
#[test]
fn the_cases_of_a_switch_are_the_enumerators() {
    let text = library("cases", true).text("starts", true);
    for part in [
        "uint32_t v1 = kind_of(item);",
        "switch (v1) {",
        "case KIND_FIRST:",
        "case KIND_SECOND: case KIND_FIFTH:",
        "case KIND_THIRD:",
        "case KIND_FOURTH:",
        "default:\n        return false;",
    ] {
        assert!(text.contains(part), "{part}:\n{text}");
    }
    assert!(!text.contains("- 0xc"), "{text}");
    // Without types, by number.
    let text = library("cases-untyped", false).text("starts", true);
    for part in ["case 0xc:", "case 0xd: case 0x10:", "case 0xe:"] {
        assert!(text.contains(part), "{part}:\n{text}");
    }
    assert!(!text.contains("- 0xc"), "{text}");
}

/// A PDB says that a literal of one character is at the address passed to a
/// `char *` parameter, from a direct call and one through a member. The
/// readable view has the literal where nothing ends at its address, and a
/// comment for the empty one, which stands right behind another literal.
#[test]
fn a_parameter_of_characters_is_given_the_literal() {
    let library = library("strings", true);
    for readable in [false, true] {
        let text = library.text("short_strings", readable);
        assert!(text.contains("put(\"%d\""), "{text}");
        for (call, literal) in [("put(", "0"), ("put(", ""), ("item->print(", "1")] {
            let given = text.contains(&format!("{call}\"{literal}\""));
            assert_eq!(given, readable && !literal.is_empty(), "{text}");
            let said = text.lines().any(|line| {
                line.contains(&format!("{call}&g_"))
                    && line.contains(&format!("/* \"{literal}\" */"))
            });
            assert_eq!(said, readable && literal.is_empty(), "{text}");
        }
        // Its bytes are a number's, `0x32`, and it has a name.
        let text = library.text("no_strings", readable);
        assert!(text.contains("keep(&number_table[1], 4"), "{text}");
    }
}

/// The same bytes are `"A"` and `L"A"`: a wide string is no literal of
/// characters of one byte, wherever it stands. A format says which it reads.
#[test]
fn a_wide_string_is_no_narrow_literal() {
    let library = library("wide", true);
    for readable in [false, true] {
        for (function, letters) in [("wide_strings", &["A", "B"][..]), ("wide_result", &["C"])] {
            let text = library.text(function, readable);
            for letter in letters {
                assert!(!text.contains(&format!("\"{letter}\"")), "{text}");
            }
            assert!(text.contains("&g_"), "{text}");
        }
        let text = library.text("formats", readable);
        assert!(text.contains("\"D\""), "{text}");
        assert!(!text.contains("\"E\""), "{text}");
        // A number beside a format counts nothing of it.
        assert!(text.contains("report(\"%c%p\""), "{text}");
    }
}

/// The address of an array is another than a literal's, wherever the function
/// has it.
#[test]
fn a_compared_array_is_no_literal() {
    for (test, typed) in [("array", true), ("array-untyped", false)] {
        let library = library(test, typed);
        for readable in [false, true] {
            let text = library.text("is_none", readable);
            let passed = text.lines().filter(|line| line.contains("hash_of("));
            for line in passed {
                assert!(!line.contains("hash_of(\"none\""), "{text}");
            }
        }
    }
}

/// A `char *` with a size need not end at its first NUL: `hash_of("ab\0cd",
/// 5)` is not `hash_of("ab", 5)`, which reads past the literal.
#[test]
fn a_string_that_goes_on_is_no_literal() {
    for (test, typed) in [("counted", true), ("counted-untyped", false)] {
        let library = library(test, typed);
        for readable in [false, true] {
            let text = library.text("counted", readable);
            // The address may have the string in a comment.
            let code: String = text
                .split("/*")
                .enumerate()
                .fold(String::new(), |code, part| {
                    let rest = part.1.split_once("*/").map_or(part.1, |(_, rest)| rest);
                    code + if part.0 == 0 { part.1 } else { rest }
                });
            // `hash_of("abc\0def", 8)` may show as `"abc"`: what follows the
            // NUL stands where the linker puts the next literal.
            for cut in ["a", "", "ab", "K"] {
                assert!(!code.contains(&format!("\"{cut}\"")), "{cut}:\n{text}");
            }
            assert!(code.contains("\"size\""), "{text}");
            // The PDB's symbol says that it has the two bytes counted.
            assert_eq!(code.contains("\"F\""), typed && readable, "{text}");
        }
    }
}

/// The NUL of `"hello"` is the end of that string for `between(p, p + 5)`, and
/// an empty literal is another object. Of `"a\0b"` a callee that takes its size
/// from a variable, or that ends at two NULs, reads more than `"a"`.
#[test]
fn a_char_pointer_alone_is_no_literal() {
    for (test, typed) in [("ends", true), ("ends-untyped", false)] {
        let library = library(test, typed);
        for readable in [false, true] {
            let ends = library.text("ends", readable);
            let uncounted = library.text("uncounted", readable);
            for text in [&ends, &uncounted] {
                for cut in ["", "a"] {
                    assert!(!text.contains(&format!("(\"{cut}\"")), "{text}");
                    assert!(!text.contains(&format!(" \"{cut}\"")), "{text}");
                }
            }
            assert!(ends.contains("between(\"hello\""), "{ends}");
            let passed = |name: &str| ends.matches(name).count();
            assert!(passed("between(") == 3 && passed("&g_") == 4, "{ends}");
            // The PDB has the symbol of a literal of two bytes there, and
            // what is before it ends three bytes before.
            assert_eq!(
                uncounted.contains("hash_of(\"G\","),
                typed && readable,
                "{uncounted}"
            );
        }
    }
}

/// What stands for a null string is an address, which may be an array's end;
/// in the readable view the literal the PDB has there, which stands behind
/// another literal that the function does not have.
#[test]
fn what_stands_for_a_null_string_is_the_literal() {
    for (test, typed) in [("default", true), ("default-untyped", false)] {
        let library = library(test, typed);
        for readable in [false, true] {
            let text = library.text("default_string", readable);
            assert!(!text.contains(": (uint64_t)\"\""), "{text}");
            assert!(!text.contains(" /* \"\" */"), "{text}");
            let shown = text.matches(" : \"\")").count();
            // Both are in place of a `const char *`, which the function called
            // returns: `keep(other ? other : "", 1)`.
            assert_eq!(shown, 2 * usize::from(typed && readable), "{text}");
            // The PDB has the names, the default view numbers them.
            let names: &[&str] = match readable {
                true => &["name", "other"],
                false => &["v"],
            };
            let declared: usize = (names.iter())
                .map(|name| text.matches(&format!("const char *{name}")).count())
                .sum();
            assert_eq!(declared, 2 * usize::from(typed), "{text}");
        }
    }
}

/// A test, a read and a store of all bits of one bit-field are the member's.
#[test]
fn the_bits_of_a_field_are_the_member() {
    let library = library("bits", true);
    for readable in [false, true] {
        // The exact view marks each argument it inferred.
        let text = library.text("tests", readable);
        let text = text.replace(" /* arguments inferred */", "");
        for part in [
            "if (item->active != 0) work(1);",
            "if (item->visible == 0) work(2);",
            "if (item->level == 5) work(3);",
            "if (item->count > 0x64) work(4);",
            "if (item->active != 0 && item->locked != 0) work(5);",
            "if (item->green != 0) work(6);",
            "item->mode;",
        ] {
            assert!(text.contains(part), "{part}:\n{text}");
        }
        let text = library.text("stores", readable);
        for part in [
            "item->active = 1;",
            "item->visible = 0;",
            "item->count = 0x4d;",
            "item->green = 1;",
        ] {
            assert!(text.contains(part), "{part}:\n{text}");
        }
        // The value of a signed field, whose bits are not, is no such test.
        let text = library.text("signed_field", readable);
        assert!(!text.contains("item->side"), "{text}");
    }
}
