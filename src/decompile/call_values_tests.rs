//! Tests of [`super::call_values`].

use std::collections::BTreeSet;

use super::call_pads::callees;
use super::call_values::{Known, Results, round};
use super::literals::generated_name;
use super::truth::Bools;

/// The body of `header { .. }` after the pass. `known` are callees and the
/// types they return. Every callee is a function, and a variable the body
/// only reads is declared behind it.
fn read(header: &str, known: &[(&str, &str)], body: &[&str]) -> Vec<String> {
    let code = body.join(" ");
    let functions: Vec<String> = (body.iter())
        .flat_map(|line| callees(line))
        .map(|(name, _)| name)
        .collect();
    let words: BTreeSet<&str> = code
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|word| generated_name(word) && word.starts_with('v'))
        .filter(|word| !code.contains(&format!("{word} = ")))
        .collect();
    let declared: Vec<String> = (words.iter())
        .map(|word| format!("uint64_t {word};"))
        .collect();
    let mut lines = body.to_vec();
    lines.extend(declared.iter().map(String::as_str));
    let functions: Vec<&str> = functions.iter().map(String::as_str).collect();
    let mut read = read_as(header, known, &functions, &lines);
    read.truncate(read.len() - declared.len());
    read
}

/// The body after the pass, where only `functions` are functions.
fn read_as(header: &str, known: &[(&str, &str)], functions: &[&str], body: &[&str]) -> Vec<String> {
    let results = Results(
        (known.iter())
            .map(|(name, ty)| ((*name).to_owned(), (*ty).to_owned()))
            .collect(),
    );
    let bools = Bools {
        calls: (known.iter())
            .filter(|(_, ty)| *ty == "bool")
            .map(|(name, _)| (*name).to_owned())
            .collect(),
        ..Bools::default()
    };
    let functions = functions.iter().map(|name| (*name).to_owned()).collect();
    let known = Known {
        results: &results,
        bools: &bools,
        functions: &functions,
    };
    let mut lines = vec![format!("{header} {{")];
    lines.extend(body.iter().map(|line| format!("    {line}")));
    lines.push("}".to_owned());
    while round(&mut lines, known, |name| name == "v77") {}
    lines[1..lines.len() - 1]
        .iter()
        .map(|line| line[4..].to_owned())
        .collect()
}

const HEADER: &str = "uint32_t sub_1000(uint64_t rcx, uint32_t rdx, struct s_1 *r8)";
const KNOWN: [(&str, &str); 8] = [
    ("count", "int32_t"),
    ("size", "uint32_t"),
    ("valid", "bool"),
    ("scale", "float"),
    ("first", "struct node *"),
    ("kind", "enum kind"),
    ("pair", "?"),
    ("low", "uint8_t"),
];

/// `call` is read by `reader`, and both are `joined`.
fn joins(call: &str, reader: &str, joined: &str) {
    assert_eq!(
        read(HEADER, &KNOWN, &[call, reader]),
        [joined],
        "{call} {reader}"
    );
}

fn stays(call: &str, reader: &str) {
    assert_eq!(read(HEADER, &KNOWN, &[call, reader]), [call, reader]);
}

#[test]
fn a_condition_has_the_call_itself() {
    joins(
        "uint32_t v1 = count(rcx);",
        "if (v1 == 0) {",
        "if (count(rcx) == 0) {",
    );
    joins(
        "bool v1 = valid(rcx, 2);",
        "if (!v1) return 0;",
        "if (!valid(rcx, 2)) return 0;",
    );
    joins("bool v1 = valid(rcx);", "if (v1) {", "if (valid(rcx)) {");
    joins(
        "uint8_t v1 = low(rcx);",
        "if ((v1 & 4) == 0) {",
        "if ((low(rcx) & 4) == 0) {",
    );
    joins(
        "struct node *v1 = first(rcx);",
        "if (v1 == 0) return 0;",
        "if (first(rcx) == 0) return 0;",
    );
    joins(
        "uint32_t v1 = size(rcx);",
        "switch (v1) {",
        "switch (size(rcx)) {",
    );
}

#[test]
fn a_cast_does_what_the_variable_did() {
    // In decimal it is a `long`, which no `int` is equal to.
    joins(
        "uint32_t v1 = count(rcx);",
        "if (v1 == 4294967295) {",
        "if ((uint32_t)count(rcx) == 4294967295) {",
    );
    joins(
        "uint64_t v1 = sub_2000(rcx);",
        "if (v1 == 0x80000000) {",
        "if ((uint64_t)sub_2000(rcx) == 0x80000000) {",
    );
    joins(
        "uint64_t v1 = sub_2000(rcx);",
        "if (v1 != 0x7fffffff) {",
        "if (sub_2000(rcx) != 0x7fffffff) {",
    );
    joins(
        "uint64_t v1 = first(rcx);",
        "if (v1 == 8) {",
        "if ((uint64_t)first(rcx) == 8) {",
    );
    // Nobody knows what `sub_2000` returns: its register has 64 bits.
    joins(
        "uint32_t v1 = sub_2000(rcx);",
        "if (v1 == 0) {",
        "if ((uint32_t)sub_2000(rcx) == 0) {",
    );
    joins(
        "uint64_t v1 = sub_2000(rcx);",
        "if (v1 == 0) {",
        "if (sub_2000(rcx) == 0) {",
    );
    joins(
        "uint64_t v1 = sub_2000(rcx);",
        "if (v1 > 9) {",
        "if ((uint64_t)sub_2000(rcx) > 9) {",
    );
    // A negative number is greater than 9 as the unsigned one of the variable.
    joins(
        "uint32_t v1 = count(rcx);",
        "if (v1 > 9) {",
        "if ((uint32_t)count(rcx) > 9) {",
    );
    joins(
        "uint8_t v1 = count(rcx);",
        "if (v1 == 0) {",
        "if ((uint8_t)count(rcx) == 0) {",
    );
    joins(
        "uint8_t v1 = low(rcx);",
        "if (v1 == 255) {",
        "if (low(rcx) == 255) {",
    );
    joins(
        "uint32_t v1 = count(rcx);",
        "if (v1 == 0xffffffff) {",
        "if (count(rcx) == 0xffffffff) {",
    );
    joins(
        "uint64_t v1 = count(rcx);",
        "if (v1 == 0xffffffff) {",
        "if ((uint64_t)count(rcx) == 0xffffffff) {",
    );
    joins(
        "uint32_t v1 = kind(rcx);",
        "if (v1 == 2) {",
        "if ((uint32_t)kind(rcx) == 2) {",
    );
    joins(
        "uint32_t v1 = count(rcx);",
        "uint64_t v2 = v1;",
        "uint64_t v2 = (uint32_t)count(rcx);",
    );
    joins(
        "uint32_t v1 = count(rcx);",
        "int32_t v2 = v1;",
        "int32_t v2 = count(rcx);",
    );
    joins(
        "uint32_t v1 = count(rcx);",
        "return v1;",
        "return count(rcx);",
    );
    joins(
        "uint32_t v1 = count(rcx);",
        "use(v1);",
        "use((uint32_t)count(rcx));",
    );
    joins(
        "uint64_t v1 = sub_2000(rcx);",
        "use(v1);",
        "use(sub_2000(rcx));",
    );
    joins(
        "float v1 = scale(rcx);",
        "r8->x = v1;",
        "r8->x = scale(rcx);",
    );
    // A `bool` is 1 for 2 and for 256.
    joins(
        "bool v1 = count(rcx);",
        "uint32_t v2 = v1;",
        "uint32_t v2 = (bool)count(rcx);",
    );
    joins(
        "uint32_t v1 = count(rcx);",
        "bool v2 = v1;",
        "bool v2 = (uint32_t)count(rcx);",
    );
    joins(
        "uint32_t v1 = count(rcx);",
        "uint8_t v2 = (uint8_t)v1;",
        "uint8_t v2 = (uint8_t)count(rcx);",
    );
    joins(
        "uint32_t v1 = count(rcx);",
        "float v2 = (float)v1;",
        "float v2 = (float)(uint32_t)count(rcx);",
    );
    // No number, a number of another kind, or a structure.
    stays("float v1 = sub_2000(rcx);", "r8->x = v1;");
    stays("uint64_t v1 = pair(rcx);", "r8->x = v1;");
    stays("uint32_t v1 = scale(rcx);", "r8->x = v1;");
    stays("struct node *v1 = sub_2000(rcx);", "r8->x = v1;");
    stays("struct s_2 v1 = sub_2000(rcx);", "r8->x = v1;");
}

#[test]
fn what_is_read_through_the_value_is_read_after_the_call() {
    joins(
        "uint64_t v1 = sub_2000(rcx);",
        "r8->x = *(uint32_t*)(v1 + 8);",
        "r8->x = *(uint32_t*)((uint64_t)sub_2000(rcx) + 8);",
    );
    joins(
        "uint64_t v1 = sub_2000(rcx);",
        "if (*(uint8_t*)v1 == 0) {",
        "if (*(uint8_t*)(uint64_t)sub_2000(rcx) == 0) {",
    );
    stays(
        "uint64_t v1 = sub_2000(rcx);",
        "r8->x = *(uint32_t*)(v1 + 8) + *(uint32_t*)(v3 + 8);",
    );
    stays(
        "uint64_t v1 = sub_2000(rcx);",
        "r8->x = *(uint32_t*)(v1 + r8->y);",
    );
    // The address of the variable is none of the call's.
    stays("uint32_t v1 = size(rcx);", "use(&v1);");
    joins(
        "struct node *v1 = first(rcx);",
        "if (v1->next == 0) {",
        "if (first(rcx)->next == 0) {",
    );
    joins(
        "struct node *v1 = first(rcx);",
        "r8->x = v1->next;",
        "r8->x = first(rcx)->next;",
    );
    // The cast would be one of the member.
    stays(
        "struct node *v1 = (struct node *)first(rcx);",
        "r8->x = v1->next;",
    );
}

/// The call may store in what the reader loads.
#[test]
fn the_reader_loads_nothing_beside_the_call() {
    for reader in [
        // Another operand than the one that has the value decides here.
        "use(v1, v3 ? r8->x : 2);",
        "use(v1, v3 && r8->x);",
        "uint32_t v4 = v1 + (v3 ? r8->x : 2);",
        "uint32_t v4 = (v1 && v3) + r8->x;",
        "if (v1 == r8->x) {",
        "if (v1 == g_2000) {",
        "if (v1 == *v3) {",
        "if (v1 == v3[2]) {",
        "if (v1 == local_18) {",
        "if (v1 == frame.slot_18) {",
        "use(v1, *(uint32_t*)(v3 + 8));",
        "r8->next->x = v1;",
        "r8->x += v1;",
        "g_2000[g_2004] = v1;",
        "(**(uint64_t*)(*v3 + 8))(v3, v1);",
        "r8->call(v1);",
        "uint32_t v4 = v1 + other();",
        "use(v1, other());",
        // What a handler gets, and no function.
        "uint64_t v4 = __handed_rbx(0x1234, v1);",
        "__jump_indirect(v1);",
        "if (v1 == v3++) {",
        "use(v3 = 2, v1);",
        "uint32_t v4 = v3 / v1 + v3 / v5;",
    ] {
        stays("uint32_t v1 = size(rcx);", reader);
    }
    joins(
        "uint32_t v1 = size(rcx);",
        "if (v1 == v3 + 2 || r8->x == 0) {",
        "if (size(rcx) == v3 + 2 || r8->x == 0) {",
    );
    joins(
        "uint32_t v1 = size(rcx);",
        "*(uint32_t*)(v3 + 8) = v1;",
        "*(uint32_t*)(v3 + 8) = size(rcx);",
    );
    joins(
        "uint32_t v1 = size(rcx);",
        "use(v3, v1, \"a(b\", &g_2000);",
        "use(v3, size(rcx), \"a(b\", &g_2000);",
    );
}

#[test]
fn a_variable_the_call_may_change_is_memory() {
    let header = "void f(uint64_t rcx, uint32_t &rdx)";
    let stays = |body: &[&str]| assert_eq!(read(header, &KNOWN, body), body);
    stays(&["uint32_t v1 = size(&v3);", "if (v1 == v3) {"]);
    stays(&[
        "g_2000 = &v3;",
        "uint32_t v1 = size(rcx);",
        "if (v1 == v3) {",
    ]);
    stays(&["uint32_t v1 = size(rcx);", "if (v1 == rdx) {"]);
    // The stack by its register.
    stays(&["uint32_t v1 = size(rsp + 0x20);", "if (v1 == rcx) {"]);
    // `&v3->x` is an address in what `v3` points to.
    assert_eq!(
        read(
            header,
            &KNOWN,
            &["uint32_t v1 = size(&v3->x);", "if (v1 == v3->n || v3) {"]
        )
        .len(),
        2
    );
    assert_eq!(
        read(
            header,
            &KNOWN,
            &["uint32_t v1 = size(&v3->x);", "if (v1 == v3) {"]
        ),
        ["if (size(&v3->x) == v3) {"]
    );
}

#[test]
fn a_call_that_ran_in_any_case_still_does() {
    for reader in [
        "if (v3 != 0 && v1 == 0) {",
        "if (v3 || v1) {",
        "uint32_t v4 = v3 ? v1 : 0;",
        "while (v1 != 0) {",
        "for (; v1 != 0; ) {",
        "do {",
        "} while (v1 != 0);",
        "case 2: use(v1);",
        "if (v3 != 0) use(v1);",
        "return rcx; // rbx = v1",
    ] {
        stays("uint32_t v1 = size(rcx);", reader);
    }
    // Behind the value the reader may stop.
    joins(
        "bool v1 = valid(rcx);",
        "if (v1 && *v3 != 0) {",
        "if (valid(rcx) && *v3 != 0) {",
    );
    // Not the next statement, or one of another block.
    let apart = ["uint32_t v1 = size(rcx);", "v3 = 2;", "if (v1 == 0) {"];
    assert_eq!(read(HEADER, &KNOWN, &apart), apart);
    let block = ["uint32_t v1 = size(rcx);", "    use(v1);"];
    assert_eq!(read(HEADER, &KNOWN, &block), block);
}

#[test]
fn a_variable_read_twice_or_named_by_the_program_stays() {
    for body in [
        &["uint32_t v1 = size(rcx);", "if (v1 == 0) {", "    use(v1);"][..],
        &[
            "uint32_t v1 = size(rcx);",
            "if (v1 == 0) {",
            "    // v1 is the size",
        ],
        &["uint32_t v1 = size(rcx);", "use(v1 /* v1 */);"],
        &["uint32_t v77 = size(rcx);", "if (v77 == 0) {"],
        &["uint32_t count = size(rcx);", "if (count == 0) {"],
        &["v1 = size(rcx);", "if (v1 == 0) {"],
    ] {
        assert_eq!(read(HEADER, &KNOWN, body), body);
    }
}

#[test]
fn only_a_value_that_is_a_call_goes() {
    for call in [
        "uint32_t v1 = size(rcx) + 1;",
        "uint32_t v1 = v3 ? size(rcx) : 0;",
        "uint32_t v1 = -size(rcx);",
        "uint32_t v1 = size(v3 = 2);",
        "uint32_t v1 = (uint32_t)(v3 + 2);",
        "uint32_t v1 = __result_xmm0();",
        "uint32_t v1 = size(rcx) /* gives nothing */;",
        "uint32_t v1 = size(rcx); // rbx = 2",
    ] {
        stays(call, "if (v1 == 0) {");
    }
    // Calls one in the other, in the order they had.
    assert_eq!(
        read(
            HEADER,
            &KNOWN,
            &[
                "uint64_t v1 = sub_2000(rcx);",
                "uint32_t v2 = size(v1);",
                "if (v2 == 0) {"
            ],
        ),
        ["if (size(sub_2000(rcx)) == 0) {"]
    );
}

#[test]
fn a_long_line_stays_two() {
    let call = format!("uint32_t v1 = size({});", "rcx + ".repeat(18) + "1");
    stays(&call, "if (v1 == 0) {");
}

/// The note goes where the two texts with and without it differ.
#[test]
fn a_note_of_possible_arguments_makes_no_line_too_long() {
    let call = |note: &str| format!("bool v1 = {}(r8{note});", "sub_2000".repeat(12));
    let note = " /* 2nd to 5th argument? */";
    for note in ["", note] {
        let text = read(HEADER, &KNOWN, &[&call(note), "return v1;"]);
        assert_eq!(text.len(), 1, "{text:?}");
        assert_eq!(text[0].contains("argument?"), !note.is_empty());
    }
}

/// The text of a part is left out where its owner's shows the same lines.
#[test]
fn each_line_is_followed_to_its_reader() {
    use super::line_trace::{Fate, LineTrace, Step};
    let mut lines: Vec<String> = [
        "void f(uint64_t rcx, uint64_t rdx) {",
        "    uint32_t v3 = size(rdx);",
        "    uint32_t v7 = size(rcx);",
        "    if (v3 == v7) {",
        "        uint32_t v4 = size(rdx);",
        "        use(rcx, v4);",
        "        uint32_t v5 = size(rcx);",
        "        act(rdx, v5);",
        "    }",
        "}",
    ]
    .map(str::to_owned)
    .into();
    let mut trace = LineTrace::new(&lines);
    let functions = ["size", "use", "act"].map(str::to_owned).into();
    let known = Known {
        results: &Results::default(),
        bools: &Bools::default(),
        functions: &functions,
    };
    while round(&mut lines, known, |_| false) {
        trace.step(&lines, Step::Rewrite);
    }
    assert_eq!(lines.len(), 7, "{lines:#?}");
    assert!(
        (trace.fates().iter()).all(|fate| *fate == Fate::Shown),
        "{:?}",
        trace.fates()
    );
}

/// `int fd = install(h); return on_open(fd);` with `static int (*on_open)(int);`
/// that `install` sets: C may read the pointer before it calls `install`.
#[test]
fn a_callee_the_call_may_set_keeps_the_line() {
    let call = "uint32_t v1 = install(rcx);";
    let both = ["install", "on_open"];
    let with = |functions: &[&str], body: &[&str]| read_as(HEADER, &[], functions, body);
    for reader in ["return on_open(v1);", "if (on_open(v1) != 0) {"] {
        // A function, and what nothing says to be one.
        assert_eq!(with(&both, &[call, reader]).len(), 1, "{reader}");
        assert_eq!(with(&["install"], &[call, reader]), [call, reader]);
    }
    let member = "return C::hook(v1) + 1;";
    assert_eq!(with(&["install"], &[call, member]), [call, member]);
    // The text itself says that it is an object.
    let object = "extern int (*on_open)(int);";
    let text = [object, call, "return on_open(v1);"];
    assert_eq!(with(&both, &text), text);
    let lane = "v2 = _mm_cvtsi32_si128(v1);";
    assert_eq!(with(&["install"], &[call, lane]).len(), 1);
    // A pointer read before the call, and one of the program's called so.
    let before = [
        "uint64_t v2 = *(uint64_t*)rcx;",
        call,
        "return v2((uint32_t)v1);",
    ];
    assert_eq!(
        with(&["install"], &before)[1],
        "return v2((uint32_t)install(rcx));"
    );
    let global = [call, "return v2((uint32_t)v1);"];
    assert_eq!(with(&["install"], &global), global);
}

/// A slot of the frame may be written by other ways than its name.
#[test]
fn a_slot_of_the_frame_beside_the_call_keeps_the_line() {
    let text = [
        "uint32_t local_48 = 1;",
        "uint32_t v1 = size(rcx);",
        "local_48 = v1 + local_48;",
    ];
    assert_eq!(read(HEADER, &KNOWN, &text), text);
}

/// `static int v8;` of the program, which `init` changes.
#[test]
fn an_object_of_the_program_called_like_a_variable_is_none() {
    let with = |body: &[&str]| read_as(HEADER, &[], &["init", "sink"], body);
    let call = "uint32_t v1 = init(rdx);";
    for reader in [
        "sink(v1, v8);",
        "return v8 + v1;",
        "if (v8 == v1) {",
        "v8->field_0 = v1;",
        "*(uint32_t*)(v8 + 8) = v1;",
        "v8[2] = v1;",
    ] {
        assert_eq!(with(&[call, reader]), [call, reader], "{reader}");
        let object = ["extern int32_t v8;", call, reader];
        assert_eq!(with(&object), object, "{reader}");
        // `extern` stands for the object, though a block has its own.
        let shared = [object[0], "uint64_t v8 = rcx;", call, reader];
        assert_eq!(with(&shared), shared, "{reader}");
        for own in ["uint64_t v8 = rcx;", "uint64_t v2, v8;"] {
            assert_eq!(with(&[own, call, reader]).len(), 2, "{own} {reader}");
        }
    }
}
