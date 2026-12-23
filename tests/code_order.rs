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

const CONDITIONS: [&str; 2] = ["conditions.dll", "conditions.so"];

/// The lines of a text that test something.
fn tests(text: &str) -> Vec<&str> {
    (text.lines().map(str::trim))
        .filter(|line| line.contains("if ("))
        .collect()
}

/// `a || (v = load) == 7` and `a && (v = load) > 9 && b` are one test in the
/// source: the arms behind it stand once and nothing jumps to them.
#[test]
fn a_load_between_two_tests_stands_in_the_condition() {
    let store = fixtures::Scratch::new("order_rides");
    for image in CONDITIONS {
        let either = text(&store.0, image, "either_loads");
        let all = text(&store.0, image, "both_load");
        for (text, fields) in [
            (&either, &["field_0", "field_4) "][..]),
            (&all, &["field_0", "field_8) ", "field_c"]),
        ] {
            let tests = tests(text);
            assert_eq!(tests.len(), 1, "{image}:\n{text}");
            assert!(
                fields.iter().all(|field| tests[0].contains(field)) && tests[0].contains(" = "),
                "{image}:\n{text}"
            );
            assert!(!text.contains("goto"), "{image}:\n{text}");
        }
    }
}

/// C leaves the order of `(v = load) * v` open, and a store between two
/// tests is no part of either.
#[test]
fn no_test_assigns_what_it_reads_twice_or_stores() {
    let store = fixtures::Scratch::new("order_rides_not");
    for image in CONDITIONS {
        for function in ["read_twice", "stores_between"] {
            let text = text(&store.0, image, function);
            let tests = tests(&text);
            assert_eq!(tests.len(), 2, "{image} {function}:\n{text}");
            assert!(
                tests.iter().all(|line| !line.contains(" = ")),
                "{image} {function}:\n{text}"
            );
        }
        let text = text(&store.0, image, "stores_between");
        let at = |what: &str| {
            text.find(what)
                .unwrap_or_else(|| panic!("{image}:\n{text}"))
        };
        let (first, store, second) = (at("field_0 "), at("field_8 = 6;"), at("field_4 "));
        assert!(first < store && store < second, "{image}:\n{text}");
    }
}

/// `kind ? size == 7 : left > 3` as GCC compiles it, two tests one branch
/// chooses from. (MSVC computes the condition as a value.)
#[test]
fn a_choice_of_two_tests_is_one_condition() {
    let store = fixtures::Scratch::new("order_choice");
    let text = text(&store.0, "conditions.so", "chosen");
    let tests = tests(&text);
    assert_eq!(tests.len(), 1, "{text}");
    let at = |what: &str| tests[0].find(what).unwrap_or_else(|| panic!("{text}"));
    let (kind, left, size) = (at("field_0"), at("field_8"), at("field_4"));
    let mark = at(" ? ");
    assert!(kind < mark && mark < left.min(size), "{text}");
    // Which arm belongs to which kind, and to which code, as in the source.
    let first_is_left = left < size;
    assert_eq!(tests[0].contains("field_0 == 0"), first_is_left, "{text}");
    let holds = tests[0].contains("field_4 == 7");
    assert_eq!(tests[0].contains("field_8 > 3"), holds, "{text}");
    assert_eq!(
        text.find("sink(0x32)") < text.find("sink(0x35)"),
        holds,
        "{text}"
    );
    assert!(!text.contains("goto"), "{text}");
}

/// The compilers jump over `size - 3`; the source tests `size`.
#[test]
fn a_switch_has_the_labels_of_the_source() {
    let store = fixtures::Scratch::new("order_labels");
    for image in CONDITIONS {
        let text = text(&store.0, image, "numbered");
        let mut lines = text.lines().map(str::trim);
        let selector = lines.find(|line| line.starts_with("switch (")).unwrap();
        assert!(!selector.contains(" - "), "{image}:\n{text}");
        for (label, call) in [
            ("3", "sink(0x3c"),
            ("4", "sink(0x3e"),
            ("5", "sink(0x3f"),
            ("6", "sink(0x40"),
            ("7", "sink(0x41"),
            ("8", "sink(0x42"),
        ] {
            let (_, arm) = (text.split_once(&format!("case {label}:")))
                .unwrap_or_else(|| panic!("{image} {label}:\n{text}"));
            let arm = arm.trim_start();
            assert!(arm.starts_with(call), "{image} {label}:\n{text}");
        }
        assert_eq!(text.matches("case ").count(), 6, "{image}:\n{text}");
    }
}
