//! Addresses of members given to calls, under the types of a PDB and of
//! DWARF: on `tests/fixtures/member_arguments`, the source beside it.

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

/// The text of each of `functions` of `image`, with its types loaded.
fn texts<const N: usize>(image: &str, functions: [&str; N]) -> [String; N] {
    let scratch = fixtures::Scratch::new(&format!("member-arguments-{image}-{}", functions[0]));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/member_arguments");
    for name in ["calls.dll", "calls.pdb", "calls.so"] {
        std::fs::copy(source.join(name), scratch.0.join(name)).unwrap();
    }
    let types = image.replace("calls.dll", "calls.pdb");
    let [image, types] = [image, &types].map(|name| scratch.0.join(name));
    let [image, types] = [&image, &types].map(|path| path.to_str().unwrap());
    let store = scratch.0.join("store");
    zword(&store, &["types-load", image, types]);
    functions.map(|name| zword(&store, &["decompile", image, name, "--text", "--no-pdb"]))
}

/// `rules` starts with `list`, which starts with `memory` and its pointer.
#[test]
fn the_member_given_is_the_one_the_callee_takes() {
    for image in ["calls.dll", "calls.so"] {
        let functions = ["clear_items", "clear_rules", "move_items"];
        let [items, rules, moved] = texts(image, functions);
        assert!(items.contains("(&shop->items) "), "{image}: {items}");
        assert!(rules.contains("(&shop->rules.list) "), "{image}: {rules}");
        let wanted = "(5, &shop->items.memory, &shop->rules.list) ";
        assert!(moved.contains(wanted), "{image}: {moved}");
    }
}

/// System V passes a `float` in no integer register and a pair in two. The
/// callee's symbol says where the number goes among the others; where the parts
/// of a pair go it does not say, and the place of an argument in the text is
/// then not that of its parameter.
#[test]
fn a_member_is_not_named_after_another_parameter() {
    let [scaled, paired] = texts("calls.so", ["scale_items", "pair_items"]);
    let (number, members) = scaled.split_once("scaled(/*float*/ 1.5f").unwrap();
    assert!(
        members.contains(", &shop->spare, &shop->items)"),
        "{number}{members}"
    );
    assert!(paired.contains("&shop->spare, &shop->items,"), "{paired}");
}

/// `owned` starts with `memory` through its base, for which the source has
/// no name.
#[test]
fn a_member_of_a_base_is_not_named_through_the_base() {
    for image in ["calls.dll", "calls.so"] {
        let [grown] = texts(image, ["grow_owned"]);
        assert!(grown.contains("&stall->owned"), "{image}: {grown}");
        assert!(!grown.contains("__base_"), "{image}: {grown}");
    }
}
