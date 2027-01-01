use super::*;

fn names(line: &str) -> Vec<String> {
    callees(line).into_iter().map(|(name, _)| name).collect()
}

#[test]
fn callees_are_what_a_line_calls() {
    assert_eq!(names("    v1 = may(b);"), ["may"]);
    assert_eq!(
        names("    if (may(b) > 3 && !this->ready(1)) return;"),
        ["may", "ready"]
    );
    assert_eq!(
        names("    return outer(inner(a), \"f(x)\"); // g(x)"),
        ["outer", "inner"]
    );
    // Computed ones have no name.
    assert_eq!(names("    (*v1)(a);"), [COMPUTED]);
    assert_eq!(
        names("    (*(uint64_t(**)(void *))(v1 + 8))(a);")
            .last()
            .unwrap(),
        COMPUTED
    );
    assert_eq!(names("    this->vftable[3](a);"), [COMPUTED]);
    assert_eq!(names("    ns::make<int, b *>(a);"), ["ns::make<int, b *>"]);
    assert_eq!(names("    Dog::slot_1/*~*/(a) + (b);"), ["Dog::slot_1"]);
    // Operators and conversions have one of several words.
    assert_eq!(names("    v1.operator==(b);"), ["operator=="]);
    assert_eq!(
        names("    v1 = ns::handle<T>::operator T *(p + 8);"),
        ["ns::handle<T>::operator T *"]
    );
    assert_eq!(names("    operator delete[](p);"), ["operator delete[]"]);
    assert_eq!(names("    v1 = operator new(0x28);"), ["operator new"]);
    assert_eq!(names("    my_operator(p) + typeid(a);"), ["my_operator"]);
    // A conversion and a bracket call nothing.
    assert!(names("    v1 = (uint32_t)(v2 + 5) * (v3 + 1);").is_empty());
    assert!(names("    v1 = (struct node<int> *)(v2 + 5);").is_empty());
    assert!(names("    while (a) x = sizeof(b);").is_empty());
    assert_eq!(names("    delete v1;"), ["delete"]);
}

#[test]
fn calls_that_differ_are_marked_and_come_back() {
    let calls = Calls::Named(BTreeMap::from([
        ("may".to_owned(), false),
        ("use".to_owned(), true),
    ]));
    let text = [
        "    v1 = may(b);",
        "    v1 = may(b);",
        "    use(b);",
        "    if (other()) use(may(may(1)));",
    ];
    let mut lines = text.map(str::to_owned);
    assert!(calls.mark(&mut lines, true));
    assert_ne!(lines[0], lines[1]);
    assert_eq!(lines[2], text[2]);
    // One the tables were not asked about.
    assert!(lines[3].contains("other(_apart"), "{}", lines[3]);
    lines.iter_mut().for_each(unmark);
    assert_eq!(lines, text);
    // `delete p;` has no place for a mark.
    assert!(!calls.mark(&mut ["    delete v1;".to_owned()], true));
}

#[test]
fn without_the_tables_no_calls_in_front_of_landing_pads_are_alike() {
    let marked = |calls: Calls, pads: bool| {
        let mut lines = ["    may(b);".to_owned()];
        assert!(calls.mark(&mut lines, pads));
        super::marked(&lines[0])
    };
    assert!(marked(Calls::Unread, true));
    assert!(marked(Calls::Unread, false));
    assert!(marked(Calls::ByTarget(None), true));
    assert!(!marked(Calls::ByTarget(None), false));
    assert!(!marked(Calls::Alike, true));
}

#[test]
fn near_calls_and_jumps_have_a_target() {
    assert_eq!(near_target(0x1000, "e8fb0f0000"), Some(0x2000));
    assert_eq!(near_target(0x1000, "e9fbffffff"), Some(0x1000));
    assert_eq!(near_target(0x1000, "eb0e"), Some(0x1010));
    assert_eq!(near_target(0x1000, "ff1500000000"), None);
    assert_eq!(near_target(0x1000, "ffd0"), None);
    assert_eq!(
        stated_target(0x1000, "ff1500100000"),
        Some(Target::Slot(0x2006))
    );
    assert_eq!(
        stated_target(0x1000, "e8fb0f0000"),
        Some(Target::At(0x2000))
    );
    assert_eq!(stated_target(0x1000, "ff5008"), None);
}

/// What a line calls through memory is no function, though a view has a name
/// for the pointer.
#[test]
fn functions_are_what_the_stored_lines_call_directly() {
    let line = |text: &str, calls: &[(&str, TokenKind)]| {
        let tokens = (calls.iter())
            .map(|(name, kind)| {
                let at = text.find(name).unwrap();
                Token {
                    start: at as u32,
                    len: name.len() as u16,
                    kind: *kind,
                    origin: Default::default(),
                    basis: crate::decompile::origin::Basis::Derived,
                    origin_truncated: false,
                    entity: Some(EntityRef::Address { address: 0x1000 }),
                    assumption: None,
                }
            })
            .collect();
        SourceLine {
            text: text.to_owned(),
            source: None,
            call_sites: Vec::new(),
            stack_accesses: Vec::new(),
            tokens,
            frame_store: None,
        }
    };
    let (function, import) = (TokenKind::Function, TokenKind::Import);
    // A stored line, what it calls directly, and the line as shown.
    type Row<'a> = (&'a str, &'a [(&'a str, TokenKind)], &'a str);
    let of = |rows: &[Row]| -> Vec<String> {
        let stored: Vec<_> = rows.iter().map(|row| line(row.0, row.1)).collect();
        functions(&stored, &|at| Some(rows[at].2.to_owned()))
            .into_iter()
            .collect()
    };
    let install = ("v1 = sub_1000(rcx);", "v1 = install(h);");
    let direct: &[(&str, TokenKind)] = &[("sub_1000", function)];
    assert_eq!(of(&[(install.0, direct, install.1)]), ["install"]);
    assert_eq!(
        of(&[("return read(v1);", &[("read", import)], "return read(v1);")]),
        ["read"]
    );
    // `on_open` is a pointer: the stored line loads it.
    let through = "return (*(uint64_t*)0x5000)(v1);";
    let rows = [
        (install.0, direct, install.1),
        (through, &[], "return on_open(v1);"),
    ];
    assert_eq!(of(&rows), ["install"]);
    // A name nothing says to be a function's.
    assert!(of(&[("return on_open(v1);", &[], "return on_open(v1);")]).is_empty());
    // One line with both: nothing tells which is which.
    let both = (
        "return (*(uint64_t*)0x5000)(sub_1000(rcx));",
        direct,
        "return on_open(install(h));",
    );
    assert!(of(&[both]).is_empty());
    // Through an object, and with a conversion the view adds.
    let virtual_call = (
        "sub_1000((**(uint64_t*)(*rcx + 8))(rcx));",
        direct,
        "install(p->__vftable->get(p), __double_bits(v2));",
    );
    assert_eq!(of(&[virtual_call]), ["install"]);
    let bits = (
        "v1 = _mm_cvtsi32_si128(sub_1000(rcx));",
        direct,
        "v1 = install(h);",
    );
    assert_eq!(of(&[bits]), ["install"]);
    let bits = (
        "v1 = _mm_cvtsi32_si128((**(uint64_t*)0x5000)(rcx));",
        &[][..],
        "v1 = on_open(h);",
    );
    assert!(of(&[bits]).is_empty());
    // The call of the function is no longer there by a name.
    let gone = (both.0, direct, "return on_open(new T);");
    assert!(of(&[gone]).is_empty());
    // Of two objects with one name the pointer counts.
    let rows = [(install.0, direct, "v1 = on_open(h);"), rows[1]];
    assert!(of(&rows).is_empty());
}
