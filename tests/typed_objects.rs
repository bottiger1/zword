//! Members and virtual functions of objects in the texts, with debug
//! information loaded: on `tests/fixtures/typed_objects`, the source beside
//! it. Each part expected here stands in the source in the same words, or is
//! what the compiler makes of it (`__vftable`, `__vecDelDtor`).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture {
    image: PathBuf,
    store: PathBuf,
}

impl Fixture {
    fn of(file: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self {
            image: Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/typed_objects")
                .join(file),
            // The store refuses redirected roots.
            store: std::env::temp_dir().canonicalize().unwrap().join(format!(
                "zword-typed-objects-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            )),
        }
    }

    /// With the types of its debug information loaded.
    fn typed(file: &str) -> Self {
        let fixture = Self::of(file);
        let mut load = Command::new(env!("CARGO_BIN_EXE_zword"));
        load.env("ZWORD_SYMBOL_PATH", "")
            .arg("types-load")
            .arg(&fixture.image);
        if file.ends_with(".dll") {
            load.arg(fixture.image.with_extension("pdb"));
        }
        let output = load.arg("--store").arg(&fixture.store).output().unwrap();
        assert!(
            output.status.success(),
            "{file}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        fixture
    }

    fn text(&self, function: &str, flags: &[&str]) -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_zword"))
            .env("ZWORD_SYMBOL_PATH", "")
            .arg("decompile")
            .arg(&self.image)
            .args([function, "--text"])
            .args(flags)
            .arg("--store")
            .arg(&self.store)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{function}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.store);
    }
}

/// The function's text in both views has every one of `parts`.
fn has(fixture: &Fixture, function: &str, parts: &[&str]) {
    for flags in [&["--no-pdb"][..], &["--no-pdb", "--readable"]] {
        let text = fixture.text(function, flags);
        for part in parts {
            assert!(text.contains(part), "{part} in {function}:\n{text}");
        }
    }
}

/// The object of `new` has the class whose table each run stores in it, and
/// its members have their names: those of the bases, of the second table, of
/// the class. The compiler stores `id`, which the constructor of the base
/// sets, before the one table it keeps.
#[test]
fn the_object_of_new_has_its_class() {
    let dll = Fixture::typed("objects_o2.dll");
    has(
        &dll,
        "make",
        &[
            "struct Square *v1",
            "v1->id = ",
            "v1->length = ",
            "v1->side = ",
            "v1->depth = 0",
            "v1->__vftable = ",
            "v1->__base_1.__vftable = ",
            "v1->side;",
        ],
    );
}

/// As [`has`], of a variable the debug information has in a register: the
/// readable view gives `v1` its `name`.
fn has_named(fixture: &Fixture, function: &str, name: &str, parts: &[&str]) {
    let text = fixture.text(function, &["--no-pdb"]);
    let readable = fixture.text(function, &["--no-pdb", "--readable"]);
    for part in parts {
        assert!(text.contains(part), "{part} in {function}:\n{text}");
        let part = part.replace("v1", name);
        assert!(
            readable.contains(&part),
            "{part} in {function}:\n{readable}"
        );
    }
}

/// `cell = &board.cells[row]` is a `Cell *`.
#[test]
fn a_product_spread_over_statements_is_an_element() {
    let dll = Fixture::typed("objects_o2.dll");
    has(
        &dll,
        "cell_height",
        &["struct Cell *v1 = ", "v1->width;", "v1->height;"],
    );
}

/// `dynamic_cast<Square *>` gives a `Square *`, in both runtimes.
#[test]
fn a_dynamic_cast_has_its_class() {
    for file in ["objects_o2.dll", "objects_o0.so", "objects_o2.so"] {
        has_named(
            &Fixture::typed(file),
            "side_of",
            if file.ends_with(".dll") {
                "square"
            } else {
                "v1"
            },
            &["struct Square *v1", "v1->side"],
        );
    }
}

/// `Report` comes back in memory: the caller holds a pointer to it.
#[test]
fn a_result_in_memory_has_its_members() {
    let dll = Fixture::typed("objects_o2.dll");
    has(
        &dll,
        "worst_of",
        &["struct Report *v1", "v1->worst->id", "v1->sum"],
    );
}

/// Calls through the second table of an object and that of its member, and
/// the deleting destructor's entry, which has no name in the source.
#[test]
fn virtual_calls_of_every_table_have_names() {
    let dll = Fixture::typed("objects_o2.dll");
    has(
        &dll,
        "calls",
        &[
            "square->__base_1.__vftable->rename(",
            "square->__vftable->edges(square",
        ],
    );
    has(&dll, "badge_label", &["to->badge.__vftable->label("]);
    has(
        &dll,
        "drop",
        &["shape->id", "shape->__vftable->__vecDelDtor(shape, 1)"],
    );
    let elf = Fixture::typed("objects_o2.so");
    has(&elf, "calls", &["square->__base_1.__vftable->rename("]);
    has(&elf, "badge_label", &["to->badge.__vftable->label("]);
    // The table of a plain DWARF class lists the destructors as well.
    let text = elf.text("drop", &["--no-pdb"]);
    assert!(!text.contains("__vecDelDtor"), "{text}");
}

/// The compiler left no type record of `Note`'s functions, only their
/// decorated names: `shop::Note::Note(enum shop::Level, const char *, int)`.
/// The constants they are given are the levels the source names, a
/// constructor's too.
#[test]
fn constants_are_named_by_the_decorated_name_of_the_callee() {
    for file in ["notes_od.dll", "notes_o2.dll"] {
        let text = Fixture::typed(file).text("report", &["--no-pdb", "--readable"]);
        for part in [
            ", LEVEL_HIGH, \"report\", 0xb)",
            ", LEVEL_MID, \"report\", 0xe)",
            ", 0xf, LEVEL_HIGH",
            "is the function its PDB names",
        ] {
            assert!(text.contains(part), "{part} in {file}:\n{text}");
        }
    }
}

/// 7 is no level. The one before a `double` is.
#[test]
fn a_constant_without_a_proven_place_has_no_name() {
    let text = Fixture::typed("notes_o2.dll").text("stray", &["--no-pdb", "--readable"]);
    assert!(text.contains("(enum shop::Level)7"), "{text}");
    assert_eq!(text.matches("LEVEL_").count(), 1, "{text}");
    assert!(text.contains("shop::post(v1, LEVEL_HIGH, "), "{text}");
}

/// `clear` gives every member of a `Record` its zero; the compiler makes
/// fewer stores of them. A pointer takes its zero alone.
#[test]
fn a_store_over_several_members_clears_each() {
    let text = Fixture::typed("notes_o2.dll").text("clear", &["--no-pdb", "--readable"]);
    let body = text.split_once("clear(int rows) {").unwrap().1;
    for member in [
        "id", "weight", "open", "sold", "lent", "lost", "row", "column", "name", "next", "tag",
    ] {
        assert!(
            body.contains(&format!("record.{member} = ")),
            "{member}:\n{text}"
        );
    }
    for pointer in ["name", "next"] {
        let line = format!("\n    record.{pointer} = 0;\n");
        assert!(body.contains(&line), "{pointer}:\n{text}");
    }
    assert!(!body.contains("*)&record"), "{text}");
    assert!(body.contains("    record.level = LEVEL_LOW;\n"), "{text}");
}

/// A store to one member of a union stays one store, whatever the other
/// members are: `pack` sets `word`, no `kind` and no part of a `colour`.
#[test]
fn a_store_to_a_union_is_not_split_over_its_members() {
    for (file, stores) in [
        (
            "notes_od.dll",
            &["*(uint32_t*)&packet.kind = 0x12345678;", ") = 0x20001;"][..],
        ),
        (
            "notes_o2.dll",
            &["*(uint64_t*)&packet.kind = 0x12345678;", ") = 0x20001;"],
        ),
    ] {
        let text = Fixture::typed(file).text("pack", &["--no-pdb", "--readable"]);
        for store in stores {
            assert!(text.contains(store), "{store} in {file}:\n{text}");
        }
        for member in [
            ".colour", ".half", ".whole", ".word", ".open", ".shut", "0x5678;",
        ] {
            let code = text.split_once("pack(int rows) {").unwrap().1;
            assert!(!code.contains(member), "{member} in {file}:\n{text}");
        }
    }
}

/// The body of `function` in `mirrors_o2.dll` as the readable view shows it.
fn mirrors(function: &str) -> String {
    let text = Fixture::typed("mirrors_o2.dll").text(function, &["--no-pdb", "--readable"]);
    let (_, body) = text.split_once(") {\n").expect("a function");
    body.to_owned()
}

/// `clear_names` has no variable: the compiler keeps `grow` and `data` in
/// registers, and loads or clears them again with the members.
#[test]
fn a_copy_kept_in_step_with_its_member_reads_as_the_member() {
    let body = mirrors("clear_names");
    for line in [
        "    if (names.memory.grow >= 0) {\n",
        "        if (names.memory.data != 0) {\n",
        "            release(names.memory.data);\n",
        "            names.memory.data = 0;\n",
        "    names.elements = names.memory.data;\n",
    ] {
        assert!(body.contains(line), "{line}:\n{body}");
    }
    assert!(!body.contains("v1"), "{body}");

    let body = mirrors("kept");
    assert!(body.contains("return gauge.level > 7;"), "{body}");
    assert!(!body.contains("v1"), "{body}");
}

/// The same shape as `kept`, but the member may hold another value than the
/// variable where that is read: after a call, a store through a pointer, one
/// to the other member of a union or to another object, where the variable
/// alone was cleared, and always where it is `volatile`.
#[test]
fn a_copy_older_than_its_member_stays_a_variable() {
    for (function, member) in [
        ("over_call", "gauge.level"),
        ("over_store", "gauge.level"),
        ("over_sibling", "gauge.whole"),
        ("read_live", "gauge.live"),
        ("step_on", "of->level"),
        ("cleared_alone", "gauge.level"),
    ] {
        let body = mirrors(function);
        let last = body
            .lines()
            .find(|line| line.trim_start().starts_with("return "))
            .unwrap();
        assert!(last.contains("return v1 > "), "{function}:\n{body}");
        let first = body.lines().find(|line| line.contains(" v1 = ")).unwrap();
        assert!(first.contains(member), "{function}:\n{body}");
    }
}

/// `tests/fixtures/typed_objects/carry.cpp`: the carry flag compares all of
/// what `balance` returns, a `long long`, without a sign. The text says so,
/// or a balance below 0 would come out as none; the signed ones need no word.
#[test]
fn an_unsigned_compare_of_a_signed_result_says_so() {
    for (image, function, shown) in [
        (
            "carry_o1.dll",
            "settled_mask",
            "((uint64_t)balance(of) > 0)",
        ),
        ("carry_o1.dll", "above", "((uint64_t)balance(of) > 9)"),
        ("carry_o1.dll", "within", "(uint64_t)balance(of) - 3 <= 6 "),
        ("carry_o1.dll", "in_debt", "return balance(of) < 0 ? 7 : 3;"),
        ("carry_o1.dll", "few", "return balance(of) <= 9 ? 7 : 3;"),
        ("carry_o2.so", "settled_mask", "((uint64_t)balance(of) > 0)"),
        ("carry_o2.so", "above", "((uint64_t)balance(of) > 9)"),
        ("carry_o2.so", "within", "((uint64_t)balance(of) - 3 < 7)"),
        ("carry_o2.so", "few", "(balance(of) <= 9)"),
        // A virtual function, a pointer to a function, an enumeration.
        (
            "carry_o1.dll",
            "account_above",
            "return (uint64_t)of->__vftable->sum(of, by) > 9;",
        ),
        (
            "carry_o1.dll",
            "account_more",
            "return of->__vftable->sum(of, by) > 9;",
        ),
        (
            "carry_o1.dll",
            "account_mark",
            "return (int64_t)of->__vftable->mark(of, by) > 9;",
        ),
        // `at(int)` returns a signed number and `at(char)` does not.
        (
            "carry_o1.dll",
            "purse_above",
            "return (uint64_t)of->__vftable->at(of, by) > 9;",
        ),
        (
            "carry_o1.dll",
            "purse_more",
            "return (int64_t)of->__vftable->at(of, by) > 9;",
        ),
        (
            "carry_o1.dll",
            "purse_part",
            "return (uint64_t)of->__vftable->at(of, by) > 9;",
        ),
        // `due(char)` returns an `int`, whose sum with 100 may overflow.
        (
            "carry_o1.dll",
            "loan_due",
            "return (uint32_t)of->__vftable->due(of, by) + 0x64;",
        ),
        (
            "carry_o1.dll",
            "loan_sum",
            "return (uint64_t)of->__vftable->due(of, by) + 1 > 9;",
        ),
        ("carry_o1.dll", "hook_above", "return (uint64_t)hook(of"),
        ("carry_o1.dll", "hook_more", "return hook(of"),
        ("carry_o1.dll", "graded", "return (uint64_t)grade(of) > 5;"),
        ("carry_o2.so", "hook_above", "return (uint64_t)hook(of"),
        ("carry_o2.so", "hook_more", "return hook(of"),
        ("carry_o2.so", "graded", "return (uint64_t)grade(of) > 5;"),
    ] {
        let text = Fixture::typed(image).text(function, &["--no-pdb", "--readable"]);
        assert!(text.contains(shown), "{image} {function}:\n{text}");
    }
}

/// `share` reads `queue.count` once where the text without the variable reads
/// it twice, and another thread's store between the two would show: the header
/// says that there is none. A text that reads it as often as the code says
/// nothing.
#[test]
fn a_member_read_more_often_than_the_code_does_is_said() {
    let shown = |file: &str, function: &str| {
        Fixture::typed(file).text(function, &["--no-pdb", "--readable"])
    };
    for (file, function, clause) in [
        (
            "waits_o2.dll",
            "share",
            "no other thread changes queue.count between two reads",
        ),
        (
            "mirrors_o2.dll",
            "kept",
            "no other thread changes gauge.level between two reads",
        ),
        (
            "mirrors_o2.dll",
            "clear_names",
            "no other thread changes names.memory.grow or names.memory.data between two reads",
        ),
    ] {
        let text = shown(file, function);
        let assumes = (text.lines())
            .find(|line| line.starts_with("// assumes: "))
            .unwrap_or_else(|| panic!("{function}:\n{text}"));
        assert!(assumes.contains(clause), "{function}:\n{text}");
        assert!(!text.contains("v1"), "{function}:\n{text}");
    }
    for function in ["over_call", "step_on"] {
        let text = shown("mirrors_o2.dll", function);
        assert!(!text.contains("other thread"), "{function}:\n{text}");
    }
}

/// Where the code shows that other threads store what the function reads (it
/// waits for one, has a fence, or changes a member in one step) the variable
/// stays: `share` with one of these.
#[test]
fn a_member_other_threads_change_is_read_as_often_as_the_code_does() {
    for function in [
        "wait_for",
        "behind_fence",
        "behind_loads",
        "behind_stores",
        "while_used",
    ] {
        let text = Fixture::typed("waits_o2.dll").text(function, &["--no-pdb", "--readable"]);
        assert!(text.contains("return 0x3e8 / v1;"), "{function}:\n{text}");
        assert_eq!(
            text.matches("v1 = queue.count;").count(),
            2,
            "{function}:\n{text}"
        );
        assert!(!text.contains("other thread"), "{function}:\n{text}");
    }
}

/// `tests/fixtures/typed_objects/once.cpp`: `slot->entry = table().find("one");`
/// and `if (compare(one, two) > 0)` read as written, without a variable for
/// the result between.
#[test]
fn a_value_read_once_by_the_next_statement_stands_in_it() {
    let typed = Fixture::typed("once_o2.dll");
    let text = typed.text("fill", &["--no-pdb", "--readable"]);
    for line in [
        "    slot->entry = Table::find(&table(), \"one\");\n",
        "    slot->resets = table().resets;\n",
        "    slot->entry = Table::find(&table(), \"another\");\n",
    ] {
        assert!(text.contains(line), "{line}:\n{text}");
    }
    let text = typed.text("greater", &["--no-pdb", "--readable"]);
    assert!(
        text.contains("if (compare(one, two) <= 0) return;"),
        "{text}"
    );
}

/// C does not say which operand it evaluates first, and `compare` writes
/// memory: beside a read of `total` or of the place the statement stores to,
/// or where another call came first, its result stays a variable. So it does
/// where a statement stands between, and in the default view.
#[test]
fn a_value_read_beside_what_its_call_changes_stays_a_variable() {
    let typed = Fixture::typed("once_o2.dll");
    for (function, made, read) in [
        (
            "beside_memory",
            "found = compare(one, two);",
            "found <= total)",
        ),
        // `first` is an `Entry *`.
        ("beside_call", "v1 = (uint32_t *)table().first;", "v1[1]"),
        ("into_read", "found = compare(one, one);", " = found;"),
        ("one_way", "found = compare(one, two);", "found <= 2"),
    ] {
        let text = typed.text(function, &["--no-pdb", "--readable"]);
        let at = text
            .find(made)
            .unwrap_or_else(|| panic!("{function}:\n{text}"));
        assert!(text[at..].contains(read), "{function}:\n{text}");
    }
    let text = typed.text("greater", &["--no-pdb"]);
    assert!(text.contains("v1 = compare(one, two)"), "{text}");
}

/// `put(found > 3 ? 100 : 7, total)`: the condition comes before what it
/// chooses, but not before the next argument, and `compare` changes `total`.
/// With nothing to read there the call stands in the condition.
#[test]
fn a_conditional_argument_orders_nothing_behind_its_comma() {
    for image in ["once_o2.dll", "once_o2.so"] {
        let typed = Fixture::typed(image);
        let text = typed.text("chosen_first", &["--no-pdb", "--readable"]);
        let found = if image.ends_with(".dll") {
            "found"
        } else {
            "v1"
        };
        for line in [
            format!("    int32_t {found} = compare(one, two);\n"),
            format!("    put({found} > 3 ? 0x64 : 7, total);\n"),
        ] {
            assert!(text.contains(&line), "{image}: {line}:\n{text}");
        }
        let text = typed.text("chosen_alone", &["--no-pdb", "--readable"]);
        assert!(
            text.contains("    put(compare(one, two) "),
            "{image}:\n{text}"
        );
    }
}

/// Without optimisation the source's `key` is in a register for as long as
/// its slot has it. It keeps its name in a line that takes in another value,
/// where `compare(one + key, two) > 0` reads as written.
#[test]
fn a_variable_keeps_its_name_beside_a_value_that_moved() {
    let typed = Fixture::typed("once_od.dll");
    let text = typed.text("named", &["--no-pdb", "--readable"]);
    for part in [
        "int key = at * 3u + 1;",
        "if (compare(one + (uint64_t)key, two) > 0) put(key, 2);",
        "if (compare(two, one + (uint64_t)key) <= 5) return;",
    ] {
        assert!(text.contains(part), "{part}:\n{text}");
    }
}

/// The layers after the types' go by the lines of the stored text: the name
/// `i` of a loop's counter, and the note on a virtual call. Both follow the
/// value into the line that shows it.
#[test]
fn a_counter_and_a_note_follow_the_value_that_moved() {
    let typed = Fixture::typed("once_o2.dll");
    let text = typed.text("counted", &["--no-pdb", "--readable"]);
    let line = (text.lines())
        .find(|line| {
            line.trim_start()
                .starts_with("keep(Table::find(&the_table, ")
        })
        .unwrap_or_else(|| panic!("{text}"));
    assert!(line.contains("(uint64_t)i << 5"), "{text}");
    assert!(text.contains("total += i;"), "{text}");
    let text = typed.text("Level::climb", &["--no-pdb", "--readable"]);
    assert!(!text.contains("read where it is used"), "{text}");
    let line = (text.lines())
        .find(|line| line.contains("doubled("))
        .unwrap_or_else(|| panic!("{text}"));
    assert!(
        line.contains("if (doubled(") && line.contains("  // virtual: "),
        "{text}"
    );
}

/// The debug information says that a constructor returns nothing; MSVC's
/// returns `this` in RAX, and `placed` goes on with that. The constructor
/// calls nothing, so it has no unwind data: its first instructions still say
/// that no caller keeps a value of its own in RAX, and nothing is open.
#[test]
fn what_a_leaf_constructor_returns_is_its_own() {
    let typed = Fixture::typed("leaves_o2.dll");
    for flags in [&["--no-pdb"][..], &["--no-pdb", "--readable"]] {
        let text = typed.text("placed", flags);
        assert!(!text.contains("// partial"), "{text}");
        assert!(text.contains("Reading::Reading(at, "), "{text}");
        let reading = if flags.contains(&"--readable") {
            "reading->unit"
        } else {
            "v1->unit"
        };
        assert!(text.contains(reading), "{text}");
        // `clear` returns nothing: the value read before the call.
        let text = typed.text("taken", flags);
        assert!(!text.contains("// partial"), "{text}");
        assert!(!text.contains("return Reading::clear"), "{text}");
        assert!(text.contains("reading->value;"), "{text}");
    }
}

/// `tests/fixtures/typed_objects/reads.cpp`: what is read before a call is
/// read before it in the text too, however the call is spelled, and no string
/// is taken for code. Whether the variable is there or not, the read of the
/// memory may stand behind the call or beside it in no text.
#[test]
fn what_is_read_before_a_call_stays_before_it() {
    let reads = ["*at", ")at", "*from", "*rcx", "*rdi", "->count", "->used"];
    // `before` is the name `behind_scale` has for it in the source.
    let sets = |line: &str| line.contains("v1 = ") || line.contains("float before = ");
    for image in ["reads_o1.dll", "reads_o1.so"] {
        for (view, fixture) in [
            ("typed", Fixture::typed(image)),
            ("untyped", Fixture::of(image)),
        ] {
            for (function, call) in [
                ("bracket", "\"size (\""),
                ("behind_bump", "("),
                ("behind_scale", "("),
                ("plus", "("),
                ("at", "("),
                ("call", "("),
                ("Shelf::room", "size"),
                ("Shelf::both", "size"),
            ] {
                if view == "untyped" && function.starts_with("Shelf") {
                    continue;
                }
                let text = fixture.text(function, &["--readable"]);
                let (_, body) = text.split_once(") {\n").expect("a function");
                let lines: Vec<&str> = body.lines().map(str::trim).collect();
                let first = (lines.iter())
                    .position(|line| reads.iter().any(|read| line.contains(read)))
                    .unwrap_or_else(|| panic!("{image} {view}: {text}"));
                assert!(sets(lines[first]), "{image} {view} {function}: {text}");
                let called = (lines.iter())
                    .position(|line| line.contains(call) && !sets(line))
                    .unwrap();
                assert!(first < called, "{image} {view} {function}: {text}");
                assert!(
                    !(lines[called..].iter())
                        .any(|line| reads.iter().any(|read| line.contains(read))),
                    "{image} {view} {function}: {text}"
                );
            }
        }
    }
}

/// The strings of `reads.cpp` name a variable of the text, and the volatile
/// read before them has no other reader.
#[test]
fn a_string_that_names_a_variable_stays_as_it_is() {
    let untyped = Fixture::of("reads_o1.so");
    for (function, string) in [
        ("named", "\"v1\""),
        ("escaped", "\"\\\"v1\\\" \\x2f\\x2f v1 (\""),
    ] {
        let text = untyped.text(function, &["--readable"]);
        assert!(text.contains(string), "{text}");
        assert!(text.contains("uint32_t v1 = *rdi;"), "{text}");
    }
}

/// `(unsigned short)(of->second * 2)` computes with integers alone.
#[test]
fn twice_a_short_is_no_floating_point_number() {
    for image in ["reads_o1.dll", "reads_o1.so"] {
        for fixture in [Fixture::typed(image), Fixture::of(image)] {
            let text = fixture.text("doubled", &["--readable"]);
            assert!(!text.contains("2.0"), "{image}: {text}");
        }
    }
}

/// `tests/fixtures/typed_objects/names.cpp`: each function reads what `p`
/// points to, then calls something that changes it. The call may have the
/// name of any operator, or one with letters outside ASCII.
#[test]
fn a_call_by_any_name_is_behind_the_read_before_it() {
    let reads = [
        "*(uint32_t *)p",
        "*(uint32_t*)p",
        "= *p;",
        "->uses",
        "*rcx",
        "*rdi",
        "->field_0",
    ];
    let pairs = [('o', 1..=9), ('p', 1..=9), ('q', 1..=7), ('r', 1..=1)];
    let mut functions: Vec<String> = pairs
        .into_iter()
        .flat_map(|(letter, numbers)| {
            numbers.flat_map(move |number| {
                [format!("{letter}{number}"), format!("{letter}{number}_b")]
            })
        })
        .collect();
    functions.extend((1..=7).map(|number| format!("name_{number}")));
    functions.extend(["text_a1", "text_a5", "text_a8", "text_b1", "text_b3"].map(String::from));
    for image in ["names_o1.dll", "names_o1.so"] {
        for fixture in [Fixture::typed(image), Fixture::of(image)] {
            for function in &functions {
                let text = fixture.text(function, &["--readable"]);
                let (_, body) = text.split_once(") {\n").expect("a function");
                let lines: Vec<&str> = body.lines().map(str::trim).collect();
                let found: Vec<usize> = (0..lines.len())
                    .filter(|&at| reads.iter().any(|read| lines[at].contains(read)))
                    .collect();
                assert_eq!(found.len(), 1, "{image} {function}: {text}");
                let (declared, _) = lines[found[0]].split_once(" = ").expect("a variable");
                let name = declared.rsplit(' ').next().unwrap();
                assert!(
                    name.starts_with('v') && name[1..].bytes().all(|byte| byte.is_ascii_digit()),
                    "{image} {function}: {text}"
                );
                // Nothing is called before it or beside it.
                assert!(
                    !(lines[..=found[0]].iter())
                        .any(|line| line.contains("(p") || line.contains("(rcx, ")),
                    "{image} {function}: {text}"
                );
            }
        }
    }
}

/// `tests/fixtures/typed_objects/copies.cpp`: a register copied only to keep
/// a variable is that variable, and one that keeps the older value while the
/// newer is made is another.
#[test]
fn a_copy_is_the_variable_it_keeps() {
    let image = "copies_o1.so";
    for (fixture, link) in [(Fixture::typed(image), "link"), (Fixture::of(image), "rdi")] {
        // `size` and `value`: one is changed under the condition and asked
        // for, the other divided.
        let mixed = fixture.text("mixed", &["--readable"]);
        assert!(mixed.contains(&format!("v1 = follow({link}, ")), "{mixed}");
        assert!(mixed.contains("if (v1 <= 5) return "), "{mixed}");
        assert!(mixed.contains("v2 / 3"), "{mixed}");
        assert!(!mixed.contains("v3"), "{mixed}");
        // `kept`, `low` and `high`: three for the swap, read after it.
        let ordered = fixture.text("ordered", &["--readable"]);
        let lines: Vec<&str> = ordered.lines().map(str::trim).collect();
        let swap = (lines.iter())
            .position(|line| line.starts_with("if ("))
            .unwrap();
        assert!(lines[swap + 1].ends_with("v4 = v1;"), "{ordered}");
        assert_eq!(
            lines[swap + 2..swap + 5],
            ["v1 = v2;", "v2 = v4;", "}"],
            "{ordered}"
        );
        // The value before the call, the exchange or the round is another.
        for (function, last) in [
            ("changed", "return v2 - v1;"),
            ("divisor", "return v2;"),
            ("before_last", "v1 = v3;"),
        ] {
            let text = fixture.text(function, &["--readable"]);
            assert!(text.contains(last), "{text}");
        }
        let divisor = fixture.text("divisor", &["--readable"]);
        assert!(divisor.contains("v1 = v2;"), "{divisor}");
        let last = fixture.text("before_last", &["--readable"]);
        assert!(last.contains("v2 = v1;"), "{last}");
    }
}

/// `tests/fixtures/typed_objects/pads.cpp`: `a` is what the clean-up and the
/// handler of the call get, and the copy `b` goes on in the loop before it.
#[test]
fn what_an_exception_finds_is_not_the_copy_that_goes_on() {
    for (image, typed) in [
        ("pads_o1.so", false),
        ("pads_o1.so", true),
        ("pads_o2.so", false),
        ("pads_o2.so", true),
    ] {
        let fixture = if typed {
            Fixture::typed(image)
        } else {
            Fixture::of(image)
        };
        let text = fixture.text("guarded", &["--readable"]);
        let (body, pad) = text.split_once("\n}\n").unwrap();
        assert!(pad.contains("    note(v1)"), "{image} {text}");
        assert!(body.contains(" v1 = first("), "{image} {text}");
        assert_eq!(body.matches("v1 = ").count(), 1, "{image} {text}");
        assert!(body.contains("= v2 * 3 + 1;"), "{image} {text}");
        assert!(body.contains("return check(v2);"), "{image} {text}");
    }
    // The funclets of MSVC read the slot: `a` is there before the loop, and
    // the register is `b`.
    for fixture in [Fixture::typed("pads_o2.dll"), Fixture::of("pads_o2.dll")] {
        let text = fixture.text("caught", &["--readable"]);
        let (before, round) = text.split_once("while (").unwrap();
        assert!(before.contains("    home_10 = v1;"), "{text}");
        assert!(!round.contains("home_10"), "{text}");
        assert!(round.contains("v1 = v1 * 3 + 1;"), "{text}");
    }
}

/// `tests/fixtures/typed_objects/faults.cpp`: `m.at` is 3 and not 4 where
/// `p[2]` faults, and the first product where `q` does. Run on a pointer to
/// the end of a page, the functions give 3 and 6.
#[test]
fn a_store_stays_where_a_fault_leaves_it_to_a_handler() {
    let fixture = Fixture::of("faults_o2.dll");
    let order = |function: &str, parts: &[&str]| {
        let text = fixture.text(function, &["--readable"]);
        let mut from = 0;
        for part in parts {
            let Some(at) = text[from..].find(part) else {
                panic!("{function}: {part} is not where the program has it: {text}");
            };
            from += at + part.len();
        }
    };
    // `ended` has a `__finally`, of which the text has no line.
    for function in ["stepped", "ended"] {
        order(
            function,
            &["frame.slot_10 = 3.0f", "= rcx[2];", "frame.slot_10 = 4.0f"],
        );
    }
    order(
        "summed",
        &[
            "frame.slot_10 = rcx[1] * rcx[0];",
            "frame.slot_10 = rdx[1] * rdx[0] + frame.slot_10;",
        ],
    );
    // Nothing sees the frame there: the load may stand where it is used.
    order("alone", &["frame.slot_10 = ", "frame.slot_34 = rcx[2];"]);
}

/// `tests/fixtures/typed_objects/ranges.cpp`: `fill(line, line + 4, first)`
/// of `int line[4]` is `fill<int>` of `int *`. What follows the array is no
/// `int`, so its address is a number there; `line` is an `int *` by itself,
/// and `&seen` is one to a `Seen`, to the `Spot` it begins with and to
/// nothing in particular.
#[test]
fn a_template_is_handed_an_address_its_parameter_takes() {
    for fixture in [
        Fixture::typed("ranges_o1.dll"),
        Fixture::typed("ranges_o2.so"),
    ] {
        let text = fixture.text("ranged", &["--readable"]);
        for part in [
            "fill<int>(frame.line, (uint64_t)&frame.",
            "rated<int>(frame.line, (uint64_t)&frame.",
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
        let text = fixture.text("taken", &["--readable"]);
        for part in [
            "weighed<Seen>(&seen, ",
            "weighed<Spot>(&seen, ",
            "hashed<unsigned char>(&seen, ",
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
        let text = fixture.text("crossed", &["--readable"]);
        assert!(text.contains("%(*(const struct Spot *)&"), "{text}");
        assert!(!text.contains("(uint64_t)&"), "{text}");
    }
}
