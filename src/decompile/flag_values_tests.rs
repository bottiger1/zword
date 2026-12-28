//! What is expected is what the conditions of the processor say of the flags
//! of `cmp a, b` (a - b) and `test a, b` (a & b) at the width of the operands.

use super::apply;

#[track_caller]
fn becomes(before: &str, after: &str) {
    let function = |body: &str| -> Vec<String> {
        (std::iter::once("void f(void) {"))
            .chain(body.lines().skip(1))
            .chain(["}"])
            .map(str::to_owned)
            .collect()
    };
    let mut lines = function(before);
    apply(&mut lines);
    assert_eq!(lines.join("\n"), function(after).join("\n"));
}

#[test]
fn the_flags_of_one_of_two_comparisons_are_a_bool() {
    becomes(
        "
    uint32_t v1, v2;
    flags_t v6, v7;
    v6 = __flags_x86_subtract_subtract32(v1, v2);
    while (!__x86_cond_ae(v6)) {
        g(v1);
        v6 = __flags_x86_subtract_subtract32(v2 + 1u, 0x80);
    }
    h(v7);",
        "
    uint32_t v1, v2;
    flags_t v7;
    bool v6;
    v6 = v1 < v2;
    while (v6) {
        g(v1);
        v6 = (uint32_t)(v2 + 1u) < 0x80;
    }
    h(v7);",
    );
}

/// The one test of `v1`, `code`, after `value`.
#[track_caller]
fn one(value: &str, code: &str, after: &str) {
    becomes(
        &format!(
            "
    flags_t v1 = {value};
    if (__x86_cond_{code}(v1)) g();"
        ),
        &format!(
            "
    bool v1 = {after};
    if (v1) g();"
        ),
    );
}

#[test]
fn each_condition_reads_the_width_and_the_sign_it_tests() {
    let less = "__flags_x86_subtract_subtract16(a, b)";
    one(less, "e", "(uint16_t)a == (uint16_t)b");
    one(less, "ne", "(uint16_t)a != (uint16_t)b");
    one(less, "b", "(uint16_t)a < (uint16_t)b");
    one(less, "ae", "(uint16_t)a >= (uint16_t)b");
    one(less, "be", "(uint16_t)a <= (uint16_t)b");
    one(less, "a", "(uint16_t)a > (uint16_t)b");
    one(less, "l", "(int16_t)a < (int16_t)b");
    one(less, "ge", "(int16_t)a >= (int16_t)b");
    one(less, "le", "(int16_t)a <= (int16_t)b");
    one(less, "g", "(int16_t)a > (int16_t)b");
    let both = "__flags_x86_logic_and8(f(1), 4)";
    one(both, "e", "((uint8_t)f(1) & 4) == 0");
    one(both, "ne", "((uint8_t)f(1) & 4) != 0");
    one(both, "s", "(int8_t)((uint8_t)f(1) & 4) < 0");
    one(both, "g", "(int8_t)((uint8_t)f(1) & 4) > 0");
    // A call runs twice as before.
    let calls = "__flags_x86_logic_and8(f(1), f(1))";
    one(calls, "ne", "((uint8_t)f(1) & (uint8_t)f(1)) != 0");
    one("__flags_x86_logic_and64(a, a)", "le", "(int64_t)a <= 0");
}

#[test]
fn a_literal_keeps_its_value_at_the_width() {
    // 0xff is -1 as a signed byte and 0xff as an unsigned one.
    let byte = "__flags_x86_subtract_subtract8(a, 0xff)";
    one(byte, "l", "(int8_t)a < (int8_t)0xff");
    one(byte, "b", "(uint8_t)a < 0xff");
    one(
        "__flags_x86_subtract_subtract32(a, 0x7fffffff)",
        "g",
        "(int32_t)a > 0x7fffffff",
    );
    one(
        "__flags_x86_subtract_subtract8(a, 0x1ff)",
        "e",
        "(uint8_t)a == (uint8_t)0x1ff",
    );
}

#[test]
fn a_read_of_the_type_that_is_compared_has_no_cast() {
    let read = "__flags_x86_subtract_subtract8(*(uint8_t*)(a + 1), *(uint8_t*)(b)[2])";
    one(
        read,
        "e",
        "*(uint8_t*)(a + 1) == (uint8_t)*(uint8_t*)(b)[2]",
    );
    one(
        read,
        "l",
        "(int8_t)*(uint8_t*)(a + 1) < (int8_t)*(uint8_t*)(b)[2]",
    );
}

#[test]
fn an_operand_of_the_type_that_is_compared_has_no_cast() {
    becomes(
        "
    int32_t v2 = f(1);
    uint32_t *v3 = f(2);
    flags_t v1 = __flags_x86_subtract_subtract32(v2, v3);
    flags_t v4 = __flags_x86_subtract_subtract32(v2, 7);
    if (__x86_cond_b(v1) || __x86_cond_l(v4)) g();",
        "
    int32_t v2 = f(1);
    uint32_t *v3 = f(2);
    bool v1 = (uint32_t)v2 < (uint32_t)v3;
    bool v4 = v2 < 7;
    if (v1 || v4) g();",
    );
}

#[test]
fn a_condition_and_its_opposite_are_one_bool() {
    becomes(
        "
    flags_t v1 = __flags_x86_subtract_subtract32(a, 3);
    if (__x86_cond_l(v1)) g();
    if (!__x86_cond_ge(v1)) g();
    if (b == 1 && !__x86_cond_l(v1)) g();",
        "
    bool v1 = (int32_t)a < 3;
    if (v1) g();
    if (v1) g();
    if (b == 1 && !v1) g();",
    );
}

#[test]
fn a_variable_with_another_use_keeps_the_flags() {
    let stays = |body: &str| becomes(body, body);
    // Two conditions that say different things.
    stays(
        "
    flags_t v1 = __flags_x86_subtract_subtract32(a, 3);
    if (__x86_cond_l(v1)) g();
    if (__x86_cond_b(v1)) h();",
    );
    // Flags of another instruction, or from elsewhere.
    stays(
        "
    flags_t v1;
    v1 = __flags_x86_subtract_subtract32(a, 3);
    if (b == 0) v1 = __flags_x86_add_add32(a, 3);
    if (__x86_cond_b(v1)) h();",
    );
    stays(
        "
    flags_t v1 = b != 0 ? __flags_x86_subtract_subtract32(a, 3) : flags;
    if (__x86_cond_b(v1)) h();",
    );
    // Given within another value, or as a part of one.
    stays(
        "
    flags_t v1;
    g(v1 = __flags_x86_subtract_subtract32(a, 3));
    if (__x86_cond_b(v1)) h();",
    );
    stays(
        "
    flags_t v1 = __flags_x86_subtract_subtract32(a, 3) | b;
    if (__x86_cond_b(v1)) h();",
    );
    stays(
        "
    flags_t v1, v2;
    v2 = v1 = __flags_x86_subtract_subtract32(a, 3);
    if (__x86_cond_b(v1)) h(v2);",
    );
    // Read as flags.
    stays(
        "
    flags_t v1 = __flags_x86_subtract_subtract32(a, 3);
    if (__x86_cond_b(v1)) h(v1);",
    );
    // `jo` and `jp` have no comparison, and `jb` after `test` never jumps.
    stays(
        "
    flags_t v1 = __flags_x86_subtract_subtract32(a, 3);
    if (__x86_cond_p(v1)) h();",
    );
    stays(
        "
    flags_t v1 = __flags_x86_logic_and32(a, 3);
    if (__x86_cond_b(v1)) h();",
    );
    // Two variables of one name.
    stays(
        "
    if (a == 1) {
        flags_t v1 = __flags_x86_subtract_subtract32(a, 3);
        if (__x86_cond_b(v1)) h();
    } else {
        flags_t v1 = __flags_x86_subtract_subtract32(b, 3);
        if (__x86_cond_e(v1)) h();
    }",
    );
}
