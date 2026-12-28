//! What each text computes is read off the lines given; the expected text is
//! what a reader would write for the same reads.

use super::*;

fn body_of(text: &str) -> Vec<String> {
    let mut lines = vec!["uint64_t f(uint64_t a) {".to_owned()];
    lines.extend(text.trim_matches('\n').lines().map(str::to_owned));
    lines.push("}".to_owned());
    lines
}

fn bools() -> Bools {
    Bools {
        calls: ["is_open".to_owned()].into(),
        ..Bools::default()
    }
}

fn split_text(text: &str) -> String {
    let mut lines = body_of(text);
    split(&mut lines, &bools());
    lines[1..lines.len() - 1].join("\n")
}

fn settled(text: &str) -> String {
    let mut lines = body_of(text);
    settle(&mut lines);
    lines[1..lines.len() - 1].join("\n")
}

fn same(text: &str) {
    assert_eq!(split_text(text), text.trim_matches('\n'));
}

#[test]
fn values_with_other_readers_part() {
    let text = "
    uint64_t v2;
    v2 = same(a);
    if ((uint32_t)v2 == 0) return 0;
    v2 = is_open(a);
    if ((uint8_t)v2 != 0) use(a);
    v2 = next(a);
    return v2;";
    let expected = "    uint64_t v3 = same(a);
    if ((uint32_t)v3 == 0) return 0;
    uint64_t v4 = is_open(a);
    if ((uint8_t)v4 != 0) use(a);
    uint64_t v2 = next(a);
    return v2;";
    assert_eq!(split_text(text), expected);
}

#[test]
fn the_first_value_is_given_with_the_declaration() {
    let text = "
    uint64_t v2 = is_open(a);
    if ((uint8_t)v2 != 0) use(a);
    v2 = next(a);
    return v2;";
    let expected = "    uint64_t v3 = is_open(a);
    if ((uint8_t)v3 != 0) use(a);
    uint64_t v2 = next(a);
    return v2;";
    assert_eq!(split_text(text), expected);
}

/// Both values come to the last line, so they are one group.
#[test]
fn values_that_meet_stay_together() {
    same(
        "
    uint64_t v2 = is_open(a);
    if ((uint8_t)v2 != 0) {
        v2 = next(a);
    }
    return v2;",
    );
    same(
        "
    uint64_t v2 = is_open(a);
    if (a != 0) v2 = next(a);
    use((uint8_t)v2);
    return v2;",
    );
}

/// The value of the last round is read at the top of the next.
#[test]
fn a_loop_brings_a_value_round() {
    same(
        "
    uint64_t v2 = next(a);
    while (a != 0) {
        use(v2);
        v2 = is_open(a);
        if ((uint8_t)v2 != 0) break;
    }",
    );
}

#[test]
fn a_variable_that_may_be_read_elsewhere_stays() {
    // Its address is taken.
    same(
        "
    uint64_t v2 = is_open(a);
    if ((uint8_t)v2 != 0) fill(&v2);
    v2 = next(a);
    return v2;",
    );
    // It is given a value inside a condition.
    same(
        "
    uint64_t v2 = is_open(a);
    if ((uint8_t)v2 != 0) use(a);
    if ((v2 = next(a)) != 0) use(v2);",
    );
    // Code behind the body reads registers by their names.
    let mut lines = body_of(
        "
    uint64_t v2 = is_open(a);
    if ((uint8_t)v2 != 0) use(a);
    v2 = next(a);
    return v2;",
    );
    lines.push("landing_pad_10:".to_owned());
    lines.push("    use(v2);".to_owned());
    let before = lines.clone();
    split(&mut lines, &bools());
    assert_eq!(lines, before);
}

/// On one way the reader finds no value: which one the text means is not
/// known.
#[test]
fn a_reader_without_a_value_keeps_the_name() {
    same(
        "
    uint64_t v2;
    if (a != 0) v2 = is_open(a);
    if ((uint8_t)v2 != 0) use(a);
    v2 = next(a);
    return v2;",
    );
}

/// The group is given its value in two arms, so it is declared above them.
#[test]
fn a_group_of_two_arms_is_declared_above() {
    let text = "
    uint64_t v2;
    if (a != 0) {
        v2 = is_open(a);
    } else {
        v2 = is_open(0);
    }
    if ((uint8_t)v2 != 0) use(a);
    v2 = next(a);
    return v2;";
    let expected = "    uint64_t v3;
    uint64_t v2;
    if (a != 0) {
        v3 = is_open(a);
    } else {
        v3 = is_open(0);
    }
    if ((uint8_t)v3 != 0) use(a);
    v2 = next(a);
    return v2;";
    assert_eq!(split_text(text), expected);
}

#[test]
fn a_variable_read_at_one_size_has_that_type() {
    let text = "
    uint64_t v2 = next(a);
    if ((uint32_t)v2 != 0) use((uint32_t)v2 + 1);";
    let expected = "    uint32_t v2 = next(a);
    if (v2 != 0) use(v2 + 1);";
    assert_eq!(settled(text), expected);
    let text = "
    uint64_t v2 = next(a);
    if ((int32_t)v2 < 0) use(a);";
    let expected = "    int32_t v2 = next(a);
    if (v2 < 0) use(a);";
    assert_eq!(settled(text), expected);
}

/// One reader takes it as unsigned: the signed ones keep their conversion.
#[test]
fn a_signed_and_an_unsigned_reader() {
    let text = "
    uint64_t v1, v2;
    v2 = next(a);
    if ((int32_t)v2 < 0) use((uint32_t)v2);
    v1 = next(v1);";
    let expected = "    uint64_t v1;
    uint32_t v2;
    v2 = next(a);
    if ((int32_t)v2 < 0) use(v2);
    v1 = next(v1);";
    assert_eq!(settled(text), expected);
}

#[test]
fn a_reader_of_all_bits_or_of_two_sizes_keeps_the_type() {
    for text in [
        "    uint64_t v2 = next(a);\n    if ((uint32_t)v2 != 0) use(v2);",
        "    uint64_t v2 = next(a);\n    if ((uint32_t)v2 != 0) use((uint8_t)v2);",
        "    uint64_t v2 = next(a);\n    if ((uint32_t)v2 != 0) return /*~ v2 */;",
        "    uint64_t v2 = next(a);\n    if ((uint32_t)v2[1] != 0) use(a);",
    ] {
        assert_eq!(settled(text), text);
    }
}

/// `truth` reads declarations of one name: each `bool` has its own.
#[test]
fn groups_in_a_shared_declaration_become_bools() {
    let mut lines = body_of(
        "
    uint64_t v1, v2;
    do {
        v1 = next(a);
        v2 = is_open(v1);
        if ((uint8_t)v2 != 0) use(v1);
        v2 = is_open(a);
    } while ((uint8_t)v2 != 0);
    use(v1);",
    );
    split(&mut lines, &bools());
    super::super::truth::apply(&mut lines, &bools());
    settle(&mut lines);
    let text = lines.join("\n");
    assert!(text.contains("    bool v2;\n"), "{text}");
    assert!(text.contains("        if (v2) use(v1);\n"), "{text}");
    assert!(text.contains("    } while (v2);\n"), "{text}");
}

/// The bound of a loop reads the variable: `i < v1` declares nothing.
#[test]
fn a_bound_of_a_loop_is_a_reader() {
    let text = "
    uint64_t v1;
    uint32_t i;
    v1 = same(a, b);
    if ((uint32_t)v1 == 0) return 0;
    v1 = next(a);
    for (i = 0; i < v1; i++) {
        use(i);
    }";
    let now = split_text(text);
    assert!(
        now.contains(" = same(a, b);\n    if ((uint32_t)v2 == 0)"),
        "{now}"
    );
    assert!(
        now.contains("v1 = next(a);\n    for (i = 0; i < v1; i++) {\n"),
        "{now}"
    );
}

#[test]
fn the_groups_of_a_whole_function() {
    let text = |note: &str| {
        body_of(&format!(
            "
    uint64_t v2;
    v2 = first(a);
    use(v2); /* v2 */
    v2 = next(v2{note});
    use(a, v2);"
        ))
    };
    let found = parts(&text(""));
    assert_eq!(found.len(), 1);
    let part = &found[0];
    assert_eq!((part.name.as_str(), part.home, part.given), ("v2", 1, None));
    let [first, next] = [part.places[0].2, part.places[3].2];
    assert_ne!(first, next);
    let expected = [
        (2, 4, first),
        (3, 8, first),
        (3, 16, first),
        (4, 4, next),
        (4, 14, first),
        (5, 11, next),
    ];
    assert_eq!(part.places, expected);
    assert_eq!(part.sets, [(first, vec![2]), (next, vec![4])].into());
    assert_eq!(part.reads, [(first, vec![3, 4]), (next, vec![5])].into());
    // A note beside a new value may speak of either.
    assert_eq!(parts(&text(" /* v2 */")), []);
}
