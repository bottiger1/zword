//! What a line of the text calls and names (`scan`): C++'s own grammar is
//! what is expected here.

use super::scan::Scan;

fn calls(code: &str) -> Option<Vec<&str>> {
    let calls = Scan::of(code).calls(&["sqrtf", "__float_bits"])?;
    Some(calls.into_iter().map(|call| &code[call]).collect())
}

#[test]
fn what_a_literal_or_a_comment_spells_is_no_code() {
    for line in [
        r#"    f("v1 (", g[v2] /* v3 ) // */ + '(');"#,
        r#"    f("\"v1\" // ( /*", g[v2] + '"');"#,
        r#"    f("\\", g[v2], '\'', "v1 ]" "(" /*v3*//*(*/);"#,
        r#"    f('\\', g[v2]); /* "v1" ( */"#,
    ] {
        let scan = Scan::of(line);
        let words: Vec<&str> = scan.words().map(|(_, word)| word).collect();
        assert_eq!(words, ["f", "g", "v2"], "{line}");
        let code = scan.code();
        assert_eq!(code.len(), line.len());
        for (at, _) in line.match_indices("v2") {
            assert_eq!(&code[at..at + 2], "v2");
        }
        assert!(!code.contains("v1") && !code.contains("v3"), "{code}");
        for bracket in ["(", ")"] {
            assert_eq!(code.matches(bracket).count(), 1, "{code}");
        }
        assert_eq!(calls(line).unwrap().len(), 1, "{line}");
        // The code of the code is itself.
        assert_eq!(Scan::of(&code).code(), code);
    }
    // The rest of the line is a comment, and the line not one statement.
    let noted = Scan::of("v1 = 2; // f(v2)").code();
    assert_eq!(noted.trim_end(), "v1 = 2; //");
    // A quote that belongs to a name.
    let scope = "v1 = `anonymous namespace'::f(v2);";
    assert_eq!(calls(scope).unwrap(), ["f(v2)"]);
}

#[test]
fn a_bracket_that_groups_or_casts_calls_nothing() {
    for code in [
        "if (v1 == (v2 & 3)) {",
        "} else if ((*(uint32_t *)(v1 + 8) & 4) != 0) {",
        "v1 = (uint32_t)(v2 + 1) * (v3 - (4 + v5));",
        "*(uint32_t *)(v1 + 8) = -(v2 + 1);",
        "if (v1) *(float*)(v2 + 4) = 1.0f;",
        "return (v1 > (v2)) ? (v3) : (v4);",
        "return !(v1 && (v2 || !!(v3)));",
        "v1 = ~(v2) + sizeof(v3) + v4[(v5 + 1)];",
        "case 3: (v1) = 2;",
        "v1 = sqrtf((v2 * v2)) + sqrtf(v3);",
        "return v1 /* f( */ + (v2);",
    ] {
        assert_eq!(calls(code).unwrap(), [""; 0], "{code}");
        assert!(Scan::of(code).acts_on_nothing(&["sqrtf"]), "{code}");
    }
}

/// Whatever is not known to be anything else.
#[test]
fn every_other_bracket_is_a_call_s() {
    for (code, found) in [
        ("v1 = f(v2);", &["f(v2)"][..]),
        ("v1 = C::slot_4/*~*/(v2, 1) + 2;", &["slot_4/*~*/(v2, 1)"]),
        ("v1 = f<int>(v2);", &["(v2)"]),
        ("v1 = f<g<int> >(v2);", &["(v2)"]),
        ("v1 = C::operator+(v2, 1);", &["(v2, 1)"]),
        ("v1 = C::operator-(v2, 1);", &["(v2, 1)"]),
        ("v1 = C::operator*(v2);", &["(v2)"]),
        ("v1 = C::operator<(v2, 1);", &["(v2, 1)"]),
        ("v1 = C::operator>(v2, 1);", &["(v2, 1)"]),
        ("v1 = C::operator[](v2, 1);", &["[](v2, 1)"]),
        ("v1 = C::operator()(v2, 1);", &["()(v2, 1)"]),
        ("v1 = C::operator uint32_t *(v2);", &["(v2)"]),
        ("v1 = (*v2)(v3);", &["(*v2)(v3)"]),
        (
            "v1 = (*(uint64_t *)(v2 + 8))(v3);",
            &["(*(uint64_t *)(v2 + 8))(v3)"],
        ),
        ("v1 = v2[3](v4);", &["[3](v4)"]),
        ("v1 = (v2)(v3);", &["(v2)(v3)"]),
        ("v1 = v2 (v3);", &["v2 (v3)"]),
        ("v1 = o->sqrtf(v2);", &["sqrtf(v2)"]),
        ("v1 = C::sqrtf(v2);", &["sqrtf(v2)"]),
        ("v1 = o->if(v2);", &["if(v2)"]),
        ("v1 = f(v2)(v3);", &["f(v2)", "(v2)(v3)"]),
        ("v1 = \"f\"(v2);", &["(v2)"]),
        ("f(g(v1));", &["f(g(v1))", "g(v1)"]),
        ("v1 = `f'(v2);", &["(v2)"]),
        ("v1 = sizeof(v2)(v3);", &["(v2)(v3)"]),
    ] {
        assert_eq!(calls(code).unwrap(), found, "{code}");
        assert!(!Scan::of(code).acts_on_nothing(&["sqrtf"]), "{code}");
    }
    for code in [
        "v1 = f(v2;",
        "v1 = v2);",
        "v1 = f(v2];",
        "delete v1;",
        "v1 = new int;",
    ] {
        assert_eq!(calls(code).map(|_| ()), None, "{code}");
    }
    assert!(!Scan::of("v1 = v2++;").acts_on_nothing(&[]));
    assert!(Scan::of("f(\"v2++\");").acts_on_nothing(&["f"]));
}

/// A function is called by any name C++ has for one, in any expression.
#[test]
fn an_operator_of_any_name_is_called() {
    let signs = [
        "+", "-", "*", "/", "%", "^", "&", "|", "~", "!", "=", "<", ">", "+=", "-=", "*=", "/=",
        "%=", "^=", "&=", "|=", "<<", ">>", ">>=", "<<=", "==", "!=", "<=", ">=", "<=>", "&&",
        "||", "++", "--", ",", "->*", "->", "()", "[]",
    ];
    let words = [
        " new",
        " delete",
        " new[]",
        " delete[]",
        " co_await",
        "\"\"_x",
        "\"\" _x",
        " bool",
        " uint32_t *",
        " const uint32_t*",
        " const uint32_t *",
        " uint32_t&",
        " uint32_t &&",
        " uint32_t*\\u{20}",
        " uint32_t *const",
        " Pair<int, char>",
        " Pair<int, Pair<int, char> >",
        " int (*)(int, char)",
        " int Shelf::*",
        " decltype(nullptr)",
        " Shelf::Caf\\u{e9}",
        "+<int>",
        ",<int, char>",
        "< <int>",
        " Pair<int>*<char>",
    ];
    let names = signs.iter().chain(&words).flat_map(|name| {
        ["", "Shelf::", "Pair<int, char>::", "v3->", "(*v3)."]
            .map(|scope| format!("{scope}operator{name}"))
    });
    called(names);
}

/// `caf\u{e9}(v2)`: a letter the text escapes is one of the name, wherever it
/// stands.
#[test]
fn a_letter_outside_ascii_belongs_to_the_name() {
    let names = [
        "\\u{e9}t",
        "r\\u{e9}el",
        "caf\\u{e9}",
        "\\u{e9}",
        "\\u{65e5}\\u{672c}",
        "Shelf::caf\\u{e9}",
        "Caf\\u{e9}::~Caf\\u{e9}",
        "Caf\\u{e9}::put<Caf\\u{e9}>",
        "put<Caf\\u{e9} *>",
        "caf\u{e9}",
        "\u{e9}",
        "f$",
        "f@4",
        "f?",
        "`lambda'",
        "}",
        "a#",
        "f\\",
    ];
    called(names.iter().map(|name| (*name).to_owned()));
    let scan = Scan::of("v1 = caf\\u{e9} + \\u{e9}v2 + 0x1f;");
    let words: Vec<&str> = scan.words().map(|(_, word)| word).collect();
    assert_eq!(words, ["v1", "caf\\u{e9}", "\\u{e9}v2"]);
}

/// Whether each of `names` before a list is a call, first in the line, as an
/// operand and as an argument.
#[track_caller]
fn called(names: impl Iterator<Item = String>) {
    for name in names {
        for (before, after) in [
            ("", ";"),
            ("v1 = ", ";"),
            ("v1 = 2 + ", " * 3;"),
            ("if (", " == v4) {"),
            ("f(v4, ", ", v5);"),
            ("return (uint32_t)", ";"),
        ] {
            let list = "(v2, k)";
            let code = format!("{before}{name}{list}{after}");
            let at = before.len() + name.len();
            let scan = Scan::of(&code);
            assert!(!scan.acts_on_nothing(&["f"]), "{code}");
            assert!(scan.lists().contains(&at), "{code}");
            if let Some(calls) = scan.calls(&["f"]) {
                assert!(
                    calls.iter().any(|call| call.end == at + list.len()),
                    "{code}"
                );
            }
        }
    }
}

/// The bytes of a name from either end, and the braces that are none of one.
#[test]
fn a_name_is_as_long_from_its_end_as_from_its_start() {
    use super::scan::{in_name, name_end, name_start};
    let text = r"if (a) {\u{e9}t\u{65e5}x2} \{ab} u{1}";
    let bytes = text.as_bytes();
    let (from, to) = (8, 25);
    assert_eq!(&text[from..to], r"\u{e9}t\u{65e5}x2");
    assert_eq!(name_end(bytes, from), to);
    assert_eq!(name_start(bytes, to), from);
    assert!(!in_name(bytes, 7) && !in_name(bytes, to));
    let braces = (to..text.len()).filter(|at| matches!(bytes[*at], b'{' | b'}'));
    assert!(braces.into_iter().all(|at| !in_name(bytes, at)));
    assert_eq!(name_end(bytes, bytes.len()), bytes.len());
}
