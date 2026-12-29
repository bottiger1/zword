use super::*;
use crate::analysis::{
    AnalysisStatus, ExceptionCallSite, ExceptionClause, ExceptionCleanupEvidence,
    PeExceptionScopeEvidence, PeExceptionScopeWitness, PeExceptionTermination, PeFh4Catch,
    PeFh4Evidence,
};
use crate::decompile::origin::Basis;
use crate::decompile::tokens::Token;
use crate::decompile::{CallSiteEvidence, SourceSpan};

fn line(text: &str, calls: &[u64]) -> SourceLine {
    SourceLine {
        frame_store: None,
        text: text.to_owned(),
        source: None,
        call_sites: calls
            .iter()
            .map(|&address| CallSiteEvidence {
                source: SourceSpan {
                    address,
                    size: 5,
                    bytes: "e800000000".to_owned(),
                },
                indirect: false,
                tail: false,
            })
            .collect(),
        stack_accesses: Vec::new(),
        tokens: Vec::new(),
    }
}

/// A range, spelled so that one-range lists read as lists.
fn span(start: u64, end: u64) -> Range<u64> {
    start..end
}

fn texts(lines: &[SourceLine]) -> Vec<&str> {
    lines.iter().map(|line| line.text.as_str()).collect()
}

fn region(number: usize, ranges: &[Range<u64>]) -> Region {
    Region {
        number,
        keyword: "try",
        ranges: ranges.to_vec(),
        handler: format!("handler {number}"),
        landing_pad: None,
        structure: None,
    }
}

fn mark_all(lines: &mut Vec<SourceLine>, regions: &[Region]) {
    assert!(mark(lines, regions, 1000, 1 << 20));
}

#[test]
fn braces_skip_literals_and_comments() {
    assert_eq!(braces("if (a) {"), (1, 0));
    assert_eq!(braces("} else {"), (0, -1));
    assert_eq!(braces("}"), (-1, -1));
    assert_eq!(braces("f(\"{\", '}'); // {"), (0, 0));
    assert_eq!(braces("x = 1; /* } */ y = 2;"), (0, 0));
    assert_eq!(braces("g(\"\\\"{\");"), (0, 0));
}

#[test]
fn labels_are_told_apart() {
    assert!(label("    case 3:") == Label::Case);
    assert!(label("    default:") == Label::Case);
    assert!(label("L_401020:") == Label::Goto);
    assert!(label("    x = a ? b : c;") == Label::None);
}

/// A run of protected calls is enclosed; lines without calls between them
/// are inside, and the unprotected call after them is not.
#[test]
fn a_run_of_calls_is_enclosed() {
    let mut lines = vec![
        line("uint64_t f() {", &[]),
        line("    v1 = g();", &[0x10]),
        line("    v2 = v1 + 1;", &[]),
        line("    h(v2);", &[0x20]),
        line("    k();", &[0x30]),
        line("    return v2;", &[]),
        line("}", &[]),
    ];
    mark_all(&mut lines, &[region(1, &[span(0x10, 0x25)])]);
    assert_eq!(
        texts(&lines),
        [
            "uint64_t f() {",
            "    // try region 1 begins: handler 1",
            "    v1 = g();",
            "    v2 = v1 + 1;",
            "    h(v2);",
            "    // try region 1 ends",
            "    k();",
            "    return v2;",
            "}",
        ]
    );
}

/// A run that starts inside a block and ends after it takes in the whole
/// block when nothing outside the region is in it. Its test may run before the
/// region, so it does not begin there.
#[test]
fn a_run_is_extended_to_whole_statements() {
    let mut lines = vec![
        line("uint64_t f(uint64_t a) {", &[]),
        line("    if (a) {", &[]),
        line("        g();", &[0x10]),
        line("    }", &[]),
        line("    h();", &[0x20]),
        line("    return 0;", &[]),
        line("}", &[]),
    ];
    mark_all(&mut lines, &[region(1, &[span(0x10, 0x30)])]);
    assert_eq!(
        texts(&lines),
        [
            "uint64_t f(uint64_t a) {",
            "    // try region 1 covers the calls up to its end: handler 1",
            "    if (a) {",
            "        g();",
            "    }",
            "    h();",
            "    // try region 1 ends",
            "    return 0;",
            "}",
        ]
    );
}

/// A protected call whose block also holds an unprotected one cannot be
/// enclosed with the call after the block: each line is marked alone.
#[test]
fn a_run_that_cannot_be_enclosed_is_marked_line_by_line() {
    let mut lines = vec![
        line("uint64_t f(uint64_t a) {", &[]),
        line("    if (a) {", &[]),
        line("        k();", &[0x50]),
        line("        g();", &[0x10]),
        line("    }", &[]),
        line("    h();", &[0x20]),
        line("    return 0;", &[]),
        line("}", &[]),
    ];
    mark_all(&mut lines, &[region(2, &[span(0x10, 0x30)])]);
    assert_eq!(
        texts(&lines),
        [
            "uint64_t f(uint64_t a) {",
            "    if (a) {",
            "        k();",
            "        // try region 2 covers the calls of the next line: handler 2",
            "        g();",
            "    }",
            "    // try region 2 covers the calls of the next line: handler 2",
            "    h();",
            "    return 0;",
            "}",
        ]
    );
}

/// An unprotected call splits a region into two runs; a line with calls
/// both inside and outside is not marked; a label ends a run.
#[test]
fn outside_calls_and_labels_split_runs() {
    let mut lines = vec![
        line("void f() {", &[]),
        line("    a();", &[0x10]),
        line("    b();", &[0x14]),
        line("    c();", &[0x90]),
        line("    d(e());", &[0x18, 0x94]),
        line("    a2();", &[0x1c]),
        line("L_1:", &[]),
        line("    b2();", &[0x20]),
        line("}", &[]),
    ];
    mark_all(&mut lines, &[region(1, &[span(0x10, 0x30)])]);
    assert_eq!(
        texts(&lines),
        [
            "void f() {",
            "    // try region 1 begins: handler 1",
            "    a();",
            "    b();",
            "    // try region 1 ends",
            "    c();",
            "    d(e());",
            "    // try region 1 covers the calls of the next line: handler 1",
            "    a2();",
            "L_1:",
            "    // try region 1 covers the calls of the next line: handler 1",
            "    b2();",
            "}",
        ]
    );
}

/// Nested regions: the outer run opens first and closes last.
#[test]
fn nested_regions_nest() {
    let mut lines = vec![
        line("void f() {", &[]),
        line("    a();", &[0x10]),
        line("    b();", &[0x20]),
        line("    c();", &[0x30]),
        line("}", &[]),
    ];
    // The inner region is the middle call; the outer covers all three
    // through two rows, as a table of a nested try lists them.
    let regions = [
        region(1, &[0x10..0x18, 0x30..0x38, 0x20..0x28]),
        region(2, &[span(0x20, 0x28)]),
    ];
    mark_all(&mut lines, &regions);
    assert_eq!(
        texts(&lines),
        [
            "void f() {",
            "    // try region 1 begins: handler 1",
            "    a();",
            "    // try region 2 covers the calls of the next line: handler 2",
            "    b();",
            "    c();",
            "    // try region 1 ends",
            "}",
        ]
    );
}

/// Runs of two regions that cross are marked line by line.
#[test]
fn crossing_runs_are_marked_line_by_line() {
    let mut lines = vec![
        line("void f(uint64_t x) {", &[]),
        line("    a();", &[0x10]),
        line("    if (x) {", &[]),
        line("        b();", &[0x20]),
        line("    }", &[]),
        line("    c();", &[0x30]),
        line("}", &[]),
    ];
    let regions = [
        region(1, &[span(0x10, 0x28)]),
        region(2, &[span(0x20, 0x38)]),
    ];
    mark_all(&mut lines, &regions);
    assert_eq!(
        texts(&lines),
        [
            "void f(uint64_t x) {",
            "    // try region 1 begins: handler 1",
            "    a();",
            "    if (x) {",
            "        // try region 2 covers the calls of the next line: handler 2",
            "        b();",
            "    }",
            "    // try region 1 ends",
            "    // try region 2 covers the calls of the next line: handler 2",
            "    c();",
            "}",
        ]
    );
}

/// Runs stay inside one routine: the routines after the body start at
/// depth 0.
#[test]
fn runs_do_not_leave_their_routine() {
    let mut lines = vec![
        line("void f() {", &[]),
        line("    a();", &[0x10]),
        line("}", &[]),
        line("// landing pad 0x40", &[]),
        line("void landing_pad_40() {", &[]),
        line("    b();", &[0x14]),
        line("}", &[]),
    ];
    mark_all(&mut lines, &[region(1, &[span(0x10, 0x18)])]);
    assert_eq!(
        texts(&lines),
        [
            "void f() {",
            "    // try region 1 covers the calls of the next line: handler 1",
            "    a();",
            "}",
            "// landing pad 0x40",
            "void landing_pad_40() {",
            "    // try region 1 covers the calls of the next line: handler 1",
            "    b();",
            "}",
        ]
    );
}

#[test]
fn markers_that_do_not_fit_change_nothing() {
    let mut lines = vec![
        line("void f() {", &[]),
        line("    a();", &[0x10]),
        line("}", &[]),
    ];
    assert!(!mark(
        &mut lines,
        &[region(1, &[span(0x10, 0x18)])],
        4,
        1 << 20
    ));
    assert_eq!(lines.len(), 3);
}

fn row(start: u64, end: u64, pad: u64, clauses: Vec<ExceptionClause>) -> ExceptionCallSite {
    ExceptionCallSite {
        protected_start: start,
        protected_end: end,
        landing_pad: Some(pad),
        action: std::num::NonZeroU64::new(u64::from(!clauses.is_empty())),
        file_offset: 0,
        bytes: String::new(),
        clauses,
        table: None,
    }
}

fn evidence(call_sites: Vec<ExceptionCallSite>) -> ExceptionCleanupEvidence {
    ExceptionCleanupEvidence {
        ordinary_block_count: 0,
        code_end: 0x2000,
        descriptor_file_offset: 0,
        descriptor_bytes: "0".repeat(16),
        lsda_address: Some(0x9000),
        lsda_file_offset: Some(0x9000),
        macho_lsda_type_table: None,
        pe_scope_table: None,
        go_recovery: None,
        call_sites,
        status: AnalysisStatus::Complete,
        call_targets: Vec::new(),
        stack_arguments: Vec::new(),
    }
}

fn catch(filter: i64, name: Option<&str>) -> ExceptionClause {
    ExceptionClause {
        filter,
        catch_all: name.is_none(),
        type_info: None,
        type_name: name.map(str::to_owned),
    }
}

/// ELF rows are grouped by landing pad; only rows whose chain catches a
/// type make a region, numbered by address.
#[test]
fn elf_regions_group_catch_rows_by_landing_pad() {
    let cleanup = ExceptionCleanup {
        evidence: evidence(vec![
            row(0x1100, 0x1105, 0x1800, vec![catch(1, Some("7Failure"))]),
            row(0x1000, 0x1005, 0x1900, Vec::new()),
            row(
                0x1010,
                0x1015,
                0x1700,
                vec![
                    catch(2, Some("N3zoo6AnimalE")),
                    catch(3, None),
                    ExceptionClause {
                        filter: 0,
                        catch_all: false,
                        type_info: None,
                        type_name: None,
                    },
                ],
            ),
            row(0x1120, 0x1125, 0x1800, vec![catch(1, Some("7Failure"))]),
        ]),
        blocks: Vec::new(),
    };
    let regions = elf(&cleanup);
    assert_eq!(regions.len(), 2);
    assert_eq!(regions[0].number, 1);
    assert_eq!(regions[0].landing_pad, Some(0x1700));
    assert_eq!(
        regions[0].handler,
        "exceptions from its calls go to landing_pad_1700, which catches zoo::Animal, any type"
    );
    assert_eq!(regions[1].landing_pad, Some(0x1800));
    assert_eq!(regions[1].ranges, [0x1100..0x1105, 0x1120..0x1125]);
    assert_eq!(
        regions[1].handler,
        "exceptions from its calls go to landing_pad_1800, which catches Failure"
    );
}

/// A landing pad that only catches every type is not named a try.
#[test]
fn a_catch_all_only_pad_is_a_catch_all_region() {
    let cleanup = ExceptionCleanup {
        evidence: evidence(vec![row(0x1100, 0x1105, 0x1800, vec![catch(1, None)])]),
        blocks: Vec::new(),
    };
    let regions = elf(&cleanup);
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0].keyword, "catch-all");
    assert_eq!(regions[0].name(), "catch-all region 1");
    assert!(
        regions[0].handler.contains("std::terminate"),
        "{}",
        regions[0].handler
    );
}

#[test]
fn caught_types_print_as_cplusplus_names() {
    assert_eq!(type_text(&catch(1, Some("N3zoo6AnimalE"))), "zoo::Animal");
    assert_eq!(type_text(&catch(1, Some("PKc"))), "char const*");
    assert_eq!(
        type_text(&catch(1, Some("*N12_GLOBAL__N_15LocalE"))),
        "(anonymous namespace)::Local"
    );
    assert_eq!(type_text(&catch(1, None)), "any type");
    let unread = ExceptionClause {
        filter: 1,
        catch_all: false,
        type_info: Some(0x3000),
        type_name: None,
    };
    assert_eq!(type_text(&unread), "the type of type_info 0x3000");
}

fn scope(kind: &str) -> PeExceptionScopeEvidence {
    PeExceptionScopeEvidence {
        kind: kind.to_owned(),
        language_data_address: 0x1_4000_4000,
        language_data_file_offset: 0x4000,
        language_handler_address: 0x1_4000_5000,
        handler_slot_address: None,
        termination_callbacks: Vec::new(),
        witnesses: Vec::new(),
        fh4: None,
    }
}

fn scope_row(begin: u32, end: u32, filter: u32, target: u32) -> ExceptionCallSite {
    let bytes = [begin, end, filter, target]
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .map(|byte| format!("{byte:02x}"))
        .collect();
    ExceptionCallSite {
        protected_start: 0x1_4000_0000 + u64::from(begin),
        protected_end: 0x1_4000_0000 + u64::from(end),
        landing_pad: Some(0x1_4000_0000 + u64::from(target)),
        action: None,
        file_offset: 0,
        bytes,
        clauses: Vec::new(),
        table: None,
    }
}

/// C scope rows: `__except` with the constant filter or a filter
/// function, and `__finally` callbacks.
#[test]
fn c_scope_rows_are_except_and_finally_regions() {
    let mut table = scope("c_scope");
    table.termination_callbacks.push(PeExceptionTermination {
        protected_start: 0x1_4000_1040,
        protected_end: 0x1_4000_1050,
        callback_address: 0x1_4000_3000,
        file_offset: 0,
        bytes: "0".repeat(32),
    });
    let mut evidence = evidence(vec![
        scope_row(0x1010, 0x1020, 1, 0x1080),
        scope_row(0x1024, 0x1030, 0x2000, 0x1090),
    ]);
    evidence.lsda_address = None;
    evidence.lsda_file_offset = None;
    evidence.pe_scope_table = Some(table);
    let regions = pe(&ExceptionCleanup {
        evidence,
        blocks: Vec::new(),
    });
    let shown: Vec<(usize, &str, &str)> = regions
        .iter()
        .map(|region| (region.number, region.keyword, region.handler.as_str()))
        .collect();
    assert_eq!(
        shown,
        [
            (
                1,
                "__try",
                "__except (1) continues at exception_continuation_140001080"
            ),
            (
                2,
                "__try",
                "__except (filter sub_140002000) continues at exception_continuation_140001090"
            ),
            (3, "__try", "__finally sub_140003000"),
        ]
    );
}

#[test]
fn fh4_types_print_with_their_adjectives() {
    let clause = |name: Option<&str>, qualifiers| crate::analysis::PeCatchClause {
        catch_all: false,
        type_descriptor: Some(0x1_4000_8000),
        type_name: name.map(str::to_owned),
        qualifiers,
    };
    assert_eq!(
        pe_type_text(Some(&clause(Some(".?AVFailure@@"), 9))),
        "const Failure&"
    );
    assert_eq!(
        pe_type_text(Some(&clause(Some(".?AUAnimal@zoo@@"), 8))),
        "zoo::Animal&"
    );
    assert_eq!(
        pe_type_text(Some(&clause(Some(".?AV?$Box@H@@"), 0))),
        "the type decorated .?AV?$Box@H@@"
    );
    assert_eq!(
        pe_type_text(Some(&clause(Some(".PEBD"), 0))),
        "the type decorated .PEBD"
    );
    assert_eq!(
        pe_type_text(Some(&clause(None, 0))),
        "the type of TypeDescriptor 0x140008000"
    );
    let mut all = clause(None, 0);
    all.catch_all = true;
    all.type_descriptor = None;
    assert_eq!(pe_type_text(Some(&all)), "any type");
    assert_eq!(pe_type_text(None), "a type not read");
}

/// FH4 catches of one try block share their guarded ranges.
#[test]
fn fh4_catches_of_one_try_block_are_one_region() {
    let witness = PeExceptionScopeWitness {
        address: 0x1_4000_4010,
        file_offset: 0x4010,
        bytes: "00".to_owned(),
    };
    let catch = |funclet, continuation, ranges: Vec<Range<u64>>| PeFh4Catch {
        catch_function_address: funclet,
        continuation_address: continuation,
        protected_ranges: ranges,
        record: witness.clone(),
        clause: None,
    };
    let mut table = scope("fh4");
    table.fh4 = Some(PeFh4Evidence {
        function_info_address: 0x1_4000_4004,
        unwind_actions: Vec::new(),
        catch_continuations: vec![
            catch(
                0x1_4000_3000,
                0x1_4000_1080,
                vec![span(0x1_4000_1010, 0x1_4000_1020)],
            ),
            catch(
                0x1_4000_3100,
                0x1_4000_1080,
                vec![span(0x1_4000_1010, 0x1_4000_1020)],
            ),
            catch(
                0x1_4000_3200,
                0x1_4000_1090,
                vec![span(0x1_4000_1004, 0x1_4000_1008)],
            ),
        ],
        unsupported: Vec::new(),
    });
    let mut evidence = evidence(Vec::new());
    evidence.lsda_address = None;
    evidence.lsda_file_offset = None;
    evidence.pe_scope_table = Some(table);
    let regions = pe(&ExceptionCleanup {
        evidence,
        blocks: Vec::new(),
    });
    assert_eq!(regions.len(), 2);
    assert_eq!(regions[0].ranges, [span(0x1_4000_1004, 0x1_4000_1008)]);
    assert_eq!(regions[1].number, 2);
    assert_eq!(
        regions[1].handler,
        "exceptions from its calls go to the catch funclets sub_140003000 for a type not read (continues at exception_continuation_140001080), sub_140003100 for a type not read (continues at exception_continuation_140001080)"
    );
}

fn structured(
    number: usize,
    ranges: &[Range<u64>],
    catches: &[(&str, i64)],
    any_only: bool,
) -> Region {
    Region {
        structure: Some(Structure {
            catches: catches
                .iter()
                .map(|(caught, selector)| ((*caught).to_owned(), *selector))
                .collect(),
            cleanup: None,
            routine: "landing_pad_900".to_owned(),
            any_only,
        }),
        ..region(number, ranges)
    }
}

/// A body and the routine of its landing pad, after it.
fn with_pad(body: &[SourceLine], pad: &[SourceLine]) -> Vec<SourceLine> {
    let mut lines = body.to_vec();
    lines.push(line("uint64_t landing_pad_900() {", &[]));
    lines.extend_from_slice(pad);
    lines.push(line("}", &[]));
    lines
}

/// A region whose calls are one run of whole statements prints as a try
/// statement with its catch clauses; a declaration the rest of the body
/// reads is made before it, one it does not read stays inside.
#[test]
fn an_exact_region_prints_as_a_try_statement() {
    let mut lines = with_pad(
        &[
            line("uint64_t f() {", &[]),
            line("    uint64_t v1 = g();", &[0x10]),
            line("    uint64_t v2 = v1 + 1;", &[]),
            line("    h(v2);", &[0x20]),
            line("    k(v1);", &[0x30]),
            line("    return 0;", &[]),
            line("}", &[]),
        ],
        &[line("    m();", &[0x40]), line("    return 1;", &[])],
    );
    let regions = [structured(
        1,
        &[span(0x10, 0x25)],
        &[("Failure /*?*/", 2), ("...", 1)],
        false,
    )];
    mark_all(&mut lines, &regions);
    assert_eq!(
        texts(&lines)[..17],
        [
            "uint64_t f() {",
            "    uint64_t v1;",
            "    try { // try region 1",
            "        v1 = g();",
            "        uint64_t v2 = v1 + 1;",
            "        h(v2);",
            "    } catch (Failure /*?*/) {",
            "        __continue_in(landing_pad_900); // rdx = 2",
            "    } catch (...) {",
            "        __continue_in(landing_pad_900); // rdx = 1",
            "    }",
            "    k(v1);",
            "    return 0;",
            "}",
            "uint64_t landing_pad_900() {",
            "    m();",
            "    return 1;",
        ]
    );
    // The assignment keeps the line's calls.
    assert_eq!(lines[3].call_sites.len(), 1);
}

/// A declaration without an initializer stays where it is when it comes
/// before the run, and a run inside a block is a try inside that block,
/// indented with it.
#[test]
fn a_try_statement_stays_in_its_block() {
    let mut lines = with_pad(
        &[
            line("void f() {", &[]),
            line("    if (a) {", &[]),
            line("        bool v1;", &[]),
            line("        v1 = g();", &[0x10]),
            line("        h(v1);", &[0x20]),
            line("    }", &[]),
            line("    k();", &[0x30]),
            line("}", &[]),
        ],
        &[line("    m();", &[0x40]), line("    return;", &[])],
    );
    let regions = [structured(1, &[span(0x10, 0x25)], &[("...", 1)], false)];
    mark_all(&mut lines, &regions);
    assert_eq!(
        texts(&lines)[..13],
        [
            "void f() {",
            "    if (a) {",
            "        bool v1;",
            "        try { // try region 1",
            "            v1 = g();",
            "            h(v1);",
            "        } catch (...) {",
            "            __continue_in(landing_pad_900); // rdx = 1",
            "        }",
            "    }",
            "    k();",
            "}",
            "uint64_t landing_pad_900() {",
        ]
    );
}

/// A declaration without an initializer inside the run that the rest
/// reads moves before the try.
#[test]
fn a_declaration_without_a_value_moves_before_the_try() {
    let mut lines = with_pad(
        &[
            line("void f() {", &[]),
            line("    g();", &[0x10]),
            line("    bool v1;", &[]),
            line("    v1 = h();", &[0x20]),
            line("    k(v1);", &[0x30]),
            line("}", &[]),
        ],
        &[line("    m();", &[0x40]), line("    return;", &[])],
    );
    let regions = [structured(1, &[span(0x10, 0x25)], &[("...", 1)], false)];
    mark_all(&mut lines, &regions);
    assert_eq!(
        texts(&lines)[..11],
        [
            "void f() {",
            "    bool v1;",
            "    try { // try region 1",
            "        g();",
            "        v1 = h();",
            "    } catch (...) {",
            "        __continue_in(landing_pad_900); // rdx = 1",
            "    }",
            "    k(v1);",
            "}",
            "uint64_t landing_pad_900() {",
        ]
    );
}

/// An empty token of kind `Type` at the start of a statement cites an
/// instruction and prints nothing: the statement is no declaration that
/// would have to leave the region.
#[test]
fn a_statement_that_only_cites_an_instruction_stays_in_its_try() {
    let token = |len: u16| Token {
        start: 4,
        len,
        kind: TokenKind::Type,
        origin: 0,
        basis: Basis::Derived,
        origin_truncated: false,
        entity: None,
        assumption: None,
    };
    let shown = |len: u16| {
        let mut store = line("    *v1 = 2;", &[0x20]);
        store.tokens = vec![token(len)];
        let mut lines = with_pad(
            &[
                line("void f() {", &[]),
                line("    g();", &[0x10]),
                store,
                line("    k();", &[0x24]),
                line("}", &[]),
            ],
            &[line("    m();", &[0x40]), line("    return;", &[])],
        );
        let regions = [structured(1, &[span(0x10, 0x25)], &[("...", 1)], false)];
        mark_all(&mut lines, &regions);
        lines.iter().any(|line| line.text.contains("try {"))
    };
    assert!(shown(0));
    // A type that is printed there declares something.
    assert!(!shown(3));
}

/// A region printed in two places, one whose routine the text does not
/// show, and a catch of any type whose routine is one call that does not
/// return (what Clang adds to end an exception in std::terminate) keep
/// their markers.
#[test]
fn regions_that_are_not_exact_keep_their_markers() {
    let body = [
        line("uint64_t f() {", &[]),
        line("    g();", &[0x10]),
        line("    k();", &[0x30]),
        line("    h();", &[0x20]),
        line("    return 0;", &[]),
        line("}", &[]),
    ];
    let pad = [line("    m();", &[0x40]), line("    return 1;", &[])];
    let mut split = with_pad(&body, &pad);
    mark_all(
        &mut split,
        &[structured(1, &[span(0x10, 0x25)], &[("...", 1)], false)],
    );
    assert!(texts(&split).iter().all(|text| !text.contains("try {")));
    assert_eq!(
        texts(&split)
            .iter()
            .filter(|text| text.contains("// try region 1 covers"))
            .count(),
        2
    );
    let mut unshown = unshown_body(&body);
    mark_all(
        &mut unshown,
        &[structured(1, &[span(0x10, 0x15)], &[("...", 1)], false)],
    );
    assert!(texts(&unshown)[1].contains("// try region 1 covers"));
    let terminate = [
        line("    sub_20e0(rax);", &[0x40]),
        line("    __no_fallthrough(); /* inferred after call */", &[]),
    ];
    let mut ends = with_pad(&unshown_body(&body), &terminate);
    mark_all(
        &mut ends,
        &[structured(1, &[span(0x10, 0x15)], &[("...", 1)], true)],
    );
    assert!(texts(&ends)[1].contains("// try region 1 covers"));
    // A catch of any type whose routine does more is a try.
    let mut more = with_pad(&unshown_body(&body), &pad);
    mark_all(
        &mut more,
        &[structured(1, &[span(0x10, 0x15)], &[("...", 1)], true)],
    );
    assert_eq!(texts(&more)[1], "    try { // try region 1");
}

fn unshown_body(body: &[SourceLine]) -> Vec<SourceLine> {
    let mut lines = body[..2].to_vec();
    lines.extend_from_slice(&body[4..]);
    lines
}

/// The structure of an action chain: catches in order and a cleanup; an
/// exception specification or a type not read leaves none.
#[test]
fn action_chains_give_catch_clauses() {
    let cleanup_clause = ExceptionClause {
        filter: 0,
        catch_all: false,
        type_info: None,
        type_name: None,
    };
    let chain = [
        catch(2, Some("N3zoo6AnimalE")),
        catch(1, None),
        cleanup_clause.clone(),
    ];
    let structure = elf_structure(&chain, 0x900, false).unwrap();
    assert_eq!(
        structure.catches,
        [("zoo::Animal /*?*/".to_owned(), 2), ("...".to_owned(), 1)]
    );
    assert_eq!(structure.cleanup, Some(0));
    assert_eq!(structure.routine, "landing_pad_900");
    let spec = ExceptionClause {
        filter: -1,
        ..cleanup_clause.clone()
    };
    assert_eq!(
        elf_structure(&[catch(1, Some("7Failure")), spec], 0x900, false),
        None
    );
    let unread = ExceptionClause {
        filter: 1,
        catch_all: false,
        type_info: Some(0x3000),
        type_name: None,
    };
    assert_eq!(elf_structure(&[unread], 0x900, false), None);
    // A cleanup first is the same structure.
    let first = elf_structure(&[cleanup_clause, catch(1, None)], 0x900, true).unwrap();
    assert_eq!(first.catches, [("...".to_owned(), 1)]);
    assert_eq!(first.cleanup, Some(0));
    // Rows of one pad with different chains give no structure.
    let cleanup = ExceptionCleanup {
        evidence: evidence(vec![
            row(0x1100, 0x1105, 0x1800, vec![catch(1, Some("7Failure"))]),
            row(0x1120, 0x1125, 0x1800, vec![catch(2, Some("7Failure"))]),
        ]),
        blocks: Vec::new(),
    };
    assert_eq!(elf(&cleanup)[0].structure, None);
}
