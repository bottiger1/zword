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

/// gcc reads `state` (offset 4) and then `first` (offset 0) in one block of
/// `asked`, `waited` and `plain`; `counted` has one load.
#[test]
fn another_order_of_loads_is_said_where_threads_show() {
    let store = fixtures::Scratch::new("load_order");
    for more in [&[][..], &["--readable"][..]] {
        for (function, atomic) in [("asked", true), ("waited", false)] {
            let text = whole(&store.0, function, more);
            assert_eq!(text.matches(CLAUSE).count(), 1, "{function}:\n{text}");
            assert_eq!(text.contains("__atomic_"), atomic, "{function}:\n{text}");
        }
        for function in ["plain", "counted"] {
            let text = whole(&store.0, function, more);
            assert!(!text.contains(CLAUSE), "{function}:\n{text}");
        }
    }
}
