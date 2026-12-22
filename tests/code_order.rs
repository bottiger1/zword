//! Where code stands in the text, on `tests/fixtures/code_order`: behind the
//! jumps to it, and what a loop found behind the loop, as in the source.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

const IMAGES: [&str; 2] = ["order.dll", "order.so"];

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
