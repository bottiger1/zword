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
