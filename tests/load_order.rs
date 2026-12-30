//! The text says that it shows plain loads in another order than the code
//! runs them, where the function has an atomic instruction or waits for
//! another thread, on `tests/fixtures/load_order/order.c`.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

const CLAUSE: &str = "they may stand in another order than they run";

fn whole(store: &std::path::Path, function: &str, more: &[&str]) -> String {
    let answer = exports::decompile(store, "load_order/order.so", function, more);
    answer["pseudocode"]
        .as_str()
        .expect("pseudocode")
        .to_owned()
}

/// gcc reads the state and then the value in one block of the first group of
/// functions, and of `plain` and `pointers_plain`; `counted` and
/// `floats_counted` have one load. The value is printed first.
#[test]
fn another_order_of_loads_is_said_where_threads_show() {
    let store = fixtures::Scratch::new("load_order");
    for more in [&[][..], &["--readable"][..]] {
        for (function, atomic) in [
            ("asked", true),
            ("waited", false),
            ("pointers", true),
            ("indexed", true),
            ("doubles", true),
            ("floats", true),
            ("waited_floats", false),
        ] {
            let text = whole(&store.0, function, more);
            assert_eq!(text.matches(CLAUSE).count(), 1, "{function}:\n{text}");
            assert_eq!(text.contains("__atomic_"), atomic, "{function}:\n{text}");
        }
        for function in ["plain", "counted", "pointers_plain", "floats_counted"] {
            let text = whole(&store.0, function, more);
            assert!(!text.contains(CLAUSE), "{function}:\n{text}");
        }
    }
}
