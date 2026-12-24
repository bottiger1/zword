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

/// The object of `new` has the class whose table the text stores in it from
/// that store on, and its members have their names: those of the bases, of
/// the second table, of the class. The compiler stores `id` before the
/// table: there nothing says what the object is.
#[test]
fn the_object_of_new_has_its_class() {
    let dll = Fixture::typed("objects_o2.dll");
    has(
        &dll,
        "make",
        &[
            "v1->field_8 = ",
            "v1->field_0 = (uint64_t)&Square::vftable;",
            "((struct Square *)v1)->__base_1.__vftable = ",
            "((struct Square *)v1)->length = ",
            "((struct Square *)v1)->side = ",
            "((struct Square *)v1)->depth = 0",
            "((struct Square *)v1)->side;",
        ],
    );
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
        has(
            &Fixture::typed(file),
            "side_of",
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
/// The object they are given is a `Note`, and the constants are the levels
/// the source names.
#[test]
fn decorated_names_say_what_a_stack_object_is() {
    for file in ["notes_od.dll", "notes_o2.dll"] {
        let text = Fixture::typed(file).text("report", &["--no-pdb", "--readable"]);
        for part in [
            "struct shop::Note obj_",
            ", LEVEL_HIGH, \"report\", 0xb)",
            ", LEVEL_MID, \"report\", 0xe)",
            ", 0xf, LEVEL_HIGH",
            "is the function its PDB names",
        ] {
            assert!(text.contains(part), "{part} in {file}:\n{text}");
        }
    }
}

/// Whether `text` declares an object of a class of the library, not only a
/// pointer to one.
fn has_object(text: &str) -> bool {
    text.lines()
        .map(str::trim)
        .filter(|line| line.starts_with("struct shop::") && line.ends_with(';'))
        .any(|line| !line.contains('*'))
}

/// `/O2` puts the `Note` and the `Shelf<int>` in one place: the bytes are
/// neither. `/Od` gives each its own.
#[test]
fn a_place_two_objects_share_has_no_type() {
    let shared = Fixture::typed("notes_o2.dll").text("either", &["--no-pdb", "--readable"]);
    assert!(!has_object(&shared), "{shared}");
    assert!(shared.contains("Shelf<int>(") && shared.contains("Note(&frame.obj_"));
    let own = Fixture::typed("notes_od.dll").text("either", &["--no-pdb", "--readable"]);
    assert!(own.contains("struct shop::Note obj_"), "{own}");
}

/// 7 is no level. The one before a `double` is.
#[test]
fn a_constant_without_a_proven_place_has_no_name() {
    let text = Fixture::typed("notes_o2.dll").text("stray", &["--no-pdb", "--readable"]);
    assert!(text.contains("(enum shop::Level)7"), "{text}");
    assert_eq!(text.matches("LEVEL_").count(), 1, "{text}");
    assert!(text.contains("shop::post((int)v1, LEVEL_HIGH, "), "{text}");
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
            body.contains(&format!("frame.record.{member} = ")),
            "{member}:\n{text}"
        );
    }
    for pointer in ["name", "next"] {
        let line = format!("\n    frame.record.{pointer} = 0;\n");
        assert!(body.contains(&line), "{pointer}:\n{text}");
    }
    assert_eq!(body.matches("*)&frame.record").count(), 1, "{text}");
    assert!(
        body.contains("*(uint32_t*)&frame.record.level = 0;"),
        "{text}"
    );
}

/// `/O2` puts the `Box` of one branch where the other has its `Note`. The
/// constructor of the `Note` is called; `area` is given the bytes as a `Box`.
/// They are neither, and no store is to a member of the other. `/Od` gives
/// each a place.
#[test]
fn a_constructor_does_not_name_the_object_of_another_branch() {
    let shared = Fixture::typed("notes_o2.dll").text("draw", &["--no-pdb", "--readable"]);
    assert!(!has_object(&shared), "{shared}");
    for part in [".level", ".file", ".right", ".owner"] {
        assert!(!shared.contains(part), "{part}:\n{shared}");
    }
    assert!(
        shared.contains("shop::area(*(const struct shop::Box*)((uint8_t*)&frame + 0x20), 2)")
            && shared.contains("Note(&frame.obj_38, LEVEL_MID, \"draw\", 0x3d)"),
        "{shared}"
    );
    let own = Fixture::typed("notes_od.dll").text("draw", &["--no-pdb", "--readable"]);
    for part in [
        "struct shop::Note obj_",
        "frame.box.right = ",
        "frame.box.brush = 4;",
    ] {
        assert!(own.contains(part), "{part}:\n{own}");
    }
}

/// A store to one member of a union stays one store, whatever the other
/// members are: `pack` sets `word`, no `kind` and no part of a `colour`.
#[test]
fn a_store_to_a_union_is_not_split_over_its_members() {
    for (file, stores) in [
        (
            "notes_od.dll",
            &[
                "*(uint32_t*)&frame.packet.kind = 0x12345678;",
                ") = 0x20001;",
            ][..],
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

/// The `Box` of `crate` and `turns` lies where the `Note` does, on the other
/// way and in the other half of each round, and goes to `ship(const void *)`,
/// which says no type. It is no `Note` for that. What `lend` gives `ship` is
/// one: its constructor ran, and its destructor runs after.
#[test]
fn an_object_has_its_class_only_as_long_as_it_lives() {
    let dll = Fixture::typed("notes_o2.dll");
    for function in ["crate", "turns"] {
        let text = dll.text(function, &["--no-pdb", "--readable"]);
        assert!(!has_object(&text), "{function}:\n{text}");
        for part in [".level", ".file", ".line", ".text", ".right"] {
            assert!(!text.contains(part), "{part} in {function}:\n{text}");
        }
        assert!(
            text.contains("ship(&frame.obj_") && text.contains("shop::Note::Note(&frame.obj_"),
            "{function}:\n{text}"
        );
    }
    let text = dll.text("lend", &["--no-pdb", "--readable"]);
    for part in ["struct shop::Note obj_", "LEVEL_HIGH, \"lend\"", "ship("] {
        assert!(text.contains(part), "{part}:\n{text}");
    }
}

/// A `Spot` has no constructor, and `find` is the only call that takes it. In
/// `spot` and `copy` every value stored before comes to the call as it is, on
/// each way, so it is the member's. Not so where a part is stored again, where
/// a way ends without the call, where bytes of another object lie there, and
/// where a loop lies between.
#[test]
fn a_store_before_the_call_that_takes_the_object_is_a_members() {
    let dll = Fixture::typed("notes_o2.dll");
    let text = |function: &str| dll.text(function, &["--no-pdb", "--readable"]);
    let spot = text("spot");
    for part in [
        "struct shop::Spot ",
        ".kind = ",
        ".count = 2;",
        ".count = 1;",
    ] {
        assert!(spot.contains(part), "{part}:\n{spot}");
    }
    // 1.0f is moved as an integer, and is not that number.
    for part in [".y = 0x3f800000", ".y = 1065353216"] {
        let bits = spot.contains(&format!("*(uint32_t*)&local_18{part}"));
        assert!(bits || !spot.contains(part), "{spot}");
    }
    // One store of all members is not a store to the first.
    let copy = text("copy");
    assert!(copy.contains("\n    struct shop::Spot "), "{copy}");
    assert!(copy.contains("*(uint128_t*)&frame."), "{copy}");
    for function in ["change", "perhaps", "spent", "around"] {
        let text = text(function);
        assert!(text.contains("shop::find("), "{function}:\n{text}");
        assert!(!has_object(&text), "{function}:\n{text}");
        for part in [".kind", ".count", ".x ", ".y "] {
            assert!(!text.contains(part), "{part} in {function}:\n{text}");
        }
    }
}
