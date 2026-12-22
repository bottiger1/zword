//! The quiet view of stored lines (`quiet`).

use super::{
    SourceLine, Unknown,
    origin::Basis,
    quiet::{QuietLine, line, partial_line, project},
    tokens::{Token, TokenKind},
};

/// A stored line whose tokens are the given substrings, in order.
fn stored(text: &str, tokens: &[(&str, TokenKind)]) -> SourceLine {
    let mut from = 0;
    let tokens = tokens
        .iter()
        .map(|(part, kind)| {
            let start = from + text[from..].find(part).expect("token text in the line");
            from = start + part.len();
            Token {
                start: start as u32,
                len: part.len() as u16,
                kind: *kind,
                origin: 0,
                basis: Basis::Derived,
                origin_truncated: false,
                entity: None,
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

/// The text the quiet view prints for a line, `None` when left out.
fn shown(source: &SourceLine) -> Option<String> {
    let text = super::quiet::stored(source).map(|text| text.into_owned());
    // Shown as stored, the projection of the stored text is the same.
    assert_eq!(text, project(source, &source.text));
    text
}

#[test]
fn an_inferred_argument_list_loses_its_comment_and_keeps_its_markers() {
    let source = stored(
        "    v1 = add6(rcx, /*?*/ rdx) /* arguments inferred */;",
        &[
            ("v1", TokenKind::Local),
            ("=", TokenKind::Operator),
            ("add6", TokenKind::Function),
            ("(", TokenKind::Punct),
            ("rcx", TokenKind::Param),
            ("rdx", TokenKind::Param),
            (")", TokenKind::Punct),
        ],
    );
    assert_eq!(
        shown(&source).as_deref(),
        Some("    v1 = add6(rcx, /*?*/ rdx);")
    );
}

#[test]
fn a_string_loses_its_address_but_not_its_look_alike_text() {
    let source = stored(
        r#"    puts("/* arguments inferred */ /* 0x10 */" /* 0x140003000 */);"#,
        &[
            ("puts", TokenKind::Function),
            ("(", TokenKind::Punct),
            (
                r#""/* arguments inferred */ /* 0x10 */""#,
                TokenKind::String,
            ),
            (")", TokenKind::Punct),
        ],
    );
    assert_eq!(
        shown(&source).as_deref(),
        Some(r#"    puts("/* arguments inferred */ /* 0x10 */");"#)
    );
}

#[test]
fn a_truncated_string_and_other_comments_are_kept() {
    for text in [
        r#"    puts("dog" /* 0x140003000, truncated, 300 bytes */);"#,
        "    return speak(rcx); /* tail call */",
        "    return speak(/* forwarded */); /* tail call */",
        "    register_handler(add6 /* inferred function start */);",
    ] {
        let tokens: Vec<(&str, TokenKind)> = if text.contains("\"dog\"") {
            vec![("\"dog\"", TokenKind::String)]
        } else {
            vec![("(", TokenKind::Punct), (")", TokenKind::Punct)]
        };
        assert_eq!(shown(&stored(text, &tokens)).as_deref(), Some(text));
    }
}

#[test]
fn a_line_without_tokens_is_shown_as_stored() {
    let source = stored("    speak() /* arguments inferred */;", &[]);
    assert_eq!(line(&source), QuietLine::Cut(Vec::new()));
}

#[test]
fn the_assumes_header_keeps_only_unusual_clauses() {
    let standard = "// assumes: microsoft_x64 at 3 calls with inferred arguments; \
                    2 stores of stack arguments shown only as the arguments of their calls; \
                    1 store overwritten before any read not shown; \
                    the stack cookie is intact: 1 check and its store not shown; \
                    saves of rbx, rsi not shown, assuming each call reaches only the objects it is handed";
    assert_eq!(shown(&stored(standard, &[])), None);
    let unusual = "// assumes: microsoft_x64 at 1 call with inferred arguments; \
                   rax is set for 1 call, which the convention does not pass; \
                   saves of rbx not shown, assuming each call reaches only the objects it is handed";
    assert_eq!(
        shown(&stored(unusual, &[])).as_deref(),
        Some("// assumes: rax is set for 1 call, which the convention does not pass")
    );
}

/// The assumption that indexed stores stay within their stack objects
/// bears on whether the text is complete: the quiet view keeps it.
#[test]
fn the_bounded_stores_clause_stays_in_the_quiet_view() {
    let header = format!(
        "// assumes: sysv_amd64 at 1 call with inferred arguments; {}",
        super::emit_text::BOUNDED_STORES
    );
    assert_eq!(
        shown(&stored(&header, &[])),
        Some(format!("// assumes: {}", super::emit_text::BOUNDED_STORES))
    );
}

#[test]
fn the_direction_flag_clear_at_entry_is_a_standard_clause() {
    let header = "// assumes: microsoft_x64 at 1 call with inferred arguments; \
                  df is clear at entry, as the convention requires";
    assert_eq!(shown(&stored(header, &[])), None);
}

#[test]
fn the_stack_pointer_a_text_reads_stays_declared_in_the_quiet_view() {
    // The clause is there only when the text shows the stack pointer, and
    // the quiet view names no standard set it could stand in: it is kept
    // where the standard clauses beside it are left out.
    let header = "// assumes: microsoft_x64 at 1 call with inferred arguments; \
                  rsp is the stack pointer this code is entered with; \
                  saves of rbx not shown, assuming each call reaches only the objects it is handed";
    assert_eq!(
        shown(&stored(header, &[])).as_deref(),
        Some("// assumes: rsp is the stack pointer this code is entered with")
    );
    let only = "// assumes: rsp is the stack pointer this code is entered with";
    assert_eq!(shown(&stored(only, &[])).as_deref(), Some(only));
}

#[test]
fn a_partial_line_names_the_first_reason_and_counts_the_rest() {
    let unknowns = [
        Unknown {
            address: Some(0x140001010),
            reason: "floating-point call argument is not rendered".to_owned(),
        },
        Unknown {
            address: None,
            reason: "another".to_owned(),
        },
    ];
    assert_eq!(
        partial_line(&unknowns[0], 4),
        "// partial: floating-point call argument is not rendered (at 0x140001010); 4 more"
    );
    assert_eq!(partial_line(&unknowns[1], 0), "// partial: another");
}

#[test]
fn a_rewritten_line_loses_the_same_occurrence_of_each_comment() {
    // Another layer named the callee; the string still holds the look-alike.
    let source = stored(
        r#"    v1 = sub_9000("/* arguments inferred */") /* arguments inferred */;"#,
        &[
            ("v1", TokenKind::Local),
            ("sub_9000", TokenKind::Function),
            ("(", TokenKind::Punct),
            (r#""/* arguments inferred */""#, TokenKind::String),
            (")", TokenKind::Punct),
        ],
    );
    assert_eq!(
        project(
            &source,
            r#"    count = add6("/* arguments inferred */") /* arguments inferred */;"#
        )
        .as_deref(),
        Some(r#"    count = add6("/* arguments inferred */");"#)
    );
    let header = stored(
        "// assumes: saves of rbx not shown, assuming each call reaches only the objects it is handed",
        &[],
    );
    assert_eq!(
        project(
            &header,
            "// assumes: saves of rbx not shown, assuming each call reaches only the objects it is \
             handed"
        ),
        None
    );
}

/// What a layer writes on the `// assumes:` line is what its text rests on:
/// it stays, and a clause it took out does not come back.
#[test]
fn a_clause_another_layer_adds_to_the_header_is_kept() {
    let header = stored(
        "// assumes: sysv_amd64 at 1 call with inferred arguments; rbx read as the caller left it",
        &[],
    );
    let quiet = |shown: &str| project(&header, shown);
    assert_eq!(
        quiet(
            "// assumes: sysv_amd64 at 1 call with inferred arguments; a `bool` read after a call \
             still holds 0 or 1; f returns the enum its prototype gives"
        )
        .as_deref(),
        Some(
            "// assumes: a `bool` read after a call still holds 0 or 1; f returns the enum its \
             prototype gives"
        )
    );
    assert_eq!(
        quiet("// assumes: sysv_amd64 at 1 call with inferred arguments"),
        None
    );
    assert_eq!(quiet("// assumes:"), None);
}
