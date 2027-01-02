//! Types carried between variables and functions (`types::flow`), on
//! stored lines written by hand and a call graph made up for each test.

use std::collections::HashMap;
use std::sync::Arc;

use super::super::frame_writers::Says;
use super::{
    Body, Kept, Life, MAX_DEPTH, Mode, Propagator, Returned, Sink, Stated, Text, World, Write, life,
};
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
    /// The type of the bytes at an address inside a global.
    inside: HashMap<u64, Ty>,
    /// Results that come back in memory, by entry.
    in_memory: Vec<u64>,
    /// `Puppy` begins with a `Dog`, and the offsets of the virtual functions
    /// only it has.
    puppy_slots: Vec<i64>,
    /// A constructor returns its object.
    returns_this: bool,
    /// What the variables in the frame are, by their offsets.
    frame: HashMap<i64, Ty>,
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
        match pointer {
            pointer if *pointer == named("Dog") => Some(16),
            pointer if *pointer == named("Puppy") => Some(32),
            _ => None,
        }
    }

    fn begins(&self, outer: &Ty, inner: &Ty) -> bool {
        *outer == named("Puppy") && *inner == named("Dog")
    }

    fn inside_global(&self, address: u64, _: Option<u64>) -> Option<Ty> {
        self.inside.get(&address).cloned()
    }

    fn structure(&self, name: &str) -> Option<Ty> {
        Some(named(name))
    }

    fn result(&self, signature: &Signature) -> Option<Ty> {
        let ret = signature.ret.clone()?;
        let in_memory = self
            .in_memory
            .iter()
            .any(|entry| self.signatures.get(entry) == Some(signature));
        Some(if in_memory {
            Ty::Pointer {
                to: Box::new(ret),
                size: 8,
                reference: false,
            }
        } else {
            ret
        })
    }

    fn returns_this(&self) -> bool {
        self.returns_this
    }

    fn life(&self, address: u64) -> Option<Life> {
        match address {
            0x500 => Some(Life::Ends),
            0x600 => Some(Life::Begins),
            _ => None,
        }
    }

    /// `struct Text *` stands for `const char *`; a literal is at 0x5000.
    fn text(&self) -> Option<Ty> {
        Some(named("Text"))
    }

    fn takes_text(&self, ty: &Ty) -> bool {
        *ty == named("Text")
    }

    fn text_param(&self, signature: &Signature, index: usize) -> bool {
        (signature.params.get(index)).is_none_or(|(_, ty)| self.takes_text(ty))
    }

    fn literal(&self, address: u64) -> bool {
        address == 0x5000
    }

    fn has_virtual(&self, pointer: &Ty, offset: i64) -> bool {
        *pointer == named("Puppy") && self.puppy_slots.contains(&offset)
    }

    fn global(&self, address: u64) -> Option<Ty> {
        self.globals.get(&address).cloned()
    }

    fn local(&mut self, _: u64, word: i64) -> Option<(Ty, String)> {
        let ty = self.frame.get(&word)?.clone();
        Some((ty, "spot".into()))
    }

    /// A `Spot` has the word 8 bytes behind its start. A `Puppy` below it ends
    /// before it, and a class derived from it may not.
    fn local_given(&mut self, _: u64, word: i64, at: i64, taken: Option<&Ty>) -> Says {
        match taken {
            Some(taken) if at + 8 == word && *taken == named("Spot") => {
                Says::Leaves { null: false }
            }
            Some(taken) if at + 8 < word && *taken == named("Puppy") => Says::Alone,
            _ => Says::Other,
        }
    }

    /// A `Spot` begins with a table where a `Puppy` has one.
    fn local_table(&self, word: i64) -> Option<i64> {
        (!self.puppy_slots.is_empty()).then_some(word - 8)
    }

    fn stated_argument(&self, callee: u64, index: usize) -> Option<Ty> {
        Some(self.signatures.get(&callee)?.params.get(index)?.1.clone())
    }
}

#[derive(Default)]
struct Graph {
    bodies: HashMap<u64, Arc<Body>>,
    callers: HashMap<u64, Vec<(u64, u64)>>,
    /// The classes whose objects begin with a table, by its address.
    tables: HashMap<u64, &'static str>,
    /// The classes type information describes, by its address.
    described: HashMap<u64, &'static str>,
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

    fn table_class(&self, address: u64) -> Option<String> {
        self.tables.get(&address).map(|name| (*name).to_owned())
    }

    fn converted_class(&self, globals: &[Option<u64>]) -> Option<String> {
        let to = globals.iter().flatten().last()?;
        self.described.get(to).map(|name| (*name).to_owned())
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
            // What the call shows of it holds after it.
            ("    sub_100(rdi);", Some(0x1010)),
            ("    uint64_t v1 = *(uint64_t*)(rdi + 8);", None),
            ("    uint64_t v2 = v1;", None),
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
                ("    sub_100(rdi);", Some(0x1010)),
                (access, None),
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
            ("    sub_100(rdi);", Some(0x1010)),
            ("    uint32_t v1 = *(uint32_t*)(rdi + 0xc);", None),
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

/// `&g` as the printer writes it: one token holds the `&`, and a conversion
/// before it.
fn with_addresses(text: &str) -> SourceLine {
    let mut line = stored(text, None);
    for token in &mut line.tokens {
        if token.kind != TokenKind::Global {
            continue;
        }
        let end = token.start as usize + usize::from(token.len);
        for lead in ["(uint64_t)&", "&"] {
            if text[..token.start as usize].ends_with(lead) {
                let address = u64::from_str_radix(&text[token.start as usize + 2..end], 16);
                token.start -= lead.len() as u32;
                token.len += lead.len() as u16;
                token.entity = Some(EntityRef::Address {
                    address: address.unwrap(),
                });
                break;
            }
        }
    }
    line.tokens
        .retain(|token| &text[token.start as usize..][..usize::from(token.len)] != "uint64_t");
    line
}

/// The types found in a function of these lines, with addresses of globals
/// in one token.
fn solved_lines(mut graph: Graph, types: &mut Types, lines: &[&str]) -> Vec<(String, Ty)> {
    let lines: Vec<SourceLine> = lines
        .iter()
        .map(|line| {
            if line.contains('&') {
                with_addresses(line)
            } else {
                stored(line, None)
            }
        })
        .collect();
    let body = Body::read(&lines, 0x1000, 8);
    graph.bodies.insert(0x1000, Arc::new(body));
    solved(&graph, types, 0x1000, MAX_DEPTH)
}

#[test]
fn the_address_of_a_global_is_read_from_its_one_token() {
    let line = with_addresses("    uint64_t v1 = (uint64_t)&g_5000;");
    let body = Body::read(&[line], 0x1000, 8);
    assert_eq!(
        body.vars["v1"].writes,
        [Write::Global {
            at: 0x5000,
            address: true
        }]
    );
}

#[test]
fn a_member_of_a_global_structure_gives_its_type() {
    let lines = [
        "void sub_1000() {",
        "    uint64_t v1 = g_5008;",
        "    uint64_t v2 = g_5010;",
        "}",
    ];
    let mut types = Types::default();
    types.inside.insert(0x5008, named("Dog"));
    // `int`: no pointer to a structure.
    types.inside.insert(0x5010, int());
    assert_eq!(
        solved_lines(Graph::default(), &mut types, &lines),
        one("v1", named("Dog"))
    );
}

#[test]
fn a_result_in_memory_is_a_pointer_to_it() {
    let dog = Ty::Named {
        kind: DefKind::Struct,
        name: "Dog".into(),
    };
    let lines = ["void sub_1000() {", "    uint64_t v1 = sub_300();", "}"];
    let mut types = Types::default().sign(0x300, Some(dog.clone()), &[]);
    types.in_memory.push(0x300);
    assert_eq!(
        solved_lines(Graph::default(), &mut types, &lines),
        one("v1", named("Dog"))
    );
    // In registers it is no pointer.
    let mut types = Types::default().sign(0x300, Some(dog), &[]);
    assert_eq!(
        solved_lines(Graph::default(), &mut types, &lines),
        Vec::new()
    );
}

#[test]
fn the_tables_stored_in_an_object_say_its_class() {
    let graph = || Graph {
        tables: HashMap::from([(0x7000, "Dog"), (0x7100, "Puppy"), (0x7200, "Cat")]),
        ..Graph::default()
    };
    let object = |lines: &[&str]| solved_lines(graph(), &mut Types::default(), lines);
    // The constructor of the base stores its table first; a destructor last.
    // Either way it was the memory of a `Puppy` from the start.
    for (first, second) in [("7000", "7100"), ("7100", "7000")] {
        assert_eq!(
            object(&[
                "void sub_1000() {",
                "    uint64_t v1 = sub_900(0x20);",
                &format!("    *(uint64_t*)v1 = (uint64_t)&g_{first};"),
                &format!("    *(uint64_t*)v1 = (uint64_t)&g_{second};"),
                "}",
            ]),
            one("v1", named("Puppy"))
        );
    }
    // Two classes that are no bases of each other, a table that is not at
    // the start, an address that is no table, and a compare: nothing.
    for lines in [
        [
            "    *(uint64_t*)v1 = (uint64_t)&g_7000;",
            "    *(uint64_t*)v1 = (uint64_t)&g_7200;",
        ],
        ["    *(uint64_t*)(v1 + 8) = (uint64_t)&g_7000;", "    ;"],
        ["    *(uint64_t*)v1 = (uint64_t)&g_7300;", "    ;"],
        ["    *(uint64_t*)v1 == (uint64_t)&g_7000;", "    ;"],
    ] {
        assert_eq!(
            object(&[
                "void sub_1000() {",
                "    uint64_t v1 = sub_900(0x20);",
                lines[0],
                lines[1],
                "}",
            ]),
            Vec::new(),
            "{lines:?}"
        );
    }
    // One of two objects a variable holds says nothing of the other.
    assert_eq!(
        object(&[
            "void sub_1000() {",
            "    uint64_t v1 = sub_900(0x20);",
            "    *(uint64_t*)v1 = (uint64_t)&g_7000;",
            "    v1 = sub_900(0x20);",
            "}",
        ]),
        Vec::new()
    );
}

#[test]
fn a_dynamic_cast_gives_the_class_it_converts_to() {
    let graph = || Graph {
        described: HashMap::from([(0x7000, "Cat"), (0x7100, "Dog")]),
        ..Graph::default()
    };
    let lines = |callee: &str| {
        [
            "void sub_1000(uint64_t rdi) {".to_owned(),
            format!("    uint64_t v1 = {callee}(rdi, &g_7000, &g_7100, 0);"),
            "}".to_owned(),
        ]
    };
    let found = |callee: &str| {
        let lines = lines(callee);
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        let mut body: Vec<SourceLine> = lines.iter().map(|line| stored(line, None)).collect();
        body[1] = with_addresses(lines[1]);
        // The import by the name the image gives it.
        for token in &mut body[1].tokens {
            if &lines[1][token.start as usize..][..usize::from(token.len)] == callee {
                token.kind = TokenKind::Import;
                token.entity = Some(EntityRef::Address { address: 0xf000 });
            }
        }
        let mut graph = graph();
        let body = Body::read(&body, 0x1000, 8);
        graph.bodies.insert(0x1000, Arc::new(body));
        solved(&graph, &mut Types::default(), 0x1000, MAX_DEPTH)
    };
    assert_eq!(found("__dynamic_cast"), one("v1", named("Dog")));
    assert_eq!(found("__RTDynamicCast"), one("v1", named("Dog")));
    // Another function of the same arguments.
    assert_eq!(found("q_compare"), Vec::new());
}

#[test]
fn an_argument_does_not_make_a_declared_base_a_derived_class() {
    // The variable holds the member of type `Dog *` and goes to a function
    // of `Puppy *`: a conversion the source may have made for the call alone.
    let found = |line: &str, slots: &[i64]| {
        let mut types =
            Types::default()
                .sign(FEED, None, &[named("Puppy")])
                .sign(0x300, None, &[named("Dog")]);
        types.puppy_slots = slots.to_vec();
        types
            .signatures
            .insert(0x1000, types.signatures[&0x300].clone());
        solved_lines(
            Graph::default(),
            &mut types,
            &[
                "void sub_1000(uint64_t rdi) {",
                "    uint64_t v1 = *(uint64_t*)(rdi + 8);",
                "    sub_100(v1);",
                "    sub_300(v1);",
                line,
                "}",
            ],
        )
    };
    // Past the end of a `Dog`, which it then is not.
    assert_eq!(found("    v2 = *(uint64_t*)(v1 + 0x18);", &[]), Vec::new());
    // Within a `Dog`, but a call of a virtual function that only a `Puppy`
    // has, or that neither is known to have: the class it certainly is.
    let call = "    (**(uint64_t*)(*(uint64_t*)(v1) + 0x20))(v1);";
    assert_eq!(found(call, &[0x20]), one("v1", named("Dog")));
    assert_eq!(found(call, &[]), one("v1", named("Dog")));
    // Past the end of both: neither.
    assert_eq!(found("    v2 = *(uint64_t*)(v1 + 0x40);", &[]), Vec::new());
}

/// `d = d->next;` kept in the frame over a call and read back: it is what was
/// kept, a `Dog` where all that was is one.
#[test]
fn a_pointer_kept_in_the_frame_has_its_type_when_read_back() {
    let found = |kept: &str| {
        let kept = format!("        *(uint64_t*)(rsp - 0x20) = {kept};");
        solved_lines(
            Graph::default(),
            &mut Types::default().sign(0x1000, None, &[named("Dog"), named("Cat")]),
            &[
                "void sub_1000(uint64_t rdi, uint64_t rsi) {",
                "    uint64_t v1 = *(uint64_t*)(rdi + 8);",
                "    *(uint64_t*)(rsp - 0x20) = v1;",
                "    if (rsi != 0) {",
                &kept,
                "    }",
                "    sub_900(rsi);",
                "    v1 = *(uint64_t*)(rsp - 0x20);",
                "    uint64_t v2 = *(uint64_t*)(v1 + 8);",
                "}",
            ],
        )
    };
    let dogs = [
        ("v1".to_owned(), named("Dog")),
        ("v2".to_owned(), named("Dog")),
    ];
    assert_eq!(found("rdi"), dogs);
    assert_eq!(found("*(uint64_t*)(v1 + 8)"), dogs);
    assert_eq!(found("0"), dogs);
    assert_eq!(found("rsi"), Vec::new());
    assert_eq!(found("rsi + 1"), Vec::new());
}

/// A `Dog *` in a variable in the frame types what is read from it where, on
/// every way, the last that may have written there is given the variable
/// (`sub_700`) or stores a `Dog *`: not before that, and not behind a callee
/// that takes another object there or is not known to take one (`sub_800`). What
/// else the function says of the value goes before it.
#[test]
fn a_variable_in_the_frame_types_what_is_read_where_it_was_last_written() {
    let found = |spot: Option<Ty>, lines: &[&str]| {
        let signed = [named("Cat"), named("Dog"), int()];
        let mut types = takers().sign(0x1000, None, &signed);
        types = types.sign(0x700, None, &[named("Spot")]);
        types.frame.extend(spot.map(|ty| (-0x20, ty)));
        let mut text = vec!["void sub_1000(uint64_t rdi, uint64_t rsi, uint64_t rdx) {"];
        text.extend(lines);
        text.push("}");
        solved_lines(Graph::default(), &mut types, &text)
    };
    let dog = || Some(named("Dog"));
    let v1 = |ty| vec![("v1".to_owned(), named(ty))];
    let read = "    uint64_t v1 = *(uint64_t*)(rsp - 0x20);";
    let used = "    *(uint32_t*)(v1 + 8) = 1;";
    let fills = "    sub_700(rsp - 0x28);";
    let other = "    sub_800(rsp - 0x28);";
    assert_eq!(found(None, &[fills, read, used]), []);
    assert_eq!(found(dog(), &[fills, read, used]), v1("Dog"));
    assert_eq!(found(dog(), &[read, fills, used]), []);
    assert_eq!(found(dog(), &[fills, other, read, used]), []);
    assert_eq!(found(dog(), &[other, fills, read, used]), v1("Dog"));
    // Each way has to have one.
    let way = |line| ["    if (rdx != 0) {", line, "    }"];
    let [open, inner, close] = way("        sub_700(rsp - 0x28);");
    assert_eq!(found(dog(), &[open, inner, close, read, used]), []);
    assert_eq!(
        found(dog(), &[fills, open, inner, close, read, used]),
        v1("Dog")
    );
    let [open, inner, close] = way("        sub_800(rsp - 0x28);");
    assert_eq!(found(dog(), &[fills, open, inner, close, read, used]), []);
    let maybe = "    uint64_t v2 = rdx != 0 && sub_700(rsp - 0x28);";
    assert_eq!(found(dog(), &[maybe, read, used]), []);
    // A marked argument is one where the prototype has it.
    let marked = "    sub_700(/*?*/ rsp - 0x28);";
    assert_eq!(found(dog(), &[marked, read, used]), v1("Dog"));
    // Stores: of a value that is one, of null, and of anything else.
    let dogs = "    *(uint64_t*)(rsp - 0x20) = rsi;";
    let cats = "    *(uint64_t*)(rsp - 0x20) = rdi;";
    let null = "    *(uint64_t*)(rsp - 0x20) = 0;";
    let number = "    *(uint64_t*)(rsp - 0x20) = rdx;";
    let part = "    *(uint32_t*)(rsp - 0x1c) = 1;";
    assert_eq!(found(dog(), &[fills, dogs, read, used]), v1("Dog"));
    assert_eq!(found(dog(), &[fills, cats, read, used]), []);
    assert_eq!(found(dog(), &[fills, number, read, used]), []);
    assert_eq!(found(dog(), &[fills, part, read, used]), []);
    assert_eq!(found(dog(), &[fills, null, read, used]), []);
    let [open, inner, close] = way("        *(uint64_t*)(rsp - 0x20) = 0;");
    assert_eq!(
        found(dog(), &[fills, open, inner, close, read, used]),
        v1("Dog")
    );
    // An address that is kept, and one that is not a constant.
    let kept = "    *(uint64_t*)(rdx + 8) = rsp - 0x28;";
    assert_eq!(found(dog(), &[kept, fills, read, used]), []);
    let computed = "    *(uint64_t*)(rsp + rdx * 8 - 0x80) = 0;";
    assert_eq!(found(dog(), &[computed, fills, read, used]), []);
    // The source converted it.
    assert_eq!(
        found(dog(), &[fills, read, "    sub_100(v1);", used]),
        v1("Dog")
    );
    assert_eq!(
        found(None, &[fills, read, "    sub_200(v1);", used]),
        v1("Cat")
    );
    assert_eq!(
        found(dog(), &[fills, read, "    sub_200(v1);", used]),
        v1("Cat")
    );
}

/// What is written there otherwise: bytes set to zero, the table of a class at
/// the start of the variable (another object is made there), and an object below
/// it taken as a class with virtual functions. Those may write past that class,
/// so each object made there has to be known by its constructor (`sub_600`) or
/// the table stored in it.
#[test]
fn a_word_in_the_frame_may_be_written_by_what_lies_in_or_below_its_variable() {
    let found = |tabled: bool, lines: &[&str]| {
        let signed = [named("Cat"), named("Dog"), int()];
        let mut types = takers().sign(0x1000, None, &signed);
        types = types.sign(0x700, None, &[named("Spot")]);
        types = types.sign(0x600, None, &[named("Puppy")]);
        types = types.sign(0x900, None, &[named("Puppy")]);
        types.frame.insert(-0x20, named("Dog"));
        types.puppy_slots.extend(tabled.then_some(0));
        let mut text = vec!["void sub_1000(uint64_t rdi, uint64_t rsi, uint64_t rdx) {"];
        text.push("    sub_700(rsp - 0x28);");
        text.extend(lines);
        text.push("    uint64_t v1 = *(uint64_t*)(rsp - 0x20);");
        text.push("    *(uint32_t*)(v1 + 8) = 1;");
        text.push("}");
        let graph = Graph {
            tables: HashMap::from([(0x7000, "Puppy"), (0x7100, "Cat")]),
            ..Graph::default()
        };
        !solved_lines(graph, &mut types, &text).is_empty()
    };
    assert!(found(false, &[]));
    assert!(!found(false, &["    memset(rsp - 0x30, 0, 0x20);"]));
    assert!(found(false, &["    memset(rsp - 0x40, 0, 0x20);"]));
    assert!(found(false, &["    memset(rsp - 0x18, 0, 0x20);"]));
    assert!(!found(false, &["    memset(rsp - 0x40, 0, rdx);"]));
    let table = "    *(uint64_t*)(rsp - 0x28) = 0x7000;";
    assert!(found(false, &[table]));
    assert!(!found(true, &[table]));

    let takes = "    sub_900(rsp - 0x40);";
    let makes = "    sub_600(rsp - 0x40);";
    let puppy = "    *(uint64_t*)(rsp - 0x40) = (uint64_t)&g_7000;";
    let cat = "    *(uint64_t*)(rsp - 0x40) = (uint64_t)&g_7100;";
    let other = "    *(uint64_t*)(rsp - 0x40) = rdx;";
    assert!(!found(false, &[takes]));
    assert!(found(false, &[makes, takes]));
    assert!(found(false, &[puppy, takes]));
    assert!(!found(false, &[cat, takes]));
    assert!(!found(false, &[makes, cat, takes]));
    assert!(!found(false, &[makes, other, takes]));
}

/// The variable, the line and the type that holds there.
type LineTypes = Vec<(String, usize, Ty)>;

/// The types shown for single lines of a function of these lines, and those
/// of whole variables.
fn placed(types: &mut Types, lines: &[&str]) -> (LineTypes, Vec<(String, Ty)>) {
    let mut graph = Graph {
        tables: HashMap::from([(0x7000, "Dog"), (0x7100, "Puppy"), (0x7200, "Cat")]),
        ..Graph::default()
    };
    let read: Vec<SourceLine> = lines
        .iter()
        .map(|line| {
            if let Some(start) = line.find("((uint64_t)&_ZTV") {
                // One token, with the address the comment has.
                let mut read = stored(line, None);
                let end = start + line[start..].find(" /*").unwrap();
                read.tokens.retain(|token| (token.start as usize) < start);
                let mut token = read.tokens[0].clone();
                token.kind = TokenKind::Global;
                token.start = start as u32;
                token.len = (end - start) as u16;
                token.entity = Some(EntityRef::Address { address: 0x7200 });
                read.tokens.push(token);
                read
            } else if line.contains("&g_") {
                with_addresses(line)
            } else {
                stored(line, None)
            }
        })
        .collect();
    graph
        .bodies
        .insert(0x1000, Arc::new(Body::read(&read, 0x1000, 8)));
    let mut propagator = Propagator::new(&graph, types, 8);
    let solved = propagator.solve(0x1000, Mode::Full, MAX_DEPTH).unwrap();
    let lines = solved.lines.iter().flat_map(|(name, lines)| {
        lines
            .iter()
            .map(|(line, fact)| (name.clone(), *line, fact.ty.clone()))
    });
    let whole = solved
        .facts
        .iter()
        .map(|(name, fact)| (name.clone(), fact.ty.clone()))
        .collect();
    (lines.collect(), whole)
}

/// The null of a `Dog *` is any type's, so the lines that only it comes to
/// have the type of what takes the pointer elsewhere, a `Puppy *`.
#[test]
fn a_copy_rests_on_the_type_its_source_has_on_every_line() {
    let rests = |value: &str| {
        let mut types = takers().sign(0x400, Some(named(value)), &[]);
        let lines: Vec<SourceLine> = [
            "void sub_1000(uint64_t rdi) {",
            "    uint64_t v1 = sub_400();",
            "    if (v1 == 0) {",
            "        uint64_t v2 = v1;",
            "        return v2;",
            "    }",
            "    sub_300(v1);",
            "}",
        ]
        .iter()
        .map(|line| stored(line, None))
        .collect();
        let mut graph = Graph::default();
        graph
            .bodies
            .insert(0x1000, Arc::new(Body::read(&lines, 0x1000, 8)));
        let mut propagator = Propagator::new(&graph, &mut types, 8);
        let solved = propagator.solve(0x1000, Mode::Full, MAX_DEPTH).unwrap();
        (solved.facts["v2"].ty.clone(), solved.rests["v2"].value)
    };
    assert_eq!(rests("Dog"), (named("Puppy"), false));
    assert_eq!(rests("Puppy"), (named("Puppy"), true));
}

/// A function shown with other names is solved again, and those it calls only
/// where they lead back to it.
#[test]
fn another_text_of_a_function_reads_the_others_once() {
    let mut types =
        Types::default()
            .sign(0x400, Some(named("Dog")), &[])
            .sign(0x401, Some(named("Cat")), &[]);
    let graph = |result: &str, at: u64| {
        Graph::default()
            .add(
                0x1000,
                &[
                    ("uint64_t sub_1000(uint64_t rdi) {", None),
                    ("    uint64_t v1 = sub_500(rdi);", Some(0x500)),
                    ("    uint64_t v2 = sub_600(rdi);", Some(0x600)),
                    ("    if (v1 == v2) return 0;", None),
                    (result, Some(at)),
                    ("    return v3;", None),
                    ("}", None),
                ],
            )
            .add(
                0x500,
                &[
                    ("uint64_t sub_500(uint64_t rdi) {", None),
                    ("    uint64_t v1 = sub_400();", Some(0x400)),
                    ("    return v1;", None),
                    ("}", None),
                ],
            )
            .add(
                0x600,
                &[
                    ("uint64_t sub_600(uint64_t rdi) {", None),
                    ("    uint64_t v1 = sub_1000(rdi);", Some(0x1000)),
                    ("    return v1;", None),
                    ("}", None),
                ],
            )
    };
    let facts = |solved: &super::Solved| {
        let facts = (solved.facts.iter()).filter(|(name, _)| *name != "v3");
        let facts = facts.map(|(name, fact)| (name.clone(), fact.ty.clone()));
        facts.collect::<Vec<_>>()
    };
    let dog = graph("    uint64_t v3 = sub_400();", 0x400);
    let mut propagator = Propagator::new(&dog, &mut types, 8);
    let solved = propagator.solve(0x1000, Mode::Full, MAX_DEPTH).unwrap();
    let both = |second: &str| {
        vec![
            ("v1".to_owned(), named("Dog")),
            ("v2".to_owned(), named(second)),
        ]
    };
    assert_eq!(facts(&solved), both("Dog"));
    assert_eq!(propagator.read, 2);
    let known = propagator.solutions(0x1000);

    // What it knows, and not this graph, says what 0x500 returns.
    let mut cat = graph("    uint64_t v3 = sub_401();", 0x401);
    cat.bodies.remove(&0x500);
    let mut propagator = Propagator::new(&cat, &mut types, 8).knowing(known);
    let solved = propagator.solve(0x1000, Mode::Full, MAX_DEPTH).unwrap();
    assert_eq!(facts(&solved), both("Cat"));
    assert_eq!(propagator.read, 2);
}

/// `sub_100` takes a `Dog *`, `sub_200` a `Cat *`, `sub_300` a `Puppy *`.
fn takers() -> Types {
    Types::default()
        .sign(FEED, None, &[named("Dog")])
        .sign(PET, None, &[named("Cat")])
        .sign(0x300, None, &[named("Puppy")])
}

/// `switch (a->kind)`: each arm converts the pointer to another class, and
/// what one arm does says nothing of the others.
#[test]
fn an_argument_types_the_lines_it_is_on_every_way_to() {
    let (lines, whole) = placed(
        &mut takers(),
        &[
            "void sub_1000(uint64_t rdi) {",
            "    if (*(uint32_t*)(rdi + 8) == 1) {",
            "        sub_100(rdi);",
            "        *(uint32_t*)(rdi + 0xc) = 1;",
            "    } else {",
            "        *(uint32_t*)(rdi + 0xc) = 2;",
            "        sub_200(rdi);",
            "        *(uint32_t*)(rdi + 0xc) = 3;",
            "    }",
            "    *(uint32_t*)(rdi + 0xc) = 4;",
            "}",
        ],
    );
    assert_eq!(whole, []);
    assert_eq!(
        lines,
        [
            ("rdi".into(), 3, named("Dog")),
            ("rdi".into(), 7, named("Cat"))
        ]
    );
}

/// `d = malloc(sizeof *d); d->legs = 4; feed(d);`: the memory is a `Dog`'s
/// where it is filled in, if every run hands it to `feed`.
#[test]
fn a_variable_every_run_passes_on_has_the_type_before_the_call() {
    let found = |lines: [&str; 3]| {
        let mut body = vec![
            "uint64_t sub_1000(uint64_t rdi) {",
            "    uint64_t v1 = sub_900(0x20);",
        ];
        body.extend(lines);
        body.push("}");
        placed(&mut takers(), &body)
    };
    for lines in [
        [
            "    *(uint32_t*)(v1 + 0xc) = 4;",
            "    sub_100(v1);",
            "    return v1;",
        ],
        // The way on which it is null has none.
        [
            "    if (v1 == 0) return 0;",
            "    *(uint32_t*)(v1 + 0xc) = 4;",
            "    sub_100(v1);",
        ],
        // The object is one until it is destroyed.
        [
            "    *(uint32_t*)(v1 + 0xc) = 4;",
            "    sub_100(v1);",
            "    sub_500(v1);",
        ],
    ] {
        assert_eq!(found(lines).1, one("v1", named("Dog")), "{lines:?}");
    }
    for lines in [
        // One run ends without the call, or has other memory by then.
        [
            "    *(uint32_t*)(v1 + 0xc) = 4;",
            "    if (rdi == 1) return 0;",
            "    sub_100(v1);",
        ],
        [
            "    *(uint32_t*)(v1 + 0xc) = 4;",
            "    if (rdi != 1) v1 = sub_900(1);",
            "    sub_100(v1);",
        ],
        [
            "    *(uint32_t*)(v1 + 0xc) = 4;",
            "    if (rdi == 1) sub_100(v1);",
            "    return v1;",
        ],
        // It is one of a `Cat` first, or destroyed before the call: the
        // call takes another object in the same memory.
        [
            "    sub_200(v1);",
            "    *(uint32_t*)(v1 + 0xc) = 4;",
            "    sub_100(v1);",
        ],
        [
            "    sub_500(v1);",
            "    *(uint32_t*)(v1 + 0xc) = 4;",
            "    sub_100(v1);",
        ],
    ] {
        let (shown, whole) = found(lines);
        assert_eq!(whole, [], "{lines:?}");
        assert!(
            shown.iter().all(|(_, line, ty)| {
                !lines[*line - 2].contains(" = 4;") || *ty != named("Dog")
            }),
            "{lines:?}: {shown:?}"
        );
    }
}

/// `p = free_list; free_list = *(void **)p; new (p) Dog;`: a constructor or
/// a table stored makes the object there, so what was read of the memory
/// before is of another one. What is only stored before it may be of it.
#[test]
fn what_is_read_before_an_object_is_made_is_not_of_it() {
    let found = |lines: [&str; 3]| {
        let mut body = vec![
            "void sub_1000(uint64_t rdi) {",
            "    uint64_t v1 = sub_900(0x20);",
        ];
        body.extend(lines);
        body.push("}");
        let mut types = takers().sign(0x600, None, &[named("Dog")]);
        let (mut lines, mut whole) = placed(&mut types, &body);
        lines.retain(|(name, ..)| name == "v1");
        whole.retain(|(name, _)| name == "v1");
        (lines, whole)
    };
    const TABLE: &str = "    *(uint64_t*)v1 = (uint64_t)&g_7000;";
    const MAKE: &str = "    sub_600(v1);";
    const STORE: &str = "    *(uint32_t*)(v1 + 0xc) = 4;";
    for make in [TABLE, MAKE] {
        assert_eq!(found([STORE, make, STORE]).1, one("v1", named("Dog")));
        // A constructor makes a part of it, bytes are filled, and what is
        // done with a copy only stores or makes one.
        for lines in [
            ["    sub_600(v1 + 8);", make, STORE],
            ["    memset(v1 + 8, 0, 8);", make, STORE],
            ["    uint64_t v2 = v1;", make, STORE],
            [
                "    uint64_t v2 = v1 + 8;",
                "    *(uint32_t*)(v2 + 4) = 0;",
                make,
            ],
            ["    uint64_t v2 = v1 + 8;", "    sub_600(v2);", make],
        ] {
            assert_eq!(found(lines).1, one("v1", named("Dog")), "{lines:?}");
        }
        // The copy is read once the object is there.
        assert_eq!(
            found(["    uint64_t v2 = v1 + 8;", make, "    sub_900(v2);"]).1,
            one("v1", named("Dog"))
        );
        for lines in [
            [
                "    uint64_t v2 = v1 + 8;",
                "    uint64_t v3 = *(uint64_t*)v2;",
                make,
            ],
            [
                "    uint64_t v2 = *(uint64_t*)(v1 + rdi * 8);",
                "    *(uint32_t*)(v2 + 4) = 0;",
                make,
            ],
            [
                "    uint64_t v2 = v1 + 8;",
                "    if (rdi != 0) sub_900(v2);",
                make,
            ],
            ["    uint64_t v2 = v1 + 8;", "    sub_900(v2);", make],
            ["    uint64_t v2 = v1 + 8;", "    sub_900(&v2);", make],
            [
                "    uint64_t v2 = v1;",
                "    *(uint64_t*)(rdi + 8) = v2;",
                make,
            ],
        ] {
            assert_eq!(found(lines).1, [], "{lines:?}");
        }
        for read in [
            "    uint64_t v2 = *(uint64_t*)(v1 + 8);",
            "    *(uint64_t*)(rdi + 8) = *(uint64_t*)(v1 + 8);",
            "    *(uint32_t*)(v1 + 0xc) += 4;",
            "    sub_900(v1 + 8);",
            "    *(uint64_t*)(rdi + 8) = v1 + 8;",
        ] {
            // One it is given to later has the made one.
            for after in [STORE, "    sub_100(v1);"] {
                let (lines, whole) = found([read, make, after]);
                assert_eq!(whole, [], "{read} {make}");
                assert!(
                    lines
                        .iter()
                        .all(|(name, line, _)| name != "v1" || *line > 2),
                    "{read} {make}: {lines:?}"
                );
                assert!(
                    lines.contains(&("v1".to_owned(), 4, named("Dog"))),
                    "{read} {make}: {lines:?}"
                );
            }
            // It was one before.
            assert_eq!(
                found([read, "    sub_100(v1);", make]).1,
                one("v1", named("Dog")),
                "{read}"
            );
        }
    }
}

/// `p = q ? new (q) Dog : 0;`: Microsoft's constructors return the object.
#[test]
fn a_constructor_returns_its_object_under_microsoft_x64() {
    let lines = [
        "void sub_1000(uint64_t rdi) {",
        "    uint64_t v1 = sub_600(rdi);",
        "    *(uint32_t*)(v1 + 0xc) = 4;",
        "}",
    ];
    for (returns_this, expected) in [(true, one("v1", named("Dog"))), (false, vec![])] {
        let mut types = takers().sign(0x600, None, &[named("Dog")]);
        types.returns_this = returns_this;
        let (_, mut whole) = placed(&mut types, &lines);
        whole.retain(|(name, _)| name == "v1");
        assert_eq!(whole, expected);
    }
}

#[test]
fn a_call_on_one_way_or_in_a_condition_types_nothing_after_it() {
    for call in [
        "    if (rsi != 0) sub_100(rdi);",
        "    rsi = rsi != 0 && sub_100(rdi) != 0;",
        "    rsi = rsi != 0 ? sub_100(rdi) : 0;",
    ] {
        let found = placed(
            &mut takers(),
            &[
                "void sub_1000(uint64_t rdi, uint64_t rsi) {",
                call,
                "    *(uint32_t*)(rdi + 0xc) = 4;",
                "}",
            ],
        );
        assert_eq!(found, (vec![], vec![]), "{call}");
    }
}

/// The statement of `if (v != 0) f(v);` types `v` as the block does.
#[test]
fn a_call_behind_the_null_test_of_its_argument_types_it() {
    let found = |lines: &[&str]| {
        let mut body = vec![
            "void sub_1000(uint64_t rdi, uint64_t rsi) {",
            "    uint64_t v1 = sub_900(1);",
        ];
        body.extend(lines);
        body.extend(["    *(uint32_t*)(v1 + 0xc) = 4;", "}"]);
        placed(&mut takers(), &body).1
    };
    for lines in [
        &["    if (v1 == 0) return;", "    sub_100(v1);"][..],
        &["    if (v1 != 0) {", "        sub_100(v1);", "    }"],
        &["    if (v1 != 0) sub_100(v1);"],
        &["    if (v1 != 0) sub_100(v1) /* arguments inferred */;"],
    ] {
        assert_eq!(found(lines), one("v1", named("Dog")), "{lines:?}");
    }
    // A run on which it is not null may pass these.
    for lines in [
        "    if (rsi != 0) sub_100(v1);",
        "    if (v1 == 0) sub_100(v1);",
        "    if (v1 != 0 && rsi != 0) sub_100(v1);",
        "    if (v1 != 0) rsi = rsi != 0 && sub_100(v1) != 0;",
        "    if (v1 != 0) rsi = rsi != 0 ? sub_100(v1) : 0;",
    ] {
        assert_eq!(found(&[lines]), vec![], "{lines}");
    }
}

/// A pointer compared with null behind `&&` is not written there.
#[test]
fn a_null_test_behind_an_and_leaves_the_type() {
    for test in ["rsi != 0 && v1 != 0", "v1 != 0 && rsi != 0"] {
        let (_, whole) = placed(
            &mut takers(),
            &[
                "void sub_1000(uint64_t rdi, uint64_t rsi) {",
                "    uint64_t v1 = sub_900(1);",
                "    sub_100(v1);",
                &format!("    if ({test}) {{"),
                "        *(uint32_t*)(v1 + 0xc) = 1;",
                "    }",
                "}",
            ],
        );
        assert_eq!(whole, one("v1", named("Dog")), "{test}");
    }
}

/// A stronger class shows on the lines after the call that asks for it; the
/// variable is what every run takes it as.
#[test]
fn a_variable_has_the_type_all_its_uses_have() {
    let (lines, whole) = placed(
        &mut takers(),
        &[
            "void sub_1000(uint64_t rdi) {",
            "    uint64_t v1 = sub_900(1);",
            "    sub_100(v1);",
            "    *(uint32_t*)(v1 + 0xc) = 1;",
            "    sub_300(v1);",
            "    *(uint32_t*)(v1 + 0x1c) = 2;",
            "}",
        ],
    );
    assert_eq!((lines, whole), (vec![], one("v1", named("Puppy"))));
    // Where a run does not come to the second call, or has another object by
    // then, that one says nothing of the lines before it.
    for (between, expected) in [
        ("    if (rdi == 0) return;", one("v1", named("Dog"))),
        ("    v1 = sub_900(2);", vec![]),
    ] {
        let (lines, whole) = placed(
            &mut takers(),
            &[
                "void sub_1000(uint64_t rdi) {",
                "    uint64_t v1 = sub_900(1);",
                "    sub_100(v1);",
                "    *(uint32_t*)(v1 + 0xc) = 1;",
                between,
                "    sub_300(v1);",
                "    *(uint32_t*)(v1 + 0x1c) = 2;",
                "}",
            ],
        );
        assert_eq!(whole, expected, "{between}");
        let puppy = |line: &(String, usize, Ty)| line.2 == named("Puppy");
        assert!(
            lines
                .iter()
                .filter(|line| puppy(line))
                .all(|line| line.1 >= 5),
            "{between}: {lines:?}"
        );
    }
    // Not where the global it is read from is declared a `Dog *`.
    let mut types = takers();
    types.inside.insert(0x5008, named("Dog"));
    let (lines, whole) = placed(
        &mut types,
        &[
            "void sub_1000(uint64_t rdi) {",
            "    uint64_t v1 = g_5008;",
            "    *(uint32_t*)(v1 + 0xc) = 1;",
            "    sub_300(v1);",
            "    *(uint32_t*)(v1 + 0x8) = 2;",
            "}",
        ],
    );
    assert_eq!((lines, whole), (vec![], one("v1", named("Dog"))));
}

/// The allocation is a `Dog` on one way only.
#[test]
fn a_table_types_the_lines_after_its_store() {
    let (lines, whole) = placed(
        &mut Types::default(),
        &[
            "void sub_1000(uint64_t rdi) {",
            "    uint64_t v1 = sub_900(rdi);",
            "    if (rdi != 0) {",
            "        *(uint32_t*)(v1 + 0xc) = 1;",
            "        *(uint64_t*)v1 = (uint64_t)&g_7000;",
            "        *(uint32_t*)(v1 + 0xc) = 2;",
            "    }",
            "    *(uint32_t*)(v1 + 0xc) = 3;",
            "}",
        ],
    );
    assert_eq!(whole, []);
    assert_eq!(lines, [("v1".into(), 5, named("Dog"))]);
}

/// `new (p) Cat` over a `Dog`: the compiler leaves out the table of the
/// `Animal` in the `Cat`, so what is stored before that of the `Cat` may
/// be either's.
#[test]
fn a_table_of_another_class_ends_the_type() {
    for (over, after) in [
        ("    *(uint64_t*)v1 = (uint64_t)&g_7200;", Some("Cat")),
        // As g++ has it, whose text names the group of tables.
        (
            "    *(uint64_t*)v1 = ((uint64_t)&_ZTV3Cat + 0x10) /* 0x7200 */;",
            Some("Cat"),
        ),
        // A table the set has no class of.
        ("    *(uint64_t*)v1 = (uint64_t)&g_7300;", None),
    ] {
        let (lines, whole) = placed(
            &mut Types::default(),
            &[
                "void sub_1000(uint64_t rdi) {",
                "    uint64_t v1 = sub_900(rdi);",
                "    *(uint64_t*)v1 = (uint64_t)&g_7000;",
                "    *(uint32_t*)(v1 + 0xc) = 1;",
                over,
                "    *(uint32_t*)(v1 + 0xc) = 2;",
                "}",
            ],
        );
        assert_eq!(whole, []);
        // Where nothing says what the second one is of, each run still
        // makes a `Dog` first.
        let expected = match after {
            Some(name) => ("v1".to_owned(), 5, named(name)),
            None => ("v1".to_owned(), 2, named("Dog")),
        };
        assert_eq!(lines, [expected]);
    }
}

/// `union { Puppy p; Tag t; }`: a store where the table was ends the object.
#[test]
fn a_store_over_the_table_ends_the_type() {
    let mut types = takers();
    types.puppy_slots = vec![0];
    let (lines, whole) = placed(
        &mut types,
        &[
            "void sub_1000(uint64_t rdi) {",
            "    sub_300(rdi);",
            "    *(uint32_t*)(rdi + 0x1c) = 1;",
            "    sub_300(rdi);",
            // The compiler may store the members of the other one in any
            // order.
            "    *(uint32_t*)(rdi + 0x1c) = 2;",
            "    *(uint32_t*)rdi = 3;",
            "    *(uint32_t*)(rdi + 0x1c) = 4;",
            "}",
        ],
    );
    assert_eq!(whole, []);
    assert_eq!(
        lines,
        [
            ("rdi".into(), 1, named("Puppy")),
            ("rdi".into(), 2, named("Puppy")),
            ("rdi".into(), 3, named("Puppy"))
        ]
    );
}

#[test]
fn a_write_a_free_and_a_constructor_end_the_type() {
    for between in [
        "    rdi = sub_900(1);",
        "    sub_500(rdi);",
        // The constructor of a class nothing is known of.
        "    sub_600(rdi);",
    ] {
        let (lines, whole) = placed(
            &mut takers(),
            &[
                "void sub_1000(uint64_t rdi) {",
                "    sub_100(rdi);",
                "    *(uint32_t*)(rdi + 0xc) = 1;",
                between,
                "    *(uint32_t*)(rdi + 0xc) = 2;",
                "}",
            ],
        );
        assert_eq!(whole, [], "{between}");
        assert!(
            lines.contains(&("rdi".into(), 2, named("Dog"))),
            "{between}"
        );
        assert!(lines.iter().all(|(_, line, _)| *line != 4), "{between}");
    }
}

/// A null pointer is one of any class: `p = q ? new Dog : 0;`.
#[test]
fn where_the_variable_is_null_its_type_is_kept() {
    let (_, whole) = placed(
        &mut takers(),
        &[
            "uint64_t sub_1000(uint64_t rdi) {",
            "    uint64_t v1 = sub_900(rdi);",
            "    if (v1 != 0) {",
            "        sub_100(v1);",
            "    }",
            "    *(uint64_t*)(rdi + 8) = v1;",
            "    return v1;",
            "}",
        ],
    );
    assert_eq!(whole, one("v1", named("Dog")));
}

/// What a callee passes on after a return on another way is not what each
/// caller passes it.
#[test]
fn a_parameter_is_of_the_type_each_run_takes_it_as() {
    for (first, expected) in [
        ("    if (rsi == 1) return;", None),
        ("    if (rdi == 0) return;", Some("Dog")),
        ("    rsi = 1;", Some("Dog")),
        ("    rdi = sub_900(1);", None),
    ] {
        let graph = Graph::default()
            .add(
                0x1000,
                &[
                    ("void sub_1000(uint64_t rdi, uint64_t rsi) {", None),
                    ("    sub_2000(rdi, rsi);", Some(0x1010)),
                    ("    *(uint32_t*)(rdi + 0xc) = 1;", None),
                    ("}", None),
                ],
            )
            .add(
                0x2000,
                &[
                    ("void sub_2000(uint64_t rdi, uint64_t rsi) {", None),
                    (first, None),
                    ("    sub_100(rdi);", Some(0x2010)),
                    ("}", None),
                ],
            );
        let expected = expected.map(|name| ("rdi".to_owned(), named(name)));
        assert_eq!(
            solved(&graph, &mut takers(), 0x1000, MAX_DEPTH),
            expected.into_iter().collect::<Vec<_>>(),
            "{first}"
        );
    }
}

#[test]
fn a_name_says_that_an_object_begins_or_ends() {
    for (name, expected) in [
        ("Dog::Dog", Some(Life::Begins)),
        ("zoo::Dog::Dog", Some(Life::Begins)),
        ("List<zoo::Dog>::List<zoo::Dog>", Some(Life::Begins)),
        ("Dog::~Dog", Some(Life::Ends)),
        ("operator delete", Some(Life::Ends)),
        ("free", Some(Life::Ends)),
        ("Dog::feed", None),
        ("Dog", None),
        ("List<Dog::Dog>::size", None),
        ("operator new", None),
    ] {
        assert_eq!(life(name), expected, "{name}");
    }
}

/// `if (is_dog((Dog *)a)) ... else ...`: the call that asks takes it as what
/// it asks for on both ways.
#[test]
fn a_call_whose_result_decides_says_nothing_of_the_ways_after_it() {
    for lines in [
        &["    if ((uint32_t)sub_100(rdi) == 0) {"][..],
        &["    v2 = sub_100(rdi);", "    if (v2 == 0) {"],
        &[
            "    *(uint32_t*)(rsi) = sub_100(rdi);",
            "    if (rdx == 0) {",
        ],
    ] {
        let mut text = vec!["uint64_t sub_1000(uint64_t rdi, uint64_t rsi, uint64_t rdx) {"];
        text.extend(lines);
        text.extend([
            "        *(uint32_t*)(rdi + 0xc) = 1;",
            "        return 0;",
            "    }",
            "    *(uint32_t*)(rdi + 0xc) = 2;",
            "    return 1;",
            "}",
        ]);
        assert_eq!(placed(&mut takers(), &text), (vec![], vec![]), "{lines:?}");
    }
    // Nothing asks for the result.
    let (_, whole) = placed(
        &mut takers(),
        &[
            "uint64_t sub_1000(uint64_t rdi) {",
            "    v2 = sub_100(rdi);",
            "    *(uint32_t*)(rdi + 0xc) = 2;",
            "    return v2;",
            "}",
        ],
    );
    assert_eq!(whole, [("rdi".into(), named("Dog"))]);
}

/// `Dog *v1 = next(); if (is_dog(v1)) ...`: the call may ask, but nothing on
/// the ways after it takes the variable as anything else.
#[test]
fn a_call_whose_result_decides_types_what_only_such_places_take() {
    let found = |lines: &[&str]| {
        let mut text = vec!["uint64_t sub_1000(uint64_t rdi, uint64_t rsi) {"];
        text.extend(lines);
        text.extend(["    return 0;", "}"]);
        placed(&mut takers(), &text)
    };
    let value = "    uint64_t v1 = sub_900(1);";
    let asked = "    if ((uint32_t)sub_100(v1) == 0) return 1;";
    let dog = (vec![], one("v1", named("Dog")));
    assert_eq!(found(&[value, asked]), dog);
    let twice = [
        value,
        "    if (v1 != 0) sub_100(v1);",
        "    if ((uint32_t)sub_100(v1) == 0) return 1;",
    ];
    assert_eq!(found(&twice), dog);
    // Something else uses it on one of the ways.
    for other in [
        "    *(uint32_t*)(v1 + 0xc) = 1;",
        "    sub_200(v1);",
        "    sub_900(v1);",
        "    sub_100(v1 + 8);",
        "    rsi = v1;",
        "    v1 += 8;",
        "    *(uint64_t*)(rsi + 8) = v1;",
        "    sub_900(/*?*/ v1);",
        "    sub_900(&v1);",
    ] {
        assert_eq!(found(&[value, asked, other]), (vec![], vec![]), "{other}");
    }
    // Loaded where nothing states a type, and at a member of another one.
    assert_eq!(
        found(&["    uint64_t v1 = *(uint64_t*)(rsi + 8);", asked]),
        dog
    );
    let mut types = takers();
    (types.variables).insert(0x1000, HashMap::from([("rsi".to_owned(), named("Dog"))]));
    let (_, whole) = placed(
        &mut types,
        &[
            "uint64_t sub_1000(uint64_t rdi, uint64_t rsi) {",
            "    uint64_t v1 = *(uint64_t*)(rsi + 0x18);",
            asked,
            "    return 0;",
            "}",
        ],
    );
    assert_ne!(whole, one("v1", named("Dog")));
    // What only the code of a callee takes, not what is stated.
    let text = [
        ("uint64_t sub_1000(uint64_t rdi) {", None),
        (value, None),
        ("    if ((uint32_t)sub_500(v1) == 0) return 1;", None),
        ("    return 0;", None),
        ("}", None),
    ];
    let taker = [
        ("uint32_t sub_500(uint64_t rdi) {", None),
        ("    sub_100(rdi);", None),
        ("    return 1;", None),
        ("}", None),
    ];
    let graph = Graph::default().add(0x1000, &text).add(0x500, &taker);
    let mut types = takers();
    let solved = Propagator::new(&graph, &mut types, 8)
        .solve(0x1000, Mode::Full, MAX_DEPTH)
        .expect("solved");
    assert!(solved.facts.is_empty(), "{:?}", solved.facts);
    // The value is stated to be of a derived class, or no pointer to one.
    for stated in [named("Puppy"), named("Cat"), int()] {
        let mut types = takers().sign(0x400, Some(stated.clone()), &[]);
        let (_, whole) = placed(
            &mut types,
            &[
                "uint64_t sub_1000(uint64_t rdi, uint64_t rsi) {",
                "    uint64_t v1 = sub_400();",
                asked,
                "    return 0;",
                "}",
            ],
        );
        assert_ne!(whole, one("v1", named("Dog")), "{stated:?}");
    }
    // A second value nothing is known of, and a parameter: its callers'.
    let second = "    if (rsi != 0) v1 = sub_900(2);";
    assert_eq!(found(&[value, second, asked]), (vec![], vec![]));
    assert_eq!(
        found(&["    if ((uint32_t)sub_100(rdi) == 0) return 1;"]),
        (vec![], vec![])
    );
}

/// What `lines`, the body of a function given a pointer to a function in `rdx`,
/// is found to hold text in.
fn holds_text(lines: &[&str], types: &mut Types) -> Vec<String> {
    let mut texts = vec![(
        "uint64_t sub_1000(uint64_t rdi, uint64_t rsi, uint64_t rdx) {",
        None,
    )];
    texts.extend(lines.iter().map(|line| (*line, None)));
    texts.push(("}", None));
    let graph = Graph::default().add(0x1000, &texts);
    let mut propagator = Propagator::new(&graph, types, 8);
    let solved = propagator
        .solve(0x1000, Mode::Full, MAX_DEPTH)
        .expect("solved");
    solved.numbers.keys().cloned().collect()
}

/// `x = &a[2]` may give the address of a literal the linker put behind `a`.
#[test]
fn an_address_with_the_symbol_of_a_literal_is_no_text_by_itself() {
    let found = |first: &str| {
        let first = format!("    v1 = {first};");
        let lines = [
            "    uint64_t v1;",
            &first,
            "    if (rsi > 3) v1 = 0;",
            "    sub_300(v1, rsi);",
            "    if (rsi > 5) v1 = (uint64_t)&g_5000;",
            "    sub_300(v1, rsi);",
            "    return 0;",
        ];
        holds_text(&lines, &mut Types::default())
    };
    assert!(found("(uint64_t)&g_5000").is_empty());
    assert_eq!(found("(uint64_t)\"low\""), ["v1"]);
    // No literal is known there.
    assert!(found("(uint64_t)&g_5008").is_empty());
}

/// Whether `lines` leave `v1`, a literal of two, one of text.
fn stays_text(lines: &[&str], types: &mut Types) -> bool {
    let mut texts = vec![
        "    uint64_t v1, v2;",
        "    v1 = (uint64_t)\"low\";",
        "    if (rsi > 3) v1 = (uint64_t)\"high\";",
    ];
    texts.extend(lines);
    holds_text(&texts, types).contains(&"v1".to_owned())
}

#[test]
fn text_stands_in_the_places_that_are_known_to_take_it() {
    for line in [
        "    sub_300(v1, rsi);",
        "    sub_300(rsi, v1) /* arguments inferred */;",
        "    sub_300(rsi, /*?*/ v1);",
        "    if (v1 == 0) return 1;",
        "    if (rsi != 0 && v1 != 0) return 1;",
        "    v2 = v1 != 0;",
        "    if (*(uint8_t*)v1 == 0) return 1;",
        "    v2 = (uint32_t)*(uint8_t*)(v1 + 2);",
        "    *(uint32_t*)rdi = *(uint32_t*)(v1 + 0x10);",
    ] {
        assert!(stays_text(&[line], &mut Types::default()), "{line}");
    }
}

#[test]
fn text_is_a_number_in_any_other_place() {
    for line in [
        // An argument that is a choice.
        "    sub_300(rsi == 0 ? 0 : v1, 2);",
        "    v2 = rsi == 0 ? v1 : 0;",
        // Two places in one statement.
        "    *(uint64_t*)(rdi + 0x10) = *(uint64_t*)(rdi + 0x18) = v1;",
        "    v2 = *(uint64_t*)(rdi + 0x18) = v1;",
        // Places nothing states a type of.
        "    *(uint64_t*)(g_3fb0) = v1;",
        "    *(uint64_t*)(rdi + 0x18) = v1;",
        "    g_4000 = v1;",
        "    home.home_18 = v1;",
        "    frame.slot_18 = v1;",
        "    *(uint64_t*)(rsp - 0x18) = v1;",
        "    local_18 = v1;",
        "    return v1;",
        "    (*rdx)(v1, 2);",
        "    (*(uint64_t(**)(...))(rdi + 8))(v1);",
        // Computed with, in part or as another number.
        "    sub_300((uint32_t)v1);",
        "    sub_300(v1 + 1);",
        "    sub_300((uint64_t)v1);",
        "    if (v1 == rsi) return 1;",
        "    if (v1 > 4) return 1;",
        "    if (rsi == v1 == 0) return 1;",
        "    v2 = rsi + v1;",
        "    v2 = *(uint8_t*)(rdi + v1);",
        "    v2 = ~v1;",
        // Written through.
        "    *(uint8_t*)v1 = 0;",
        "    *(uint8_t*)(v1 + 2) |= 4;",
        "    sub_300(&v1);",
    ] {
        assert!(!stays_text(&[line], &mut Types::default()), "{line}");
    }
}

/// What is stated to take a number does, called by its name or through a
/// pointer; so does a member, a global and the result.
#[test]
fn text_stays_a_number_where_a_type_says_so() {
    let long = || Ty::Base {
        name: "unsigned long".into(),
        size: 8,
        encoding: crate::types::model::Encoding::Unsigned,
    };
    let types = |ty: Ty| {
        let mut types = Types::default().sign(0x300, Some(ty.clone()), &[ty.clone(), int()]);
        types.globals.insert(0x4000, ty);
        types
    };
    for line in [
        "    sub_300(v1, 2);",
        "    sub_300(/*?*/ v1, 2);",
        "    g_4000 = v1;",
    ] {
        assert!(stays_text(&[line], &mut types(named("Text"))), "{line}");
        assert!(!stays_text(&[line], &mut types(long())), "{line}");
        assert!(!stays_text(&[line], &mut types(named("Dog"))), "{line}");
    }
    let result = |ty: Ty| {
        let mut types = Types::default().sign(0x1000, Some(ty), &[long(), long(), long()]);
        stays_text(&["    return v1;"], &mut types)
    };
    assert!(result(named("Text")));
    assert!(!result(long()));
}

/// All of the variables a text goes through are text, or none.
#[test]
fn text_and_its_copies_go_together() {
    let copy = |then: &str| {
        let lines = [
            "    uint64_t v1, v2;",
            "    v1 = (uint64_t)\"low\";",
            "    if (rsi > 3) v1 = (uint64_t)\"high\";",
            "    sub_300(v1);",
            "    v2 = v1;",
            then,
            "    sub_300(v2);",
            "    return 0;",
        ];
        holds_text(&lines, &mut Types::default())
    };
    assert_eq!(copy("    if (rsi > 5) v2 = 0;"), ["v1", "v2"]);
    assert!(copy("    if (rsi > 5) v2 = rsi;").is_empty());
    assert!(copy("    sub_300(v2 + 1);").is_empty());
    // None that nothing reads.
    let unread = ["    uint64_t v1;", "    v1 = (uint64_t)\"low\";"];
    assert!(holds_text(&unread, &mut Types::default()).is_empty());
}
