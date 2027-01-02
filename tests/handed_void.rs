//! Functions that end in a call of one that returns nothing, on
//! `tests/fixtures/handed_void`: the readable view guesses `void`, marked,
//! and keeps its hands off value functions of nearly the same code. The
//! source beside the images says which is which.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

const IMAGES: [&str; 2] = ["handed.dll", "handed.so"];

fn shown(image: &str, function: &str) -> String {
    let store = fixtures::Scratch::new(&format!("handed_void_{image}_{function}"));
    exports::body(&exports::decompile(
        &store.0,
        &format!("handed_void/{image}"),
        function,
        &["--readable"],
    ))
}

/// The line that declares `function`, up to its name.
fn declared<'t>(text: &'t str, function: &str) -> &'t str {
    (text.lines())
        .find_map(|line| {
            line.ends_with('{')
                .then(|| line.split_once(&format!("{function}(")))?
        })
        .unwrap_or_else(|| panic!("no declaration of {function} in {text}"))
        .0
}

/// `note` returns without touching RAX where there is no node. What it
/// leaves, over one jump or several, is no result; nor is what it leaves on
/// one way where the other hands on a number. (In the library MSVC built
/// `weigh_or_note` jumps to `weigh` below itself, whose code is read as its
/// own.)
#[test]
fn a_function_that_hands_on_what_a_void_function_leaves_returns_nothing() {
    for image in IMAGES {
        let more = (image == "handed.so").then_some("weigh_or_note");
        for function in ["note_later", "note_either"].into_iter().chain(more) {
            let text = shown(image, function);
            assert_eq!(declared(&text, function), "void /*~*/ ", "{image}: {text}");
            assert!(
                text.contains("RAX looks left over from other work"),
                "{image}: {text}"
            );
            let returns = text
                .lines()
                .filter(|line| line.trim().starts_with("return"));
            assert!(
                returns.clone().all(|line| line.trim() == "return;"),
                "{image}: {text}"
            );
        }
    }
}

/// A number set after the call of a void function, or kept over it in a saved
/// register or, by GCC, in RAX itself.
#[test]
fn a_result_set_beside_a_call_of_a_void_function_is_a_result() {
    for image in IMAGES {
        for function in [
            "zero_after",
            "count_after",
            "weight_kept",
            "kept_over_mark",
            "node_after",
            "weight_or_five",
            "noted",
            "first_weight",
        ] {
            let text = shown(image, function);
            assert!(
                !declared(&text, function).starts_with("void")
                    && !declared(&text, function).starts_with("/*?*/ void"),
                "{image}: {text}"
            );
            assert!(text.contains("return "), "{image}: {text}");
        }
    }
}

/// `return weigh(node);`, where the function called returns a number (another
/// caller reads it): RAX or XMM0 may be the result, and the text shows it.
#[test]
fn a_number_handed_on_is_not_taken_for_nothing() {
    for image in IMAGES {
        for function in ["weigh_last", "odd_last", "half_last"] {
            let text = shown(image, function);
            assert!(
                !declared(&text, function).contains("void"),
                "{image}: {text}"
            );
            assert!(text.contains("return "), "{image}: {text}");
        }
    }
}

/// `crt_registered.dll` of `void_proofs`, with a word of its data that is
/// zero there (0x180003020) set to `word`.
fn registered_beside(name: &str, word: &[u8]) -> serde_json::Value {
    let scratch = fixtures::Scratch::new(name);
    let mut bytes = std::fs::read(exports::fixture("void_proofs/crt_registered.dll")).unwrap();
    let at = 0xa20;
    assert!(bytes[at..at + 8].iter().all(|&byte| byte == 0));
    bytes[at..at + word.len()].copy_from_slice(word);
    let image = scratch.0.join("image.dll");
    std::fs::write(&image, bytes).unwrap();
    exports::decompile(
        &scratch.0.join("store"),
        image.to_str().unwrap(),
        "0x1800011f0",
        &[],
    )
}

/// A number of the program's data that equals the offset of an entry in the
/// table `_initterm` is given is not its address: what the table calls is
/// `void (*)(void)` all the same. The entry's address itself may be one
/// other code reads the table through.
#[test]
fn a_number_is_no_reference_to_the_table_of_initializers() {
    // The entry of `dyn_init_a`, at 0x180002020.
    let found = registered_beside("handed_void_number", &0x2020_u32.to_le_bytes());
    let claim = &found["decompilation"]["return_type"];
    assert_eq!(claim["status"], "proven", "{found}");
    let evidence = claim["evidence"].as_str().unwrap();
    assert!(
        evidence.ends_with("void (*)(void) (_initterm)"),
        "{evidence}"
    );
    let text = exports::body(&found);
    assert_eq!(declared(&text, "sub_1800011f0"), "void ", "{text}");

    let found = registered_beside("handed_void_address", &0x1_8000_2020_u64.to_le_bytes());
    let claim = &found["decompilation"]["return_type"];
    assert_ne!(claim["status"], "proven", "{found}");
}

/// The `static` function of `handed_void/tables.dll` at `address`, by the
/// readable view.
fn in_a_table(address: u64) -> String {
    let text = shown("tables.dll", &format!("{address:#x}"));
    declared(&text, &format!("sub_{address:x}")).to_owned()
}

/// The program hands `_initterm` a table of its own. What only the runtime
/// calls is `void (*)(void)`. A table the image exports is called through by
/// other modules too, which the image does not show: `shared_a` and
/// `shared_b` return a pointer. So do `walked_a` and `walked_b`, whose table
/// `walk` reads by its offset from the image's start, and `part_a` and
/// `part_b`, whose table is a member of a structure `use_part` has the
/// address of.
#[test]
fn a_table_of_initializers_used_otherwise_proves_nothing() {
    // quiet_a, quiet_b.
    for address in [0x1_8000_1020, 0x1_8000_1030] {
        assert_eq!(in_a_table(address), "void ", "{address:#x}");
    }
    // shared_a and the others: at most a guess.
    for address in [0x1000, 0x1010, 0x1050, 0x1060, 0x1070, 0x1080] {
        let address = 0x1_8000_0000 + address;
        assert_ne!(in_a_table(address), "void ", "{address:#x}");
    }
}
