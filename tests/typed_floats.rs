//! Copies of `float` and `double` members of globals and of objects on the
//! stack, on `tests/fixtures/typed_floats` (see its README). The compilers
//! make them with integer registers; SSE copies every bit of a number, so an
//! assignment of one type is the same copy.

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
    let scratch = fixtures::Scratch::new(&format!("typed-floats-{name}"));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/typed_floats");
    let place = |name: &str| {
        let target = scratch.0.join(name);
        std::fs::copy(source.join(name), &target).unwrap();
        target.to_str().unwrap().to_owned()
    };
    let (dll, pdb, so) = (place("floats.dll"), place("floats.pdb"), place("floats.so"));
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

/// Where `line` is one of `text`'s, without its indentation.
fn line(text: &str, wanted: &str) -> usize {
    (text.lines())
        .position(|line| line.trim() == wanted)
        .unwrap_or_else(|| panic!("no `{wanted}` in {text}"))
}

/// `g_body.place = from;`: the third member is copied by itself. The text of
/// the library g++ built does not name the members of its globals.
#[test]
fn a_member_of_a_global_takes_the_number() {
    let [[to, from], _] = texts("globals", ["to_global", "from_global"]);
    line(&to, "g_body.place.z = from.z;");
    line(&to, "g_body.turn.z = turn.z;");
    line(&from, "body->place.z = g_zero.z;");
}

/// `event.from = body->place;` and back, and from one object to another.
#[test]
fn a_member_of_a_stack_object_takes_the_number() {
    let names = ["to_stack", "from_stack", "on_the_stack"];
    for [to, from, both] in texts("stack", names) {
        for text in [&to, &from, &both] {
            assert!(!text.contains("*(uint32_t*)&"), "{text}");
        }
        assert!(to.contains(" = body->place.z;"), "{to}");
        assert!(from.contains("v.z"), "{from}");
        // The two are variables of their own, or members of the frame.
        let named = both.replace("frame.", "");
        line(&named, "two.z = one.z;");
    }
}

/// The variable that keeps the number over a call is a `float`.
#[test]
fn a_variable_between_two_members_is_a_number() {
    let [[text], _] = texts("variable", ["over_a_call"]);
    let read = line(&text, "float v1 = g_body.turn.z;");
    let call = line(&text, "step();");
    assert!(
        read < call && call < line(&text, "body->size = v1;"),
        "{text}"
    );
}

/// `*(int *)&g_body.size = body->count;`: C would convert the `int`.
#[test]
fn an_integer_in_a_number_stays_bits() {
    let names = ["bits_in", "bits_out", "bits_on_the_stack"];
    let both = texts("bits", names);
    let [into, out, _] = &both[0];
    assert!(into.contains("*(uint32_t*)&g_body.size = "), "{into}");
    assert!(out.contains("*(uint32_t*)&g_body.size;"), "{out}");
    for [_, _, stack] in &both {
        assert!(stack.contains("*(uint32_t*)&v.y = "), "{stack}");
    }
}

/// `event.word = body->word;`: which member of the union it is, nobody says.
/// The object that is `volatile` is not declared so.
#[test]
fn a_union_and_a_volatile_object_stay_bits() {
    for [union, kept] in texts("others", ["of_a_union", "kept_volatile"]) {
        assert!(!union.contains("= body->word.number"), "{union}");
        assert!(!kept.contains("v.z = body->place.z;"), "{kept}");
    }
}
