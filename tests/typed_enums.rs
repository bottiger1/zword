//! An enum stored in a member of an object on the stack that has that type, on
//! `tests/fixtures/typed_enums` (see its README): the source's assignment.
//! C++ converts no integer and no other enum to it.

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
    let scratch = fixtures::Scratch::new(&format!("typed-enums-{name}"));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/typed_enums");
    let place = |name: &str| {
        let target = scratch.0.join(name);
        std::fs::copy(source.join(name), &target).unwrap();
        target.to_str().unwrap().to_owned()
    };
    let (dll, pdb, so) = (place("enums.dll"), place("enums.pdb"), place("enums.so"));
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

/// The lines of `text` that store in the place `target`, by itself or read
/// as an integer.
fn stores<'t>(text: &'t str, target: &str) -> Vec<&'t str> {
    (text.lines().map(str::trim))
        .filter(|line| {
            line.split_once(" = ").is_some_and(|(place, _)| {
                place == target || place == format!("*(uint32_t*)&{target}")
            })
        })
        .collect()
}

/// `item.color = from->color;`, through a variable of the compiler's.
#[test]
fn an_enum_of_the_members_type_is_assigned() {
    for [member, parameter] in texts("same", ["from_member", "from_parameter"]) {
        assert!(member.contains("enum Color v1 = from->color;"), "{member}");
        assert_eq!(stores(&member, "item.color"), ["item.color = v1;"]);
        // g++ leaves more room than the object takes.
        assert!(parameter.contains(".color = color;"), "{parameter}");
    }
}

/// `two.color = one.color;`: g++ keeps the value in a register.
#[test]
fn an_enum_goes_from_one_object_to_another() {
    let [[dll], [so]] = texts("objects", ["from_object"]);
    for text in [&dll, &so] {
        assert_eq!(stores(text, "one.color"), ["one.color = v1;"]);
    }
    let two = stores(&dll, "two.color");
    assert_eq!(two, ["two.color = one.color;"]);
    assert_eq!(stores(&so, "two.color"), ["two.color = v1;"]);
}

/// `item.color = (Color)from->shape;` and `(Color)from->count`: main's text.
#[test]
fn another_type_stays_bits() {
    for [another, number] in texts("others", ["from_another", "from_number"]) {
        for text in [&another, &number] {
            let stores = stores(text, "item.color");
            assert!(
                stores[0].starts_with("*(uint32_t*)&item.color = "),
                "{text}"
            );
        }
    }
}

/// `mixed.either.color = from->color;`: which member of the union it is,
/// nobody says.
#[test]
fn a_union_stays_bits() {
    for [union] in texts("union", ["to_union"]) {
        assert!(!union.contains("mixed.either.color = "), "{union}");
    }
}
