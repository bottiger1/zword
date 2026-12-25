//! Arrays the function indexes itself (`stack_arrays`).

use super::super::guesses::{Guesses, apply_framed_with};
use super::super::stack_floor::StackFacts;

/// The readable text of `body`, a function whose frame is 0x48 bytes and
/// that has the stack addresses `addresses` in registers.
fn shown(body: &[&str], addresses: &[i64]) -> String {
    let mut lines = vec!["uint32_t f(uint32_t *rcx, uint64_t rdx, uint32_t r8) {".to_owned()];
    lines.extend(body.iter().map(|line| format!("    {line}")));
    lines.push("}".to_owned());
    let facts = StackFacts {
        entered_by_call: true,
        microsoft: true,
        lowest: -0x48,
        addresses: addresses.iter().copied().collect(),
        ..StackFacts::default()
    };
    apply_framed_with(
        &mut lines,
        true,
        &Guesses::default(),
        Some(&facts),
        None,
        &[],
    );
    lines.join("\n")
}

/// `for (int i = 0; i < 3; i++) b[i] = a[i] + a[3 - i];` over
/// `int a[4], b[3];` with other slots beside them: no address is left, so
/// each is a variable.
#[test]
fn an_array_a_loop_counts_through_is_a_variable() {
    let text = shown(
        &[
            "uint32_t i;",
            "*(uint32_t*)(rsp - 0x28) = r8;",
            "*(uint32_t*)(rsp - 0x1c) = 0;",
            "*(uint64_t*)(rsp - 0x40) = rdx;",
            "for (i = 0; (int32_t)i < 3; i = i + 1) {",
            "    uint64_t v1 = (uint64_t)i * 4;",
            "    uint32_t *v2 = (uint32_t *)(rsp - 8 + v1);",
            "    *(uint32_t*)(rsp - 0x48 + v1 + 0x10) = v2[-8] + *(uint32_t*)(rsp - 0x1c - v1);",
            "}",
            "return *(uint32_t*)(rsp - 0x34) + *(uint32_t*)(rsp - 0x40);",
        ],
        &[-8, -0x48, -0x1c],
    );
    for line in [
        "    uint32_t local_38[3];\n",
        "    uint32_t local_28[4];\n",
        "    uint64_t local_40;\n",
        "    local_28[0] = r8;\n",
        "    local_28[3] = 0;\n",
        "        local_38[i] = local_28[i] + local_28[3 - i];\n",
        "    return local_38[1] + (uint32_t)local_40;\n",
    ] {
        assert!(text.contains(line), "{line}{text}");
    }
    assert!(!text.contains("rsp") && !text.contains("frame"), "{text}");
}

/// `a[(i == 2) ? 0 : i + 1]` compiled to a choice of two offsets, and
/// `a[n & 3]`.
#[test]
fn a_choice_and_a_mask_say_which_elements_there_are() {
    let text = shown(
        &[
            "bool v1 = r8 == 2;",
            "uint64_t v2 = (uint64_t)(v1 ? 4 : 8);",
            "float v3 = *(float*)(rsp - 0x5f + v2 + 0x37);",
            "float v4 = *(float*)(rsp - 0x18 + (uint64_t)(r8 & 3) * 4);",
            "rcx[0] = __float_bits(v3 + v4 + *(float*)(rsp - 0x14));",
            "return 0;",
        ],
        &[-0x5f, -0x18],
    );
    for part in [
        "    float local_24[2];\n",
        "    float local_18[4];\n",
        "local_24[v1 ? 0 : 1]",
        "local_18[r8 & 3]",
        "local_18[1])",
    ] {
        assert!(text.contains(part), "{part}\n{text}");
    }
}

/// `do { a[n] = 0; n = i + 1; i = n; } while (n < 4)`: both counters run
/// from what they are before the loop.
#[test]
fn a_loop_tested_at_its_end_bounds_what_it_counts() {
    let text = shown(
        &[
            "uint32_t v4;",
            "uint32_t v2 = 0;",
            "uint64_t v3 = 1;",
            "do {",
            "    v4 = v2 + 1;",
            "    *(uint32_t*)(rsp - 0x28 + v3 * 4) = v4;",
            "    v3 = v3 + 1;",
            "    v2 = v4;",
            "} while ((int32_t)v4 < 4);",
            "return *(uint32_t*)(rsp - 0x18);",
        ],
        &[-0x28],
    );
    // v2 is 0 to 3, v3 is 1 to 4.
    assert!(text.contains("    uint32_t local_24[4];\n"), "{text}");
    assert!(text.contains("        local_24[v3 - 1] = v4;\n"), "{text}");
    assert!(text.contains("    return local_24[3];\n"), "{text}");
}

/// The address of the array also goes to a callee, `sum(a, 4)`: the callee
/// may reach other bytes, so there is a frame.
#[test]
fn an_array_given_away_is_a_member_of_the_frame() {
    let text = shown(
        &[
            "uint32_t i;",
            "*(uint32_t*)(rsp - 0x10) = 7;",
            "for (i = 0; i < 4; i = i + 1) {",
            "    *(uint32_t*)(rsp - 0x28 + (uint64_t)i * 4) = r8;",
            "}",
            "return sum(rsp - 0x28, 4);",
        ],
        &[-0x28],
    );
    for line in [
        "    uint32_t arr_28[4];\n",
        "    uint32_t slot_10;\n",
        "        frame.arr_28[i] = r8;\n",
        "    return sum(frame.arr_28, 4);\n",
    ] {
        assert!(text.contains(line), "{line}{text}");
    }
}

/// Where something else can change the index, or its values are not all
/// known, there is no array.
#[test]
fn an_index_that_is_not_known_makes_no_array() {
    let bodies: [&[&str]; 7] = [
        // No bound at all.
        &["return *(uint32_t*)(rsp - 0x28 + (uint64_t)r8 * 4);"],
        // The bound is an argument.
        &[
            "uint32_t i;",
            "for (i = 0; i < r8; i = i + 1) {",
            "    *(uint32_t*)(rsp - 0x28 + (uint64_t)i * 4) = 0;",
            "}",
            "return 0;",
        ],
        // The loop skips on.
        &[
            "uint32_t i;",
            "for (i = 0; i < 3; i = i + 1) {",
            "    i = i + r8;",
            "    *(uint32_t*)(rsp - 0x28 + (uint64_t)i * 4) = 0;",
            "}",
            "return 0;",
        ],
        // A callee has the counter.
        &[
            "uint32_t i;",
            "for (i = 0; i < 3; i = i + 1) {",
            "    g(&i);",
            "    *(uint32_t*)(rsp - 0x28 + (uint64_t)i * 4) = 0;",
            "}",
            "return 0;",
        ],
        // After the loop the counter is one more.
        &[
            "uint32_t i;",
            "for (i = 0; i < 3; i = i + 1) {",
            "    g(i);",
            "}",
            "return *(uint32_t*)(rsp - 0x28 + (uint64_t)i * 4);",
        ],
        // A way into the loop past its start.
        &[
            "uint32_t i;",
            "if (r8 == 1) goto L1;",
            "for (i = 0; i < 3; i = i + 1) {",
            "    L1:",
            "    *(uint32_t*)(rsp - 0x28 + (uint64_t)i * 4) = 0;",
            "}",
            "return 0;",
        ],
        // The variable has another value the second time round.
        &[
            "uint64_t v1 = (uint64_t)(r8 & 3);",
            "while (true) {",
            "    *(uint32_t*)(rsp - 0x28 + v1 * 4) = 0;",
            "    v1 = v1 + 5;",
            "    if (g(v1)) return 0;",
            "}",
        ],
    ];
    for body in bodies {
        let text = shown(body, &[-0x28]);
        assert!(!text.contains("arr_") && !text.contains("local_"), "{text}");
    }
}

/// An 8-byte store over the end of `a[4]` and the slot after it, and one
/// use of the pointer that is no access.
#[test]
fn what_disagrees_with_the_array_keeps_it_out() {
    let bodies: [&[&str]; 2] = [
        &[
            "*(uint64_t*)(rsp - 0x1c) = rdx;",
            "return *(uint32_t*)(rsp - 0x28 + (uint64_t)(r8 & 3) * 4);",
        ],
        &[
            "uint32_t *v1 = (uint32_t *)(rsp - 0x28 + (uint64_t)(r8 & 3) * 4);",
            "g(v1);",
            "return *v1;",
        ],
    ];
    for body in bodies {
        let text = shown(body, &[-0x28]);
        assert!(!text.contains("arr_") && !text.contains("local_"), "{text}");
    }
}

/// `(uint8_t)` and 32-bit sums that may lose bits are not followed.
#[test]
fn a_sum_that_may_wrap_is_no_index() {
    for index in ["(uint8_t)(r8 & 0x1ff)", "((r8 & 3) - 2)"] {
        let line = format!("return *(uint32_t*)(rsp - 0x28 + (uint64_t){index} * 4);");
        let text = shown(&[&line], &[-0x28]);
        assert!(!text.contains("local_"), "{text}");
    }
}
