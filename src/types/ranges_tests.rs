use super::*;

/// What is known of `term` where `use(` of the text is, whose parameters are
/// `a`, `b` and the signed `n`, `w` of 32 bits and the signed `m` of 32.
fn read(body: &str) -> (Ranges, String, usize) {
    let text =
        format!("int f(uint64_t a, uint64_t b, int64_t n, uint32_t w, int32_t m) {{\n{body}\n}}");
    let lines: Vec<SourceLine> = text
        .lines()
        .map(|text| crate::types::flow::tests::stored(text, None))
        .collect();
    let line = text.lines().find(|line| line.contains("use")).unwrap();
    let params = ["a", "b", "n", "w", "m"].map(str::to_owned);
    let at = line.find("use").unwrap() + 4;
    (Ranges::read(&lines, &params), line.to_owned(), at)
}

fn bounds(body: &str, term: &str) -> Bounds {
    let (ranges, line, at) = read(body);
    ranges.bounds((&line, None), at, term)
}

fn within(body: &str, term: &str) -> (Option<i64>, Option<i64>) {
    let found = bounds(body, term);
    (found.least, found.most)
}

fn named(body: &str, term: &str) -> (Option<i64>, Option<i64>) {
    let found = bounds(body, term);
    (found.from, found.to)
}

/// A condition holds in its arm and behind an arm that leaves.
#[test]
fn a_condition_holds_where_it_leads() {
    let both = (Some(8), Some(15));
    assert_eq!(within("if (a - 8 > 7) return 1;\nuse(a);", "a"), both);
    assert_eq!(named("if (a - 8 > 7) return 1;\nuse(a);", "a"), both);
    assert_eq!(within("if (a - 8 <= 7) {\nuse(a);\n}", "a"), both);
    assert_eq!(within("if (n < 8 || n > 15) return 1;\nuse(n);", "n"), both);
    assert_eq!(within("if (n >= 8 && n < 16) use(n);", "n"), both);
    assert_eq!(
        within("if (a > 7) {\nb = 1;\n} else {\nuse(a);\n}", "a"),
        (Some(0), Some(7))
    );
    assert_eq!(
        within("if (a > 7) {\nb = 1;\nreturn 1;\n}\nuse(a);", "a"),
        (Some(0), Some(7))
    );
    assert_eq!(within("b = a <= 7 ? use(a) : 1;", "a"), (Some(0), Some(7)));
    // What is added counts, and a mask says the same.
    let more = within("if (a > 7) return 1;\nuse(a);", "a + 8");
    assert_eq!(more, both);
    assert_eq!(within("use(a);", "a & 15"), (Some(0), Some(15)));
}

/// It does not hold elsewhere.
#[test]
fn a_condition_does_not_hold_elsewhere() {
    let never = (None, None);
    for body in [
        "use(a);\nif (a > 7) return 1;",
        // One of two.
        "if (a > 7 && b > 7) return 1;\nuse(a);",
        "if (a > 7) {\nb = 1;\n}\nuse(a);",
        // Another value since.
        "if (a > 7) return 1;\na = b;\nuse(a);",
        "if (a > 7) {\nreturn 1;\n}\na = b;\nuse(a);",
        "if (a > 7) return 1;\nwhile (b != 0) {\nuse(a);\na = b;\n}",
        "if (a > 7) return 1;\nif (b != 0) {\na = b;\n}\nuse(a);",
        // Written through a pointer.
        "if (a > 7) return 1;\ng(&a);\nuse(a);",
        // Reached from elsewhere.
        "if (b == 3) goto L;\nif (a > 7) return 1;\nL:\nuse(a);",
        // Another variable, and only a few of its bits.
        "if (b > 7) return 1;\nuse(a);",
        "if ((uint8_t)a > 7) return 1;\nuse(a);",
    ] {
        assert_eq!(within(body, "a"), never, "{body}");
        assert_eq!(named(body, "a"), never, "{body}");
    }
    // No bound below: an unsigned comparison says nothing of what a signed
    // one takes for negative.
    assert_eq!(within("if (a < 8) return 1;\nuse(a);", "a"), never);
}

/// A counting variable goes from where it starts to where the loop ends.
#[test]
fn a_loop_counts_from_and_to() {
    let both = (Some(8), Some(15));
    let text = "int64_t v1;\nfor (v1 = 8; v1 < 16; v1 = v1 + 1) {\nuse(v1);\n}";
    assert_eq!(named(text, "v1"), both);
    let text = "uint64_t v1 = 8;\ndo {\nuse(v1);\nv1 = v1 + 1;\n} while (v1 != 16);";
    assert_eq!(named(text, "v1"), both);
    // More is added than the loop says.
    let text = "uint64_t v1 = 8;\ndo {\nuse(v1);\nv1 = v1 + b;\n} while (v1 != 16);";
    assert_eq!(named(text, "v1"), (None, None));
    // It starts from two places.
    let text =
        "uint64_t v1 = 8;\nif (b != 0) v1 = 0;\ndo {\nuse(v1);\nv1 = v1 + 1;\n} while (v1 != 16);";
    assert_eq!(named(text, "v1"), (Some(0), Some(15)));
}

/// A variable is computed from another until one of them gets a value.
#[test]
fn a_variable_holds_what_it_was_computed_from() {
    let holds = |body: &str| {
        let (ranges, line, _) = read(&body.replace("use(", "(*use)("));
        ranges.holds((&line, None), line.find("(*use").unwrap(), "v1", "a")
    };
    assert!(holds("uint64_t *v1 = *(uint64_t **)a;\nuse(v1);"));
    for body in [
        "v1 = *(uint64_t **)a;\nb = 3;\nuse(v1);",
        "v1 = *(uint64_t **)a;\nif (b != 0) {\nb = 3;\n}\nuse(v1);",
        "v1 = *(uint64_t **)a;\nv2 = *(uint64_t*)(b + 8) + (uint32_t)(b + 1);\nuse(v1);",
        // Not where the table lies.
        "v1 = *(uint64_t **)a;\n*(uint64_t *)(a + 8) = b;\nuse(v1);",
        "v1 = *(uint64_t **)a;\na->field_10 = b;\nuse(v1);",
        "v1 = *(uint64_t **)a;\n*(uint64_t *)(rsp - 8) = b;\nuse(v1);",
        // Made after the call.
        "v1 = *(uint64_t **)a;\nb = g(use(v1));",
        "v1 = *(uint64_t **)a;\nif (use(v1) != 0 && g(b)) return 1;",
        "v1 = *(uint64_t **)a;\nif (use(v1) != 1) g(b);",
        "v1 = *(uint64_t **)a;\n*(uint64_t*)(rsp + 8) = rbx;\nb = rsp + 8;\nuse(v1);",
    ] {
        assert!(holds(body), "{body}");
    }
    for body in [
        "v1 = *(uint64_t **)a;\na = b;\nuse(v1);",
        "v1 = *(uint64_t **)a;\na = a + 8;\nv1 = v1 + 1;\nuse(v1);",
        "v1 = *(uint64_t **)a;\nif (b != 0) {\na = b;\n}\nuse(v1);",
        "v1 = *(uint64_t **)a;\nwhile (b != 0) {\nuse(v1);\na = b;\n}",
        "if (b != 0) {\nv1 = *(uint64_t **)a;\n}\nuse(v1);",
        "v1 = *(uint64_t **)a;\nL:\nuse(v1);",
        "v1 = *(uint64_t **)a;\n*(uint64_t *)a = b;\nuse(v1);",
        "v1 = *(uint64_t **)a;\ng(&a);\nuse(v1);",
        // What may write the table.
        "v1 = *(uint64_t **)a;\ng(b);\nuse(v1);",
        "v1 = *(uint64_t **)a;\n(*(uint64_t*)b)(b);\nuse(v1);",
        "v1 = *(uint64_t **)a;\n*(uint64_t *)b = 3;\nuse(v1);",
        "v1 = *(uint64_t **)a;\n*(uint64_t *)(b + 8) = 3;\nuse(v1);",
        "v1 = *(uint64_t **)a;\nb->field_8 += 3;\nuse(v1);",
        "v1 = *(uint64_t **)a;\nb->field_8++;\nuse(v1);",
        "v1 = *(uint64_t **)a;\ng_1000 = 3;\nuse(v1);",
        "v1 = *(uint64_t **)a;\nif (b != 0) {\ng(b);\n}\nuse(v1);",
        "v1 = *(uint64_t **)a;\nif (g(b) == 0) return 1;\nuse(v1);",
        "v1 = *(uint64_t **)a;\nwhile (b != 0) {\nuse(v1);\ng(b);\n}",
        "v1 = *(uint64_t **)a;\nwhile (b != 0) {\nb = use(v1);\n}",
        "v1 = *(uint64_t **)a;\nb = g(b) + use(v1);",
        "v1 = *(uint64_t **)a;\nb = use(v1, g(b));",
        "v1 = *(uint64_t **)a;\nb = use(v1, b != 0 && g(b));",
        "v1 = *(uint64_t **)a;\nif (g(b) != 0 && use(v1)) return 1;",
        "v1 = *(uint64_t **)a;\nif (g(b) != 1) use(v1);",
        "v1 = *(uint64_t **)a;\nif (b != 1) b = g(b) + use(v1);",
    ] {
        assert!(!holds(body), "{body}");
    }
}

/// Where a loop is known to end, all the values are.
#[test]
fn a_loop_with_one_end_proves_its_values() {
    let both = (Some(8), Some(15));
    for text in [
        "uint64_t v1 = 8;\ndo {\nuse(v1);\nv1 = v1 + 1;\n} while (v1 != 16);",
        "uint64_t v1 = 8;\ndo {\nuse(v1);\nv1 = v1 + 1;\n} while (v1 < 16);",
        "uint64_t v1 = 8;\nwhile (v1 < 16) {\nuse(v1);\nv1 = v1 + 1;\n}",
        "uint64_t v1 = 8;\nwhile (true) {\nuse(v1);\nif (v1 == 15) break;\nv1 = v1 + 1;\n}",
    ] {
        assert_eq!(within(text, "v1"), both, "{text}");
    }
    for text in [
        // The step does not meet the end.
        "uint64_t v1 = 8;\ndo {\nuse(v1);\nv1 = v1 + 3;\n} while (v1 != 16);",
        // Another loop goes on.
        "uint64_t v1 = 8;\ndo {\nv1 = v1 + 1;\n} while (v1 != 16);\nwhile (b != v1) {\nuse(v1);\nv1 = v1 + 1;\n}",
        // Counted twice, in a loop within, and behind the use.
        "uint64_t v1 = 8;\ndo {\nuse(v1);\nv1 = v1 + 1;\nif (b != 0) v1 = v1 + 1;\n} while (v1 != 16);",
        "uint64_t v1 = 8;\ndo {\nuse(v1);\ndo {\nv1 = v1 + 1;\n} while (b != v1);\n} while (v1 != 16);",
        "uint64_t v1 = 8;\ndo {\nv1 = v1 + 1;\nuse(v1);\n} while (v1 != 16);",
    ] {
        assert_eq!(within(text, "v1").1, None, "{text}");
    }
}

/// Limits are proven for every value the term can have: what is only
/// guessed, or said of a part of the variable, gives none.
#[test]
fn limits_hold_for_every_value() {
    let limits = |body: &str, term: &str| {
        let (ranges, line, at) = read(body);
        let bytes = |name: &str| match name {
            "a" | "b" | "n" => Some(8),
            "w" | "m" => Some(4),
            _ => None,
        };
        ranges.limits((&line, None), at, term, &bytes)
    };
    let guarded = |guard: &str, term: &str| limits(&format!("if ({guard}) use(a);"), term);
    for (guard, term, proven) in [
        ("a <= 6", "a", Some((0, 6))),
        ("a - 3 <= 3", "a - 3", Some((0, 3))),
        ("a <= 6", "(uint32_t)a", Some((0, 6))),
        ("a <= 6", "a * 2 + 1", Some((1, 13))),
        ("a <= 6", "a >> 1", Some((0, 3))),
        ("b == 0", "a & 7", Some((0, 7))),
        ("b == 0", "(uint64_t)(uint8_t)a", Some((0, 255))),
        ("b == 0", "(int64_t)(int8_t)a", Some((-128, 127))),
        ("b == 0", "a % 10", None),
        ("b == 0", "(uint32_t)a % 10", Some((0, 9))),
        ("b == 0", "a > b", Some((0, 1))),
        ("b == 0", "a != 0 ? 2 : 5", Some((2, 5))),
        // In 32 bits C has nothing past them, and nothing below 0 of an
        // unsigned number.
        ("b == 0", "(w + 1) % 6", Some((0, 5))),
        ("b == 0", "(w - 1) % 6", Some((0, 5))),
        ("b == 0", "(m + 1u) % 6", Some((0, 5))),
        ("b == 0", "(m + 1) % 6", None),
        ("b == 0", "(w + 1ull) % 6", None),
        ("b == 0", "((uint64_t)w - 1) % 6", None),
        ("b == 0", "(a + 1) % 6", None),
        // Below 0 is a large number.
        ("a <= 6", "a - 3", None),
        // One end only, and nothing.
        ("a >= 3", "a", None),
        ("b == 0", "a", None),
        ("n < 10", "n", None),
        ("n >= 0 && n < 10", "n", Some((0, 9))),
        // `n` is an `int`; with `8u` C subtracts and compares unsigned.
        ("n - 8 > 7 && n < 20", "n", Some((16, 19))),
        ("n - 8u > 7 && n < 20", "n", None),
        ("n - 8u <= 7", "n - 8", Some((0, 7))),
        // The low half is compared, the whole is used.
        ("(uint32_t)a <= 6", "a", None),
        ("(uint32_t)a <= 6", "(uint32_t)a", Some((0, 6))),
        // Another variable, and a value from memory.
        ("b <= 6", "a", None),
        ("a <= 6", "a + b", None),
        ("a <= 6", "*(uint32_t*)a", None),
        ("a <= 6", "sub_1000(a)", None),
    ] {
        assert_eq!(guarded(guard, term), proven, "{guard}: {term}");
    }
    assert_eq!(limits("if (a > 6) return 1;\na = b;\nuse(a);", "a"), None);
}

/// The helper between a number and its bits is no call: what is known of an
/// object holds past it.
#[test]
fn the_bits_of_a_number_are_no_call() {
    assert_eq!(calls("f(v1, __float_bits(0.5f))"), [(1, 24)]);
    assert_eq!(calls("__double_from_bits(v1) + 1.0"), []);
}

/// Every value a variable is given is a multiple of what all of them are.
#[test]
fn a_variable_is_a_multiple_of_what_every_value_it_is_given_is() {
    let of = |body: &str, term: &str| bounds(body, term).multiple;
    assert_eq!(of("v1 = a * 4;\nuse(v1);", "v1"), Some(4));
    assert_eq!(of("v1 = (uint64_t)a << 3;\nuse(v1);", "v1"), Some(8));
    assert_eq!(
        of("v1 = 0;\nv1 = a * 6;\nuse(v1);\nv1 = b * 4;", "v1"),
        Some(2)
    );
    // One more value that may be any number, or a step that is.
    assert_eq!(of("v1 = a * 4;\nuse(v1);\nv1 = b;", "v1"), None);
    assert_eq!(of("v1 = a * 4;\nv1 += b;\nuse(v1);", "v1"), None);
    assert_eq!(of("v1 = a * 4 + 1;\nuse(v1);", "v1"), None);
    // The caller gives a parameter its first value.
    assert_eq!(of("a = b * 4;\nuse(a);", "a"), None);
}
