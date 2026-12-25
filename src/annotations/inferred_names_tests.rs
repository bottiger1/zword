//! Variable names inferred at read time (`inferred_names`).

use super::{Inferred, Source, identifiers, infer, register_name, rename_page, written};
use crate::decompile::{
    SourceLine,
    library_types::{LibraryTypes, TypedName},
    origin::Basis,
    protos::Family,
    tokens::{EntityRef, Token, TokenKind},
};

/// A stored line whose tokens are the given substrings, in order. Locals
/// named `vN` carry the variable entity `N`.
fn stored(text: &str, tokens: &[(&str, TokenKind)]) -> SourceLine {
    let mut from = 0;
    let tokens = tokens
        .iter()
        .map(|(part, kind)| {
            let start = from + text[from..].find(part).expect("token text in the line");
            from = start + part.len();
            let entity = match kind {
                TokenKind::Local => part
                    .strip_prefix('v')
                    .and_then(|rest| rest.parse().ok())
                    .map(|id| EntityRef::Variable { id }),
                _ => None,
            };
            Token {
                start: start as u32,
                len: part.len() as u16,
                kind: *kind,
                origin: 0,
                basis: Basis::Derived,
                origin_truncated: false,
                entity,
                assumption: None,
            }
        })
        .collect();
    SourceLine {
        frame_store: None,
        text: text.to_owned(),
        source: None,
        call_sites: Vec::new(),
        stack_accesses: Vec::new(),
        tokens,
    }
}

/// Library types typing each `(name, callees)` from the built-in table.
fn typed(rows: &[(&str, &[&str])]) -> LibraryTypes {
    LibraryTypes {
        basis: "inferred".to_owned(),
        variables: rows
            .iter()
            .map(|(name, via)| TypedName {
                name: (*name).to_owned(),
                kind: if name.starts_with('v') {
                    "local"
                } else {
                    "parameter"
                }
                .to_owned(),
                ty: "int".to_owned(),
                c_type: "int".to_owned(),
                source: "built_in_table".to_owned(),
                via: via.iter().map(|via| (*via).to_owned()).collect(),
                role: "argument 0".to_owned(),
            })
            .collect(),
        ..LibraryTypes::default()
    }
}

fn names(lines: &[SourceLine], types: Option<&LibraryTypes>) -> Vec<(String, String)> {
    infer(lines, Some(Family::Posix), types, &|_| false, &|_| false)
        .into_iter()
        .map(|inferred| (inferred.was, inferred.name))
        .collect()
}

fn pair(was: &str, name: &str) -> (String, String) {
    (was.to_owned(), name.to_owned())
}

use TokenKind::{Function, Keyword, Literal, Local, Operator, Param, Type};

/// `int sub_1000(int rdi)` reading `v1 = read(rdi, rsi, 0x10)` then
/// `close(rdi)`.
fn reader() -> Vec<SourceLine> {
    vec![
        stored(
            "int64_t sub_1000(uint32_t rdi, uint64_t rsi) {",
            &[
                ("int64_t", Type),
                ("sub_1000", Function),
                ("uint32_t", Type),
                ("rdi", Param),
                ("uint64_t", Type),
                ("rsi", Param),
            ],
        ),
        stored(
            "    ssize_t v1 = read(rdi, rsi, 0x10);",
            &[
                ("ssize_t", Type),
                ("v1", Local),
                ("=", Operator),
                ("read", Function),
                ("rdi", Param),
                ("rsi", Param),
                ("0x10", Literal),
            ],
        ),
        stored("    close(rdi);", &[("close", Function), ("rdi", Param)]),
        stored("    return v1;", &[("return", Keyword), ("v1", Local)]),
        stored("}", &[]),
    ]
}

#[test]
fn a_parameter_passed_to_prototyped_calls_takes_their_parameter_name() {
    let lines = reader();
    let types = typed(&[("rdi", &["close", "read"]), ("rsi", &["read"])]);
    let found = names(&lines, Some(&types));
    // read(int fd, void *buf, size_t nbytes) and close(int fd) agree.
    assert!(found.contains(&pair("rdi", "fd")), "{found:?}");
    assert!(found.contains(&pair("rsi", "buf")), "{found:?}");
    // v1 = read(...) has no well-known result name.
    assert!(!found.iter().any(|(was, _)| was == "v1"), "{found:?}");
}

#[test]
fn without_library_types_no_callee_gives_a_name() {
    let lines = reader();
    assert!(names(&lines, None).is_empty());
    // A callee the types do not name for this variable does not either.
    let types = typed(&[("rdi", &["write"])]);
    assert!(names(&lines, Some(&types)).is_empty());
}

#[test]
fn callees_that_disagree_leave_the_identifier() {
    let lines = vec![
        stored(
            "    memcpy(v1, rdi, 8);",
            &[
                ("memcpy", Function),
                ("v1", Local),
                ("rdi", Param),
                ("8", Literal),
            ],
        ),
        stored(
            "    memcpy(rsi, v1, 8);",
            &[
                ("memcpy", Function),
                ("rsi", Param),
                ("v1", Local),
                ("8", Literal),
            ],
        ),
    ];
    let types = typed(&[
        ("v1", &["memcpy"]),
        ("rdi", &["memcpy"]),
        ("rsi", &["memcpy"]),
    ]);
    let found = names(&lines, Some(&types));
    assert!(!found.iter().any(|(was, _)| was == "v1"), "{found:?}");
    assert!(found.contains(&pair("rdi", "src")), "{found:?}");
    assert!(found.contains(&pair("rsi", "dest")), "{found:?}");
}

#[test]
fn a_doubtful_or_computed_argument_gives_no_name() {
    let lines = vec![
        stored(
            "    close(/*?*/ rdi);",
            &[("close", Function), ("rdi", Param)],
        ),
        stored(
            "    close(v1 + 1);",
            &[
                ("close", Function),
                ("v1", Local),
                ("+", Operator),
                ("1", Literal),
            ],
        ),
        // A cast is looked through.
        stored(
            "    close((int32_t)v2);",
            &[("close", Function), ("int32_t", Type), ("v2", Local)],
        ),
    ];
    let types = typed(&[("rdi", &["close"]), ("v1", &["close"]), ("v2", &["close"])]);
    assert_eq!(names(&lines, Some(&types)), vec![pair("v2", "fd")]);
}

#[test]
fn a_well_known_result_names_its_only_assignment() {
    let lines = vec![
        stored(
            "    size_t v1 = strlen(rsi);",
            &[
                ("size_t", Type),
                ("v1", Local),
                ("=", Operator),
                ("strlen", Function),
                ("rsi", Param),
            ],
        ),
        stored(
            "    *(uint8_t*)v1 = 0;",
            &[("uint8_t*", Type), ("v1", Local), ("0", Literal)],
        ),
        stored(
            "    v2 = strlen(rdi) /* arguments inferred */;",
            &[
                ("v2", Local),
                ("=", Operator),
                ("strlen", Function),
                ("rdi", Param),
            ],
        ),
        stored(
            "    v2 = v2 + 1;",
            &[("v2", Local), ("v2", Local), ("1", Literal)],
        ),
    ];
    let types = typed(&[("v1", &["strlen"]), ("v2", &["strlen"])]);
    // A store through v1 does not assign it; v2 is assigned twice. The
    // parameter of strlen is `s`, a generic name.
    assert_eq!(names(&lines, Some(&types)), vec![pair("v1", "len")]);
}

fn counted(header: &str, var: &str) -> SourceLine {
    let indent = &header[..header.len() - header.trim_start().len()];
    let text = format!("{indent}for ({var} = 0; {var} != rsi; {var} = {var} + 1) {{");
    stored(
        &text,
        &[
            ("for", Keyword),
            (var, Local),
            ("0", Literal),
            (var, Local),
            ("rsi", Param),
            (var, Local),
            (var, Local),
            ("1", Literal),
        ],
    )
}

#[test]
fn counters_of_nested_loops_are_i_j_and_unique() {
    let lines = vec![
        stored(
            "    uint64_t v1, v2;",
            &[("uint64_t", Type), ("v1", Local), ("v2", Local)],
        ),
        stored("    uint32_t v3;", &[("uint32_t", Type), ("v3", Local)]),
        stored("    uint8_t *v4;", &[("uint8_t *", Type), ("v4", Local)]),
        counted("    ", "v1"),
        counted("        ", "v2"),
        stored(
            "            v5 = v5 + v2;",
            &[("v5", Local), ("v5", Local), ("v2", Local)],
        ),
        stored("        }", &[]),
        stored("    }", &[]),
        counted("    ", "v3"),
        stored("    }", &[]),
        // A pointer is not a counter.
        counted("    ", "v4"),
        stored("    }", &[]),
        // Nor an integer that starts at another value (a pointer walk).
        stored("    uint64_t v6;", &[("uint64_t", Type), ("v6", Local)]),
        stored(
            "    for (v6 = rdi; v6 != rsi; v6 = v6 + 1) {",
            &[
                ("for", Keyword),
                ("v6", Local),
                ("rdi", Param),
                ("v6", Local),
                ("rsi", Param),
                ("v6", Local),
                ("v6", Local),
                ("1", Literal),
            ],
        ),
        stored("    }", &[]),
    ];
    assert_eq!(
        names(&lines, None),
        vec![pair("v1", "i"), pair("v2", "j"), pair("v3", "i_2")]
    );
}

#[test]
fn a_counter_assigned_in_the_body_is_not_named() {
    let lines = vec![
        stored("    uint64_t v1;", &[("uint64_t", Type), ("v1", Local)]),
        counted("    ", "v1"),
        stored(
            "        if (v1 == 3) v1 = 7;",
            &[
                ("if", Keyword),
                ("v1", Local),
                ("3", Literal),
                ("v1", Local),
                ("7", Literal),
            ],
        ),
        stored("    }", &[]),
    ];
    assert!(names(&lines, None).is_empty());
}

#[test]
fn annotated_identifiers_and_taken_names_are_respected() {
    let lines = reader();
    let types = typed(&[("rdi", &["close", "read"]), ("rsi", &["read"])]);
    let found: Vec<(String, String)> = infer(
        &lines,
        Some(Family::Posix),
        Some(&types),
        &|identifier| identifier == "rdi",
        &|name| name == "buf",
    )
    .into_iter()
    .map(|inferred| (inferred.was, inferred.name))
    .collect();
    assert_eq!(found, vec![pair("rsi", "buf_2")]);
}

#[test]
fn a_parameter_written_by_the_function_keeps_its_register() {
    let mut lines = reader();
    lines.insert(3, stored("    rdi = 0;", &[("rdi", Local), ("0", Literal)]));
    let types = typed(&[("rdi", &["close", "read"])]);
    assert!(names(&lines, Some(&types)).is_empty());
}

#[test]
fn register_names_are_never_given() {
    for name in ["rdi", "r8", "r8d", "xmm0", "eax", "x0", "w3"] {
        assert!(register_name(name), "{name}");
    }
    for name in ["fd", "len", "buf", "rdx_value"] {
        assert!(!register_name(name), "{name}");
    }
    assert!(!super::acceptable("rdi"));
    assert!(!super::acceptable("v3"));
    assert!(!super::acceptable("this"));
    assert!(!super::acceptable("int"));
    assert!(super::acceptable("fd"));
}

#[test]
fn identifiers_skip_literals_comments_and_numbers() {
    let text = r#"    v1 = f("v1 x", 'v', 0x1f, v2) /* v1 */; // v3"#;
    let found: Vec<&str> = identifiers(text)
        .into_iter()
        .map(|range| &text[range])
        .collect();
    assert_eq!(found, vec!["v1", "f", "v2"]);
}

#[test]
fn every_page_shows_the_same_names_and_other_layers_win() {
    let lines = reader();
    let names = vec![
        Inferred {
            was: "rdi".to_owned(),
            name: "fd".to_owned(),
            source: Source::Argument {
                callee: "read".to_owned(),
                index: 0,
                declared: "fd".to_owned(),
                calls: 2,
            },
        },
        Inferred {
            was: "rsi".to_owned(),
            name: "buf".to_owned(),
            source: Source::Argument {
                callee: "read".to_owned(),
                index: 1,
                declared: "buf".to_owned(),
                calls: 1,
            },
        },
    ];
    // Page 1: a layer renamed rsi in the header.
    let shown = [
        "int64_t sub_1000(uint32_t rdi, uint64_t count) {",
        "    ssize_t v1 = read(rdi, rsi, 0x10);",
    ];
    let (texts, applied) = rename_page(&lines[..2], &shown, &names);
    assert_eq!(
        texts,
        vec![
            "int64_t sub_1000(uint32_t fd, uint64_t count) {",
            "    ssize_t v1 = read(fd, rsi, 0x10);",
        ]
    );
    assert_eq!(applied.len(), 1);
    // Page 2: the same name.
    let shown: Vec<&str> = lines[2..].iter().map(|line| line.text.as_str()).collect();
    let (texts, _) = rename_page(&lines[2..], &shown, &names);
    assert_eq!(texts[0], "    close(fd);");
}

/// `a && v1 != 0` reads `v1`; `a && &v1` and `a & &v1` hand out its address.
#[test]
fn a_name_behind_a_logical_and_is_read() {
    let written = |text: &str| {
        let start = text.find("v1").expect("the name");
        written(text, start, start + 2, false)
    };
    for text in [
        "if (v2 != 0 && v1 != 0) {",
        "if (v2 != 0 &&v1 == 0) return;",
        "v3 = v2 & v1;",
        "v3 = f(v2) & v1;",
    ] {
        assert!(!written(text), "{text}");
    }
    for text in [
        "f(&v1);",
        "v3 = &v1;",
        "if (v2 != 0 && &v1 != v3) {",
        "if (v2 != 0 && (v1 = f()) != 0) {",
        "v1 = 0;",
        "v1++;",
    ] {
        assert!(written(text), "{text}");
    }
}
