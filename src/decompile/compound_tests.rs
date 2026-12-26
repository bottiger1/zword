//! Expected texts are written by hand from what C computes for the long form.

use super::compound::apply;

/// `declared` stand before the statement.
#[track_caller]
fn becomes_after(declared: &[&str], before: &str, after: &str) {
    let mut lines = vec!["uint64_t f(struct dog *a, uint64_t b) {".to_owned()];
    lines.extend(declared.iter().map(|line| format!("    {line}")));
    lines.push(format!("    {before}"));
    lines.push("}".to_owned());
    let at = lines.len() - 2;
    let mut wanted = lines.clone();
    wanted[at] = format!("    {after}");
    apply(&mut lines);
    assert_eq!(lines, wanted);
}

#[track_caller]
fn becomes(before: &str, after: &str) {
    becomes_after(&[], before, after);
}

#[track_caller]
fn stays(line: &str) {
    becomes(line, line);
}

#[test]
fn one_operation_on_a_value_is_short() {
    for (before, after) in [
        ("v1 = v1 + 1;", "v1++;"),
        ("v1 = v1 - 1;", "v1--;"),
        ("v1 = v1 + 0x10;", "v1 += 0x10;"),
        ("v1 = v1 - v2 * 3;", "v1 -= v2 * 3;"),
        ("v1 = v1 * (v2 + 1);", "v1 *= (v2 + 1);"),
        ("v1 = v1 & ~v2;", "v1 &= ~v2;"),
        ("v1 = v1 | v2 & 3;", "v1 |= v2 & 3;"),
        ("v1 = v1 ^ 1;", "v1 ^= 1;"),
        ("v1 = v1 << 5;", "v1 <<= 5;"),
        ("v1 = v1 >> v2 + 1;", "v1 >>= v2 + 1;"),
        ("v1 = v1 + 1.0f;", "v1 += 1.0f;"),
        ("v1 = v1 + v1;", "v1 += v1;"),
        ("a->on.n = a->on.n + 1;", "a->on.n++;"),
        (
            "a->rows[v1 & 3] = a->rows[v1 & 3] | 2;",
            "a->rows[v1 & 3] |= 2;",
        ),
        (
            "((struct cat *)a)->n = ((struct cat *)a)->n - 1;",
            "((struct cat *)a)->n--;",
        ),
        // `*v1++` moves the pointer.
        ("*v1 = *v1 + 1;", "*v1 += 1;"),
        (
            "*(uint32_t*)(b + 8) = *(uint32_t*)(b + 8) + 1;",
            "*(uint32_t*)(b + 8) += 1;",
        ),
        ("(*v1).n = (*v1).n + 1;", "(*v1).n += 1;"),
        (
            "v1 = v1 ^ _mm(-0.0f) /* 0x1000 */;",
            "v1 ^= _mm(-0.0f) /* 0x1000 */;",
        ),
        (
            "v1 = v1 + g(a, \"; v2 = v2 + 1\");",
            "v1 += g(a, \"; v2 = v2 + 1\");",
        ),
    ] {
        becomes(before, after);
    }
}

#[test]
fn statements_behind_a_condition_and_steps_are_found() {
    for (before, after) in [
        ("if (a != 0) v1 = v1 + 1;", "if (a != 0) v1++;"),
        (
            "} else if (g(\")\") == 2) v1 = v1 | 2;",
            "} else if (g(\")\") == 2) v1 |= 2;",
        ),
        ("else v1 = v1 - 2;", "else v1 -= 2;"),
        (
            "v2 = v1; v1 = v1 + 1; v3 = v3 + 2;",
            "v2 = v1; v1++; v3 += 2;",
        ),
        (
            "for (v1 = 0; v1 < 4; v1 = v1 + 1) {",
            "for (v1 = 0; v1 < 4; v1++) {",
        ),
        (
            "for (; v1 != 0; v1 = v1 - 1) v2 = v2 + v1;",
            "for (; v1 != 0; v1--) v2 += v1;",
        ),
        ("case 3: v1 = v1 + 1; break;", "case 3: v1++; break;"),
    ] {
        becomes(before, after);
    }
}

/// `x + 1u` of an `int` wraps, `x++` need not.
#[test]
fn an_unsigned_one_counts_an_unsigned_variable() {
    for ty in ["uint32_t", "uint64_t", "uint8_t"] {
        let line = format!("{ty} v0, v1;");
        becomes_after(&[&line], "v1 = v1 + 1u;", "v1++;");
        becomes_after(&[&line], "v1 = v1 - 1u;", "v1--;");
    }
    becomes_after(&["int v1;"], "v1 = v1 + 1u;", "v1 += 1u;");
    becomes_after(&["float v1;"], "v1 = v1 + 1u;", "v1 += 1u;");
    becomes_after(&["uint32_t *v1;"], "v1 = v1 + 1u;", "v1 += 1u;");
    becomes("a->n = a->n - 1u;", "a->n -= 1u;");
}

#[test]
fn another_value_stays_long() {
    for line in [
        // `v1 -= v2 - v3` adds `v3`.
        "v1 = v1 - v2 - v3;",
        "v1 = v1 + v2 + v3;",
        "v1 = v1 - v2 + v3;",
        "v1 = v1 * v2 + v3;",
        "v1 = v1 * v2 / v3;",
        "v1 = v1 & v2 | v3;",
        "v1 = v1 << 2 << 3;",
        "v1 = v1 + 1 < v2;",
        "v1 = v1 + 1 == v2;",
        "v1 = v1 + 1 ? v2 : v3;",
        "v1 = v1 + 1 && v2;",
        "v1 = v2 + 1;",
        "v1 = v11 + 1;",
        "v1 = v1->n + 1;",
        "v1 = v1[2] + 1;",
        "v1 = -v1 + 1;",
        "v1 = v2 + v1;",
        "v1 = (uint8_t)(v1 + 1);",
        "v1 = (uint32_t)v1 + 1;",
        "v1 = v2 = v1 + 1;",
        "v1 = v1 + 1, v2 = 3;",
        "uint32_t v1 = v1 + 1;",
        "a->n = b->n + 1;",
        "a->n = a->n2 + 1;",
        "a->rows[v1] = a->rows[v2] + 1;",
        "if ((v1 = v1 + 1) < 3) {",
        "g(v1 = v1 + 1);",
        "return v1 = v1 + 1;",
        "// v1 = v1 + 1;",
        "g(\"v1 = v1 + 1;\");",
        "g(a /* v1 = v1 + 1; */);",
        "while (v1 = v1 + 1);",
    ] {
        stays(line);
    }
}

/// The place is worked out once in the short form, and a call may change it.
#[test]
fn a_place_with_effects_stays_long() {
    for line in [
        "g(a)->n = g(a)->n + 1;",
        "(*v2)(a)->n = (*v2)(a)->n + 1;",
        "a->rows[g(1)] = a->rows[g(1)] + 1;",
        "a->rows[v1++] = a->rows[v1++] + 1;",
        "*(v2 = b) = *(v2 = b) + 1;",
        "a->n = a->n + g(a);",
        "b = b + g(a);",
        "a->n = a->n + (uint32_t)(*v2)(a);",
        // The note would be lost.
        "a->n /* 0x8 */ = a->n /* 0x8 */ + 1;",
        "a->n = a->n /*~*/ + 1;",
    ] {
        stays(line);
    }
    becomes("v1 = v1 + (uint8_t)g(a);", "v1 += (uint8_t)g(a);");
    becomes(
        "a->n = a->n + (uint32_t)(v1 + 2);",
        "a->n += (uint32_t)(v1 + 2);",
    );
    let line = "v1 = v1 + g(a);";
    becomes_after(&["h(&v1);"], line, line);
    becomes_after(&["extern int v1;"], line, line);
}

#[test]
fn a_volatile_place_stays_long() {
    let line = "g_ticks = g_ticks + 1;";
    becomes_after(&["extern volatile int g_ticks;"], line, line);
    becomes_after(&["extern int g_ticks;"], line, "g_ticks++;");
    stays("*(volatile int *)b = *(volatile int *)b + 1;");
    let line = "g_dog.age = g_dog.age | 1;";
    becomes_after(&["extern volatile struct dog g_dog;"], line, line);
}
