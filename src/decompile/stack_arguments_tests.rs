//! Stack arguments of the `--readable` view under their declared names, and
//! what else a function keeps in their slots (`stack_arguments`).

use super::super::guesses::{Guesses, apply_framed_with};
use super::super::stack_floor::StackFacts;
use super::{Kind, Phase, Received, Use, phases};

/// The facts of a Windows function whose prototype gives it the parameters
/// of [`HEADER`] from the fifth on.
fn facts() -> StackFacts {
    let received = |name: &str, spelling: &str, bytes: i64, kind: Kind| Received {
        name: name.to_owned(),
        spelling: spelling.to_owned(),
        bytes,
        kind,
    };
    StackFacts {
        entered_by_call: true,
        microsoft: true,
        entry_reads: [0x28, 0x30, 0x38, 0x40, 0x48, 0x50].into(),
        received: [
            (0x28, received("scale", "float", 4, Kind::Float)),
            (0x30, received("side", "enum side", 4, Kind::Enumeration)),
            (0x38, received("list", "struct item *", 8, Kind::Pointer)),
            (
                0x40,
                received("origin", "struct item &", 8, Kind::Reference),
            ),
            (0x48, received("only", "bool", 1, Kind::Bool)),
            (
                0x50,
                received("limit", "int", 4, Kind::Integer { signed: true }),
            ),
        ]
        .into(),
        ..StackFacts::default()
    }
}

const HEADER: &str = "void f(uint64_t a, uint64_t b, uint64_t c, uint64_t d, float scale, \
                      enum side side, struct item *list, const struct item &origin, bool only, \
                      int limit) {";

/// The body of a function under [`HEADER`] as the view shows it.
fn body_with(lines: &[&str], facts: &StackFacts) -> Vec<String> {
    let mut shown = vec![HEADER.to_owned()];
    shown.extend(lines.iter().map(|line| format!("    {line}")));
    shown.push("}".to_owned());
    let prior = Guesses::default();
    apply_framed_with(&mut shown, true, &prior, Some(facts), None, &[]);
    let from = shown.iter().position(|line| line.starts_with("void f("));
    shown[from.expect("the header") + 1..shown.len() - 1]
        .iter()
        .map(|line| line[4..].to_owned())
        .collect()
}

fn body(lines: &[&str]) -> Vec<String> {
    body_with(lines, &facts())
}

#[test]
fn a_load_of_an_argument_is_the_parameter() {
    for (load, shown) in [
        ("float v = *(float*)(rsp + 0x28);", "float v = scale;"),
        (
            "uint32_t v = *(uint32_t*)(rsp + 0x28);",
            "uint32_t v = *(uint32_t*)&scale;",
        ),
        (
            "uint32_t v = *(uint32_t*)(rsp + 0x30);",
            "uint32_t v = (uint32_t)side;",
        ),
        (
            "uint8_t v = *(uint8_t*)(rsp + 0x30);",
            "uint8_t v = (uint8_t)side;",
        ),
        (
            "struct item *v = *(struct item **)(rsp + 0x38);",
            "struct item *v = list;",
        ),
        ("g(*(uint64_t*)(rsp + 0x38) + 8);", "g((uint64_t)list + 8);"),
        (
            "g(*(uint64_t*)(rsp + 0x40) + 8);",
            "g((uint64_t)&origin + 8);",
        ),
        (
            "struct other *v = (struct other *)*(uint64_t*)(rsp + 0x40);",
            "struct other *v = (struct other *)&origin;",
        ),
        ("if (*(uint8_t*)(rsp + 0x48) != 0) g();", "if (only) g();"),
        ("g(*(int32_t*)(rsp + 0x50) >> 1);", "g(limit >> 1);"),
        (
            "g(*(uint32_t*)(rsp + 0x50) >> 1);",
            "g((uint32_t)limit >> 1);",
        ),
        ("g(*(uint8_t*)(rsp + 0x50));", "g((uint8_t)limit);"),
    ] {
        assert_eq!(body(&[load]), [shown], "{load}");
    }
}

#[test]
fn bytes_that_are_not_the_parameters_alone_keep_their_address() {
    for load in [
        // Above an `int` is what the caller left there.
        "g(*(uint64_t*)(rsp + 0x50));",
        "g(*(uint32_t*)(rsp + 0x54));",
        "g(*(uint8_t*)(rsp + 0x39));",
        "g(*(uint32_t*)(rsp + 0x38));",
    ] {
        assert_eq!(body(&[load]), [load], "{load}");
    }
    // Nor is one the text already names: it may have another value there.
    let named = ["limit = 3;", "g(*(uint32_t*)(rsp + 0x50));"];
    assert_eq!(body(&named), named);
    // A callee takes this by reference (`struct item *&`): of a cast it would
    // have a copy.
    let given = "g(*(struct item **)(rsp + 0x38));";
    assert_eq!(body(&[given]), [given]);
    // A callee that has the address may store.
    let handed = ["h(rsp + 0x50);", "g(*(uint32_t*)(rsp + 0x50));"];
    let mut facts = facts();
    facts.addresses.insert(0x50);
    assert_eq!(body_with(&handed, &facts), handed);
}

#[test]
fn what_the_function_stores_there_later_is_a_variable() {
    assert_eq!(
        body(&[
            "uint64_t v = *(uint64_t*)(rsp + 0x38);",
            "*(float*)(rsp + 0x38) = g(v);",
            "g();",
            "h(*(float*)(rsp + 0x38));",
        ]),
        [
            "float stack_38;",
            "uint64_t v = (uint64_t)list;",
            "stack_38 = g(v);",
            "g();",
            "h(stack_38);",
        ]
    );
    // A store that uses the argument.
    assert_eq!(
        body(&[
            "*(uint32_t*)(rsp + 0x50) = *(uint32_t*)(rsp + 0x50) >> 1;",
            "h(*(uint32_t*)(rsp + 0x50));",
        ]),
        [
            "uint32_t stack_50;",
            "stack_50 = (uint32_t)limit >> 1;",
            "h(stack_50);",
        ]
    );
}

/// Where the text does not show which it is, the variable is what the slot
/// is: the argument until something is stored.
#[test]
fn a_load_of_either_reads_a_copy_of_the_argument() {
    assert_eq!(
        body(&[
            "if (a != 0) *(uint32_t*)(rsp + 0x50) = 0;",
            "h(*(uint32_t*)(rsp + 0x50));",
        ]),
        [
            "uint32_t stack_50 = (uint32_t)limit;",
            "if (a != 0) stack_50 = 0;",
            "h(stack_50);",
        ]
    );
    // It would need bytes the parameter does not have.
    let wide = [
        "if (a != 0) *(uint64_t*)(rsp + 0x50) = b;",
        "h(*(uint64_t*)(rsp + 0x50));",
    ];
    assert_eq!(body(&wide), wide);
}

/// `seen.digit[*text - '0'] = 1` of an argument in the slot at 0x28 adds the
/// character to `rsp - 8`: no constant says that an index stays in the frame.
#[test]
fn an_index_added_to_a_frame_address_may_reach_every_argument() {
    for reach in [
        "*(uint8_t*)(rsp + c - 8) = 1;",
        "*(uint32_t*)(rsp + c * 4 - 0xb8) = 1;",
        "*(uint32_t*)(rsp + c * 4) = 1;",
        "uint8_t *p = (uint8_t *)(rsp - 0x48);",
    ] {
        for load in [
            "g(*(uint32_t*)(rsp + 0x50));",
            "g(*(uint64_t*)(rsp + 0x38));",
        ] {
            assert!(body(&[reach, load]).contains(&load.to_owned()), "{reach}");
        }
        let set = [
            reach,
            "g(*(uint32_t*)(rsp + 0x50));",
            "*(uint32_t*)(rsp + 0x50) = c;",
            "g(*(uint32_t*)(rsp + 0x50));",
        ];
        let shown = body(&set).join("\n");
        assert!(
            !shown.contains("limit") && !shown.contains("stack_50"),
            "{shown}"
        );
    }
    // A callee that has the address of an object stays in the object.
    let shown = body(&["h(rsp - 0x48);", "g(*(uint32_t*)(rsp + 0x50));"]);
    assert!(
        shown.contains(&"g((uint32_t)limit);".to_owned()),
        "{shown:?}"
    );
}

/// What a handler of an exception reads depends on where it was thrown.
#[test]
fn a_function_with_a_handler_keeps_the_slots_it_stores_in() {
    let lines = [
        "uint32_t v = *(uint32_t*)(rsp + 0x50);",
        "*(uint32_t*)(rsp + 0x50) = 0;",
        "h(v, *(uint32_t*)(rsp + 0x50));",
    ];
    let mut facts = facts();
    facts.guarded = true;
    assert_eq!(body_with(&lines, &facts), lines);
}

/// The phases of the loads of `x` in `lines`, a text whose stores are
/// `x = ...`: `E` for the argument, `O` for a stored value, `?` for either.
fn loads(lines: &[&str]) -> String {
    let lines: Vec<String> = lines.iter().map(|&line| line.to_owned()).collect();
    let mut uses = Vec::new();
    for (line, text) in lines.iter().enumerate() {
        for (at, _) in text.match_indices("X") {
            uses.push(Use {
                line,
                span: at..at + 1,
                offset: 0x28,
                bytes: 4,
                stored: text[at + 1..].starts_with(" = "),
            });
        }
    }
    let Some(found) = phases(&lines, 0..lines.len(), &uses) else {
        return "?".to_owned();
    };
    uses.iter()
        .zip(found)
        .filter(|(one, _)| !one.stored)
        .map(|(_, phase)| match phase {
            Phase::Entry => 'E',
            Phase::Own => 'O',
        })
        .collect()
}

#[test]
fn the_phases_follow_the_control_flow() {
    for (lines, wanted) in [
        (&["f(X);", "X = 1;", "f(X);"][..], "EO"),
        (&["X = X + 1;", "f(X);"], "EO"),
        // A store on one of two ways.
        (&["if (a) X = 1;", "f(X);"], "?"),
        (&["if (a) {", "    X = 1;", "}", "f(X);"], "?"),
        (&["if (a) {", "    X = 1;", "    f(X);", "}"], "O"),
        (
            &["if (a) {", "    X = 1;", "} else {", "    f(X);", "}"],
            "?",
        ),
        // The load is above the store and comes after it in the next round.
        (&["while (a) {", "    f(X);", "    X = 1;", "}"], "?"),
        (&["do {", "    f(X);", "    X = 1;", "} while (a);"], "?"),
        (&["do {", "    X = 1;", "} while (X);"], "?"),
        (&["while (X) {", "    X = 1;", "}"], "?"),
        (&["for (; a; a++) X = X + 1;"], "?"),
        (&["while (a) {", "    X = 1;", "    f(X);", "}"], "O"),
        (
            &["f(X);", "while (a) {", "    X = 1;", "    f(X);", "}"],
            "EO",
        ),
        (
            &["L_1:", "f(X);", "X = 1;", "if (a) goto L_1;", "f(X);"],
            "?",
        ),
        // Two loops of `goto`s that share lines are one.
        (
            &[
                "L_1:",
                "f(X);",
                "L_2:",
                "g();",
                "if (a) goto L_1;",
                "X = 1;",
                "if (b) goto L_2;",
            ],
            "?",
        ),
        // Ways around the store.
        (&["if (a) goto L_1;", "X = 1;", "L_1:", "f(X);"], "?"),
        (
            &["X = 1;", "if (a) goto L_1;", "f();", "L_1:", "f(X);"],
            "O",
        ),
        (
            &[
                "switch (a) {",
                "case 1:",
                "    X = 1;",
                "case 2:",
                "    f(X);",
                "}",
            ],
            "?",
        ),
        (
            &[
                "switch (a) {",
                "case 1:",
                "    X = 1;",
                "    f(X);",
                "    break;",
                "}",
            ],
            "O",
        ),
        (&["if (a)", "    X = 1;", "f(X);"], "?"),
        // A jump to nowhere, and one whose end is not known.
        (&["f(X);", "X = 1;", "goto L_9;"], "?"),
        // Names in strings and comments are no jumps.
        (&["f(X, \"goto L_9;\"); // goto L_9;", "X = 1;"], "E"),
    ] {
        assert_eq!(loads(lines), wanted, "{lines:?}");
    }
}

#[test]
fn a_load_of_more_than_was_stored_is_of_either() {
    let lines: Vec<String> = ["a = 1;", "b = 2;"].map(str::to_owned).into();
    let one = |line: usize, bytes: i64, stored: bool| Use {
        line,
        span: 0..1,
        offset: 0x28,
        bytes,
        stored,
    };
    let of = |bytes: i64| phases(&lines, 0..2, &[one(0, 4, true), one(1, bytes, false)]);
    assert_eq!(of(4), Some(vec![Phase::Own, Phase::Own]));
    assert_eq!(of(1), Some(vec![Phase::Own, Phase::Own]));
    assert_eq!(of(8), None);
}
