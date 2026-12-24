//! What stands at a place of a call, on `tests/fixtures/typed_places` (see
//! its README): a local array where a stack argument would be, and a number
//! whose integer register holds something else. `tests/fixtures/typed_live`
//! has a number the text does know.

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

/// The library in `scratch`, and a store that has its PDB if `typed`.
fn image(scratch: &fixtures::Scratch, typed: bool) -> (String, std::path::PathBuf) {
    library(scratch, "places", typed)
}

fn library(scratch: &fixtures::Scratch, name: &str, typed: bool) -> (String, std::path::PathBuf) {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/typed_{name}"));
    let place = |name: &str| {
        let target = scratch.0.join(name);
        std::fs::copy(source.join(name), &target).unwrap();
        target.to_str().unwrap().to_owned()
    };
    let store = scratch.0.join("store");
    let dll = place(&format!("{name}.dll"));
    if typed {
        zword(
            &store,
            &["types-load", &dll, &place(&format!("{name}.pdb"))],
        );
    }
    (dll, store)
}

/// The body of `function`, without its comment lines.
fn body(store: &Path, dll: &str, function: &str, flags: &[&str]) -> String {
    let mut args = vec!["decompile", dll, function, "--text"];
    args.extend(flags);
    zword(store, &args)
        .lines()
        .filter(|line| !line.starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `first` is at `rsp - 0x48` and read by an index the code adds to the
/// frame pointer, `rsp - 8`. Its four numbers are stored in the slot a fifth
/// argument of the calls after it would have, but they are no argument.
#[test]
fn an_array_in_the_slot_of_an_argument_is_stored() {
    for typed in [true, false] {
        let scratch = fixtures::Scratch::new(&format!("typed-places-slots-{typed}"));
        let (dll, store) = image(&scratch, typed);
        let text = body(&store, &dll, "pick", &[]);
        assert!(text.contains(" * 4 - 0x40)"), "{text}");
        let stored = text.find("*(uint128_t*)(rsp - 0x48) = ").expect(&text);
        assert!(stored < text.find(" * 4 - 0x40)").unwrap(), "{text}");
    }
}

/// The `float` of these calls is in the XMM register of its position, whose
/// value the text does not know; the integer register holds the caller's
/// structure or is not set.
#[test]
fn a_number_is_not_what_its_integer_register_holds() {
    let scratch = fixtures::Scratch::new("typed-places-numbers");
    let (dll, store) = image(&scratch, true);
    for (function, call) in [
        ("in_place", "same(/*xmm0*/ ?, s)"),
        ("unread", "left(s, /*xmm1*/ ?, "),
        ("own", "left(s, /*xmm1*/ ?, "),
    ] {
        for flags in [&[][..], &["--readable"]] {
            let text = body(&store, &dll, function, flags);
            assert!(text.contains(call), "{text}");
        }
    }
    // The declaration of a function is no call of it.
    let text = body(&store, &dll, "half", &[]);
    assert!(
        text.contains("half(float x, float y, struct S *s) {"),
        "{text}"
    );
}

/// `(int)fabsf(...)`, of a product whose register keeps the upper lanes of
/// what both sides of the branch before it left.
#[test]
fn a_number_without_its_sign_is_converted_as_a_number() {
    for typed in [true, false] {
        let scratch = fixtures::Scratch::new(&format!("typed-places-sign-{typed}"));
        let (dll, store) = image(&scratch, typed);
        let text = body(&store, &dll, "whole", &[]);
        let returned = text
            .lines()
            .find(|line| line.trim_start().starts_with("return"))
            .expect(&text);
        assert!(returned.contains("(int32_t)(fabsf("), "{text}");
        assert!(!text.contains("__float_bits"), "{text}");
        assert!(!text.contains("g_"), "{text}");
    }
}

/// `show` passes its own `float` on in XMM2, which the text knows, also
/// where another note stands before the register's name.
#[test]
fn a_number_the_text_knows_stays_the_argument() {
    let scratch = fixtures::Scratch::new("typed-live");
    let (dll, store) = library(&scratch, "live", true);
    for flags in [&[][..], &["--readable"]] {
        let text = body(&store, &dll, "show", flags);
        let call = text
            .lines()
            .find(|line| line.contains("Effect::create("))
            .expect(&text);
        assert!(call.contains("delay"), "{text}");
        assert!(!call.contains("*/ ?"), "{text}");
    }
}
