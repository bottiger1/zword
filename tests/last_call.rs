//! Functions that end in a call which leaves a result in RAX and keeps the
//! double XMM0 holds, on `tests/fixtures/last_call`.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

/// MSVC compiles `return sum(..);` of the `int` function and
/// `sum(..); return w;` of the `double` one to the same instructions, so no
/// text of either is complete.
#[test]
fn a_result_in_one_of_two_registers_is_not_complete() {
    for function in ["sum_after_weights", "weight_before_sum"] {
        for view in [&[][..], &["--readable"]] {
            let store = fixtures::Scratch::new(&format!("last_call_{function}_{}", view.len()));
            let answer = exports::decompile(&store.0, "last_call/last.dll", function, view);
            let text = answer["pseudocode"].as_str().unwrap();
            assert_eq!(answer["status"], "partial", "{text}");
            assert!(
                text.contains(
                    "// partial: the result may be what the last call leaves in RAX: the text \
                     returns XMM0 as it was before that call"
                ),
                "{text}"
            );
        }
    }
}
