//! Where code stands in the text, on `tests/fixtures/code_order`: behind the
//! jumps to it, and what a loop found behind the loop, as in the source.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

const IMAGES: [&str; 2] = ["order.dll", "order.so"];
const LOOPS: [&str; 2] = ["loops.dll", "loops.so"];

fn text(store: &std::path::Path, image: &str, function: &str) -> String {
    let image = format!("code_order/{image}");
    exports::body(&exports::decompile(store, &image, function, &[]))
}

/// A tail that tests before, in and behind a loop reach is one block at the
/// end of the source; it stands in no `if` a jump would have to enter.
#[test]
fn a_shared_end_stands_behind_every_test() {
    let store = fixtures::Scratch::new("order_end");
    for image in IMAGES {
        let text = text(&store.0, image, "shared_end");
        for call in ["sink(0xb)", "sink(0xc)"] {
            assert_eq!(text.matches(call).count(), 1, "{image}:\n{text}");
        }
        let line = |what: &str| text.lines().find(|line| line.contains(what)).unwrap();
        assert!(
            line("sink(0xb)").starts_with("    sink"),
            "{image}:\n{text}"
        );
        assert!(
            text.find("sink(0xb)") > text.rfind("probe("),
            "{image}:\n{text}"
        );
    }
}

/// The code of the item a loop looks for runs once, behind the loop.
#[test]
fn what_a_loop_found_stands_behind_the_loop() {
    let store = fixtures::Scratch::new("order_found");
    for image in IMAGES {
        let text = text(&store.0, image, "picked");
        for call in ["sink(0x33)", "sink(0x36)", "sink(0x3b)", "sink(0x3d)"] {
            assert_eq!(text.matches(call).count(), 1, "{image} {call}:\n{text}");
        }
        assert!(text.contains("\n    sink(0x33)"), "{image}:\n{text}");
        assert!(!text.contains("goto"), "{image}:\n{text}");
    }
}

/// An arm the compiler puts behind the function stands in its loop.
#[test]
fn a_rare_arm_stands_in_its_loop() {
    let store = fixtures::Scratch::new("order_rare");
    for image in IMAGES {
        let text = text(&store.0, image, "rare_arm");
        assert_eq!(text.matches("sink(1)").count(), 1, "{image}:\n{text}");
        assert!(
            text.find("sink(1)") < text.find("sink(2)"),
            "{image}:\n{text}"
        );
        assert!(!text.contains("goto"), "{image}:\n{text}");
    }
}

/// A `while` the compiler turned round, its test before the loop and at the
/// end of the body, is a `while` with one test, and what the function
/// returns when the body never runs is what follows the loop.
#[test]
fn a_loop_that_tests_first_is_a_while() {
    let store = fixtures::Scratch::new("order_while");
    for function in ["letters", "chain", "tested_last"] {
        let text = text(&store.0, "loops.dll", function);
        assert_eq!(text.matches("while (").count(), 1, "{function}:\n{text}");
        assert!(!text.contains("do {"), "{function}:\n{text}");
        assert!(!text.contains("while (true)"), "{function}:\n{text}");
        // One `return` for each of the source after the loop's own test.
        let returns = if function == "tested_last" { 2 } else { 1 };
        assert_eq!(text.matches("return").count(), returns, "{text}");
    }
}

/// A body that runs once at least stays before its test, also behind a
/// guard that does not say what the test says.
#[test]
fn a_loop_that_tests_last_stays_one() {
    let store = fixtures::Scratch::new("order_do");
    for image in LOOPS {
        for function in ["once_at_least", "other_guard", "retried"] {
            let text = text(&store.0, image, function);
            assert!(text.contains("do {"), "{image} {function}:\n{text}");
            assert_eq!(text.matches("while (").count(), 1, "{image}:\n{text}");
        }
        let text = text(&store.0, image, "other_guard");
        assert!(
            text.contains("> 5)") || text.contains("<= 5)"),
            "{image}:\n{text}"
        );
    }
}

/// `continue` in a `for` runs its step: the step stands in the loop's head
/// and nowhere in the body.
#[test]
fn the_rest_of_a_for_is_behind_a_continue() {
    let store = fixtures::Scratch::new("order_continue");
    for image in LOOPS {
        let text = text(&store.0, image, "stepped");
        assert!(text.contains("for ("), "{image}:\n{text}");
        assert!(text.contains(" == 0) continue;"), "{image}:\n{text}");
        assert_eq!(text.matches("i + 1").count(), 1, "{image}:\n{text}");
        // The source's calls in its order (a guard may leave by the last).
        let mut last = 0;
        for call in 0x46..=0x51 {
            let at = text.rfind(&format!("({call:#x})")).expect("a call");
            assert!(at > last, "{image}:\n{text}");
            last = at;
        }
    }
}

/// What a loop leaves with a flag set or not is tested behind it, once.
#[test]
fn a_flag_a_loop_leaves_with_is_read_once() {
    let store = fixtures::Scratch::new("order_flag");
    for image in LOOPS {
        let text = text(&store.0, image, "found");
        assert_eq!(text.matches("sink(0x5a)").count(), 1, "{image}:\n{text}");
        assert_eq!(text.matches("break;").count(), 1, "{image}:\n{text}");
        // The flag is clear before the loop, where every pass finds it so.
        assert!(text.find(" = 0;") < text.find("do {"), "{image}:\n{text}");
        assert!(!text.contains("goto"), "{image}:\n{text}");
    }
}
