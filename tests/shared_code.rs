//! Code that several paths of the source share, on
//! `tests/fixtures/shared_code`: the source has it once, and so has the
//! text, unless what stands between the paths keeps it apart.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

const IMAGES: [&str; 2] = ["shared.dll", "shared.so"];

fn text(store: &std::path::Path, image: &str, function: &str) -> String {
    let image = format!("shared_code/{image}");
    exports::body(&exports::decompile(store, &image, function, &[]))
}

/// How often a call or statement prints.
fn calls(text: &str, call: &str) -> usize {
    text.matches(call).count()
}

/// `if (a > 1 || (b > 2 && c > 3))` is one test with one arm.
#[test]
fn a_mixed_condition_is_one_test() {
    let store = fixtures::Scratch::new("shared_mixed");
    for image in IMAGES {
        let text = text(&store.0, image, "mixed");
        assert_eq!(calls(&text, "sink(2"), 1, "{image}:\n{text}");
        assert_eq!(text.matches("if (").count(), 1, "{image}:\n{text}");
        assert!(
            text.contains(" > 1 || (") && text.contains(" > 2 && ") && !text.contains("goto"),
            "{image}:\n{text}"
        );
    }
}

/// Every statement of the arms and tails the source writes once prints
/// once, whether the paths to it are tests alone or run code first.
#[test]
fn a_shared_tail_prints_once() {
    let store = fixtures::Scratch::new("shared_tails");
    for (function, statements) in [
        (
            "called",
            ["sink(1", "sink(2", "sink(5", "sink(7", "sink(9"].as_slice(),
        ),
        ("cleanup", &["sink(1", " = 5;", " = 7;"]),
        ("common", &["sink(5", "sink(6"]),
        ("stored_between", &["sink(1", "sink(4", "sink(8"]),
    ] {
        for image in IMAGES {
            let text = text(&store.0, image, function);
            for statement in statements {
                assert_eq!(
                    calls(&text, statement),
                    1,
                    "{image} {function} {statement}:\n{text}"
                );
            }
        }
    }
}

/// The end of `common` behind its two `probe`s stands once in the source. A
/// layout that copies it so that a later pass may join the copies stays only
/// where the finished text is cheaper to read; no pass joins these.
#[test]
fn a_copied_tail_that_no_pass_joins_does_not_stay() {
    let store = fixtures::Scratch::new("shared_joined");
    let text = text(&store.0, "shared.so", "common");
    assert_eq!(text.matches("return v1 + rsi;").count(), 1, "{text}");
    assert!(!text.contains("goto"), "{text}");
}

/// `g1 = b` runs only after the first test fails, and before `probe`.
#[test]
fn a_store_between_two_tests_stays_between_them() {
    let store = fixtures::Scratch::new("shared_store");
    for image in IMAGES {
        let text = text(&store.0, image, "stored_between");
        let test = text.find(" 7) {").expect("the first test");
        let stored = [" = rdx;", " = rsi;"]
            .iter()
            .find_map(|store| text.find(store))
            .expect("the store");
        let probed = text.find("probe(").expect("the call");
        assert!(
            test < stored && stored < probed && !text.contains("||"),
            "{image}:\n{text}"
        );
    }
}

/// A volatile variable is read again only when the first test fails: the
/// second read stands behind `||` or in the arm of the first test.
#[test]
fn volatile_reads_keep_their_order() {
    let store = fixtures::Scratch::new("shared_ports");
    for image in IMAGES {
        let text = text(&store.0, image, "ports");
        assert_eq!(calls(&text, "sink(2"), 1, "{image}:\n{text}");
        let first = text.find(" 1").expect("the first test");
        // Two reads, as in the source: of the variable itself, or through its
        // address in `v1`.
        let reads = [
            " = g_180",
            "(g_180004144 ==",
            "|| g_180004144 ==",
            " = *v1;",
            "|| *v1 ==",
        ]
        .map(|read| text.matches(read).count());
        assert_eq!(reads.iter().sum::<usize>(), 2, "{image}:\n{text}");
        let second = ["|| *v1 ==", "|| g_180004144 ==", " = g_180"]
            .iter()
            .find_map(|read| text.rfind(read));
        assert!(first < second.expect("the second read"), "{image}:\n{text}");
    }
}

/// `return i` and the code behind `break` are two exits.
#[test]
fn a_loop_with_two_exits_keeps_both() {
    let store = fixtures::Scratch::new("shared_exits");
    for image in IMAGES {
        let text = text(&store.0, image, "two_exits");
        assert_eq!(calls(&text, "probe("), 1, "{image}:\n{text}");
        assert_eq!(calls(&text, "sink("), 1, "{image}:\n{text}");
        assert_eq!(text.matches("return").count(), 2, "{image}:\n{text}");
    }
}

/// A loop entered at two places runs `sink(2)` first when `a > 5`, and
/// `sink(1)` before it otherwise.
#[test]
fn a_loop_with_two_entries_keeps_both() {
    let store = fixtures::Scratch::new("shared_entries");
    for image in IMAGES {
        let text = text(&store.0, image, "two_entries");
        let test = text.find(" 5) {").expect("the test of the entry");
        assert!(
            text.find("sink(1").is_some_and(|at| at > test)
                && text.find("sink(2").is_some_and(|at| at > test),
            "{image}:\n{text}"
        );
    }
}

/// Two paths leave the `__try` for the tail, one of them from before it:
/// the tail prints once and behind the region's end, so that no fault of it
/// would go to the handler.
#[test]
fn a_tail_entered_from_a_try_region_stays_outside() {
    let store = fixtures::Scratch::new("shared_tried");
    let text = text(&store.0, "shared.dll", "tried");
    for statement in ["sink(5", "sink(6"] {
        assert_eq!(calls(&text, statement), 1, "{statement}:\n{text}");
    }
    let end = text.find("__try region 1 ends").expect("the region's end");
    assert!(text.find("sink(5").is_some_and(|at| at > end), "{text}");
}
