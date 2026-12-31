use super::super::tail_copies::tree_of;
use super::super::truth::Bools;
use super::super::{equal_ends, tail_copies};

const HEADER: &str = "uint32_t f(uint32_t a, uint32_t b) {";

fn function(body: &str) -> Vec<String> {
    let mut lines = vec![HEADER.to_owned()];
    lines.extend(body.lines().skip(1).map(str::to_owned));
    lines.push("}".to_owned());
    lines
}

#[track_caller]
fn written_again(before: &str, after: &str) {
    let mut lines = function(before);
    tail_copies::apply(&mut lines);
    assert_eq!(lines, function(after));
}

#[track_caller]
fn joined(before: &str, after: &str) {
    let mut lines = function(before);
    equal_ends::apply_alike(&mut lines, &Bools::default());
    assert_eq!(lines, function(after));
}

/// `if (a) { try { v1 = g(a); if (v1 > 7) goto L; h(v1); } catch (int) {..} }
/// else { L: TAIL }`, where the region is marked by `begins` and `ends`.
fn jump_out(begins: &str, tail: &str, ends: &str) -> String {
    format!(
        "
    uint32_t v1, v2;
    if (a != 0) {{
        v2 = 3;
        // {begins}: exceptions go to landing_pad_40
        v1 = g(a);
        if (v1 > 7) goto L_10;
        h(v1);
        // {ends}
    }} else {{
        v2 = 4;
    L_10:
        {tail}
        v2 = 2;
    }}
    return v2;"
    )
}

/// The handler does not run for what `k` throws, wherever the jump to it
/// stands.
#[test]
fn a_call_is_not_written_again_inside_a_region() {
    for (begins, ends) in [
        ("try region 1 begins", "try region 1 ends"),
        (
            "try region 1 covers the calls up to its end",
            "try region 1 ends",
        ),
        ("__try region 1 begins", "__try region 1 ends"),
        ("catch-all region 1 begins", "catch-all region 1 ends"),
    ] {
        for call in ["k(b);", "ga[0] = k(b) + 1;", "if (b != 0) k(b);"] {
            let text = jump_out(begins, call, ends);
            written_again(&text, &text);
        }
    }
    // What cannot throw may stand there.
    let text = |then: &str, last: &str| {
        format!(
            "
    uint32_t v1, v2;
    // try region 1 begins: exceptions go to landing_pad_40
    v1 = g(a);
    if (a != 0) {{
        h(v1);
{then}
    }}
    h(a);
    // try region 1 ends
{last}    v2 = 2;
    return v2;"
        )
    };
    written_again(
        &text("        goto L_10;", "L_10:\n"),
        &text("        v2 = 2;\n        return v2;", ""),
    );
}

/// The marker says it of one line.
#[test]
fn a_call_is_not_written_again_on_a_marked_line() {
    let text = "
    uint32_t v1;
    // try region 1 covers the calls of the next line: exceptions go to landing_pad_40
    if (g(a) > 7) goto L_10;
    h(a);
    if (b != 0) {
    L_10:
        k(b);
    }
    return 0;";
    let mut lines = function(text);
    tail_copies::apply(&mut lines);
    for (at, line) in lines.iter().enumerate() {
        if line.contains("covers the calls") {
            assert!(!lines[at + 1].contains("k("), "{lines:#?}");
            assert!(lines[at + 1].contains("g(a)"), "{lines:#?}");
        }
    }
}

/// Both ends call `h(b)`; the exceptions of one go to a handler.
#[test]
fn a_call_in_a_region_is_not_joined_with_one_outside() {
    joined(
        "
    if (a != 0) {
        g(a);
        // try region 1 covers the calls of the next line: exceptions go to landing_pad_40
        h(b);
        k(b);
    } else {
        h(b);
        k(b);
    }
    return 0;",
        "
    if (a != 0) {
        g(a);
        // try region 1 covers the calls of the next line: exceptions go to landing_pad_40
        h(b);
    } else {
        h(b);
    }
    k(b);
    return 0;",
    );
}

/// The ends of two regions, whose beginnings stay in the arms, are no equal
/// lines behind the `if`.
#[test]
fn the_end_of_a_region_stays_in_the_block_of_its_beginning() {
    let text = "
    if (a != 0) {
        // try region 1 begins: exceptions go to landing_pad_40
        g(a);
        h(b);
        // try region 1 ends
    } else {
        // try region 1 begins: exceptions go to landing_pad_40
        k(b);
        h(b);
        // try region 1 ends
    }
    return 0;";
    joined(text, text);
}

/// A test that calls is not taken into the condition outside the region.
#[test]
fn a_test_in_a_region_stays_in_it() {
    for text in [
        "
    if (a != 0) goto L_10;
    // try region 1 begins: exceptions go to landing_pad_40
    if (g(b) != 0) goto L_10;
    // try region 1 ends
    h(a);
    h(b);
    h(3);
    h(4);
    h(5);
    h(6);
    h(7);
L_10:
    k(b);
    return 0;",
        "
    if (a != 0) {
        // try region 1 covers the calls of the next line: exceptions go to landing_pad_40
        if (g(b) != 0) {
            h(a);
            k(b);
        }
    }
    return 0;",
    ] {
        written_again(text, text);
        joined(text, text);
    }
}

#[test]
fn a_mark_names_the_regions_around_a_call() {
    let mut lines = function(
        "
    // try region 1 begins: x
    g(a);
    // __try region 2 covers the calls up to its end: x
    v1 = h();
    // __try region 2 ends
    // try region 3 covers the calls of the next line: x
    if (g(h(b)) != 0) k(a);
    // try region 1 ends
    g(b);",
    );
    let plain = lines.clone();
    assert!(super::mark(&mut lines[1..]));
    assert_eq!(lines[2], "    g(_within_1, a);");
    assert_eq!(lines[4], "    v1 = h(_within_1_2);");
    assert_eq!(
        lines[7],
        "    if (g(_within_1_3, h(_within_1_3, b)) != 0) k(_within_1_3, a);"
    );
    assert_eq!(lines[9], "    g(b);");
    assert!(super::held(&tree_of(HEADER, &lines[1..]).unwrap()));
    lines.swap(8, 9);
    assert!(!super::held(&tree_of(HEADER, &lines[1..]).unwrap()));
    lines.swap(8, 9);
    lines.iter_mut().for_each(super::unmark);
    assert_eq!(lines, plain);
}
