//! A variable the code converts to one class again and again, on
//! `tests/fixtures/typed_one_class` (see its README): it is declared as a
//! pointer to that class.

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
    let scratch = fixtures::Scratch::new(&format!("typed-one-class-{name}"));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/typed_one_class");
    let place = |name: &str| {
        let target = scratch.0.join(name);
        std::fs::copy(source.join(name), &target).unwrap();
        target.to_str().unwrap().to_owned()
    };
    let (dll, pdb, so) = (
        place("classes.dll"),
        place("classes.pdb"),
        place("classes.so"),
    );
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

/// `Crate *crate = (Crate *)find(index);`, where `find` returns an `Item *`
/// and `Crate` begins with an `Item`: the members the value is shown to have
/// stand without a conversion. `crate->extra`, at 0x50, is none of an `Item`:
/// without a record of the local it stays the number read there.
#[test]
fn a_variable_read_as_one_class_is_declared_as_it() {
    let [[dll], [so]] = texts("one", ["fill"]);
    // The PDB says what the variable is called, and that it is a `Crate`.
    for (text, name, declared, read) in [
        (
            dll,
            "crate",
            "struct Crate *crate = (struct Crate *)find(index);",
            "crate->extra",
        ),
        (
            so,
            "v1",
            "struct Item *v1 = find(index);",
            "((uint32_t *)v1)[0x14]",
        ),
    ] {
        assert!(text.contains(declared), "{text}");
        for member in ["kind = 1;", "score = 3;", "rank = 4;"] {
            let wanted = format!("{name}->{member}");
            assert!(text.lines().any(|shown| shown.trim() == wanted), "{text}");
        }
        assert!(text.contains(read), "{text}");
        assert!(!text.contains("(struct Item *)"), "{text}");
    }
}

/// Two conversions are no more to read than the one of the declaration and
/// that of `crate->extra`.
#[test]
fn a_variable_converted_twice_stays() {
    let [[text], _] = texts("twice", ["twice"]);
    assert!(text.contains("((struct Item *)v1)->kind = 1;"), "{text}");
    assert!(text.contains("((struct Item *)v1)->hits = 2;"), "{text}");
}

/// One value the source converts to an `Item` on one way and to a `Lamp` on
/// the other: neither is what the variable is.
#[test]
fn a_variable_of_two_classes_is_declared_as_neither() {
    for [text] in texts("either", ["either"]) {
        assert!(text.contains("((struct Lamp *)v1)->angle = 7;"), "{text}");
        assert!(text.contains("((struct Item *)v1)->score = 3;"), "{text}");
        for class in ["Item", "Lamp"] {
            assert!(!text.contains(&format!("struct {class} *v1 =")), "{text}");
        }
    }
}
