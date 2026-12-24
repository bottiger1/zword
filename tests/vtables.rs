//! `zword vtables` on compiler output (`tests/fixtures/classes/hier.cpp`)
//! and on copies of it with damaged class data.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    process::Command,
};

use serde_json::Value;

#[path = "common/native_fixtures.rs"]
mod fixtures;

const ELF: &str = "hier-gcc-O2";
const PE: &str = "hier-msvc-O0.exe";
const PE_BASE: u64 = 0x1_4000_0000;
const HEADER: &str = "class\ttable\tsubobject_offset\tslot\tslot_offset\tkind\tfunction\tname\t\
                      name_source\tdefined_by\tsource\tentry\ttable_end";

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/classes")
        .join(name)
}

fn run(store: &Path, args: &[&str]) -> (Option<i32>, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .args(args)
        .arg("--store")
        .arg(store)
        .output()
        .expect("running zword");
    (
        output.status.code(),
        String::from_utf8(output.stdout).expect("UTF-8 output"),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// One line, by column.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    class: String,
    table: u64,
    offset: String,
    slot: usize,
    kind: String,
    function: String,
    name: String,
    defined_by: String,
    source: String,
    entry: String,
    end: String,
}

fn number(text: &str) -> u64 {
    u64::from_str_radix(text.strip_prefix("0x").expect(text), 16).expect(text)
}

fn rows(text: &str) -> Vec<Row> {
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some(HEADER));
    lines
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            let cells: Vec<&str> = line.split('\t').collect();
            assert_eq!(cells.len(), HEADER.split('\t').count(), "{line}");
            let slot = cells[3].parse().unwrap();
            assert_eq!(number(cells[4]), 8 * slot as u64, "{line}");
            Row {
                class: cells[0].into(),
                table: number(cells[1]),
                offset: cells[2].into(),
                slot,
                kind: cells[5].into(),
                function: cells[6].into(),
                name: cells[7].into(),
                defined_by: cells[9].into(),
                source: cells[10].into(),
                entry: cells[11].into(),
                end: cells[12].into(),
            }
        })
        .collect()
}

fn export(store: &Path, path: &Path) -> Vec<Row> {
    let (code, out, err) = run(store, &["vtables", path.to_str().unwrap()]);
    assert_eq!(code, Some(0), "{}: {err}", path.display());
    rows(&out)
}

fn table<'r>(all: &'r [Row], class: &str, offset: &str) -> Vec<&'r Row> {
    all.iter()
        .filter(|row| row.class == class && row.offset == offset)
        .collect()
}

/// What the C++ source and the Itanium ABI say of the tables g++ writes:
/// the virtual functions in the order of their declaration, two entries for
/// a virtual destructor, those of a base first, and a second table with a
/// thunk for the second base.
#[test]
fn every_slot_of_a_gcc_image_is_listed() {
    let scratch = fixtures::Scratch::new("vtables-elf");
    let all = export(&scratch.0.join("store"), &fixture(ELF));
    let names = |class: &str, offset: &str| -> Vec<(String, String)> {
        table(&all, class, offset)
            .iter()
            .enumerate()
            .map(|(slot, row)| {
                assert_eq!(row.slot, slot);
                (row.name.clone(), row.defined_by.clone())
            })
            .collect()
    };
    let expect = |rows: &[(&str, &str)]| -> Vec<(String, String)> {
        rows.iter()
            .map(|&(name, class)| (name.into(), class.into()))
            .collect()
    };
    assert_eq!(
        names("Circle", "0"),
        expect(&[
            ("Circle::~Circle()", "Circle"),
            ("Circle::~Circle()", "Circle"),
            ("Circle::area() const", "Circle"),
            ("Circle::name() const", "Circle"),
        ])
    );
    assert_eq!(
        names("Square", "0")[2..],
        expect(&[
            ("Square::area() const", "Square"),
            ("Shape::name() const", "Shape"),
        ])
    );
    assert_eq!(
        names("Dog", "0")[..6],
        expect(&[
            ("Dog::speak() const", "Dog"),
            ("Animal::eat(int) const", "Animal"),
            ("Animal::sleep() const", "Animal"),
            ("Animal::move(int) const", "Animal"),
            ("Animal::size() const", "Animal"),
            ("Dog::describe(int) const", "Dog"),
        ])
    );
    assert_eq!(names("Dog", "0").len(), 8);
    assert_eq!(
        names("Widget", "0"),
        expect(&[
            ("Widget::label() const", "Widget"),
            ("Widget::print() const", "Widget"),
        ])
    );
    assert_eq!(
        names("Widget", "16"),
        expect(&[("non-virtual thunk to Widget::print() const", "-")])
    );
    // The image's sized `_ZTV` symbols cover every table.
    for row in &all {
        assert_eq!(row.source, "itanium_rtti", "{row:?}");
        assert_eq!(row.entry, "observed", "{row:?}");
    }
}

/// The Microsoft ABI writes one entry for the destructor. The function
/// addresses are the words of the file at the tables. Without symbols only
/// the first slot is certain.
#[test]
fn every_slot_of_a_microsoft_abi_image_is_listed() {
    let scratch = fixtures::Scratch::new("vtables-pe");
    let all = export(&scratch.0.join("store"), &fixture(PE));
    let functions = |class: &str, offset: &str| -> Vec<u64> {
        table(&all, class, offset)
            .iter()
            .map(|row| number(&row.function) - PE_BASE)
            .collect()
    };
    assert_eq!(
        functions("Dog", "0"),
        [0x19b0, 0x19c0, 0x19e0, 0x19f0, 0x1a10, 0x1a20, 0x1a40]
    );
    assert_eq!(functions("Shape", "0"), [0x1b10, 0x1070, 0x1b30]);
    assert_eq!(functions("Widget", "0"), [0x1ba0]);
    assert_eq!(functions("Widget", "16"), [0x1bb0]);
    assert_eq!(all.len(), 37);
    let tables: BTreeSet<u64> = all.iter().map(|row| row.table).collect();
    assert_eq!(tables.len(), 15);
    for row in &all {
        assert_eq!(row.source, "msvc_rtti", "{row:?}");
        // Slot N of a second table is not the function slot N of the first
        // one is: its name says which table it is in.
        let first = table(&all, &row.class, "0");
        let other = first
            .iter()
            .any(|first| first.slot == row.slot && first.function != row.function);
        let at = match row.offset.parse::<u64>().unwrap() {
            offset if offset != 0 && other => format!("_at_{offset:#x}"),
            _ => String::new(),
        };
        assert_eq!(row.name, format!("{}::slot_{}{at}", row.class, row.slot));
        assert_eq!(row.defined_by, "-", "{row:?}");
        let entry = if row.slot == 0 {
            "observed"
        } else {
            "inferred"
        };
        assert_eq!(row.entry, entry, "{row:?}");
        assert_eq!(row.end, "inferred", "{row:?}");
    }
}

/// `tests/fixtures/vtable_export`: thunks of another library are slots, and
/// a static array of functions right after a table is not.
#[test]
fn a_table_ends_where_its_symbol_says() {
    let scratch = fixtures::Scratch::new("vtables-ends");
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/vtable_export/ends.so");
    let all = export(&scratch.0.join("store"), &path);
    let shown = |class: &str, offset: &str| -> Vec<(String, String)> {
        table(&all, class, offset)
            .iter()
            .map(|row| {
                assert_eq!(row.end, "observed", "{row:?}");
                (row.kind.clone(), row.name.clone())
            })
            .collect()
    };
    let expect = |rows: &[(&str, &str)]| -> Vec<(String, String)> {
        rows.iter()
            .map(|&(kind, name)| (kind.into(), name.into()))
            .collect()
    };
    assert_eq!(
        shown("U", "0"),
        expect(&[("code", "U::u() const"), ("code", "U::u2() const")])
    );
    assert_eq!(
        shown("Here", "0"),
        expect(&[
            ("code", "Here::first() const"),
            ("import", "_ZNK4Both3oneEv"),
            ("import", "_ZNK4Both3twoEv"),
            ("code", "Here::three() const"),
        ])
    );
    assert_eq!(
        shown("Here", "16"),
        expect(&[
            ("import", "_ZThn16_NK4Both3oneEv"),
            ("import", "_ZThn16_NK4Both3twoEv"),
            ("code", "non-virtual thunk to Here::three() const"),
        ])
    );
}

fn exported(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/vtable_export")
        .join(name)
}

/// The rows, the `# partial:` lines and the reply of `--out`.
fn full_export(scratch: &Path, path: &Path, more: &[&str]) -> (Vec<Row>, Vec<String>, Value) {
    let store = scratch.join("store");
    let file = scratch.join("all.tsv");
    let mut args = vec!["vtables", path.to_str().unwrap()];
    args.extend(more);
    args.extend(["--out", file.to_str().unwrap()]);
    let (code, reply, err) = run(&store, &args);
    assert_eq!(code, Some(0), "{}: {err}", path.display());
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::remove_file(&file).unwrap();
    let comments = text
        .lines()
        .filter(|line| line.starts_with('#'))
        .map(str::to_owned)
        .collect();
    (rows(&text), comments, serde_json::from_str(&reply).unwrap())
}

/// The last line that says what is left out, and whether the line on what
/// cannot be seen ends the output.
fn last_partial(comments: &[String]) -> (&str, bool) {
    let partial = comments
        .iter()
        .rfind(|line| line.starts_with("# partial:"))
        .map_or("", String::as_str);
    let note = comments.last().is_some_and(|line| {
        line.starts_with("# note: no symbol states the size of these tables")
            && line.contains("cannot be seen or counted")
    });
    (partial, note)
}

fn read_back<'r>(rows: impl IntoIterator<Item = &'r Row>) -> Vec<(String, String)> {
    rows.into_iter()
        .map(|row| (row.kind.clone(), row.name.clone()))
        .collect()
}

fn expected(rows: &[(&str, &str)]) -> Vec<(String, String)> {
    rows.iter()
        .map(|&(kind, name)| (kind.into(), name.into()))
        .collect()
}

/// `List<...>` of the 24 messages of `slots.cpp`, as C++ and mangled.
fn long_type() -> (String, String) {
    let name = |n| format!("A_message_type_with_a_name_long_enough_to_fill_a_symbol_{n}");
    let numbers = || (10..18).chain(20..28).chain(30..38);
    let shown: Vec<String> = numbers().map(name).collect();
    let mangled: String = numbers()
        .map(|n| format!("{}{}", name(n).len(), name(n)))
        .collect();
    (
        format!("List<{}>", shown.join(", ")),
        format!("4ListIJ{mangled}EE"),
    )
}

/// `slots.cpp`: the two entries of a destructor nobody defined are zeros at
/// the end of the table, a slot whose symbol is longer than 1024 bytes
/// is one, and a class whose base is in another library has a table for the
/// time that base is built. The same tables are there without typeinfo.
#[test]
fn slots_at_the_end_with_long_names_and_of_foreign_classes_are_listed() {
    let scratch = fixtures::Scratch::new("vtables-slots");
    let (shown, mangled) = long_type();
    assert!(mangled.len() > 1024);
    let cost = format!("Task::cost({shown} const*) const");
    let put = format!("Sink::put({shown} const*) const");
    let last = format!("_ZN6Middle4lastEPK{mangled}");
    for (file, source) in [("slots.so", "itanium_rtti"), ("slots-nortti.so", "symbol")] {
        let (all, comments, reply) = full_export(&scratch.0, &exported(file), &[]);
        // `Own` does not override `Root::root`: the offset for it, a zero
        // after `Middle`'s last function, can also be a slot.
        assert_eq!(reply["status"], "partial", "{file}: {reply}");
        assert!(
            comments
                .iter()
                .any(|line| line.contains("followed by zeros")),
            "{comments:?}"
        );
        let slots = |class: &str, offset: &str| read_back(table(&all, class, offset));
        assert_eq!(
            slots("Task", "0"),
            expected(&[
                ("pure", "__cxa_pure_virtual"),
                ("code", &cost),
                ("null", "-"),
                ("null", "-"),
            ])
        );
        assert_eq!(
            slots("Sink", "0"),
            expected(&[
                ("code", "Sink::open(int) const"),
                ("code", &put),
                ("code", "Sink::flush(int) const"),
            ])
        );
        let middle = [
            ("import", "_ZN6Middle6middleEv"),
            ("import", "plain_label"),
            ("import", last.as_str()),
        ];
        let root = [("import", "_ZN4Root4rootEv")];
        // `long b` of `Middle` is at 8, its virtual base `Root` at 16.
        assert_eq!(slots("Middle", "0"), expected(&middle));
        assert_eq!(slots("Middle", "16"), expected(&root));
        assert_eq!(
            slots("Own", "0"),
            expected(&[&middle[..], &[("code", "Own::own()")]].concat())
        );
        assert_eq!(slots("Own", "16"), expected(&root));
        assert_eq!(all.len(), 4 + 3 + 3 + 1 + 4 + 1, "{file}");
        for row in &all {
            let zeros = matches!(&*row.class, "Middle" | "Own") && row.offset == "0";
            let end = if zeros { "inferred" } else { "observed" };
            assert_eq!((&*row.source, &*row.end), (source, end), "{row:?}");
        }
    }
}

/// Without the vtables' sized symbols, words after a table that may be its
/// last slots are not listed, and the export is not called complete.
#[test]
fn doubtful_words_after_a_table_without_a_symbol_are_said() {
    let scratch = fixtures::Scratch::new("vtables-stripped");
    let (all, comments, reply) = full_export(&scratch.0, &exported("slots-stripped.so"), &[]);
    assert_eq!(reply["status"], "partial");
    // `plain_label` may be data: `Own` has more slots than are listed.
    for (class, slot, note) in [
        ("Task", ("pure", "__cxa_pure_virtual"), "zeros"),
        (
            "Own",
            ("import", "_ZN6Middle6middleEv"),
            "bound to a symbol",
        ),
    ] {
        let rows = table(&all, class, "0");
        assert_eq!(read_back(rows.iter().copied())[0], expected(&[slot])[0]);
        assert!(rows.iter().all(|row| row.end == "inferred"), "{rows:?}");
        assert!(
            comments.iter().any(|line| line.contains(note)),
            "{comments:?}"
        );
    }
    assert_eq!(table(&all, "Task", "0").len(), 2);
}

/// `names.cpp`: a type descriptor whose name is longer than 1024 bytes.
#[test]
fn a_class_with_a_long_type_name_is_listed() {
    let scratch = fixtures::Scratch::new("vtables-names");
    let (all, comments, reply) = full_export(&scratch.0, &exported("names.dll"), &[]);
    let names: Vec<String> = (0..24)
        .map(|n| format!("struct A_type_with_a_name_long_enough_to_fill_a_type_descriptor<{n}>"))
        .collect();
    let class = format!("Handler<struct List<{}>>", names.join(", "));
    let slots = table(&all, &class, "0");
    assert_eq!(slots.len(), 2, "{all:?}");
    assert!(slots.iter().all(|row| row.kind == "code"));
    assert_eq!((&reply["status"], comments.len()), (&"complete".into(), 1));
    assert!(last_partial(&comments).1, "{comments:?}");
}

/// `arrays.cpp`: the one table is stored at the start of a new object. The
/// arrays of functions are stored in a later field and on the stack: they
/// are no vtables, and are left out and counted unless asked for.
#[test]
fn an_array_of_functions_is_no_vtable() {
    let scratch = fixtures::Scratch::new("vtables-arrays");
    // A zero follows the table: nothing refers to it in arrays.so, and
    // start-up code reads it in arrays.dll.
    for (file, arrays) in [("arrays.so", 1), ("arrays.dll", 2)] {
        let path = exported(file);
        let (all, comments, reply) = full_export(&scratch.0, &path, &[]);
        let own: Vec<&Row> = all.iter().filter(|row| row.source != "msvc_rtti").collect();
        assert_eq!(own.len(), 3, "{file}: {own:?}");
        for (slot, row) in own.iter().enumerate() {
            assert_eq!(row.slot, slot);
            assert_eq!(row.table, own[0].table);
            assert_eq!(row.source, "vtable_store");
            assert_eq!((&*row.entry, &*row.end), ("inferred", "unsure"));
        }
        assert_eq!(reply["status"], "partial", "{file}");
        assert_eq!(reply["left_out"], arrays, "{file}");
        let (last, note) = last_partial(&comments);
        assert!(note, "{comments:?}");
        assert!(last.contains("--inferred"), "{last}");
        assert!(last.contains(&format!(" {arrays} ")), "{last}");
        assert!(
            comments.iter().any(|line| line.contains("RTTI")),
            "{comments:?}"
        );

        let (more, comments, reply) = full_export(&scratch.0, &path, &["--inferred"]);
        assert_eq!(reply["left_out"], Value::Null);
        assert!(comments.iter().all(|line| !line.contains("--inferred")));
        let doubtful: BTreeSet<u64> = more
            .iter()
            .filter(|row| row.source == "pointer_store")
            .map(|row| row.table)
            .collect();
        assert_eq!(doubtful.len(), arrays, "{file}");
        assert!(!doubtful.contains(&own[0].table));
        let certain: Vec<Row> = more
            .into_iter()
            .filter(|row| row.source != "pointer_store")
            .collect();
        assert_eq!(certain, all);
    }
}

/// `zeros.cpp`: zeros before a function are offsets, the header or slots.
/// The address in use tells where a table starts; without one the table is
/// listed from its first function.
#[test]
fn a_table_after_zeros_starts_where_it_is_certain() {
    let scratch = fixtures::Scratch::new("vtables-zeros");
    let (all, comments, reply) = full_export(&scratch.0, &exported("zeros-nortti.so"), &[]);
    assert_eq!(reply["status"], "partial");
    for (class, function) in [
        ("Root", "Root::first()"),
        ("Used", "Used::first()"),
        ("Kept", "Kept::first()"),
    ] {
        let rows = table(&all, class, "0");
        assert_eq!(
            read_back(rows.iter().copied()),
            expected(&[("code", function)]),
            "{class}"
        );
        assert_eq!(rows[0].entry, "observed", "{class}");
    }
    let bare = table(&all, "Bare", "0");
    assert_eq!(
        read_back(bare.iter().copied()),
        expected(&[("pure", "__cxa_pure_virtual"), ("code", "Bare::given()")])
    );
    assert!(bare.iter().all(|row| row.entry == "inferred"));
    assert!(
        comments
            .iter()
            .any(|line| line.contains(" 1 tables are listed from their first certain slot")),
        "{comments:?}"
    );
}

/// `parts.cpp`: the tables of a part built without type information, beside
/// a part with it, are counted, and `--inferred` lists them. No table takes
/// words of the next one or of the loader's list of functions.
#[test]
fn tables_without_rtti_beside_others_are_counted() {
    let scratch = fixtures::Scratch::new("vtables-parts");
    for file in ["parts.so", "parts.dll"] {
        let path = exported(file);
        let (all, comments, reply) = full_export(&scratch.0, &path, &[]);
        assert_eq!(reply["status"], "partial", "{file}");
        assert_eq!(reply["left_out"], 2, "{file}");
        let (last, note) = last_partial(&comments);
        assert!(last.contains("--inferred") && note, "{comments:?}");
        assert_eq!(table(&all, "Typed", "0").len(), 2, "{file}");
        let (more, _, _) = full_export(&scratch.0, &path, &["--inferred"]);
        let mut sizes: BTreeMap<u64, usize> = BTreeMap::new();
        for row in more
            .iter()
            .filter(|row| row.source == "pointer_store" && row.entry != "possible")
        {
            *sizes.entry(row.table).or_default() += 1;
            assert_eq!(row.entry, "inferred");
        }
        let mut sizes: Vec<usize> = sizes.into_values().collect();
        sizes.sort_unstable();
        assert_eq!(sizes, [1, 2], "{file}");
    }
}

/// `next.cpp`: a table ends where one begins whose address only data holds.
/// In a section that the program can write such tables are counted.
#[test]
fn a_table_ends_where_data_points_to_the_next() {
    let scratch = fixtures::Scratch::new("vtables-next");
    for (file, slots) in [("next.dll", 2), ("merged.dll", 1)] {
        let path = exported(file);
        let (all, comments, reply) = full_export(&scratch.0, &path, &[]);
        let typed = table(&all, "Typed", "0");
        assert_eq!(typed.len(), 2, "{file}");
        assert_eq!(reply["status"], "partial", "{file}");
        assert!(last_partial(&comments).1, "{file}: {comments:?}");
        assert!(reply["not_seen"].is_string());
        let (more, _, _) = full_export(&scratch.0, &path, &["--inferred"]);
        let mut next: BTreeMap<u64, usize> = BTreeMap::new();
        for row in more
            .iter()
            .filter(|row| row.source == "pointer_store" && row.entry != "possible")
        {
            *next.entry(row.table).or_default() += 1;
        }
        assert_eq!(reply["left_out"], next.len(), "{file}");
        let after = typed[0].table + 16;
        assert_eq!(next.get(&after), Some(&slots), "{file}: {next:x?}");
        assert_eq!(typed[0].end, "unsure", "{file}");
        assert_eq!(reply["possible_slots"], slots, "{file}");
        let possible: Vec<_> = more
            .iter()
            .filter(|row| row.class == "Typed" && row.entry == "possible")
            .map(|row| row.slot)
            .collect();
        assert_eq!(possible, (2..2 + slots).collect::<Vec<_>>(), "{file}");
    }
}

/// `inside.cpp`: the size a symbol states is certain, whatever points into
/// the table.
#[test]
fn a_pointer_into_a_sized_table_does_not_end_it() {
    let scratch = fixtures::Scratch::new("vtables-inside");
    let (all, comments, reply) = full_export(&scratch.0, &exported("inside.so"), &[]);
    assert_eq!(
        read_back(table(&all, "Typed", "0")),
        expected(&[("code", "Typed::here()"), ("code", "Typed::there()")])
    );
    assert_eq!(reply["status"], "complete");
    assert!(comments.is_empty() && reply["not_seen"].is_null());
}

/// `biased.cpp`: code uses an address inside the table of `Typed`, as g++
/// writes `array[i - 1]` with the address of `array - 8`. The slot there is
/// not lost without a word.
#[test]
fn a_function_address_behind_an_unsure_end_is_counted() {
    let scratch = fixtures::Scratch::new("vtables-biased");
    let path = exported("biased-1.so");
    let (all, comments, reply) = full_export(&scratch.0, &path, &[]);
    let typed = table(&all, "Typed", "0");
    assert_eq!(typed.len(), 3);
    assert!(typed.iter().all(|row| row.end == "unsure"));
    assert_eq!(reply["status"], "partial");
    assert_eq!(reply["slots"], 3);
    assert_eq!(reply["tables_with_unsure_end"], 1);
    assert_eq!(reply["possible_slots"], 1);
    let said = |comments: &[String]| {
        comments
            .iter()
            .any(|line| line.starts_with("# partial: 1 tables (table_end unsure)"))
    };
    assert!(said(&comments), "{comments:?}");

    // Listed, the fourth function is there, and it is still not certain.
    let (all, comments, reply) = full_export(&scratch.0, &path, &["--inferred"]);
    let typed = table(&all, "Typed", "0");
    let entries: Vec<&str> = typed.iter().map(|row| row.entry.as_str()).collect();
    assert_eq!(entries, ["inferred", "inferred", "inferred", "possible"]);
    let functions: BTreeSet<&str> = typed.iter().map(|row| row.function.as_str()).collect();
    assert_eq!(functions.len(), 4);
    assert!(!functions.contains("-"));
    assert_eq!(reply["status"], "partial");
    assert!(said(&comments), "{comments:?}");

    // The word at the address of the array itself is no function address.
    // It could still be the second one of a structure.
    let (all, _, reply) = full_export(&scratch.0, &exported("biased-0.so"), &[]);
    let typed = table(&all, "Typed", "0");
    assert_eq!(typed.len(), 4);
    assert!(typed.iter().all(|row| row.end == "unsure"));
    assert_eq!(reply["status"], "partial");
    assert_eq!(reply["possible_slots"], 0);
}

/// `indexed.cpp`: the functions of an array whose address code only adds to
/// a register are no slots of the table before it.
#[test]
fn an_array_that_code_only_indexes_ends_the_table() {
    let scratch = fixtures::Scratch::new("vtables-indexed");
    let (all, comments, reply) = full_export(&scratch.0, &exported("indexed.dll"), &[]);
    let typed = table(&all, "Typed", "0");
    assert_eq!(typed.len(), 1);
    assert_eq!(typed[0].end, "unsure");
    assert_eq!(reply["possible_slots"], 3, "{comments:?}");
    assert_eq!(reply["status"], "partial");
}

/// `beside.cpp`: what follows a table is constant data that begins with a
/// function. Code reads it straight from memory (`HOOK`), or only refers to
/// what is behind the first function and number (`PAIRS`, `NODE`).
#[test]
fn a_function_pointer_behind_a_table_is_said() {
    let scratch = fixtures::Scratch::new("vtables-beside");
    for (file, listed, possible) in [
        ("beside-HOOK.so", 2, 1),
        ("beside-HOOK.dll", 2, 1),
        // g++ -fPIC takes the address of the first pair from the GOT.
        ("beside-PAIRS.so", 2, 1),
        ("beside-PAIRS.dll", 3, 0),
        // The table has two slots. Only data refers to the member behind the
        // function, and the code gets at the function from there.
        ("beside-NODE.so", 3, 0),
        ("beside-NODE.dll", 3, 0),
    ] {
        let (all, comments, reply) = full_export(&scratch.0, &exported(file), &[]);
        let typed = table(&all, "Typed", "0");
        // Where nothing says that the third word is none of the two slots,
        // the end is not certain.
        assert_eq!(typed.len(), listed, "{file}");
        assert!(typed.iter().all(|row| row.end == "unsure"), "{file}");
        assert_eq!(reply["status"], "partial", "{file}");
        assert_eq!(reply["tables_with_unsure_end"], 1, "{file}");
        assert_eq!(reply["possible_slots"], possible, "{file}");
        assert!(
            comments
                .iter()
                .any(|line| line.contains("the last slots listed may be part of the data")),
            "{comments:?}"
        );
    }
}

/// `stream.cpp`: tables that hold only zeros are listed or counted. The
/// zeros of the two `ostream` tables before their next header can be slots or
/// offsets.
#[test]
fn construction_tables_of_zeros_are_not_dropped() {
    let scratch = fixtures::Scratch::new("vtables-stream");
    let (all, comments, reply) = full_export(&scratch.0, &exported("stream.so"), &[]);
    assert_eq!(reply["status"], "partial");
    assert!(
        comments
            .iter()
            .any(|line| line.contains(" 4 tables are followed by zeros")),
        "{comments:?}"
    );
    let own = table(&all, "Pipe", "0");
    assert_eq!(own.len(), 3);
    assert_eq!(own[2].name, "Pipe::kind()");
    // The last table of each construction group ends with the group.
    let zeros: BTreeSet<u64> = all
        .iter()
        .filter(|row| row.kind == "null")
        .map(|row| row.table)
        .collect();
    assert_eq!(zeros.len(), 3);
}

/// A relocation whose symbol cannot be read is still a slot.
#[test]
fn a_slot_whose_symbol_is_not_read_is_not_null() {
    let scratch = fixtures::Scratch::new("vtables-unread");
    let mut bytes = std::fs::read(exported("slots.so")).unwrap();
    let all = export(&scratch.0.join("store"), &exported("slots.so"));
    let middle = table(&all, "Own", "0")[0].table;
    // The R_X86_64_64 rows of the slot `plain_label` name a symbol outside
    // the symbol table.
    let slot = middle + 8;
    let row = (0..bytes.len() - 24)
        .step_by(8)
        .find(|&at| read64(&bytes, at) == slot && read64(&bytes, at + 8) & 0xffff_ffff == 1)
        .unwrap();
    put64(&mut bytes, row + 8, 0x00ff_ffff << 32 | 1);
    let path = scratch.0.join("unread.so");
    std::fs::write(&path, &bytes).unwrap();
    let (all, comments, reply) = full_export(&scratch.0, &path, &[]);
    let own = table(&all, "Own", "0");
    assert_eq!(own.len(), 4, "{own:?}");
    assert_eq!((&*own[1].kind, &*own[1].name), ("unread", "-"));
    assert_eq!(reply["status"], "partial");
    assert!(
        comments.iter().any(|line| line.contains("not read")),
        "{comments:?}"
    );
}

/// The export says of each class what `zword class` says.
#[test]
fn the_export_and_class_agree() {
    let scratch = fixtures::Scratch::new("vtables-class");
    let store = scratch.0.join("store");
    for file in [ELF, PE] {
        let path = fixture(file);
        let all = export(&store, &path);
        let classes: BTreeSet<&str> = all.iter().map(|row| row.class.as_str()).collect();
        assert!(classes.len() >= 10, "{file}: {classes:?}");
        for class in classes {
            let (code, out, err) = run(
                &store,
                &[
                    "class",
                    path.to_str().unwrap(),
                    class,
                    "--slot-limit",
                    "1024",
                ],
            );
            assert_eq!(code, Some(0), "{err}");
            let answer: Value = serde_json::from_str(&out).unwrap();
            let mut shown = Vec::new();
            for table in answer["class"]["vtables"].as_array().unwrap() {
                for slot in table["slots"].as_array().unwrap() {
                    let text = |key: &str| slot[key].as_str().map(str::to_owned);
                    shown.push((
                        number(table["address"].as_str().unwrap()),
                        table["offset"].to_string(),
                        slot["index"].as_u64().unwrap() as usize,
                        text("target").unwrap_or("-".into()),
                        text("name").or(text("import")).unwrap_or("-".into()),
                    ));
                }
            }
            let listed: Vec<_> = all
                .iter()
                .filter(|row| row.class == class)
                .map(|row| {
                    (
                        row.table,
                        row.offset.clone(),
                        row.slot,
                        row.function.clone(),
                        row.name.clone(),
                    )
                })
                .collect();
            assert_eq!(listed, shown, "{file}: {class}");
        }
    }
}

#[test]
fn out_writes_a_new_file_and_query_selects_classes() {
    let scratch = fixtures::Scratch::new("vtables-out");
    let store = scratch.0.join("store");
    let path = fixture(ELF);
    let path = path.to_str().unwrap();
    let file = scratch.0.join("tables.tsv");
    let out = file.to_str().unwrap();
    let (_, printed, _) = run(&store, &["vtables", path]);
    let (code, reply, err) = run(&store, &["vtables", path, "--out", out]);
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), printed);
    let reply: Value = serde_json::from_str(&reply).unwrap();
    assert_eq!(reply["slots"], rows(&printed).len());
    // An existing file is left as it is.
    std::fs::write(&file, "mine").unwrap();
    let (code, reply, _) = run(&store, &["vtables", path, "--out", out]);
    assert_ne!(code, Some(0));
    assert!(reply.contains("exists"), "{reply}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine");

    let (_, some, _) = run(&store, &["vtables", path, "--query", "dOG"]);
    let some = rows(&some);
    assert_eq!(some.len(), 8);
    assert!(some.iter().all(|row| row.class == "Dog"));
    let (code, none, err) = run(&store, &["vtables", path, "--query", "NoSuchClass"]);
    assert_eq!(code, Some(0));
    assert!(rows(&none).is_empty());
    assert!(err.contains("No table is of a class"), "{err}");
}

fn read32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn read64(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}

fn put32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn put64(bytes: &mut [u8], at: usize, value: u64) {
    bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
}

/// The sections of [`PE`]: `(RVA, file offset, file size)`.
const RDATA: (u32, u32, u32) = (0x2000, 4608, 2560);
const DATA: (u32, u32, u32) = (0x3000, 7168, 512);
const RELOC: (u32, u32, u32) = (0x15000, 8704, 512);
/// Zero words of `.data` in the file that no relocation writes.
const PE_FREE: u32 = 0x31c0;

fn pe_at(rva: u32) -> usize {
    [RDATA, DATA, RELOC]
        .into_iter()
        .find(|&(start, _, size)| rva >= start && rva < start + size)
        .map(|(start, file, _)| (file + rva - start) as usize)
        .expect("a mapped RVA")
}

/// The entries of the base relocation directory: file offset by the RVA of
/// the word.
fn pe_relocations(bytes: &[u8]) -> BTreeMap<u32, usize> {
    let mut found = BTreeMap::new();
    let start = RELOC.1 as usize;
    let mut at = start;
    while at < start + 148 {
        let (page, size) = (read32(bytes, at), read32(bytes, at + 4) as usize);
        for entry in (at + 8..at + size).step_by(2) {
            let word = u16::from_le_bytes([bytes[entry], bytes[entry + 1]]);
            if word >> 12 == 10 {
                found.insert(page + u32::from(word & 0xfff), entry);
            }
        }
        at += size;
    }
    found
}

/// Where the parts of one class of [`PE`] are, as RVAs.
struct Parts {
    table: u32,
    locator: u32,
    descriptor: u32,
    hierarchy: u32,
    bases: u32,
}

fn pe_parts(bytes: &[u8], all: &[Row], class: &str) -> Parts {
    let table = (table(all, class, "0")[0].table - PE_BASE) as u32;
    let locator = (read64(bytes, pe_at(table - 8)) - PE_BASE) as u32;
    let hierarchy = read32(bytes, pe_at(locator + 16));
    Parts {
        table,
        locator,
        descriptor: read32(bytes, pe_at(locator + 12)),
        hierarchy,
        bases: read32(bytes, pe_at(hierarchy + 12)),
    }
}

/// What a damaged copy must still list: the original rows, but at most so
/// many slots of `Dog`'s table, and the added `(table, functions)`.
struct Damage {
    name: &'static str,
    bytes: Vec<u8>,
    dog: usize,
    added: Option<(u64, Vec<u64>)>,
}

fn keys(all: &[Row]) -> BTreeSet<(u64, usize, String)> {
    all.iter()
        .map(|row| (row.table, row.slot, row.function.clone()))
        .collect()
}

fn check(scratch: &Path, original: &[Row], damages: Vec<Damage>) {
    for damage in damages {
        let path = scratch.join("damaged");
        std::fs::write(&path, &damage.bytes).unwrap();
        let mut found = export(&scratch.join("store"), &path);
        // A table that lost its class is still one that a constructor
        // stores or a vtable symbol covers: it is listed under no class.
        let unnamed: Vec<Row> = found
            .extract_if(.., |row| {
                row.class.starts_with("vtable_") || row.class.starts_with("typeinfo_")
            })
            .collect();
        for row in &unnamed {
            assert_eq!(damage.dog, 0, "{}: {row:?}", damage.name);
            if row.source == "vtable_store" {
                assert_eq!(row.class, format!("vtable_{:x}", row.table));
                assert_eq!(row.entry, "inferred");
            }
        }
        let dog: Vec<Row> = original
            .iter()
            .filter(|row| row.class == "Dog")
            .cloned()
            .collect();
        assert!(
            keys(&unnamed).is_subset(&keys(&dog)),
            "{}: {unnamed:?}",
            damage.name
        );
        let mut expected: BTreeSet<_> = original
            .iter()
            .filter(|row| row.class != "Dog" || row.slot < damage.dog)
            .map(|row| (row.table, row.slot, row.function.clone()))
            .collect();
        if let Some((table, functions)) = damage.added {
            for (slot, function) in functions.iter().enumerate() {
                expected.insert((table, slot, format!("0x{function:x}")));
            }
        }
        assert_eq!(keys(&found), expected, "{}", damage.name);
    }
}

#[test]
fn damaged_microsoft_class_data_gives_no_other_table() {
    let scratch = fixtures::Scratch::new("vtables-pe-damage");
    let good = std::fs::read(fixture(PE)).unwrap();
    let original = export(&scratch.0.join("store"), &fixture(PE));
    let relocations = pe_relocations(&good);
    let dog = pe_parts(&good, &original, "Dog");
    let animal = pe_parts(&good, &original, "Animal");
    let header = pe_at(dog.table - 8);
    let code = read64(&good, pe_at(dog.table));
    assert!((0..8).all(|word| {
        let rva = PE_FREE + 8 * word;
        read64(&good, pe_at(rva)) == 0 && !relocations.contains_key(&rva)
    }));
    let mut damages = Vec::new();
    let mut damage = |name, dog, change: &dyn Fn(&mut Vec<u8>)| {
        let mut bytes = good.clone();
        change(&mut bytes);
        damages.push(Damage {
            name,
            bytes,
            dog,
            added: None,
        });
    };
    // The word before the table.
    damage("locator outside the image", 0, &|b| {
        put64(b, header, PE_BASE + 0x1000_0000);
    });
    damage("locator in code", 0, &|b| put64(b, header, code));
    damage("locator word pointing to itself", 0, &|b| {
        put64(b, header, PE_BASE + u64::from(dog.table) - 8);
    });
    // The locator.
    let locator = pe_at(dog.locator);
    damage("locator's own address wrong", 0, &|b| {
        put32(b, locator + 20, 0xffff_fff0);
    });
    damage("locator as its own type descriptor", 0, &|b| {
        put32(b, locator + 12, dog.locator);
    });
    damage("type descriptor outside the image", 0, &|b| {
        put32(b, locator + 12, 0xffff_fff0);
    });
    damage("type descriptor in code", 0, &|b| {
        put32(b, locator + 12, (code - PE_BASE) as u32);
    });
    damage("hierarchy outside the image", 0, &|b| {
        put32(b, locator + 16, 0xffff_fff0);
    });
    // The hierarchy says nothing of the slots.
    let hierarchy = pe_at(dog.hierarchy);
    damage("base count 0xffffffff", 7, &|b| {
        put32(b, hierarchy + 8, u32::MAX);
    });
    damage("base array outside the image", 7, &|b| {
        put32(b, hierarchy + 12, 0xffff_fff0);
    });
    damage("a class that is its own base", 7, &|b| {
        let own = read32(b, pe_at(dog.bases));
        put32(b, pe_at(dog.bases + 4), own);
    });
    damage("two classes that are each other's base", 7, &|b| {
        let own = read32(b, pe_at(animal.bases));
        let other = read32(b, pe_at(dog.bases));
        put32(b, pe_at(PE_FREE), own);
        put32(b, pe_at(PE_FREE + 4), other);
        put32(b, pe_at(animal.hierarchy + 8), 2);
        put32(b, pe_at(animal.hierarchy + 12), PE_FREE);
    });
    // Words equal to addresses where the loader changes nothing.
    damage("numbers shaped like a table", 7, &|b| {
        put64(b, pe_at(PE_FREE), PE_BASE + u64::from(dog.locator));
        for slot in 1..4 {
            put64(b, pe_at(PE_FREE + 8 * slot), code);
        }
    });
    damage("a number after the third slot", 3, &|b| {
        let entry = relocations[&(dog.table + 24)];
        b[entry..entry + 2].copy_from_slice(&[0, 0]);
    });
    // A table whose second slot is the last word of its section.
    let last = DATA.0 + DATA.2 - 24;
    let mut bytes = good.clone();
    put64(&mut bytes, pe_at(last), PE_BASE + u64::from(dog.locator));
    put64(&mut bytes, pe_at(last + 8), code);
    put64(&mut bytes, pe_at(last + 16), code + 0x10);
    let block = RELOC.1 as usize + 148;
    put32(&mut bytes, block, DATA.0);
    put32(&mut bytes, block + 4, 16);
    for word in 0..3 {
        let entry = 0xa000 | (last + 8 * word - DATA.0) as u16;
        let at = block + 8 + 2 * word as usize;
        bytes[at..at + 2].copy_from_slice(&entry.to_le_bytes());
    }
    let pe = read32(&bytes, 60) as usize;
    put32(&mut bytes, pe + 24 + 112 + 44, 164);
    let sections = pe + 24 + 240;
    assert_eq!(&bytes[sections + 80..sections + 85], b".data");
    put32(&mut bytes, sections + 80 + 8, DATA.2);
    assert_eq!(&bytes[sections + 160..sections + 166], b".reloc");
    put32(&mut bytes, sections + 160 + 8, 164);
    damages.push(Damage {
        name: "a table up to the end of its section",
        bytes,
        dog: 7,
        added: Some((PE_BASE + u64::from(last) + 8, vec![code, code + 0x10])),
    });
    check(&scratch.0, &original, damages);

    // A type name without an end takes the names after it with it.
    let mut bytes = good.clone();
    bytes[pe_at(dog.descriptor + 16) + 4..(DATA.1 + DATA.2) as usize].fill(b'A');
    let path = scratch.0.join("endless");
    std::fs::write(&path, &bytes).unwrap();
    let found = export(&scratch.0.join("store"), &path);
    assert!(found.iter().all(|row| row.class != "Dog"));
    assert!(keys(&found).is_subset(&keys(&original)));
}

/// The dynamic relocations of [`ELF`]: file offset of the row by the
/// address it writes.
fn elf_relocations(bytes: &[u8]) -> BTreeMap<u64, usize> {
    (0x1a90..0x1a90 + 0xb88)
        .step_by(24)
        .map(|row| (read64(bytes, row), row))
        .collect()
}

#[test]
fn damaged_itanium_class_data_gives_no_other_table() {
    let scratch = fixtures::Scratch::new("vtables-elf-damage");
    let good = std::fs::read(fixture(ELF)).unwrap();
    let original = export(&scratch.0.join("store"), &fixture(ELF));
    let relocations = elf_relocations(&good);
    // `st_value` of the symbol, plus the addend, that a row writes.
    let target = |slot: u64| {
        let row = relocations[&slot];
        let info = read64(&good, row + 8);
        let symbol = 0x9b8 + 24 * (info >> 32) as usize;
        let value = if info & 0xffff_ffff == 8 {
            0
        } else {
            read64(&good, symbol + 8)
        };
        value + read64(&good, row + 16)
    };
    // As R_X86_64_RELATIVE to `value`.
    let point = |bytes: &mut Vec<u8>, slot: u64, value: u64| {
        put64(bytes, relocations[&slot] + 8, 8);
        put64(bytes, relocations[&slot] + 16, value);
    };
    let first = |class: &str| table(&original, class, "0")[0].table;
    let dog = first("Dog");
    let info = |class: &str| target(first(class) - 8);
    let code = target(dog);
    let mut damages = Vec::new();
    let mut damage = |name, dog, change: &dyn Fn(&mut Vec<u8>)| {
        let mut bytes = good.clone();
        change(&mut bytes);
        damages.push(Damage {
            name,
            bytes,
            dog,
            added: None,
        });
    };
    damage("typeinfo outside the image", 0, &|b| {
        point(b, dog - 8, 0x7fff_ffff_0000);
    });
    damage("typeinfo in code", 0, &|b| point(b, dog - 8, code));
    damage("typeinfo word pointing to itself", 0, &|b| {
        point(b, dog - 8, dog - 8);
    });
    damage("type name outside the image", 0, &|b| {
        point(b, info("Dog") + 8, 0x7fff_ffff_0000);
    });
    damage("a class that is its own base", 8, &|b| {
        point(b, info("Dog") + 16, info("Dog"));
    });
    damage("two classes that are each other's base", 8, &|b| {
        // Left's virtual base is Diamond, whose first base is Left.
        assert_eq!(target(info("Diamond") + 24), info("Left"));
        point(b, info("Left") + 24, info("Diamond"));
    });
    // The unwind table, which no relocation writes and nothing here needs.
    let free = 0x4268 + 0x400;
    damage("numbers shaped like a table", 8, &|b| {
        put64(b, free, 0);
        put64(b, free + 8, info("Dog"));
        for slot in 2..5 {
            put64(b, free + 8 * slot, code);
        }
    });
    damage("a number after the third slot", 3, &|b| {
        put64(b, relocations[&(dog + 24)] + 8, 0);
        // `.data.rel.ro` is 0x1000 further in memory than in the file.
        put64(b, (dog + 24 - 0x1000) as usize, code);
    });
    check(&scratch.0, &original, damages);

    let mut endless = good.clone();
    let name = target(info("Dog") + 8) as usize;
    assert_eq!(&endless[name..name + 5], b"3Dog\0");
    endless[name + 4..0x4268 + 0x4cc].fill(b'A');
    let mut many = good.clone();
    let diamond = (info("Diamond") - 0x1000) as usize;
    assert_eq!(read32(&many, diamond + 20), 2);
    put32(&mut many, diamond + 20, u32::MAX);
    for (bytes, name) in [(endless, "endless name"), (many, "base count")] {
        let path = scratch.0.join("damaged");
        std::fs::write(&path, &bytes).unwrap();
        let found = export(&scratch.0.join("store"), &path);
        assert!(keys(&found).is_subset(&keys(&original)), "{name}");
        if name == "endless name" {
            assert!(found.iter().all(|row| row.class != "Dog"));
        }
    }
}

/// Bits of the RTTI (locators, hierarchies, base classes, type
/// descriptors) turned over at random: a table may be lost, but no slot may
/// appear that the file does not have. With bits of the tables themselves
/// turned over too, every function is still an address in the code.
#[test]
fn flipped_rtti_bits_invent_no_slot() {
    let scratch = fixtures::Scratch::new("vtables-flips");
    let good = std::fs::read(fixture(PE)).unwrap();
    let original = keys(&export(&scratch.0.join("store"), &fixture(PE)));
    let relocations = pe_relocations(&good);
    let words: Vec<u32> = (0x2010..0x2840).chain(0x3000..PE_FREE).step_by(8).collect();
    let rtti: Vec<u32> = words
        .iter()
        .copied()
        .filter(|word| !relocations.contains_key(word))
        .collect();
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = |bound: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as usize % bound
    };
    let mut lost = 0;
    for round in 0..60 {
        let from = if round % 3 == 0 { &words } else { &rtti };
        let mut bytes = good.clone();
        for _ in 0..=round % 12 {
            let at = pe_at(from[next(from.len())]) + next(8);
            bytes[at] ^= 1 << next(8);
        }
        let path = scratch.0.join("flipped.exe");
        std::fs::write(&path, &bytes).unwrap();
        let found = export(&scratch.0.join("store"), &path);
        if round % 3 == 0 {
            for row in &found {
                let function = number(&row.function) - PE_BASE;
                assert!((0x1000..0x1000 + 3388).contains(&function), "{row:?}");
            }
        } else {
            let found = keys(&found);
            assert!(found.is_subset(&original), "round {round}");
            lost += usize::from(found != original);
        }
    }
    assert!(lost > 5, "the flips hit nothing: {lost}");
}
