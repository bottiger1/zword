use super::super::tests::{entry, flagged_texts, set, set_with, shown_lines};
use super::*;

/// Callees by address: how many parameters their code reads, and whether
/// all of it was read. Every text is one of the readable view, or none is.
struct Code(&'static [(u64, usize, bool)], bool);

impl flow::World for Code {
    fn text(&self, _entry: u64) -> Option<flow::Text> {
        None
    }

    fn callers(&self, _entry: u64) -> Option<Vec<(u64, u64)>> {
        None
    }

    fn readable(&self) -> bool {
        self.1
    }

    fn parameters_read(
        &self,
        entry: u64,
        _abi: &str,
        _extra: std::ops::Range<usize>,
        _all: bool,
    ) -> Option<flow::ParametersRead> {
        self.0
            .iter()
            .find(|(at, ..)| *at == entry)
            .map(|&(_, count, whole)| flow::ParametersRead {
                count,
                registers: (1 << count.min(31)) - 1,
                whole,
            })
    }
}

fn shown(abi: Abi, prototypes: &[(&str, &str)], code: &Code, texts: &[&str]) -> Vec<String> {
    flagged_texts(abi, prototypes, &[], 0x5000, &[], texts, Some(code))
}

/// The line `call` of a function of one parameter, shown.
fn call(abi: Abi, prototype: &str, call: &str) -> String {
    let code = Code(&[(0x6000, 0, true)], false);
    let header = if abi.name == "win64" {
        "void sub_5000(uint64_t rcx) {"
    } else {
        "void sub_5000(uint64_t rdi) {"
    };
    shown(
        abi,
        &[("0x6000", prototype)],
        &code,
        &[
            header,
            "    uint64_t v4 = 7;",
            "    uint8_t v5 = 2;",
            call,
            "}",
        ],
    )[3]
    .trim()
    .to_owned()
}

/// A `bool` parameter reads the low byte of its register: 1 is `true`, the
/// bits a caller leaves above it are none of it. A byte that is neither 0
/// nor 1 keeps its value.
#[test]
fn a_bool_parameter_takes_the_byte_alone() {
    for abi in [Abi::WIN64, Abi::SYSV_X86_64] {
        for (given, wanted) in [
            ("1", "true"),
            ("0", "false"),
            ("/*low 8*/ 1", "true"),
            ("(v4 & 0xffffffffffffff00) | 1", "true"),
            ("(v4 & 0xffffffffffffff00) | 0", "false"),
            ("(v4 & 0xffffffffffffff00) | v5", "v5"),
            ("(v4 & 0xffffffffffffff00) | (uint8_t)v4", "(uint8_t)v4"),
            ("v5", "v5"),
            ("v4", "(uint8_t)v4"),
            ("v4 + 1", "(uint8_t)(v4 + 1)"),
            ("2", "(uint8_t)(2)"),
            // The bits above come of a call, which is made.
            (
                "(sub_7000() & 0xffffffffffffff00) | 1",
                "(uint8_t)((sub_7000() & 0xffffffffffffff00) | 1)",
            ),
            // Not one byte: the sum is.
            (
                "(v4 & 0xffffffffffffff00) | v4 + 1",
                "(uint8_t)((v4 & 0xffffffffffffff00) | v4 + 1)",
            ),
        ] {
            assert_eq!(
                call(abi, "void set(bool on)", &format!("    sub_6000({given});")),
                format!("set({wanted});"),
                "{given}"
            );
        }
    }
}

/// The fifth argument of Microsoft x64 is a stack slot: the text has the
/// bits of a `float` there, which C would convert as an integer.
#[test]
fn a_stack_slot_of_a_float_is_the_number() {
    let line = |given: &str| {
        call(
            Abi::WIN64,
            "void line(int a, int b, int c, int d, float t, double u)",
            &format!("    sub_6000(1, 2, 3, 4, {given});"),
        )
    };
    assert_eq!(
        line("/*low 32*/ 0x3f800000, 0x4000000000000000"),
        "line(1, 2, 3, 4, 1.0f, 2.0);"
    );
    assert_eq!(line("/*low 32*/ 0, 0"), "line(1, 2, 3, 4, 0.0f, 0.0);");
    assert_eq!(
        line("/*low 32*/ __float_bits(v7), __double_bits(v8)"),
        "line(1, 2, 3, 4, v7, v8);"
    );
    assert_eq!(
        line("/*low 32*/ v5, v4"),
        "line(1, 2, 3, 4, __float_from_bits(v5), __double_from_bits(v4));"
    );
    // A NaN and a subnormal have no literal.
    assert_eq!(
        line("/*low 32*/ 0x7fc00000, 1"),
        "line(1, 2, 3, 4, __float_from_bits(0x7fc00000), __double_from_bits(1));"
    );
    // The upper half of the slot is not the float's.
    assert_eq!(
        line("v4, v4"),
        "line(1, 2, 3, 4, __float_from_bits((uint32_t)(v4)), __double_from_bits(v4));"
    );
    // The text may have the integer register where the callee takes XMM1:
    // the slot is the fifth argument all the same.
    assert_eq!(
        call(
            Abi::WIN64,
            "float mix(int *p, float a, float b, float c, float d)",
            "    sub_6000(rcx, /*?*/ rdx, /*?*/ r8, /*?*/ v4, /*low 32*/ v5);",
        ),
        "mix(rcx, /*?*/ rdx, /*?*/ r8, /*?*/ v4, __float_from_bits(v5));"
    );
}

/// A structure passed by value takes one place, as its bytes or its address,
/// and so does the pointer to a result in memory.
#[test]
fn a_stack_slot_of_a_float_beside_a_structure_is_the_number() {
    assert_eq!(
        call(
            Abi::WIN64,
            "double mix(int *p, long long a, long long b, struct F1 c, double d, signed char e, struct I3 f)",
            "    sub_6000(v4, v4, v4, v4, v4, /*low 8*/ 2, v4);",
        ),
        "mix(v4, v4, v4, v4, __double_from_bits(v4), /*low 8*/ 2, v4);"
    );
}

/// The place of an argument says that a prototype's `float` is passed in an
/// XMM register; a value the text has as bits, or of the other width, keeps
/// its note.
#[test]
fn an_argument_in_its_float_s_place_needs_no_note() {
    let win = |given: &str| {
        call(
            Abi::WIN64,
            "void scale(int a, float f, double d)",
            &format!("    sub_6000(1, {given});"),
        )
    };
    assert_eq!(
        win("/*float*/ 1.5f, /*double*/ 2.5"),
        "scale(1, 1.5f, 2.5);"
    );
    assert_eq!(
        win("/*double*/ 1.5, /*double*/ 2.5"),
        "scale(1, /*double*/ 1.5, /*double*/ 2.5);"
    );
    // System V lists it after the integers, wherever the prototype has it.
    let sysv = |prototype: &str| {
        call(
            Abi::SYSV_X86_64,
            prototype,
            "    sub_6000(1, 2, /*float*/ 1.5f);",
        )
    };
    assert_eq!(sysv("void f(int a, int b, float c)"), "f(1, 2, 1.5f);");
    assert_eq!(
        sysv("void f(int a, float c, int b)"),
        "f(1, 2, /*float*/ 1.5f);"
    );
}

/// The number stays one where the address it is loaded from, or a value it is
/// computed from, reads as the prototype of the function shown has it.
#[test]
fn a_number_computed_from_a_typed_parameter_needs_no_note() {
    let shown = shown(
        Abi::WIN64,
        &[
            ("0x5000", "void top(int *p, long long i)"),
            ("0x6000", "void scale(int a, float f)"),
        ],
        &Code(&[(0x6000, 2, true)], false),
        &[
            "void sub_5000(uint64_t rcx, uint64_t rdx) {",
            "    sub_6000(1, /*float*/ *(float*)(rcx + rdx * 4 + 0x10));",
            "    sub_6000(1, /*float*/ (float)(int32_t)rdx * 2.0f);",
            "    sub_6000(1, /*float*/ *(uint32_t*)(rcx + rdx * 4 + 0x10));",
            "}",
        ],
    );
    assert!(!shown[1].contains("/*float*/"), "{shown:?}");
    assert_eq!(shown[1], "    scale(1, *(float*)&p[(uint64_t)i + 4]);");
    assert_eq!(shown[2], "    scale(1, (float)(int32_t)i * 2.0f);");
    assert_eq!(
        shown[3],
        "    scale(1, __float_from_bits((uint32_t)p[(uint64_t)i + 4]));"
    );
}

/// Arguments past the prototype that code nobody read may take stay in the
/// default text; the readable view shows the prototype's list and names the
/// registers in a marked comment. A callee that reads them itself keeps
/// them in both.
#[test]
fn registers_past_the_prototype_go_only_with_proof() {
    let prototypes = &[
        ("0x6000", "uint64_t one(uint64_t a)"),
        ("0x6100", "uint64_t two(uint64_t a)"),
    ];
    let texts = [
        "uint64_t sub_5000(uint64_t rcx, uint64_t rdx) {",
        "    sub_6000(rcx, rdx, 5);",
        "    return sub_6100(rcx, rdx);",
        "}",
    ];
    for readable in [false, true] {
        let code = Code(&[(0x6000, 1, false), (0x6100, 2, true)], readable);
        let shown = shown(Abi::WIN64, prototypes, &code, &texts);
        assert_eq!(shown[1], "    one(rcx, rdx, 5);");
        assert_eq!(shown[2], "    return two(rcx, rdx);");
    }
    // So does the `?` behind one that is not shown.
    let open = [
        "uint64_t sub_5000(uint64_t rcx, uint64_t rdx) {",
        "    sub_6000(rcx, rdx, 5, 6, ? /* stack argument not shown */);",
        "}",
    ];
    let code = Code(&[(0x6000, 1, true)], true);
    let open = shown(Abi::WIN64, prototypes, &code, &open);
    assert_eq!(open[1], "    one(rcx);");
    // Code that was not read at all may read them itself.
    let shown = shown(Abi::WIN64, prototypes, &Code(&[], true), &texts);
    assert_eq!(shown[1], "    one(rcx, rdx, 5);");
}

/// A register the prototype does not have, which only a call's guessed
/// arguments and a value nothing else reads name, is no parameter.
#[test]
fn a_register_read_for_nothing_is_no_parameter() {
    let prototypes = &[
        ("0x5000", "void top(uint64_t a)"),
        ("0x6000", "uint64_t one(uint64_t a)"),
    ];
    let code = Code(&[(0x6000, 1, true)], true);
    let texts = |last: &'static str| {
        [
            "uint64_t sub_5000(uint64_t rcx, uint64_t rdx) {",
            "    uint64_t v1 = rdx;",
            "    sub_6000(rcx, v1);",
            last,
            "}",
        ]
    };
    let dropped = shown(Abi::WIN64, prototypes, &code, &texts("    return;"));
    assert!(
        dropped[0].starts_with("void top(uint64_t a) {"),
        "{dropped:?}"
    );
    assert_eq!(dropped[2], "    one(a);");
    // Where the callee's code may go on to read RDX, it is one.
    let code = Code(&[(0x6000, 1, false)], true);
    let kept = shown(Abi::WIN64, prototypes, &code, &texts("    return;"));
    assert!(kept[0].contains("rdx"), "{kept:?}");
    assert_eq!(kept[2], "    one(a, v1);");
    let read = shown(Abi::WIN64, prototypes, &code, &texts("    g_10 = v1;"));
    assert!(read[0].contains("rdx"), "{read:?}");
}

/// The result of a function that returns nothing: the call stands alone
/// where nothing reads the variable before its next value. Where something
/// does, RAX has what the code left there, and the text keeps saying so.
#[test]
fn a_call_that_returns_nothing_gives_no_value() {
    let prototypes = &[("0x6000", "void put(uint64_t a)")];
    let code = Code(&[(0x6000, 1, true)], false);
    let run = |body: &[&str]| {
        let mut texts = vec!["uint64_t sub_5000(uint64_t rcx) {"];
        texts.extend(body);
        texts.push("}");
        shown(Abi::WIN64, prototypes, &code, &texts)
    };
    let joined = [
        "    uint64_t v1 = 5;",
        "    if (rcx != 0) {",
        "        v1 = sub_6000(rcx);",
        "    }",
        "    v1 = rcx + 1;",
        "    return v1;",
    ];
    assert_eq!(run(&joined)[3], "        put(rcx);");
    // Read before it gets another value.
    let mut read = joined;
    read[4] = "    v1 = v1 + 1;";
    assert_eq!(run(&read)[3], "        v1 = put(rcx);");
    // Another value on one way only.
    let mut one = joined;
    one[4] = "    if (rcx == 9) v1 = rcx + 1;";
    assert_eq!(run(&one)[3], "        v1 = put(rcx);");
    // The way round a loop reads it.
    let looped = [
        "    uint64_t v1 = 5;",
        "    while (rcx != 0) {",
        "        rcx = rcx - v1;",
        "        v1 = sub_6000(rcx);",
        "    }",
        "    v1 = 3;",
        "    return v1;",
    ];
    assert_eq!(run(&looped)[4], "        v1 = put(rcx);");
    // A way out of the loop passes the next value by.
    let left = [
        "    uint64_t v1 = 5;",
        "    while (rcx != 0) {",
        "        if (rcx == 4) {",
        "            v1 = sub_6000(rcx);",
        "            break;",
        "        }",
        "        v1 = 3;",
        "        rcx = v1;",
        "    }",
        "    return v1;",
    ];
    assert_eq!(run(&left)[4], "            v1 = put(rcx);");
    // Declared with it and named nowhere else.
    assert_eq!(
        run(&["    uint64_t v2 = sub_6000(rcx);", "    return 1;"])[1],
        "    put(rcx);"
    );
}

/// The last line of a function with the prototype `prototype`, from a PDB
/// or not, with the declarations `own` before it.
fn last(prototype: &str, pdb: bool, own: &[&str], line: &str) -> String {
    let mut texts = vec!["/*?*/ uint64_t sub_5000(uint64_t rcx, uint64_t rdx) {"];
    texts.extend(own);
    texts.extend([line, "}"]);
    let flags: &[(&str, &str)] = if pdb {
        &[("0x5000", "pdb_record_without_flag")]
    } else {
        &[]
    };
    let prototypes = [("0x5000", prototype), ("0x6000", "void nothing(int a)")];
    let shown = flagged_texts(Abi::WIN64, &prototypes, flags, 0x5000, &[], &texts, None);
    shown[texts.len() - 2].trim().to_owned()
}

/// `mov al, 1`, `setg al` write the byte a `bool` function returns; what
/// stands above it in RAX is no part of the result.
#[test]
fn a_bool_function_returns_the_byte() {
    let own = [
        "    uint64_t v1 = rcx + rdx;",
        "    bool v2;",
        "    uint8_t v3 = (uint8_t)rcx;",
    ];
    for (given, wanted) in [
        ("(v1 & 0xffffffffffffff00) | (v1 > 2)", "(v1 > 2)"),
        (
            "(v1 & 0xffffffffffffff00) | (v1 > 2 && v1 != 9)",
            "(v1 > 2 && v1 != 9)",
        ),
        ("(v1 & 0xffffffffffffff00) | v2", "v2"),
        ("(v1 & 0xffffffffffffff00) | (uint8_t)v1", "(uint8_t)v1"),
        ("v3", "v3"),
        ("v2", "v2"),
        ("v1", "(uint8_t)v1"),
        ("v1 + 1", "(uint8_t)(v1 + 1)"),
        // `==` binds closer than `&`: the value is not 0 or 1 by its form.
        (
            "(v1 & 0xffffffffffffff00) | (v1 == 2 & v1)",
            "(uint8_t)((v1 & 0xffffffffffffff00) | (v1 == 2 & v1))",
        ),
        (
            "(v1 & 0xffffffffffffff00) | (v1 > 2 ? 4 : v1)",
            "(uint8_t)((v1 & 0xffffffffffffff00) | (v1 > 2 ? 4 : v1))",
        ),
        // The call above the byte is made.
        (
            "(sub_7000() & 0xffffffffffffff00) | (v1 > 2)",
            "(uint8_t)((sub_7000() & 0xffffffffffffff00) | (v1 > 2))",
        ),
    ] {
        assert_eq!(
            last(
                "bool f(long long a, long long b)",
                false,
                &own,
                &format!("    return {given};")
            ),
            format!("return {wanted};"),
            "{given}"
        );
    }
}

/// The mark on a return says that the function may return nothing. A PDB's
/// prototype says that it does; a prototype someone declared does not make
/// the code return anything.
#[test]
fn a_pdb_prototype_settles_what_returns() {
    let own = ["    uint64_t v1 = rcx + rdx;"];
    for (prototype, pdb, given, wanted) in [
        (
            "bool f(long long a, long long b)",
            true,
            "0",
            "return false;",
        ),
        ("int f(long long a, long long b)", true, "v1", "return v1;"),
        (
            "char *f(long long a, long long b)",
            true,
            "v1",
            "return v1;",
        ),
        (
            "bool f(long long a, long long b)",
            false,
            "0",
            "return /*?*/ false;",
        ),
        // What a function that returns nothing left in RAX.
        (
            "int f(long long a, long long b)",
            true,
            "sub_6000(1)",
            "return /*?*/ nothing(1);",
        ),
    ] {
        assert_eq!(
            last(prototype, pdb, &own, &format!("    return /*?*/ {given};")),
            wanted,
            "{prototype} {given}"
        );
    }
}

/// C gives a `bool` and a `uint8_t` as an `int` of the same value: the
/// conversion to `uint8_t` says nothing. Any other type keeps it.
#[test]
fn a_byte_needs_no_conversion_to_a_byte() {
    let own = [
        "    bool v1, v2;",
        "    uint8_t v3 = 1;",
        "    int8_t v4 = 1;",
        "    uint32_t v5 = 1;",
        "    if (v5 == 1) { uint8_t v5 = 2; }",
        "    uint64_t v6;",
    ];
    for (given, wanted) in [
        (
            "v6 = (uint8_t)v1 + (uint64_t)(uint8_t)v3;",
            "v6 = v1 + (uint64_t)v3;",
        ),
        ("if ((uint8_t)v2 == 0) v6 = 1;", "if (v2 == 0) v6 = 1;"),
        ("v6 = (uint8_t)on;", "v6 = on;"),
        ("v6 = (uint8_t)v4;", "v6 = (uint8_t)v4;"),
        ("v6 = (uint8_t)v5;", "v6 = (uint8_t)v5;"),
        ("v6 = (uint8_t)(v1 + v3);", "v6 = (uint8_t)(v1 + v3);"),
        ("v6 = (uint8_t)v6;", "v6 = (uint8_t)v6;"),
    ] {
        assert_eq!(
            last(
                "void f(bool on, long long b)",
                false,
                &own,
                &format!("    {}", given.replace("on;", "rcx;"))
            ),
            wanted,
            "{given}"
        );
    }
}

/// A run of bases goes where the class and its bases have one member of the
/// name. `tag` is in both bases, `id` in the class and a base: C++ would
/// read another member, or none.
#[test]
fn a_member_of_a_base_has_its_own_name() {
    let mut set = set_with(
        "struct left { int id; int tag; int far; }; struct right { int tag; int near; }; \
         struct both { struct left __base_0; struct right __base_1; int id; };",
        "int f(struct both *p)",
    );
    let known = |set: &mut AnnotationSet, class: &str, names: &[&str]| {
        let mut entry = set.get(store::STRUCT, class).unwrap().clone();
        entry.value["other_names"] = serde_json::json!(names);
        set.insert_for_tests(store::STRUCT, class, entry);
    };
    let far = [
        "uint64_t sub_1000(uint64_t rdi) {",
        "    return *(uint32_t*)(rdi + 8);",
        "}",
    ];
    // Until all three are known to have no other `far`, one of them may.
    known(&mut set, "left", &[]);
    known(&mut set, "right", &[]);
    assert!(shown_lines(&set, &far)[1].contains("p->__base_0.far"));
    for class in ["left", "both"] {
        known(&mut set, "both", &[]);
        known(&mut set, class, &["far"]);
        assert!(shown_lines(&set, &far)[1].contains("p->__base_0.far"));
        known(&mut set, class, &["other"]);
    }
    for (offset, wanted) in [
        ("", "p->__base_0.id"),
        (" + 4", "p->__base_0.tag"),
        (" + 8", "p->far"),
        (" + 0xc", "p->__base_1.tag"),
        (" + 0x10", "p->near"),
        (" + 0x14", "p->id"),
    ] {
        let place = if offset.is_empty() {
            "*(uint32_t*)rdi".to_owned()
        } else {
            format!("*(uint32_t*)(rdi{offset})")
        };
        let shown = shown_lines(
            &set,
            &[
                "uint64_t sub_1000(uint64_t rdi) {",
                &format!("    return {place};"),
                "}",
            ],
        );
        assert!(shown[1].contains(wanted), "{offset}: {}", shown[1]);
    }
}

/// The member a call is given is the one of the parameter's type, and a base
/// is not named.
#[test]
fn the_member_of_the_type_a_callee_takes() {
    let definitions = "struct mem { int *data; int room; }; struct list { struct mem mem; int n; }; \
         struct own { struct list __base_0; int more; }; struct held { int x; struct list items; struct own own; };";
    let shown = |parameter: &str, offset: &str| {
        let mut set = set_with(definitions, "void f(struct held *p)");
        let abi = Abi::SYSV_X86_64;
        let prototype = format!("void take({parameter})");
        let (name, signature) =
            c::parse_prototype(&prototype, &abi, &store::SetResolver::new(&set)).unwrap();
        let value = store::signature_to_json(Some(&name), &signature, store::DECLARED);
        set.insert_for_tests(store::SIGNATURE, "0x6000", entry(value));
        shown_lines(
            &set,
            &[
                "void sub_1000(uint64_t rdi) {",
                &format!("    sub_6000(rdi + {offset});"),
                "}",
            ],
        )[1]
        .clone()
    };
    for (parameter, offset, wanted) in [
        ("struct list *l", "8", "(&p->items);"),
        ("struct mem *m", "8", "(&p->items.mem);"),
        ("int *x", "8", "(&p->items);"),
        ("struct own *o", "0x20", "(&p->own);"),
        ("struct list *l", "0x20", "(&p->own);"),
        // The way there passes the base: the text stays.
        ("struct mem *m", "0x20", "(&p->own);"),
    ] {
        let text = shown(parameter, offset);
        assert!(text.contains(wanted), "{parameter} at {offset}: {text}");
    }
}

/// One callee whose code is not read whole, seen to read its first
/// argument, and which positions (a bit each) hold what other work left at
/// every call.
struct Left(u32, bool);

impl flow::World for Left {
    fn text(&self, _entry: u64) -> Option<flow::Text> {
        None
    }

    fn callers(&self, _entry: u64) -> Option<Vec<(u64, u64)>> {
        None
    }

    fn readable(&self) -> bool {
        self.1
    }

    fn parameters_read(
        &self,
        _entry: u64,
        _abi: &str,
        _extra: std::ops::Range<usize>,
        _all: bool,
    ) -> Option<flow::ParametersRead> {
        Some(flow::ParametersRead {
            // The first, unless that is left over too.
            count: usize::from(self.0 & 1 == 0),
            registers: u32::from(self.0 & 1 == 0),
            whole: false,
        })
    }

    fn left_over(
        &self,
        _entry: u64,
        _sites: &[u64],
        _callee: flow::Called,
        mut positions: std::ops::Range<usize>,
        floats: u8,
    ) -> bool {
        // Of XMM registers it knows RDX's position alone.
        floats & !0b10 == 0 && positions.all(|position| self.0 >> position & 1 != 0)
    }
}

/// `?` after a call's list stands for any register after it: the readable
/// view takes it for left over only where all of them are.
#[test]
fn what_a_callee_may_take_past_a_pdb_prototype_is_a_guess() {
    let line = |code: &Left, flags: &[(&str, &str)], call: &str| {
        flagged_texts(
            Abi::WIN64,
            &[("0x6000", "void step(long long i);")],
            flags,
            0x5000,
            &[],
            &[
                "void sub_5000(uint64_t rcx) {",
                "    uint64_t v4 = 7;",
                call,
                "}",
            ],
            Some(code),
        )[2]
        .trim()
        .to_owned()
    };
    let pdb = [("0x6000", "one_prototype")];
    let all = Left(0b1110, true);
    for (call, wanted) in [
        (
            "    sub_6000(v4, ?);",
            "step(v4 /*~ also rdx, r8, r9 of step */);",
        ),
        (
            "    sub_6000(v4, /*?*/ v4, ?);",
            "step(v4 /*~ also rdx, r8, r9 of step */);",
        ),
        (
            "    sub_6000(v4, rcx);",
            "step(v4 /*~ also rdx of step */);",
        ),
        // Registers that may pass more.
        (
            "    sub_6000(v4 /* rdx, r8=v4? */);",
            "step(v4 /*~ also rdx, r8 of step */);",
        ),
        // A load is work the source may name.
        (
            "    sub_6000(v4, *(uint64_t*)rcx, ?);",
            "step(v4, *(uint64_t*)rcx, ?);",
        ),
    ] {
        assert_eq!(line(&all, &pdb, call), wanted);
        // The default text, and a prototype not known to be the only one.
        let kept = call.trim().replace("sub_6000", "step");
        assert_eq!(line(&Left(0b1110, false), &pdb, call), kept);
        assert_eq!(line(&all, &[], call), kept);
    }
    // R9 is set for the call.
    let set = Left(0b0110, true);
    assert_eq!(line(&set, &pdb, "    sub_6000(v4, ?);"), "step(v4, ?);");
    assert_eq!(
        line(&set, &pdb, "    sub_6000(v4, rcx);"),
        "step(v4 /*~ also rdx of step */);"
    );
    // The address of a member takes no load; a note may name an XMM register.
    assert_eq!(
        line(&all, &pdb, "    sub_6000(v4, &rcx->field_50, v4, ?);"),
        "step(v4 /*~ also rdx, r8, r9 of step */);"
    );
    assert_eq!(
        line(&all, &pdb, "    sub_6000(v4, &rcx->field_8->field_50, ?);"),
        "step(v4, &rcx->field_8->field_50, ?);"
    );
    assert_eq!(
        line(&all, &pdb, "    sub_6000(v4, ? /* xmm1=v4? */);"),
        "step(v4 /*~ also xmm1, r8, r9 of step */);"
    );
    // The same marked as doubtful.
    assert_eq!(
        line(&all, &pdb, "    sub_6000(v4, /*?*/ &rcx->field_50, v4, ?);"),
        "step(v4 /*~ also rdx, r8, r9 of step */);"
    );
    // What XMM2 holds is not known to be left over.
    assert_eq!(
        line(&all, &pdb, "    sub_6000(v4, ? /* xmm2=v4? */);"),
        "step(v4, ? /* xmm2=v4? */);"
    );
    // `push rbp; sub rsp, 0x20` leaves the caller's RBP where a fifth
    // argument would be; a value of the function's own may be one.
    assert_eq!(
        line(&all, &pdb, "    sub_6000(v4, /*?*/ rcx, v4, v4, rbp);"),
        "step(v4 /*~ also rdx, r8, r9, stack rbp of step */);"
    );
    assert_eq!(
        line(&all, &pdb, "    sub_6000(v4, /*?*/ rcx, v4, v4, v4);"),
        "step(v4, /*?*/ rcx, v4, v4, v4);"
    );
    // One only its place speaks for is none.
    assert_eq!(
        line(&all, &pdb, "    sub_6000(v4, /*?*/ rcx, v4, v4, /*?*/ v4);"),
        "step(v4 /*~ also rdx, r8, r9, stack of step */);"
    );
    // A number of the caller's own in XMM1, and one in XMM2.
    assert_eq!(
        line(&all, &pdb, "    sub_6000(v4, /*?*/ /*float*/ v5);"),
        "step(v4 /*~ also xmm1 of step */);"
    );
    assert_eq!(
        line(&all, &pdb, "    sub_6000(v4, rcx, /*?*/ /*float*/ v5);"),
        "step(v4, rcx, /*?*/ /*float*/ v5);"
    );
}

#[test]
fn a_prototype_without_parameters_takes_none() {
    let line = |code: &Left, prototype: &str, call: &str| {
        flagged_texts(
            Abi::WIN64,
            &[("0x6000", prototype)],
            &[("0x6000", "one_prototype")],
            0x5000,
            &[],
            &["void sub_5000(uint64_t rcx) {", call, "}"],
            Some(code),
        )[1]
        .trim()
        .to_owned()
    };
    let all = Left(0b1111, true);
    let call = "    sub_6000(?);";
    assert_eq!(
        line(&all, "int draw(void);", call),
        "draw(/*~ also rcx, rdx, r8, r9 of draw */);"
    );
    // RCX is set for the call; the default text; `...` takes any.
    assert_eq!(
        line(&Left(0b1110, true), "int draw(void);", call),
        "draw(?);"
    );
    assert_eq!(
        line(&Left(0b1111, false), "int draw(void);", call),
        "draw(?);"
    );
    assert_eq!(
        line(&all, "int draw(const char *form, ...);", call),
        "draw(?) /* the prototype has 1 parameters; the call shows 0 */;"
    );
}

/// `count` (a `uint32_t` at `rsp - 0x20`): where the text also reaches its
/// bytes through an address with an index in it, the name alone would not
/// say that the two are one object.
#[test]
fn a_slot_an_index_reaches_keeps_its_address() {
    let store =
        |other: &str| shown_lines(&set(), &["    *(uint32_t*)(rsp - 0x20) = 1;", other]).remove(0);
    let plain = "    *(uint32_t*)(rsp - 0x20) = 1;";
    // The constants of the sum are `rsp - 0x20`, wherever they stand.
    for other in [
        "    v1 = *(uint32_t*)(rsp - 0x58 + (uint64_t)(v2 & 3) * 4 + 0x38);",
        "    v1 = *(uint32_t*)(rsp - 0x20 + v2 * 4);",
        "    *(uint32_t*)(rsp - 8 + v1 * 4 - 0x18) = 5;",
    ] {
        assert_eq!(store(other), plain, "{other}");
    }
    assert_eq!(store("    v1 = v2 * 4 + 0x38;"), "    count = 1;");
}

/// The linker map has several names for `_stricmp`; its documented
/// declaration has the PDB's two parameters. The PDB says `void f(void)` of
/// a routine in assembly: C's own declaration has its parameters.
#[test]
fn a_function_of_the_c_runtime_has_its_documented_parameters() {
    let flagged = |flag: &str, prototype: &str, call: &str, left: u32| {
        flagged_texts(
            Abi::WIN64,
            &[("0x6000", prototype)],
            &[("0x6000", flag)],
            0x5000,
            &[],
            &["void sub_5000(uint64_t rcx) {", call, "}"],
            Some(&Left(left, true)),
        )[1]
        .trim()
        .to_owned()
    };
    let line = |prototype: &str, call: &str, left| flagged("debug_info", prototype, call, left);
    let two = "    sub_6000(rcx, rcx, ?);";
    let compare = "int _stricmp(const char *a, const char *b);";
    assert_eq!(
        line(compare, two, 0b1100),
        "_stricmp(rcx, rcx /*~ also r8, r9 of _stricmp */);"
    );
    // R8 is set for the call.
    assert_eq!(line(compare, two, 0b1000), "_stricmp(rcx, rcx, ?);");
    // Another function of two parameters, and one of the runtime's names
    // with other parameters.
    assert_eq!(
        line("int same(const char *a, const char *b);", two, 0b1100),
        "same(rcx, rcx, ?);"
    );
    assert_eq!(
        line("int _stricmp(const char *a);", two, 0b1110),
        "_stricmp(rcx, rcx, ?);"
    );
    // Its module is an assembler's.
    let routine = |prototype: &str, call: &str| flagged("assembly", prototype, call, 0b1110);
    let one = "    sub_6000(rcx, ?);";
    assert_eq!(
        routine("void strlen(void);", one),
        "strlen(rcx /*~ also rdx, r8, r9 of strlen */);"
    );
    // The program's own function of that name.
    assert_eq!(line("void exp(void);", one, 0b1110), "exp(rcx, ?);");
    assert_eq!(
        flagged(
            "one_prototype",
            "void exp(void);",
            "    sub_6000();",
            0b1110
        ),
        "exp();"
    );
    // Of a routine C does not know it says nothing, nor of one that hands on
    // what it is called with.
    assert_eq!(routine("void scan(void);", one), "scan(rcx, ?);");
    assert_eq!(
        flagged("assembly", "void guard(void);", "    sub_6000(?);", 0b1111),
        "guard(?);"
    );
}

/// What the text says of a `void` function's result: nothing, unless the
/// linker merged it with one that returns something.
#[test]
fn a_stated_void_leaves_no_return_type_open() {
    let shown = |prototype: &str, flag: &str, line: &str, header: &str, body: &[&str]| {
        let texts: Vec<&str> = [line, header]
            .iter()
            .chain(body)
            .chain(&["}"])
            .copied()
            .collect();
        flagged_texts(
            Abi::WIN64,
            &[("0x5000", prototype)],
            &[("0x5000", flag)],
            0x5000,
            &[],
            &texts,
            None,
        )
    };
    let unknown = "// return type: unknown (RAX, or void)";
    let header = "/*?*/ uint64_t sub_5000(uint64_t rcx) {";
    let body = &[
        "    if (rcx == 0) return /*?*/ (uint64_t)&g_7000;",
        "    if (rcx == 1) return /*?*/ g_7000;",
        "    return ((**(uint64_t*)rcx)(rcx) /* arguments inferred */); /* tail call */",
    ][..];
    let void = "void note(long long n);";
    let text = shown(void, "declared", unknown, header, body);
    assert_eq!(text[0], STATED_VOID);
    assert_eq!(text[2], "    if ((uint64_t)n == 0) return;");
    // A load the code makes stays.
    assert_eq!(text[3], "    if ((uint64_t)n == 1) return /*?*/ g_7000;");
    assert_eq!(
        text[4],
        "    (**(uint64_t*)(uint64_t)n)((uint64_t)n) /* arguments inferred */; /* tail call */"
    );
    // Merged with a function of another return type.
    let text = shown(void, "folded_return_differs", unknown, header, body);
    assert_eq!(text[0], unknown);
    assert_eq!(
        text[2],
        "    if ((uint64_t)n == 0) return /*?*/ (uint64_t)&g_7000;"
    );
    // A prototype whose source is not known.
    let text = shown(void, "debug_info", unknown, header, body);
    assert_eq!(text[0], unknown);
    // A prototype that returns something says nothing here.
    let text = shown(
        "long long note(long long n);",
        "declared",
        unknown,
        header,
        body,
    );
    assert_eq!(text[0], unknown);
    assert!(text[2].contains("&g_7000"), "{}", text[2]);
    let never = "// return type: unknown (never returns)";
    let text = shown(void, "declared", never, header, &["    sub_6000();"]);
    assert_eq!(text[0], "// never returns");
    // The body reads a register the prototype does not have: its return type
    // holds, but not that of a prototype without parameters, which a PDB
    // gives any routine in assembly.
    let two = "/*?*/ uint64_t sub_5000(uint64_t rcx, uint64_t rdx) {";
    let body = &["    *(uint64_t*)rcx = rdx;", "    return /*?*/ rdx;"][..];
    let text = shown(void, "declared", unknown, two, body);
    assert!(text[1].starts_with("void "), "{}", text[1]);
    assert!(text[1].contains("uint64_t rdx"), "{}", text[1]);
    assert_eq!(text[3], "    return;");
    let text = shown("void note(void);", "declared", unknown, two, body);
    assert_eq!(text[0], unknown);
    assert_eq!(text[3], "    return /*?*/ rdx;");
}

/// The operand of an operation the text names stays an address, which the
/// name of the slot would not stand for: `count` is not what it reads.
#[test]
fn a_slot_a_named_operation_reads_keeps_its_address() {
    let store = "    *(uint32_t*)(rsp - 0x20) = 1;";
    for read in [
        "    __x86_op(src=*(uint32_t*)(rsp - 8 - 0x18), &xmm0=v2);",
        "    __x86_op(src=*(uint32_t*)(rsp - 0x20), &xmm0=v2);",
        "    v1 = *(uint32_t*)(rsp - 8 - 0x18);",
    ] {
        let shown = shown_lines(&set(), &[store, read]);
        let named = shown.iter().filter(|line| line.contains("count")).count();
        assert!(named == 0 || named == 2, "{shown:?}");
    }
}

/// `body` of `void read(void *data, const char *text)`, which the stored
/// text gives a `float *`, where 0x6000 is `callee`.
fn read_body(callee: &str, body: &[&str]) -> Vec<String> {
    let mut texts = vec!["void sub_5000(float *rcx, uint64_t rdx) {"];
    texts.extend(body);
    texts.push("}");
    let code = Code(&[(0x6000, 1, true)], false);
    let shown = shown(
        Abi::WIN64,
        &[
            ("0x5000", "void read(void *data, const char *text)"),
            ("0x6000", callee),
        ],
        &code,
        &texts,
    );
    shown[1..=body.len()].to_vec()
}

/// A callee declared to return a `double` returns it in XMM0: the call has
/// the number the next line reads there, and what the text had it leave in
/// RAX is nothing.
#[test]
fn a_call_gives_the_number_its_prototype_returns() {
    const READ: &str = "    double v4 = _mm_cvtsd_f64((__m128d)__result_xmm0());";
    const NUMBER: &str = "double number(const char *text)";
    for call in ["    uint64_t v3 = sub_6000(rdx);", "    sub_6000(rdx);"] {
        assert_eq!(
            read_body(NUMBER, &[call, READ]),
            ["    double v4 = number(text);", ""],
        );
    }
    assert_eq!(
        read_body(
            "float number(const char *text)",
            &[
                "    sub_6000(rdx);",
                "    v5 = _mm_cvtss_f32((__m128)__result_xmm0());",
            ]
        ),
        ["    v5 = number(text);", ""],
    );
    for (callee, body) in [
        // The other width, and a result in RAX.
        (
            "float number(const char *text)",
            &["    sub_6000(rdx);", READ][..],
        ),
        (
            "long long number(const char *text)",
            &["    sub_6000(rdx);", READ],
        ),
        // Something reads RAX.
        (
            NUMBER,
            &[
                "    uint64_t v3 = sub_6000(rdx);",
                READ,
                "    sub_7000(v3);",
            ],
        ),
        // More of the register is read behind it.
        (
            NUMBER,
            &[
                "    sub_6000(rdx);",
                READ,
                "    __m128 v6 = (__m128)__result_xmm0();",
            ],
        ),
        // Two statements.
        (NUMBER, &["    v2 = 1; sub_6000(rdx);", READ]),
    ] {
        let shown = read_body(callee, body);
        assert_eq!(shown[1], READ, "{callee} {body:?}");
        assert!(!shown[0].contains("double"), "{shown:?}");
    }
}

/// The PDB writes `void cosf(void)` of the runtime's routine in assembly. The
/// value read from XMM0 is still that of its call.
#[test]
fn a_runtime_routine_in_assembly_gives_its_number() {
    for call in ["    uint64_t v3 = sub_6000(rdx);", "    sub_6000(rdx);"] {
        let shown = flagged_texts(
            Abi::WIN64,
            &[("0x6000", "void cosf(void)")],
            &[("0x6000", "assembly")],
            0x5000,
            &[],
            &[
                "void sub_5000(uint64_t rcx, uint64_t rdx) {",
                call,
                "    float v4 = _mm_cvtss_f32((__m128)__result_xmm0());",
                "    *(float*)(rcx + 8) = v4;",
                "}",
            ],
            Some(&Code(&[], true)),
        );
        assert!(shown[1].starts_with("    float v4 = cosf("), "{shown:?}");
        assert_eq!(shown[2], "", "{shown:?}");
    }
}

/// A `void *` of which one member is a `float` is no array of `float`: its
/// members are at the offsets in bytes. A pointer the function steps
/// through by a variable keeps its element.
#[test]
fn members_of_a_void_pointer_are_at_byte_offsets() {
    let number = "double number(const char *text)";
    assert_eq!(
        read_body(
            number,
            &[
                "    rcx[0x106] = 1.0f;",
                "    rcx[0] = 2.0f;",
                "    *(uint8_t*)(rcx + 0x109 /* 0x424 bytes */) = 1;",
                "    *(uint8_t*)((uint64_t)rcx + 0x426) = 1;",
            ],
        ),
        [
            "    *(float *)((uint8_t *)data + 0x418) = 1.0f;",
            "    *(float *)data = 2.0f;",
            "    *(uint8_t*)((uint8_t *)data + 0x424) = 1;",
            "    *(uint8_t*)((uint64_t)data + 0x426) = 1;",
        ],
    );
    for body in [
        &["    rcx[1] = 1.0f;", "    rcx[2] = 2.0f;"][..],
        &[
            "    rcx[v1] = 1.0f;",
            "    *(uint8_t*)((uint64_t)rcx + 5) = 1;",
        ],
    ] {
        let shown = read_body(number, body);
        assert!(shown[0].contains("((float *)data)["), "{shown:?}");
    }
}
