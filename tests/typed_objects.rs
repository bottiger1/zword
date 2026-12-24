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
