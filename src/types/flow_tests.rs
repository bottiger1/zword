//! Types carried between variables and functions (`types::flow`), on
//! stored lines written by hand and a call graph made up for each test.

use std::collections::HashMap;
use std::sync::Arc;

use super::{Body, Kept, MAX_DEPTH, Mode, Propagator, Returned, Sink, Stated, Text, World, Write};
use crate::decompile::{
    CallSiteEvidence, SourceLine, SourceSpan,
    origin::Basis,
    tokens::{EntityRef, Token, TokenKind},
};
use crate::types::model::{DefKind, Signature, Ty};

/// A stored line with tokens for its words: `sub_<hex>` is a function,
/// `q_<name>` an import shown by its name (slot 0xf000), `g_<hex>` a
/// global,
/// argument registers are parameters, `vN` and `local_N` locals, words
/// after `->` fields, known type and keyword words those kinds.
/// `site`: the call instruction the line cites.
pub(crate) fn stored(text: &str, site: Option<u64>) -> SourceLine {
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut at = 0;
    // A declaration's parameter types are not tokens.
    let header = text.ends_with(") {");
    let mut named = false;
    while at < bytes.len() {
        if text[at..].starts_with("*(")
            && let Some(end) = text[at..].find("*)")
        {
            tokens.push(Token {
                start: at as u32,
                len: (end + 2) as u16,
                kind: TokenKind::Operator,
                origin: 0,
                basis: Basis::Derived,
                origin_truncated: false,
                entity: None,
                assumption: None,
            });
            at += end + 2;
            continue;
        }
        if text[at..].starts_with("/*") {
            at += text[at..]
                .find("*/")
                .map_or(bytes.len() - at, |end| end + 2);
            continue;
        }
        if !(bytes[at].is_ascii_alphabetic() || bytes[at] == b'_') {
            if bytes[at].is_ascii_digit() {
                while at < bytes.len() && bytes[at].is_ascii_alphanumeric() {
                    at += 1;
                }
            } else {
                at += 1;
            }
            continue;
        }
        let start = at;
        while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
            at += 1;
        }
        let word = &text[start..at];
        let (kind, entity) = if let Some(hex) = word.strip_prefix("sub_") {
            (
                TokenKind::Function,
                Some(EntityRef::Address {
                    address: u64::from_str_radix(hex, 16).unwrap(),
                }),
            )
        } else if word.starts_with("q_") {
            (
                TokenKind::Import,
                Some(EntityRef::Address { address: 0xf000 }),
            )
        } else if word.starts_with("g_") {
            // As the printer writes them: the name holds the address.
            (TokenKind::Global, None)
        } else if text[..start].ends_with("->") {
            (TokenKind::Field, None)
        } else if ["rdi", "rsi", "rdx", "rcx", "r8", "r9"].contains(&word)
            || word.strip_prefix("xmm").is_some_and(|number| {
                !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
            })
            || word.strip_prefix("stack_").is_some_and(|offset| {
                !offset.is_empty() && offset.bytes().all(|b| b.is_ascii_hexdigit())
            })
        {
            (TokenKind::Param, None)
        } else if ["return", "if", "while", "do", "for", "else", "struct"].contains(&word) {
            (TokenKind::Keyword, None)
        } else if word.starts_with('v') && word[1..].bytes().all(|b| b.is_ascii_digit()) {
            (
                TokenKind::Local,
                Some(EntityRef::Variable {
                    id: word[1..].parse().unwrap(),
                }),
            )
        } else if word.starts_with("local_") {
            (TokenKind::Local, None)
        } else {
            (TokenKind::Type, None)
        };
        if header && named && kind != TokenKind::Param {
            continue;
        }
        named |= kind == TokenKind::Function;
        tokens.push(Token {
            start: start as u32,
            len: word.len() as u16,
            kind,
            origin: 0,
            basis: Basis::Derived,
            origin_truncated: false,
            entity,
            assumption: None,
        });
    }
    SourceLine {
        frame_store: None,
        text: text.to_owned(),
        source: None,
        call_sites: site
            .map(|address| CallSiteEvidence {
                source: SourceSpan {
                    address,
                    size: 5,
                    bytes: "e800000000".to_owned(),
                },
                indirect: false,
                tail: false,
            })
            .into_iter()
            .collect(),
        stack_accesses: Vec::new(),
        tokens,
    }
}

/// A function's text: `(line, cited call site)`.
fn function(entry: u64, lines: &[(&str, Option<u64>)]) -> Body {
    let lines: Vec<SourceLine> = lines
        .iter()
        .map(|(text, site)| stored(text, *site))
        .collect();
    Body::read(&lines, entry, 8)
}

fn named(name: &str) -> Ty {
    Ty::Pointer {
        to: Box::new(Ty::Named {
            kind: DefKind::Struct,
            name: name.to_owned(),
        }),
        size: 8,
        reference: false,
    }
}

fn int() -> Ty {
    Ty::Base {
        name: "int".into(),
        size: 4,
        encoding: crate::types::model::Encoding::Signed,
    }
}

/// `struct Dog { int legs; int age; struct Dog *next; }` and an opaque
/// `struct Cat`; signatures by entry.
#[derive(Default)]
struct Types {
    signatures: HashMap<u64, Signature>,
    variables: HashMap<u64, HashMap<String, Ty>>,
    globals: HashMap<u64, Ty>,
}

impl Types {
    fn sign(mut self, entry: u64, ret: Option<Ty>, params: &[Ty]) -> Self {
        self.signatures.insert(
            entry,
            Signature {
                ret,
                params: params
                    .iter()
                    .map(|ty| (String::new(), ty.clone()))
                    .collect(),
                variadic: false,
                calling_convention: None,
            },
        );
        self
    }
}

impl Stated for Types {
    fn variables(&self, entry: u64, _: &str) -> HashMap<String, Ty> {
        let mut out = self.variables.get(&entry).cloned().unwrap_or_default();
        if let Some(signature) = self.signatures.get(&entry) {
            for (register, (_, ty)) in ["rdi", "rsi", "rdx"].iter().zip(&signature.params) {
                out.insert((*register).to_owned(), ty.clone());
            }
        }
        out
    }

    fn signature(&self, entry: u64) -> Option<Signature> {
        self.signatures.get(&entry).cloned()
    }

    fn param(&self, signature: &Signature, index: usize, count: usize) -> Option<Ty> {
        (count == signature.params.len())
            .then(|| signature.params.get(index).map(|p| p.1.clone()))?
    }

    fn member(&mut self, pointer: &Ty, offset: i64, bytes: u64) -> Option<(Ty, String)> {
        (*pointer == named("Dog") && offset == 8 && bytes == 8)
            .then(|| (named("Dog"), "next".into()))
    }

    fn travels(&self, ty: &Ty) -> bool {
        matches!(ty, Ty::Pointer { .. })
    }

    fn same(&self, a: &Ty, b: &Ty) -> bool {
        a == b
    }

    fn pointee_size(&self, pointer: &Ty) -> Option<u64> {
        (*pointer == named("Dog")).then_some(16)
    }

    fn global(&self, address: u64) -> Option<Ty> {
        self.globals.get(&address).cloned()
    }
}

#[derive(Default)]
struct Graph {
    bodies: HashMap<u64, Arc<Body>>,
    callers: HashMap<u64, Vec<(u64, u64)>>,
}

impl Graph {
    fn add(mut self, entry: u64, lines: &[(&str, Option<u64>)]) -> Self {
        self.bodies.insert(entry, Arc::new(function(entry, lines)));
        self
    }

    fn called(mut self, entry: u64, by: &[(u64, u64)]) -> Self {
        self.callers.insert(entry, by.to_vec());
        self
    }
}

impl World for Graph {
    fn text(&self, entry: u64) -> Option<Text> {
        Some(Text {
            artifact: "a".into(),
            body: self.bodies.get(&entry)?.clone(),
        })
    }

    fn callers(&self, entry: u64) -> Option<Vec<(u64, u64)>> {
        self.callers.get(&entry).cloned()
    }
}

/// The types found for the function at `entry`, by variable.
fn solved(graph: &Graph, types: &mut Types, entry: u64, depth: usize) -> Vec<(String, Ty)> {
    let mut propagator = Propagator::new(graph, types, 8);
    let solved = propagator.solve(entry, Mode::Full, depth).unwrap();
    solved
        .facts
        .iter()
        .map(|(name, fact)| (name.clone(), fact.ty.clone()))
        .collect()
}

fn one(name: &str, ty: Ty) -> Vec<(String, Ty)> {
    vec![(name.to_owned(), ty)]
}

const FEED: u64 = 0x100;
const PET: u64 = 0x200;

#[test]
fn the_text_gives_copies_loads_calls_and_returns() {
    let body = function(
        0x1000,
        &[
            ("struct s_1000_1 {", None),
            ("    uint64_t field_8;", None),
            ("};", None),
            (
                "uint64_t sub_1000(struct s_1000_1 *rdi, uint64_t rsi) {",
                None,
            ),
            ("    uint64_t v1, v2;", None),
            ("    uint32_t *v3 = *(uint32_t **)(rsi + v1);", None),
            ("    v1 = rdi->field_8;", None),
            ("    v2 = sub_100(v1, (uint64_t)v3);", Some(0x1010)),
            ("    sub_200(v2, /*?*/ 0);", Some(0x1020)),
            ("    v2++;", None),
            ("    if (v1 == 0) return 0;", None),
            ("    return v1;", None),
            ("}", None),
        ],
    );
    assert_eq!(body.params, ["rdi", "rsi"]);
    assert!(body.decls["v3"].pointer_wide);
    assert!(!body.vars["v3"].mixed);
    // Either may be the address the other is added to.
    let term = |name: &str| (1, Some(Write::Copy(name.into())), Default::default());
    assert_eq!(
        body.vars["v3"].writes,
        [Write::Scaled {
            terms: vec![term("rsi"), term("v1")],
            offset: 0,
            load: true
        }]
    );
    assert_eq!(
        body.vars["v1"].writes,
        [Write::Load {
            base: "rdi".into(),
            offset: 8
        }]
    );
    assert_eq!(body.vars["v2"].writes, [Write::Result(0), Write::Modified]);
    assert_eq!(body.calls[0].args, [Some("v1".into()), Some("v3".into())]);
    assert_eq!(body.calls[0].sites, [0x1010]);
    assert_eq!(body.calls[0].kept, Kept::Assigned("v2".into()));
    assert!(body.calls[1].doubtful);
    assert_eq!(body.calls[1].kept, Kept::Discarded);
    assert_eq!(
        body.vars["v1"].sinks,
        [Sink::Argument { call: 0, index: 0 }, Sink::Returned]
    );
    assert_eq!(body.returns, [Returned::Null, Returned::Var("v1".into())]);
    assert_eq!(body.vars["rdi"].param, Some(0));
}

#[test]
fn a_callee_parameter_types_the_variable_passed_and_what_it_loads() {
    let graph = Graph::default().add(
        0x1000,
        &[
            ("void sub_1000(uint64_t rdi) {", None),
            ("    uint64_t v1 = *(uint64_t*)(rdi + 8);", None),
            ("    uint64_t v2 = v1;", None),
            ("    sub_100(rdi);", Some(0x1010)),
            ("}", None),
        ],
    );
    let mut types = Types::default().sign(FEED, None, &[named("Dog")]);
    let found = solved(&graph, &mut types, 0x1000, MAX_DEPTH);
    assert_eq!(
        found,
        [
            ("rdi".into(), named("Dog")),
            ("v1".into(), named("Dog")),
            ("v2".into(), named("Dog")),
        ]
    );
}

/// `?` at the end of a list says that the callee may take more, and `/*?*/`
/// that a value may be none: what stands before keeps its place.
#[test]
fn an_open_list_types_what_stands_before_its_end() {
    let call = |call: &str| {
        Graph::default()
            .add(
                0x1000,
                &[
                    ("void sub_1000(uint64_t rdi, uint64_t rsi) {", None),
                    (call, Some(0x1010)),
                    ("}", None),
                ],
            )
            .add(
                0x200,
                &[("void sub_200(uint64_t rdi) {", None), ("}", None)],
            )
    };
    let types = || Types::default().sign(FEED, None, &[named("Dog")]);
    let of = |text: &str| solved(&call(text), &mut types(), 0x1000, MAX_DEPTH);
    assert_eq!(of("    sub_100(rdi, ?);"), one("rdi", named("Dog")));
    // The one value in doubt, and one argument too many.
    assert_eq!(of("    sub_100(/*?*/ rdi);"), []);
    assert_eq!(of("    sub_100(rdi, rsi);"), []);
    assert_eq!(of("    sub_100(?);"), []);
}

#[test]
fn a_variable_read_past_the_type_it_is_offered_stays_untyped() {
    // Passed where a Dog goes, but read at 0x18 (a Dog has 16 bytes) or
    // before its start: a larger structure that begins with a Dog.
    for (header, access) in [
        (
            "void sub_1000(uint64_t rdi) {",
            "    uint32_t v1 = *(uint32_t*)(rdi + 0x18);",
        ),
        (
            "void sub_1000(uint64_t rdi) {",
            "    uint32_t v1 = *(uint32_t*)(rdi - 8);",
        ),
        (
            "void sub_1000(uint64_t *rdi) {",
            "    uint64_t *v1 = rdi + 4 /* 0x20 bytes */;",
        ),
    ] {
        let graph = Graph::default().add(
            0x1000,
            &[
                (header, None),
                (access, None),
                ("    sub_100(rdi);", Some(0x1010)),
                ("}", None),
            ],
        );
        let mut types = Types::default().sign(FEED, None, &[named("Dog")]);
        assert_eq!(
            solved(&graph, &mut types, 0x1000, MAX_DEPTH),
            [],
            "{access}"
        );
    }
    // Inside it, it is typed.
    let graph = Graph::default().add(
        0x1000,
        &[
            ("void sub_1000(uint64_t rdi) {", None),
            ("    uint32_t v1 = *(uint32_t*)(rdi + 0xc);", None),
            ("    sub_100(rdi);", Some(0x1010)),
            ("}", None),
        ],
    );
    let mut types = Types::default().sign(FEED, None, &[named("Dog")]);
    assert_eq!(
        solved(&graph, &mut types, 0x1000, MAX_DEPTH),
        one("rdi", named("Dog"))
    );
}

/// The texts of a sweep say of no call which instruction it is: a caller
/// passes what all of the calls it prints do, where they show each of its
/// sites. Code may be printed twice, so two calls printed for two sites are
/// both of them only in a text that leaves none out.
#[test]
fn a_caller_without_call_sites_counts_its_calls() {
    let found = |complete: bool, calls: &[&'static str], sites: &[(u64, u64)]| {
        let mut caller = vec![("void sub_1000(uint64_t rdi, uint64_t rsi) {", None)];
        caller.push(("    sub_100(rdi);", None));
        caller.extend(calls.iter().map(|call| (*call, None)));
        caller.push(("}", None));
        let mut graph = Graph::default()
            .add(
                0x2000,
                &[
                    ("void sub_2000(uint64_t rdi) {", None),
                    ("    *(uint32_t*)(rdi + 4) = 1;", None),
                    ("}", None),
                ],
            )
            .called(0x2000, sites);
        let mut body = function(0x1000, &caller);
        body.complete = complete;
        graph.bodies.insert(0x1000, Arc::new(body));
        let mut types = Types::default().sign(FEED, None, &[named("Dog")]);
        solved(&graph, &mut types, 0x2000, 2)
    };
    let dog = || one("rdi", named("Dog"));
    let two = [(0x1020, 0x1000), (0x1030, 0x1000)];
    let (passed, other) = ("    sub_2000(rdi);", "    sub_2000(rsi);");
    // One site, printed once or twice.
    assert_eq!(found(false, &[passed], &two[..1]), dog());
    assert_eq!(found(false, &[passed, passed], &two[..1]), dog());
    assert_eq!(found(true, &[passed, other], &two[..1]), vec![]);
    assert_eq!(found(true, &[], &two[..1]), vec![]);
    // Two sites.
    assert_eq!(found(true, &[passed, passed], &two), dog());
    assert_eq!(found(true, &[passed, passed, passed], &two), dog());
    assert_eq!(found(false, &[passed, passed], &two), vec![]);
    assert_eq!(found(true, &[passed, other], &two), vec![]);
    assert_eq!(found(true, &[passed], &two), vec![]);
}

#[test]
fn every_caller_passing_one_type_types_the_parameter() {
    // sub_2000(rdi) is called by sub_1000 and sub_3000, both with a Dog.
    let graph = Graph::default()
        .add(
            0x1000,
            &[
                ("void sub_1000(uint64_t rdi) {", None),
                ("    sub_100(rdi);", Some(0x1010)),
                ("    sub_2000(rdi);", Some(0x1020)),
                ("}", None),
            ],
        )
        .add(
            0x3000,
            &[
                ("void sub_3000() {", None),
                ("    uint64_t v1 = sub_400();", Some(0x3010)),
                ("    sub_2000(v1);", Some(0x3020)),
                ("}", None),
            ],
        )
        .add(
            0x2000,
            &[
                ("void sub_2000(uint64_t rdi) {", None),
                ("    *(uint32_t*)(rdi + 4) = 1;", None),
                ("}", None),
            ],
        )
        .called(0x2000, &[(0x1020, 0x1000), (0x3020, 0x3000)]);
    let mut types =
        Types::default()
            .sign(FEED, None, &[named("Dog")])
            .sign(0x400, Some(named("Dog")), &[]);
    assert_eq!(
        solved(&graph, &mut types, 0x2000, MAX_DEPTH),
        one("rdi", named("Dog"))
    );
    // One caller passing another type: none.
    let mut types =
        Types::default()
            .sign(FEED, None, &[named("Dog")])
            .sign(0x400, Some(named("Cat")), &[]);
    assert!(solved(&graph, &mut types, 0x2000, MAX_DEPTH).is_empty());
    // A caller passing something untyped, or callers not known: none.
    let mut types = Types::default().sign(FEED, None, &[named("Dog")]);
    assert!(solved(&graph, &mut types, 0x2000, MAX_DEPTH).is_empty());
    let unknown = Graph {
        callers: HashMap::new(),
        ..graph
    };
    let mut types =
        Types::default()
            .sign(FEED, None, &[named("Dog")])
            .sign(0x400, Some(named("Dog")), &[]);
    assert!(solved(&unknown, &mut types, 0x2000, MAX_DEPTH).is_empty());
}

#[test]
fn a_result_is_typed_by_the_callee_body_or_by_every_caller_that_keeps_it() {
    // sub_2000 returns what it passes to feed; sub_1000 keeps the result.
    let graph = Graph::default()
        .add(
            0x2000,
            &[
                ("uint64_t sub_2000() {", None),
                ("    uint64_t v1 = sub_500();", Some(0x2010)),
                ("    sub_100(v1);", Some(0x2020)),
                ("    return v1;", None),
                ("}", None),
            ],
        )
        .add(
            0x1000,
            &[
                ("void sub_1000() {", None),
                ("    uint64_t v1 = sub_2000();", Some(0x1010)),
                ("    *(uint32_t*)v1 = 4;", None),
                ("}", None),
            ],
        );
    let mut types = Types::default().sign(FEED, None, &[named("Dog")]);
    assert_eq!(
        solved(&graph, &mut types, 0x1000, MAX_DEPTH),
        one("v1", named("Dog"))
    );
    // The other way: sub_3000 returns a fresh value its callers keep as
    // a Dog.
    let graph = graph
        .add(
            0x3000,
            &[
                ("uint64_t sub_3000() {", None),
                ("    uint64_t v1 = sub_500();", Some(0x3010)),
                ("    return v1;", None),
                ("}", None),
            ],
        )
        .add(
            0x4000,
            &[
                ("void sub_4000() {", None),
                ("    uint64_t v1 = sub_3000();", Some(0x4010)),
                ("    sub_100(v1);", Some(0x4020)),
                ("    sub_3000();", Some(0x4030)),
                ("}", None),
            ],
        )
        .called(0x3000, &[(0x4010, 0x4000), (0x4030, 0x4000)]);
    let mut types = Types::default().sign(FEED, None, &[named("Dog")]);
    assert_eq!(
        solved(&graph, &mut types, 0x3000, MAX_DEPTH),
        one("v1", named("Dog"))
    );
}

#[test]
fn a_shared_helper_is_not_typed_by_one_caller_for_another() {
    // `sub_3000` returns a value its two callers use as different types.
    let graph = Graph::default()
        .add(
            0x3000,
            &[
                ("uint64_t sub_3000(uint64_t rdi) {", None),
                ("    uint64_t v1 = *(uint64_t*)rdi;", None),
                ("    return v1;", None),
                ("}", None),
            ],
        )
        .add(
            0x1000,
            &[
                ("void sub_1000(uint64_t rdi) {", None),
                ("    uint64_t v1 = sub_3000(rdi);", Some(0x1010)),
                ("    sub_100(v1);", Some(0x1020)),
                ("}", None),
            ],
        )
        .add(
            0x2000,
            &[
                ("void sub_2000(uint64_t rdi) {", None),
                ("    uint64_t v1 = sub_3000(rdi);", Some(0x2010)),
                ("    sub_200(v1);", Some(0x2020)),
                ("}", None),
            ],
        )
        .called(0x3000, &[(0x1010, 0x1000), (0x2010, 0x2000)]);
    let mut types =
        Types::default()
            .sign(FEED, None, &[named("Dog")])
            .sign(PET, None, &[named("Cat")]);
    assert!(solved(&graph, &mut types, 0x3000, MAX_DEPTH).is_empty());
    // Each caller's variable has the type its own use gives.
    assert_eq!(
        solved(&graph, &mut types, 0x1000, MAX_DEPTH),
        one("v1", named("Dog"))
    );
    assert_eq!(
        solved(&graph, &mut types, 0x2000, MAX_DEPTH),
        one("v1", named("Cat"))
    );
}

#[test]
fn disagreeing_evidence_cancels_and_is_listed() {
    let graph = Graph::default().add(
        0x1000,
        &[
            ("void sub_1000(uint64_t rdi) {", None),
            ("    sub_100(rdi);", Some(0x1010)),
            ("    sub_200(rdi);", Some(0x1020)),
            ("}", None),
        ],
    );
    let mut types =
        Types::default()
            .sign(FEED, None, &[named("Dog")])
            .sign(PET, None, &[named("Cat")]);
    let mut propagator = Propagator::new(&graph, &mut types, 8);
    let found = propagator.solve(0x1000, Mode::Full, MAX_DEPTH).unwrap();
    assert!(found.facts.is_empty());
    assert_eq!(found.conflicts["rdi"], [named("Dog"), named("Cat")]);
}

#[test]
fn writes_of_other_values_keep_a_variable_untyped() {
    let graph = Graph::default().add(
        0x1000,
        &[
            ("void sub_1000(uint64_t rdi, uint64_t rsi) {", None),
            ("    uint64_t v1 = sub_500();", Some(0x1010)),
            ("    v1 = sub_600();", Some(0x1020)),
            ("    sub_100(v1);", Some(0x1030)),
            ("    uint64_t v2 = 0;", None),
            ("    v2 = sub_500();", Some(0x1040)),
            ("    sub_100(v2);", Some(0x1050)),
            ("    uint64_t v3 = sub_500();", Some(0x1060)),
            ("    v3 = v3 + 8;", None),
            ("    sub_100(v3);", Some(0x1070)),
            ("    rdi = rsi;", None),
            ("    sub_100(rdi);", Some(0x1080)),
            ("    uint64_t v4 = sub_500();", Some(0x1090)),
            ("    v4 += 8;", None),
            ("    sub_100(v4);", Some(0x10a0)),
            ("    uint32_t v5 = sub_500();", Some(0x10b0)),
            ("    sub_100(v5);", Some(0x10c0)),
            ("}", None),
        ],
    );
    let mut types = Types::default().sign(FEED, None, &[named("Dog")]);
    // Two unknown values (v1, v3, rdi), a change in place (v4), a type that
    // holds no pointer (v5): untyped. A null and one value (v2): typed.
    assert_eq!(
        solved(&graph, &mut types, 0x1000, MAX_DEPTH),
        one("v2", named("Dog"))
    );
}

#[test]
fn types_travel_a_bounded_number_of_calls() {
    // sub_1000 passes a Dog to sub_2000, which passes its parameter on to
    // sub_3000, and so on to sub_5000.
    let mut graph = Graph::default().add(
        0x1000,
        &[
            ("void sub_1000() {", None),
            ("    uint64_t v1 = sub_400();", Some(0x1010)),
            ("    sub_2000(v1);", Some(0x1020)),
            ("}", None),
        ],
    );
    for (entry, next) in [(0x2000u64, 0x3000u64), (0x3000, 0x4000), (0x4000, 0x5000)] {
        let header = format!("void sub_{entry:x}(uint64_t rdi) {{");
        let call = format!("    sub_{next:x}(rdi);");
        graph = graph
            .add(
                entry,
                &[(&header, None), (&call, Some(entry + 0x10)), ("}", None)],
            )
            .called(next, &[(entry + 0x10, entry)]);
    }
    graph = graph
        .add(
            0x5000,
            &[("void sub_5000(uint64_t rdi) {", None), ("}", None)],
        )
        .called(0x2000, &[(0x1020, 0x1000)]);
    let mut types = Types::default().sign(0x400, Some(named("Dog")), &[]);
    // Three calls away: typed; four: not.
    assert_eq!(
        solved(&graph, &mut types, 0x4000, MAX_DEPTH),
        one("rdi", named("Dog"))
    );
    assert!(solved(&graph, &mut types, 0x5000, MAX_DEPTH).is_empty());
    assert_eq!(
        solved(&graph, &mut types, 0x5000, MAX_DEPTH + 1),
        one("rdi", named("Dog"))
    );
}

#[test]
fn removing_the_stated_type_removes_what_travelled_from_it() {
    let graph = Graph::default().add(
        0x1000,
        &[
            ("void sub_1000(uint64_t rdi) {", None),
            ("    sub_100(rdi);", Some(0x1010)),
            ("}", None),
        ],
    );
    let mut types = Types::default().sign(FEED, None, &[named("Dog")]);
    assert_eq!(
        solved(&graph, &mut types, 0x1000, MAX_DEPTH),
        one("rdi", named("Dog"))
    );
    let mut types = Types::default();
    assert!(solved(&graph, &mut types, 0x1000, MAX_DEPTH).is_empty());
    // A stated type that is not a pointer travels nowhere, and a variable
    // the set types keeps it.
    let mut types = Types::default().sign(FEED, None, &[int()]);
    assert!(solved(&graph, &mut types, 0x1000, MAX_DEPTH).is_empty());
    let mut types = Types::default().sign(FEED, None, &[named("Dog")]);
    types
        .variables
        .insert(0x1000, HashMap::from([("rdi".to_owned(), int())]));
    assert!(solved(&graph, &mut types, 0x1000, MAX_DEPTH).is_empty());
}

#[test]
fn globals_and_stores_carry_types() {
    let lines = [
        ("void sub_1000(uint64_t rdi) {", None),
        ("    uint64_t v1 = g_5000;", None),
        ("    uint64_t v2 = (uint64_t)&g_6000;", None),
        ("    uint64_t v3 = sub_300();", Some(0x1008)),
        ("    g_5000 = v3;", None),
        ("    uint64_t v4 = sub_300();", Some(0x1010)),
        ("    *(uint64_t*)(rdi + 8) = v4;", None),
        ("    uint64_t v5 = sub_300();", Some(0x1018)),
        ("    *(uint64_t*)(rdi + 8) == v5;", None),
        ("    *(uint64_t*)(rdi + 8) += v5;", None),
        ("}", None),
    ];
    let body = function(0x1000, &lines);
    assert_eq!(
        body.vars["v1"].writes,
        [Write::Global {
            at: 0x5000,
            address: false
        }]
    );
    assert_eq!(
        body.vars["v2"].writes,
        [Write::Global {
            at: 0x6000,
            address: true
        }]
    );
    assert_eq!(body.vars["v3"].sinks, [Sink::Global(0x5000)]);
    assert_eq!(
        body.vars["v4"].sinks,
        [Sink::Store {
            base: "rdi".into(),
            offset: 8
        }]
    );
    // A compare and a compound assignment store nothing.
    assert!(body.vars["v5"].sinks.is_empty());
    let graph = Graph::default().add(0x1000, &lines);
    let dog = Ty::Named {
        kind: DefKind::Struct,
        name: "Dog".into(),
    };
    let mut types = Types::default().sign(0x1000, None, &[named("Dog")]);
    types.globals.insert(0x5000, named("Dog"));
    types.globals.insert(0x6000, dog);
    let found = solved(&graph, &mut types, 0x1000, MAX_DEPTH);
    assert_eq!(
        found,
        [
            ("v1".into(), named("Dog")),
            ("v2".into(), named("Dog")),
            ("v3".into(), named("Dog")),
            ("v4".into(), named("Dog")),
        ]
    );
    // Without the globals' types only the store travels.
    let mut types = Types::default().sign(0x1000, None, &[named("Dog")]);
    let found = solved(&graph, &mut types, 0x1000, MAX_DEPTH);
    assert_eq!(found, one("v4", named("Dog")));
}
