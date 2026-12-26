use super::{drop_addresses, is_float};

#[track_caller]
fn becomes(before: &str, after: &str) {
    let mut line = before.to_owned();
    drop_addresses(&mut line);
    assert_eq!(line, after);
}

#[test]
fn a_number_goes_without_the_address_it_was_read_from() {
    becomes(
        "    float v1 = (a - 0.1f /* 0x18000206c */) * -1.1111112f /* 0x180002090 */;",
        "    float v1 = (a - 0.1f) * -1.1111112f;",
    );
    becomes(
        "    if (a > 1e-05 /* 0x2000 */) f(\"x\", 2.0 /* 0x2008 */, 0x1p-149f /* 0x2010 */);",
        "    if (a > 1e-05) f(\"x\", 2.0, 0x1p-149f);",
    );
    becomes("return 1.5e+20f /* 0x2000 */;", "return 1.5e+20f;");
}

#[test]
fn other_comments_stay() {
    for line in [
        // The address of an object, bytes of a step, a vector, an integer.
        "    v1 = *(uint32_t*)&g_5200 /* 0x5200 */;",
        "    v1 = p + 5 /* 0x14 bytes */;",
        "    v1 = _mm_set1_ps(0.5f) /* 0x2000 */;",
        "    v1 = 5 /* 0x2000 */;",
        "    v1 = 0x1e5 /* 0x2000 */;",
        // Members and names that look like a number's end.
        "    v1 = v2.f /* 0x2000 */;",
        "    v1 = g_1e5 /* 0x2000 */;",
        "    v1 = s.x1.0f5 /* 0x2000 */;",
        // Another comment, and what a string says.
        "    v1 = 0.5f /* 0x2000, twice */;",
        "    f(\"0.5f /* 0x2000 */\");",
        "    // 0.5f /* 0x2000 */",
        "    // assumes: 0.5f /* 0x2000 */",
    ] {
        becomes(line, line);
    }
}

#[test]
fn what_a_floating_point_literal_is() {
    for text in [
        "0.0",
        "1.5f",
        "10.25L",
        "1e-05f",
        "1.5e20",
        "0x1p-149f",
        "0x3p-1074",
    ] {
        assert!(is_float(text), "{text}");
    }
    for text in [
        "", "1", "0x1e5", "1f", "e5", "f", ".5", "1.", "v1.5", "0x1p", "1.5.5", "1e",
    ] {
        assert!(!is_float(text), "{text}");
    }
}
