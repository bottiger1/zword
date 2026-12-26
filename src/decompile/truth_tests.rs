//! Expected texts are written by hand from what C computes: `x != 0` of a
//! `bool` is the `bool`, and only a condition reads any other byte the same.

use super::truth::{Bools, apply, keys};

const RULES: &str =
    "// assumes: a `bool` read after a call or a store through another pointer still holds 0 or 1";

fn known() -> Bools {
    let names = |names: &[&str]| names.iter().map(|&name| name.to_owned()).collect();
    Bools {
        calls: names(&[
            "ready",
            "door::open",
            "box<int>::has",
            "qualit\\u{e9}",
            "C::operator==",
            "C::operator,",
            "C::operator\\u{20}bool",
        ]),
        virtuals: names(&["alive"]),
        places: names(&[".on", ".lit.value", "g_ready", "lamp::shown", ".rows[]"]),
    }
}

fn shown(header: &str, body: &str) -> String {
    let mut lines: Vec<String> = header.lines().map(str::to_owned).collect();
    lines.extend(body.lines().skip(1).map(|line| line.trim_end().to_owned()));
    lines.push("}".to_owned());
    apply(&mut lines, &known());
    lines.pop();
    let head = header.lines().count();
    assert_eq!(lines[..head].join("\n"), header);
    lines[head..].join("\n")
}

const HEADER: &str = "bool f(struct lamp *l, bool now, int wide, uint8_t byte) {";

#[track_caller]
fn reads(header: &str, pairs: &[(&str, &str)]) {
    for (before, after) in pairs {
        assert_eq!(
            shown(header, &format!("\n    {before}")),
            format!("    {after}"),
            "{before}"
        );
    }
}

#[track_caller]
fn stay(header: &str, lines: &[&str]) {
    for line in lines {
        reads(header, &[(line, line)]);
    }
}

#[test]
fn a_condition_reads_a_bool_as_one() {
    reads(
        HEADER,
        &[
            ("if ((uint8_t)ready(l) != 0) {", "if (ready(l)) {"),
            (
                "if ((uint8_t)ready(l) == 0) return 0;",
                "if (!ready(l)) return 0;",
            ),
            (
                "} else if ((uint8_t)ready(l) == 0) {",
                "} else if (!ready(l)) {",
            ),
            ("} while ((uint8_t)ready(l) != 0);", "} while (ready(l));"),
            ("while (l->on == 0) {", "while (!l->on) {"),
            (
                "for (v1 = 0; l->on != 0; v1 = v1 + 1) {",
                "for (v1 = 0; l->on; v1 = v1 + 1) {",
            ),
            (
                "if (now != 0 && wide != 0 && now == 0) {",
                "if (now && wide != 0 && !now) {",
            ),
            (
                "if (v1 < 3 || l->a[v1].on == 0) {",
                "if (v1 < 3 || !l->a[v1].on) {",
            ),
            (
                "if (!(l->on == 0 || wide == 0)) {",
                "if (!(!l->on || wide == 0)) {",
            ),
            ("v1 = l->on != 0 ? 3 : 4;", "v1 = l->on ? 3 : 4;"),
            (
                "v1 = (l->on == 0 ? g(1) : 4) + 2;",
                "v1 = (!l->on ? g(1) : 4) + 2;",
            ),
            (
                "if ((uint8_t)l->__vftable->alive(l) == 0) {",
                "if (!l->__vftable->alive(l)) {",
            ),
            (
                "if (v1 != 0 && (uint8_t)v1->__base_0.__vftable->alive(&v1->x, 3) != 0) {",
                "if (v1 != 0 && v1->__base_0.__vftable->alive(&v1->x, 3)) {",
            ),
            (
                "if ((uint8_t)((struct lamp *)v1)->__vftable->alive(v1) != 0) {",
                "if (((struct lamp *)v1)->__vftable->alive(v1)) {",
            ),
            (
                "if (g_ready != 0 && lamp::shown == 0) {",
                "if (g_ready && !lamp::shown) {",
            ),
            ("if (l->lit.value == 0) {", "if (!l->lit.value) {"),
            ("if (l->rows[v1 + 1] != 0) {", "if (l->rows[v1 + 1]) {"),
            ("if (next(l)->on == 0) {", "if (!next(l)->on) {"),
        ],
    );
}

/// Names of any spelling, and strings and notes in a list, are no operators
/// and no brackets.
#[test]
fn names_strings_and_notes_are_whole() {
    reads(
        HEADER,
        &[
            (
                "if ((uint8_t)box<int>::has(l, 2) != 0) {",
                "if (box<int>::has(l, 2)) {",
            ),
            (
                "if ((uint8_t)qualit\\u{e9}(l) == 0) {",
                "if (!qualit\\u{e9}(l)) {",
            ),
            (
                "if ((uint8_t)C::operator==(l, v1) == 0) {",
                "if (!C::operator==(l, v1)) {",
            ),
            (
                "if ((uint8_t)C::operator,(l, v1) != 0) {",
                "if (C::operator,(l, v1)) {",
            ),
            (
                "if ((uint8_t)C::operator\\u{20}bool(l) != 0) {",
                "if (C::operator\\u{20}bool(l)) {",
            ),
            (
                "if ((uint8_t)ready(\") == 0 && (\") == 0) {",
                "if (!ready(\") == 0 && (\")) {",
            ),
            ("if ((uint8_t)ready(')') == 0) {", "if (!ready(')')) {"),
            (
                "if ((uint8_t)ready(?) /* the call shows (0 */ == 0 && now != 0) {",
                "if (!ready(?) /* the call shows (0 */ && now) {",
            ),
            (
                "if ((uint8_t)ready(l /* rdx=v2? */) != 0) {  // l->on == 0",
                "if (ready(l /* rdx=v2? */)) {  // l->on == 0",
            ),
        ],
    );
    stay(
        HEADER,
        &[
            "log(\"if (l->on == 0) and now != 0\");",
            "if ((uint8_t)unready(l) != 0) {",
            "if ((uint8_t)x::ready(l) != 0) {",
            "if ((uint8_t)l->ready(l) != 0) {",
            "if ((uint8_t)alive(l) != 0) {",
            "if ((uint8_t)l->alive(l) != 0) {",
            "if ((uint8_t)w\\u{20}ready(l) != 0 & v1) {",
            "/* l->on == 0 */ g(1);",
        ],
    );
}

/// Every byte but 0 is true to a condition; as a number 2 is not 1.
#[test]
fn the_byte_of_a_bool_is_not_its_truth() {
    let assumed = &format!("{RULES}\n{HEADER}");
    reads(
        assumed,
        &[
            ("if (*(uint8_t*)&l->on != 0) {", "if (l->on) {"),
            (
                "if (wide == 1 || *(uint8_t*)&l->on == 0) {",
                "if (wide == 1 || !l->on) {",
            ),
        ],
    );
    // Nothing says that it holds 0 or 1.
    stay(HEADER, &["if (*(uint8_t*)&l->on != 0) {"]);
    stay(
        assumed,
        &[
            "if (*(uint8_t*)&l->on == 1) {",
            "if ((*(uint8_t*)&l->on & 1) == 0) {",
            "if ((*(uint8_t*)&l->on ^ 1) != 0) {",
            "if (*(uint8_t*)&l->on != v1) {",
            "v1 = *(uint8_t*)&l->on;",
            "return (*(uint8_t*)&l->on != 0);",
            "return *(uint8_t*)&l->on == 0;",
            "v1 = (*(uint8_t*)&l->on != 0) + 1;",
            "*(uint8_t*)&l->on = 0;",
            "l->on = v1;",
            "if (l->on == 1) {",
            "if (l->on + v1 != 0) {",
            "if (v1 + l->on != 0) {",
            "if ((l->on & v1) != 0) {",
            "if (~l->on == 0) {",
            "if (!l->on == 0) {",
            "if (-l->on != 0) {",
            "if (l->on == 0 & v1) {",
            "if (l->on == 0x10) {",
            "if (l->on == 0.0) {",
            "if (&l->on == 0) {",
            "if (*l->on == 0) {",
            "if (l->on->x == 0) {",
            "return (l->on != 0);",
            "v1 = l->on != 0;",
            "g(l->on != 0);",
            "v1 = v2 + (l->on == 0);",
            "v1 = v2 ? l->on != 0 : 3;",
        ],
    );
}

/// Only a prototype that says `bool`, and only the low byte.
#[test]
fn what_is_no_bool_stays() {
    stay(
        HEADER,
        &[
            "if (ready(l) != 0) {",
            "if ((uint32_t)ready(l) != 0) {",
            "if ((int32_t)ready(l) == 0) {",
            "if ((uint64_t)(uint8_t)ready(l) == 0) {",
            "if (((uint8_t)ready(l) ^ 1) != 0) {",
            "if ((uint8_t)ready(l) == 1) {",
            "if ((uint8_t)ready(l) + 1 == 0) {",
            "if ((uint8_t)other(l) != 0) {",
            "if (wide != 0) {",
            "if (byte == 0) {",
            "if (l->off == 0) {",
            "if (l->dim.value == 0) {",
            "if (on == 0) {",
            "if (l->g_ready == 0) {",
            "v1 = (uint8_t)ready(l);",
            "v1 = (uint8_t)ready(l) * 4 + 2;",
            "g((uint8_t)ready(l));",
            "g((uint8_t)ready(l) != 0);",
            "if ((*l->test)(l) != 0) {",
        ],
    );
}

#[test]
fn a_bool_is_returned_and_given_to_one() {
    reads(
        HEADER,
        &[
            ("return (uint8_t)ready(l);", "return ready(l);"),
            ("return (uint8_t)now;", "return now;"),
            ("return ((uint8_t)ready(l) != 0);", "return ready(l);"),
            ("return ((uint8_t)ready(l) == 0);", "return !ready(l);"),
            ("return l->on == 0;", "return !l->on;"),
            (
                "if (wide < 0) return (uint8_t)now;",
                "if (wide < 0) return now;",
            ),
            ("now = (uint8_t)ready(l);", "now = ready(l);"),
            ("now = (uint8_t)ready(l) != 0;", "now = ready(l);"),
            ("v1 = (uint8_t)ready(l) == 0;", "v1 = !ready(l);"),
            ("bool v1 = (uint8_t)ready(l);", "bool v1 = ready(l);"),
        ],
    );
    let wide = "uint64_t f(struct lamp *l, bool now) {";
    stay(
        wide,
        &[
            "return (uint8_t)ready(l);",
            "return ((uint8_t)ready(l) != 0);",
            "return (uint8_t)now;",
            "l->now = (uint8_t)ready(l);",
            "*now = (uint8_t)ready(l);",
        ],
    );
    // A return type that is a guess.
    stay(
        "bool /*~*/ f(struct lamp *l) {",
        &["return (uint8_t)ready(l);"],
    );
}

#[test]
fn a_variable_that_only_holds_bools_is_one() {
    assert_eq!(
        shown(
            HEADER,
            "
    uint64_t v1 = ready(l);
    uint8_t v2;
    uint64_t v3;
    if ((uint8_t)v1 == 0) return 0;
    if (wide == 3) v2 = 0;
    else v2 = l->on;
    v3 = 1;
    if (v2 != 0) v3 = v1x;
    v3 = ready(l);
    return (uint8_t)v3;"
        ),
        "    bool v1 = ready(l);
    bool v2;
    uint64_t v3;
    if (!v1) return 0;
    if (wide == 3) v2 = false;
    else v2 = l->on;
    v3 = 1;
    if (v2) v3 = v1x;
    v3 = ready(l);
    return (uint8_t)v3;"
    );
    assert_eq!(
        shown(
            HEADER,
            "
    uint32_t v1 = (uint8_t)ready(l);
    uint64_t v2;
    if (now) {
        v2 = (uint8_t)v1;
    } else {
        v2 = 1u;
    }
    v4 = (uint8_t)v2 * 4 + (uint8_t)v1;
    return (uint8_t)v2;"
        ),
        "    bool v1 = ready(l);
    bool v2;
    if (now) {
        v2 = v1;
    } else {
        v2 = true;
    }
    v4 = (uint8_t)v2 * 4 + (uint8_t)v1;
    return v2;"
    );
}

/// The register holds more than the result, an address or another value is
/// given, or nothing but numbers.
#[test]
fn a_variable_that_holds_more_stays() {
    for body in [
        "
    uint64_t v1 = ready(l);
    if ((uint8_t)v1 == 0) return v1;",
        "
    uint64_t v1 = ready(l);
    if ((uint32_t)v1 == 0) return 0;",
        "
    uint8_t v1 = other(l);
    if (v1 == 0) return 0;",
        "
    uint8_t v1 = *(uint8_t*)&l->on;
    if (v1 == 0) return 0;",
        "
    uint8_t v1 = 0;
    if (v1 == 0) return 0;",
        "
    uint8_t v1 = (uint8_t)ready(l) + 1;
    if (v1 == 0) return 0;",
        "
    uint8_t v1 = l->on;
    v1 = 2;
    if (v1 == 0) return 0;",
        "
    uint8_t v1 = l->on;
    v1 += 1;
    if (v1 == 0) return 0;",
        "
    uint8_t v1 = l->on;
    while ((v1 = next(l)) != 0) {",
        "
    uint8_t v1 = l->on;
    for (v1 = 5; v1 != 0; v1 = v1 - 1) {",
        "
    uint8_t v1 = l->on;
    fill(&v1);
    if (v1 == 0) return 0;",
        "
    uint8_t v1 = l->on;
    v1++;",
        "
    uint64_t v1 = ready(l);
    g((uint8_t)v1, 1 /*~ low byte; upper bits of v1 kept */);",
        "
    extern uint8_t g_1;
    g_1 = l->on;
    if (g_1 == 0) return 0;",
        "
    uint8_t v1, v2;
    v1 = l->on;
    if (v1 == 0) return 0;",
        "
    uint8_t v1[2] = {0};
    v1 = l->on;",
    ] {
        assert_eq!(shown(HEADER, body), body[1..], "{body}");
    }
}

#[test]
fn a_member_is_told_by_what_holds_it() {
    let found = |place: &str| {
        let (one, two) = keys(place)?;
        Some(
            format!("{one} {}", two.unwrap_or_default())
                .trim()
                .to_owned(),
        )
    };
    assert_eq!(found("v1->on").as_deref(), Some(".on"));
    assert_eq!(
        found("(*v1).lit.value").as_deref(),
        Some(".value .lit.value")
    );
    assert_eq!(found("g_ready").as_deref(), Some("g_ready"));
    assert_eq!(found("l->rows[v1[2] + 1]").as_deref(), Some(".rows[]"));
    assert_eq!(found("*v1"), None);
    assert_eq!(found("3"), None);
    assert_eq!(found(""), None);
}
