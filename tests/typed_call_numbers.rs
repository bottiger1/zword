//! The `float` a call returns, stored in a member or handed to a function that
//! takes one, on `tests/fixtures/typed_call_numbers` (see its README): a
//! variable of that type, not the whole XMM0.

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
    let scratch = fixtures::Scratch::new(&format!("typed-call-numbers-{name}"));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/typed_call_numbers");
    let place = |name: &str| {
        let target = scratch.0.join(name);
        std::fs::copy(source.join(name), &target).unwrap();
        target.to_str().unwrap().to_owned()
    };
    let (dll, pdb, so) = (
        place("numbers.dll"),
        place("numbers.pdb"),
        place("numbers.so"),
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

/// Where `wanted` is one of the lines of `text`, without its indentation.
fn line(text: &str, wanted: &str) -> usize {
    (text.lines())
        .position(|line| line.trim() == wanted)
        .unwrap_or_else(|| panic!("no `{wanted}` in {text}"))
}

/// `return whole(roll(1, 2)) * scale;`: the prototype of `whole` says that it
/// takes a `float`, that of `roll` that it returns one.
#[test]
fn a_result_handed_to_a_parameter_is_a_number() {
    let [[dll], [so]] = texts("handed", ["handed_on"]);
    line(&dll, "float v1 = roll(1.0f, 2.0f);");
    line(&dll, "return whole(/*float*/ v1) * (uint32_t)scale;");
    // What g++ leaves in the integer registers, the text does not know.
    line(&so, "float v1 = roll(?, /*float*/ 1.0f, /*float*/ 2.0f);");
    line(&so, "return whole(?, /*float*/ v1) * (uint32_t)scale;");
}

/// `body->size = make(3);`: the member says which part of XMM0 is read. What
/// a function called through a pointer returns stays marked.
#[test]
fn a_result_stored_in_a_member_is_a_number() {
    for [text] in texts("stored", ["through_a_pointer"]) {
        let call = line(&text, "float v2 = make(3) /*~*/;");
        assert_eq!(line(&text, "body->size = v2;"), call + 1);
    }
    let [[dll], _] = texts("member", ["of_a_member"]);
    let call = line(&dll, "float v2 = maker->__vftable->make(maker, 4) /*~*/;");
    assert_eq!(line(&dll, "body->size = v2;"), call + 1);
}

/// `*(int *)&body->size != *(int *)&value`, then `body->size = value;`.
#[test]
fn the_bits_of_such_a_number_say_so() {
    for [text] in texts("bits", ["changed"]) {
        assert!(text.contains("float v1 = roll("), "{text}");
        assert!(text.contains("(uint32_t)__float_bits(v1)"), "{text}");
        line(&text, "body->size = v1;");
    }
}

/// `fifth(1, 2, 3, 4, value);`: Microsoft x64 passes the fifth argument on the
/// stack, where the code writes 32 bits.
#[test]
fn a_number_on_the_stack_is_a_number() {
    let [[dll], _] = texts("fifth", ["on_the_stack"]);
    assert!(dll.contains("float v1 = roll("), "{dll}");
    assert!(dll.contains("fifth(1, 2, 3, 4, v1);"), "{dll}");
}

/// `_mm_storeu_ps(body->four, four(3));` reads all of XMM0.
#[test]
fn a_vector_stays_whole() {
    for [text] in texts("vector", ["all_four"]) {
        line(&text, "uint128_t v2 = __result_xmm0();");
    }
}

/// `body->size = _mm_cvtss_f32(four(3));`: C converts no vector to its low
/// lane, so the call does not initialise a `float`; the lane does.
#[test]
fn the_low_lane_of_a_vector_is_no_result() {
    for [text] in texts("lane", ["one_of_four"]) {
        assert!(!text.contains("= four("), "{text}");
        assert!(text.contains("four("), "{text}");
        line(&text, "float v2 = _mm_cvtss_f32((__m128)__result_xmm0());");
        line(&text, "body->size = v2;");
    }
}
