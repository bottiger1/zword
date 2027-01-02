//! `zword diff` of two builds that differ only in which data one function
//! reads or writes (`tests/fixtures/bindiff_data`, built by its build.sh):
//! another global, the same globals in the other order, a store to another
//! global, another element of a global array or member of a global struct,
//! a read-only table with another value, a table of pointers in the other
//! order, a jump table whose entry lands on another case, a writable
//! global or table that starts with another value, two writable globals
//! whose uses trade places, and large read-only tables changed far from
//! their start, two writable buffers with the same text (written, returned
//! or in a table), readers of a zero global that switch to another, and a
//! call or a table entry to another function of the same instructions,
//! and a function whose cold part alone changes (a part with its own
//! symbol, and a bare block outside every function). The changed
//! functions must never be reported identical, with names or without, and
//! no other function may be reported changed. A pair is identical only when every reference maps
//! under one conflict-free mapping of the builds; the same code with a
//! reference the mapping cannot place is `same_code`.
//! A function reached only by another's tail jump (`tests/fixtures/
//! tail_wrap`) is listed as its own function, while a part gcc names
//! `.cold`, or whose unwind entry starts in the frame of the one function
//! that enters it, is shown in its owner's row. A function that moved far
//! hides no function after it (`tests/fixtures/gap_order`): functions only
//! their place identifies pair by it.

mod common;

use std::{collections::HashMap, path::Path, process::Command};

use common::Scratch;
use object::{Object, ObjectSection, ObjectSymbol};
use serde_json::{Value, json};

const EDITS: [&str; 23] = [
    "glob", "order", "store", "elem", "member", "table", "pointers", "cases", "winit", "wtbl",
    "wswap", "big", "bigl", "wstr", "wstrr", "ptabw", "maj", "ucall", "utab", "cold", "coldb",
    "coldi", "vslot",
];

/// What a pair rests on that refers to an object of a known size.
const OBJECT_ASSUMPTION: &str = "an address at an object's start is that object's, and objects are read within their symbol size";

/// The functions an edit changes.
fn changed_by(edit: &str) -> Vec<String> {
    match edit {
        "wswap" => ["t_wswap", "u_p1", "u_p2", "u_q1", "u_q2"]
            .map(str::to_owned)
            .to_vec(),
        "maj" => ["t_maj", "r_a", "r_b", "r_c"].map(str::to_owned).to_vec(),
        // t_cold.cold is part of t_cold's code: t_cold's row shows it.
        "cold" => vec!["t_cold".to_owned()],
        "coldi" => vec!["t_coldb".to_owned()],
        "vslot" => vec!["b_two".to_owned()],
        _ => vec![format!("t_{edit}")],
    }
}

fn zword(store: &Path, args: &[&str]) -> Value {
    for _ in 0..20 {
        let output = Command::new(env!("CARGO_BIN_EXE_zword"))
            .args(args)
            .arg("--store")
            .arg(store)
            .output()
            .expect("running zword");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "{args:?} failed: {stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let value: Value =
            serde_json::from_str(stdout.trim()).unwrap_or_else(|error| panic!("{error}: {stdout}"));
        if value["status"] != "preparing" {
            return value;
        }
    }
    panic!("{args:?} is still preparing");
}

fn fixture(name: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/bindiff_data")
        .join(name)
        .to_string_lossy()
        .into_owned()
}

/// Function names by address, from the image's symbol table.
fn symbols(path: &str) -> HashMap<u64, String> {
    let bytes = std::fs::read(path).unwrap();
    let file = object::File::parse(&*bytes).unwrap();
    file.symbols()
        .filter(|symbol| symbol.kind() == object::SymbolKind::Text)
        .filter_map(|symbol| Some((symbol.address(), symbol.name().ok()?.to_owned())))
        .collect()
}

/// Function names by address, from the dynamic symbols alone.
fn dynamic_symbols(path: &str) -> HashMap<u64, String> {
    let bytes = std::fs::read(path).unwrap();
    let file = object::File::parse(&*bytes).unwrap();
    file.dynamic_symbols()
        .filter(|symbol| symbol.kind() == object::SymbolKind::Text)
        .filter_map(|symbol| Some((symbol.address(), symbol.name().ok()?.to_owned())))
        .collect()
}

/// The old names of the rows of one view, with each row's change kinds.
fn rows(
    store: &Path,
    old: &str,
    new: &str,
    view: &str,
    extra: &[&str],
    names: &HashMap<u64, String>,
) -> HashMap<String, Vec<String>> {
    let mut args = vec!["diff", old, new, "--view", view, "--limit", "256"];
    args.extend_from_slice(extra);
    let answer = zword(store, &args);
    answer["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("{answer}"))
        .iter()
        .map(|row| {
            let address = u64::from_str_radix(
                row["old"]["address"]
                    .as_str()
                    .unwrap()
                    .trim_start_matches("0x"),
                16,
            )
            .unwrap();
            let kinds = row["changes"]
                .as_array()
                .map(|kinds| {
                    kinds
                        .iter()
                        .map(|kind| kind.as_str().unwrap().to_owned())
                        .collect()
                })
                .unwrap_or_default();
            (
                names
                    .get(&address)
                    .cloned()
                    .unwrap_or_else(|| format!("{address:#x}")),
                kinds,
            )
        })
        .collect()
}

#[test]
fn a_function_that_reads_or_writes_other_data_is_never_identical() {
    let scratch = Scratch::new("bindiff-data");
    let store = scratch.0.join("store");
    for optimisation in ["O0", "O2"] {
        let old = fixture(&format!("places_{optimisation}_base.elf"));
        let names = symbols(&old);
        for edit in EDITS {
            let new = fixture(&format!("places_{optimisation}_{edit}.elf"));
            let functions = changed_by(edit);
            for extra in [&[][..], &["--no-names"][..]] {
                let case = format!("{optimisation} {edit} {extra:?}");
                let identical = rows(&store, &old, &new, "identical", extra, &names);
                let changed = rows(&store, &old, &new, "changed", extra, &names);
                for function in &functions {
                    assert!(
                        !identical.contains_key(function),
                        "{case}: {function} is reported identical"
                    );
                    // Without names, two functions of the same shape may be
                    // left unmatched instead; that claims nothing false.
                    if extra.is_empty() {
                        let kinds = changed.get(function).unwrap_or_else(|| {
                            panic!("{case}: {function} is not changed: {changed:?}")
                        });
                        assert!(!kinds.is_empty(), "{case}: {function} lists no change");
                    }
                }
                let others: Vec<&String> = changed
                    .keys()
                    .filter(|name| !functions.contains(name))
                    .collect();
                assert!(others.is_empty(), "{case}: also changed: {others:?}");
            }
        }
    }
}

#[test]
fn read_only_data_in_the_executable_segment_is_compared_by_what_it_holds() {
    let scratch = Scratch::new("bindiff-data-rodata-code");
    let store = scratch.0.join("store");
    let (base, values) = (
        fixture("rodata_code_base.so"),
        fixture("rodata_code_values.so"),
    );
    let names = symbols(&base);
    for extra in [&[][..], &["--no-names"][..]] {
        let identical = rows(&store, &base, &values, "identical", extra, &names);
        let same = rows(&store, &base, &values, "same_code", extra, &names);
        let changed = rows(&store, &base, &values, "changed", extra, &names);
        // A float constant and an entry of a table of masks change: the
        // code reads them from .rodata, which shares the segment of .text.
        for function in ["t_float", "t_table"] {
            assert!(
                !identical.contains_key(function) && !same.contains_key(function),
                "{extra:?}: {function} is not changed: {changed:?}"
            );
            if extra.is_empty() {
                assert!(changed.contains_key(function), "{function}: {changed:?}");
            }
        }
    }
}

/// The rows of one view by the old side's name, with each row's change
/// kinds.
fn rows_by_name(store: &Path, old: &str, new: &str, view: &str) -> HashMap<String, Vec<String>> {
    let answer = zword(store, &["diff", old, new, "--view", view, "--limit", "256"]);
    answer["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("{answer}"))
        .iter()
        .filter_map(|row| {
            let name = row["old"]["name"].as_str()?.to_owned();
            let kinds = row["changes"]
                .as_array()
                .map(|kinds| {
                    kinds
                        .iter()
                        .map(|kind| kind.as_str().unwrap().to_owned())
                        .collect()
                })
                .unwrap_or_default();
            Some((name, kinds))
        })
        .collect()
}

#[test]
fn an_rtti_locator_ends_with_its_own_bytes_and_a_change_beside_it_still_shows() {
    let scratch = Scratch::new("bindiff-data-rtti");
    let store = scratch.0.join("store");
    let (base, next) = (
        fixture("rtti_rdata_base.dll"),
        fixture("rtti_rdata_next.dll"),
    );
    let identical = rows_by_name(&store, &base, &next, "identical");
    let changed = rows_by_name(&store, &base, &next, "changed");
    let same_code = rows_by_name(&store, &base, &next, "same_code");
    // t_make stores the address of a virtual table, whose word before
    // points to a locator; past the locator's 24 bytes lie records that
    // change (code addresses after t_frame), which t_make never reads, so
    // it is not changed. The table runs from there through the slots the
    // base relocations patch to point into code, and each slot points to
    // a function paired the same: t_make is identical.
    assert!(
        identical.contains_key("t_make"),
        "t_make: changed {changed:?} same_code {same_code:?}"
    );
    // t_keep reads its table at an index it masks to 0..7. The image
    // gives the table no size, and an extent is taken only from a size or
    // from a switch's range check, never from a mask: the comparison cannot
    // show it read the whole of what it compares, so it is the same code.
    assert!(
        same_code.contains_key("t_keep"),
        "t_keep: changed {changed:?} identical {identical:?}"
    );
    assert!(
        identical.contains_key("t_call"),
        "t_call: changed {changed:?}"
    );
    // A table among the RTTI records, and one elsewhere, change: the code
    // that reads them shows it.
    for function in ["t_beside", "t_table"] {
        assert!(
            changed.get(function).is_some_and(|kinds| kinds
                .iter()
                .any(|kind| kind == "data" || kind == "constants")),
            "{function}: {changed:?}"
        );
    }
    assert!(changed.contains_key("t_frame"), "{changed:?}");
}

#[test]
fn a_slot_bound_by_name_holds_that_name_and_the_object_the_image_defines() {
    let scratch = Scratch::new("bindiff-data-named-slot");
    let store = scratch.0.join("store");
    let shared = fixture("named_slot_shared.so");
    let names = symbols(&shared);
    let view = |new: &str, view: &str| rows(&store, &shared, &fixture(new), view, &[], &names);
    // The record points into named_table: another module's in one build,
    // the image's own in the other. The loader binds both by that name,
    // but the image's own table is part of the image and is compared; the
    // other module's is not there to compare with it.
    assert!(
        view("named_slot_own.so", "changed").contains_key("t_info"),
        "{:?}",
        view("named_slot_own.so", "identical")
    );
    // Another table's name is another record.
    assert!(
        view("named_slot_other.so", "changed").contains_key("t_info"),
        "{:?}",
        view("named_slot_other.so", "identical")
    );
    // An image that also holds a static table of that name binds the slot
    // to one of two objects of one name: the name proves nothing, and the
    // record compares as before, by the table it points to.
    assert!(
        view("named_slot_dup.so", "changed").contains_key("t_info"),
        "{:?}",
        view("named_slot_dup.so", "identical")
    );
}

#[test]
fn an_object_the_image_defines_still_compares_behind_a_slot_bound_by_its_name() {
    let scratch = Scratch::new("bindiff-data-named-object");
    let store = scratch.0.join("store");
    let (one, two) = (fixture("named_obj_1.so"), fixture("named_obj_2.so"));
    let changed = rows_by_name(&store, &one, &two, "changed");
    // f_ind reads g_tab through a table of pointers the loader binds by
    // name, f_sp reads g_s through a pointer reached by its GOT slot; one
    // word of each object differs.
    for function in ["f_ind", "f_sp"] {
        assert!(
            changed
                .get(function)
                .is_some_and(|kinds| kinds.iter().any(|kind| kind == "data")),
            "{function}: {changed:?}"
        );
    }
    assert!(
        rows_by_name(&store, &one, &two, "identical").contains_key("f_keep"),
        "{changed:?}"
    );
}

#[test]
fn the_address_of_an_import_slot_names_the_import() {
    let scratch = Scratch::new("bindiff-data-import-slot");
    let store = scratch.0.join("store");
    // f_addr returns the address of foo's import slot in one build and of
    // bar's in the other. Each build of the first pair imports only that
    // function, so the two hold one slot at one address and the same
    // instruction; both builds of the second pair import both.
    for (pair, keep) in [("one", false), ("both", true)] {
        let (old, new) = (
            fixture(&format!("imp_slot_{pair}_1.dll")),
            fixture(&format!("imp_slot_{pair}_2.dll")),
        );
        let changed = rows_by_name(&store, &old, &new, "changed");
        assert!(
            changed
                .get("f_addr")
                .is_some_and(|kinds| kinds.iter().any(|kind| kind == "data")),
            "{pair}: {changed:?}"
        );
        if keep {
            assert!(
                rows_by_name(&store, &old, &new, "identical").contains_key("f_keep"),
                "{pair}: {changed:?}"
            );
        }
    }
}

#[test]
fn a_virtual_table_compares_by_its_slots_and_its_locator_s_content_not_where_they_lie() {
    let scratch = Scratch::new("bindiff-data-vt");
    let store = scratch.0.join("store");
    // vt_make stores the address of Shape's virtual table. Its row by the
    // edit (see vt_rdata.cpp): the class of vt_make.
    let make = |old: &str, new: &str| -> &'static str {
        let (old, new) = (fixture(old), fixture(new));
        ["identical", "same_code", "changed"]
            .into_iter()
            .find(|view| rows_by_name(&store, &old, &new, view).contains_key("vt_make"))
            .unwrap_or("none")
    };
    // Read-only data before the tables grows: the tables, the locators
    // and what they point to all move. The locator's fields are addresses
    // relative to the image base, so its bytes differ; what they lead to
    // (the type's name, its offsets, its bases) does not, nor do the slots.
    assert_eq!(make("vt_base.dll", "vt_shift.dll"), "identical");
    // A slot more, or two slots swapped: other code is reached.
    assert_eq!(make("vt_base.dll", "vt_slot.dll"), "changed");
    assert_eq!(make("vt_base.dll", "vt_order.dll"), "changed");
    // Without RTTI no locator says where a table starts; without base
    // relocations no word is known to hold an address. Neither table has
    // an extent, and equal bytes up to the next place prove nothing.
    assert_eq!(make("vt_nort_base.dll", "vt_nort_shift.dll"), "same_code");
    assert_eq!(make("vt_fixed_base.dll", "vt_fixed_shift.dll"), "same_code");
}

#[test]
fn a_virtual_table_ends_where_the_table_after_it_starts() {
    let scratch = Scratch::new("bindiff-data-vt-tail");
    let store = scratch.0.join("store");
    // The linker lays vt_after, a read-only table of function pointers,
    // right after Shape's virtual table, which vt_make stores; the edit
    // swaps two of vt_after's entries, which only vt_use reads.
    let (old, new) = (fixture("vt_tail_base.dll"), fixture("vt_tail_swap.dll"));
    let changed = rows_by_name(&store, &old, &new, "changed");
    assert!(changed.contains_key("vt_use"), "{changed:?}");
    assert!(!changed.contains_key("vt_make"), "{changed:?}");
    let identical = rows_by_name(&store, &old, &new, "identical");
    assert!(identical.contains_key("vt_make"), "{identical:?}");
}

#[test]
fn a_function_whose_chained_code_changes_and_pairs_with_nothing_is_changed() {
    // sk_sum's head has an unwind row of its own, the same bytes in both
    // builds; its loop sits in a row chained to it, changed to code that
    // nothing pairs with the old loop. The head falls into the loop and
    // names nothing of it: only the parts themselves say the function
    // changed.
    let scratch = Scratch::new("bindiff-data-chained");
    let store = scratch.0.join("store");
    let (old, new) = (fixture("chained_base.dll"), fixture("chained_edit.dll"));
    let changed = rows_by_name(&store, &old, &new, "changed");
    let kinds = changed
        .get("sk_sum")
        .unwrap_or_else(|| panic!("sk_sum is not changed: {changed:?}"));
    assert!(kinds.iter().any(|kind| kind == "cold_part"), "{kinds:?}");
    for view in ["identical", "same_code"] {
        let listed = rows_by_name(&store, &old, &new, view);
        assert!(!listed.contains_key("sk_sum"), "{view}: {listed:?}");
    }
    // sk_last's code is the same.
    let identical = rows_by_name(&store, &old, &new, "identical");
    assert!(identical.contains_key("sk_last"), "{identical:?}");
}

#[test]
fn a_function_in_the_same_slot_of_its_class_rests_on_data_not_on_its_callers() {
    // Shape::f and Ring::f have the same code over two read-only tables
    // whose extent nothing gives, so neither pairs by its exact code and
    // each is the same code at best; they pair by their callers. Each is
    // the first slot of its class's virtual table in both builds, which
    // says which function it is whatever its callers do: vt_direct and
    // vt_ring, which call them, read nothing that moved but where. Under
    // MSVC so do vt_make and vt_ring_make, which store the tables; gcc's
    // (Itanium) tables are marked alike.
    for (base, shift, identical_names) in [
        (
            "vt_slot_base.dll",
            "vt_slot_shift.dll",
            &["vt_direct", "vt_ring", "vt_make", "vt_ring_make"][..],
        ),
        (
            "vt_slot_gcc_base.so",
            "vt_slot_gcc_shift.so",
            &["vt_direct", "vt_ring"][..],
        ),
    ] {
        let scratch = Scratch::new(&format!("bindiff-data-vt-slot-{base}"));
        let store = scratch.0.join("store");
        let (old, new) = (fixture(base), fixture(shift));
        let identical = rows_by_name(&store, &old, &new, "identical");
        for name in identical_names {
            assert!(
                identical.contains_key(*name),
                "{base} {name}: {identical:?}"
            );
        }
        let answer = zword(
            &store,
            &["diff", &old, &new, "--view", "same_code", "--limit", "256"],
        );
        let slots: Vec<&Value> = answer["rows"]
            .as_array()
            .unwrap_or_else(|| panic!("{answer}"))
            .iter()
            .filter(|row| {
                row["evidence"]
                    .as_array()
                    .is_some_and(|all| all.iter().any(|one| one == "same_slot_of_class"))
            })
            .collect();
        assert_eq!(slots.len(), 2, "{base}: {answer}");
    }
}

#[test]
fn a_pointer_at_an_odd_offset_whose_low_bytes_read_as_text_is_not_text() {
    let scratch = Scratch::new("bindiff-data-packed-pointer");
    let store = scratch.0.join("store");
    // pk_take takes the address of a pointer at an odd offset of a packed
    // read-only structure, patched by a base relocation that no aligned
    // word holds. Its low bytes read as "P" and a NUL in both builds; the
    // pointer itself moves 0x10000 bytes on, into another array.
    let (old, new) = (fixture("pk_text_base.dll"), fixture("pk_text_hi.dll"));
    let identical = rows_by_name(&store, &old, &new, "identical");
    assert!(!identical.contains_key("pk_take"), "{identical:?}");
}

#[test]
fn a_table_that_begins_with_bytes_that_read_as_text_is_not_text() {
    let scratch = Scratch::new("bindiff-data-text-tail");
    let store = scratch.0.join("store");
    // Each table's first bytes read as text and a NUL in both builds;
    // what changes lies after the NUL (a later element, or the element
    // after a table whose first element alone reads as text and whose
    // other element was zero). Code reads each as a table: by index from
    // the address it takes, or in the function it passes the address to.
    for (old, new) in [
        ("text_tail_base.dll", "text_tail_next.dll"),
        ("text_tail_gcc_base.so", "text_tail_gcc_next.so"),
        ("text_tail_clang_base.so", "text_tail_clang_next.so"),
    ] {
        let identical = rows_by_name(&store, &fixture(old), &fixture(new), "identical");
        for function in ["tt_a", "tt_b", "tt_c", "tt_get", "tt_pick"] {
            assert!(
                !identical.contains_key(function),
                "{old}: {function}: {identical:?}"
            );
        }
        // The strings tt_name returns lie before a table nothing proves
        // apart from them, so they are not known to be all their place
        // holds: whatever their row says, they never show as changed.
        let changed = rows_by_name(&store, &fixture(old), &fixture(new), "changed");
        assert!(!changed.contains_key("tt_name"), "{old}: {changed:?}");
    }
}

#[test]
fn rows_of_an_array_of_fixed_width_strings_are_not_whole_text() {
    let scratch = Scratch::new("bindiff-data-text-rows");
    let store = scratch.0.join("store");
    // tr_rows and tr_short are arrays of fixed-width strings: each row is
    // text, a NUL and zeros, back to back with the next, and code takes
    // the rows by address as well as by index. The third row of each
    // changes. A row's text ends no other's: tr_name and tr_pick read
    // every row, so they are never identical; the rows that changed show
    // as changed where code takes them.
    for (old, new) in [
        ("text_rows_base.dll", "text_rows_mid.dll"),
        ("text_rows_gcc_base.so", "text_rows_gcc_mid.so"),
    ] {
        let (old, new) = (fixture(old), fixture(new));
        let identical = rows_by_name(&store, &old, &new, "identical");
        for function in ["tr_name", "tr_pick"] {
            assert!(
                !identical.contains_key(function),
                "{old}: {function}: {identical:?}"
            );
        }
        let changed = rows_by_name(&store, &old, &new, "changed");
        for function in ["tr_two", "tr_s2"] {
            assert!(
                changed.contains_key(function),
                "{old}: {function}: {changed:?}"
            );
        }
    }
}

#[test]
fn text_proven_whole_in_one_build_alone_is_unproven_not_changed() {
    let scratch = Scratch::new("bindiff-data-text-proof");
    let store = scratch.0.join("store");
    // tp_name returns text, and tp_pick a table that points to text, that
    // lie alone in a section of their own in the base build, whose end
    // ends their zeros; in the edit a float follows each, and nothing
    // proves where the text ends. No text changes, and no code: the rows
    // rest on text one build alone proves whole, so they are the same
    // code at most, and never changed.
    for (old, new) in [
        ("text_proof_gcc_base.so", "text_proof_gcc_next.so"),
        ("text_proof_clang_base.so", "text_proof_clang_next.so"),
    ] {
        let (old, new) = (fixture(old), fixture(new));
        let changed = rows_by_name(&store, &old, &new, "changed");
        let identical = rows_by_name(&store, &old, &new, "identical");
        let same_code = rows_by_name(&store, &old, &new, "same_code");
        for function in ["tp_name", "tp_pick"] {
            assert!(
                !changed.contains_key(function),
                "{old}: {function}: {changed:?}"
            );
            assert!(
                identical.contains_key(function) || same_code.contains_key(function),
                "{old}: {function}: {same_code:?}"
            );
        }
        assert!(same_code.contains_key("tp_name"), "{old}: {same_code:?}");
        // clang puts tp_other after its float, at its section's end, in
        // both builds; gcc puts the float after it in the edit.
        if old.contains("gcc") {
            assert!(same_code.contains_key("tp_pick"), "{old}: {same_code:?}");
        }
    }
}

#[test]
fn a_table_read_at_a_fixed_index_too_is_not_text() {
    let scratch = Scratch::new("bindiff-data-text-index");
    let store = scratch.0.join("store");
    // Each table's first element reads as a character and three NULs, its
    // second is zero, and its last changes. ti_get, ti_get_lea and
    // ti_get_ptr read them by index from their addresses. Code or data
    // reaches each at its third element too (ti_two loads it alone,
    // ti_rest takes its address, the pointer ti_at holds it), which says
    // where something reads, not where the table ends.
    let identical = rows_by_name(
        &store,
        &fixture("text_index_base.dll"),
        &fixture("text_index_next.dll"),
        "identical",
    );
    for function in ["ti_get", "ti_get_lea", "ti_get_ptr"] {
        assert!(
            !identical.contains_key(function),
            "{function}: {identical:?}"
        );
    }
}

#[test]
fn text_before_a_virtual_table_only_data_takes_is_text() {
    let scratch = Scratch::new("bindiff-data-text-vtable");
    let store = scratch.0.join("store");
    // tv_name's text is followed by zeros and then the virtual table of a
    // class whose one object the compiler initializes as a constant, so
    // only that object takes the table's address. Data before them grows.
    // It is the same text up to its end, which the table proves. Nothing
    // proves that an object starts with it, and what lies before it differs.
    let same_code = zword(
        &store,
        &[
            "diff",
            &fixture("text_vt_base.dll"),
            &fixture("text_vt_shift.dll"),
            "--view",
            "same_code",
            "--name-contains",
            "tv_name",
        ],
    );
    let row = &same_code["rows"][0];
    assert_eq!(row["unproven"], json!(["text_end"]), "{same_code}");
}

#[test]
fn a_pointer_after_text_in_an_image_without_relocations_is_not_text() {
    let scratch = Scratch::new("bindiff-data-packed-fixed");
    let store = scratch.0.join("store");
    // A packed read-only structure holds two characters and a pointer
    // whose low byte is zero, at offset 2, in programs the image lists no
    // base relocations for; only the pointer's second byte changes.
    for (old, new) in [
        ("packed_text_base.exe", "packed_text_next.exe"),
        ("packed_text_gcc_base", "packed_text_gcc_next"),
    ] {
        let identical = rows_by_name(&store, &fixture(old), &fixture(new), "identical");
        assert!(!identical.contains_key("pt_get"), "{old}: {identical:?}");
    }
}

#[test]
fn a_table_that_only_starts_like_an_rtti_locator_ends_as_any_other_place() {
    let scratch = Scratch::new("bindiff-data-rtti-forged");
    let store = scratch.0.join("store");
    // t's word 0 is 1 and its word 5 its own address relative to the
    // image base, but no type descriptor follows; f_t reads 64 bytes of
    // it, and the word at offset 44 differs.
    let changed = rows_by_name(
        &store,
        &fixture("rtti_forged_1.dll"),
        &fixture("rtti_forged_2.dll"),
        "changed",
    );
    assert!(changed.contains_key("f_t"), "{changed:?}");
}

#[test]
fn a_switch_table_indexed_from_the_image_base_compares_by_where_its_cases_land() {
    let scratch = Scratch::new("bindiff-data-switch-rva");
    let store = scratch.0.join("store");
    let base = fixture("switch_rva_base.dll");
    // Each edit and the functions it changes; every other function is the
    // same. swap and swapc swap two cases' bodies in the table only (a leaf
    // function and one with unwind data), two sends a case of a two-level
    // switch to another body through its table of byte indices, and shift
    // moves every function and table.
    let functions = ["f_sw", "f_two", "f_keep", "f_call", "f_leaf"];
    for (edit, changes) in [
        ("swap", &["f_sw"][..]),
        ("two", &["f_two"][..]),
        ("swapc", &["f_call"][..]),
        ("shift", &[][..]),
    ] {
        let new = fixture(&format!("switch_rva_{edit}.dll"));
        let changed = rows_by_name(&store, &base, &new, "changed");
        let identical = rows_by_name(&store, &base, &new, "identical");
        for function in functions {
            if changes.contains(&function) {
                assert!(
                    changed.contains_key(function),
                    "{edit}: {function}: {changed:?}"
                );
            } else {
                assert!(
                    identical.contains_key(function),
                    "{edit}: {function}: {changed:?}"
                );
            }
        }
    }
}

#[test]
fn a_switch_whose_base_register_lives_across_the_flow_compares_its_tables() {
    let scratch = Scratch::new("bindiff-data-switch-flow");
    let store = scratch.0.join("store");
    let base = fixture("switch_flow_base.dll");
    // Each edit and the function whose table it changes; every other
    // function is the same and must not differ.
    let functions = ["f_loop", "f_two", "f_byte", "f_two2", "g0", "g1", "g2"];
    for (edit, function) in [
        ("loop", "f_loop"),
        ("second", "f_two"),
        ("byte", "f_byte"),
        ("b", "f_two2"),
    ] {
        let new = fixture(&format!("switch_flow_{edit}.dll"));
        let changed = rows_by_name(&store, &base, &new, "changed");
        let identical = rows_by_name(&store, &base, &new, "identical");
        let same_code = rows_by_name(&store, &base, &new, "same_code");
        assert!(changed.contains_key(function), "{edit}: {changed:?}");
        for other in functions.iter().filter(|other| **other != function) {
            // The analysis does not recover f_byte's switch (its base
            // register lives across the calls of a loop and a table of
            // byte indices picks the case), so nothing bounds that table
            // of indices: unchanged, f_byte is the same code, not proven
            // identical. Nor f_loop's: the entries read while they land in
            // the function are not shown to be all its table holds.
            let view = if *other == "f_byte" || *other == "f_loop" {
                &same_code
            } else {
                &identical
            };
            assert!(view.contains_key(*other), "{edit}: {other}: {changed:?}");
        }
    }
}

#[test]
fn demangled_names_sit_beside_the_symbol_names_and_overloads_stay_apart() {
    let scratch = Scratch::new("bindiff-data-demangle");
    let store = scratch.0.join("store");
    let (base, new) = (fixture("names_base.so"), fixture("names_new.so"));
    let mut demangled: HashMap<String, String> = HashMap::new();
    for view in ["changed", "identical"] {
        let answer = zword(
            &store,
            &[
                "diff",
                &base,
                &new,
                "--view",
                view,
                "--limit",
                "256",
                "--demangle",
            ],
        );
        for row in answer["rows"].as_array().unwrap() {
            for side in ["old", "new"] {
                let Some(name) = row[side]["name"].as_str() else {
                    continue;
                };
                match row[side]["demangled"].as_str() {
                    Some(text) => {
                        demangled.insert(name.to_owned(), text.to_owned());
                    }
                    None => assert!(!name.starts_with("_Z"), "{name}: {row}"),
                }
            }
        }
        // Without the option, no row carries the field.
        let plain = zword(
            &store,
            &["diff", &base, &new, "--view", view, "--limit", "256"],
        );
        assert!(!plain.to_string().contains("\"demangled\""), "{plain}");
    }
    // ov(int) and ov(double) are two names and two texts.
    let overloads: Vec<&String> = demangled
        .iter()
        .filter(|(name, _)| name.starts_with("_Z2ov"))
        .map(|(_, text)| text)
        .collect();
    assert_eq!(overloads.len(), 2, "{demangled:?}");
    assert_ne!(overloads[0], overloads[1], "{demangled:?}");
    assert!(
        overloads.iter().all(|text| text.starts_with("ov(")),
        "{overloads:?}"
    );
}

#[test]
fn an_import_is_keyed_by_the_version_both_builds_ask_for_and_a_change_of_library_is_noted_once() {
    let scratch = Scratch::new("bindiff-data-import-version");
    let store = scratch.0.join("store");
    let a = fixture("ver_use_a.so");
    let names = symbols(&a);
    // The same library name, the imports at another version: the calls
    // through the PLT and the reads through the GOT all change.
    let b = fixture("ver_use_b.so");
    let changed = rows(&store, &a, &b, "changed", &[], &names);
    for function in ["t_call", "t_efn", "t_addr", "t_tab"] {
        assert!(changed.contains_key(function), "{function}: {changed:?}");
    }
    assert!(
        rows(&store, &a, &b, "identical", &[], &names).contains_key("t_keep"),
        "{changed:?}"
    );
    assert!(zword(&store, &["diff", &a, &b])["libraries"].is_null());
    // Another library gives the imports at the same version: the rows are
    // the same, and the summary says once which library each build needs.
    let other = fixture("ver_use_other.so");
    let identical = rows(&store, &a, &other, "identical", &[], &names);
    for function in ["t_call", "t_efn", "t_addr", "t_tab", "t_keep"] {
        assert!(
            identical.contains_key(function),
            "{function}: {identical:?}"
        );
    }
    let libraries = &zword(&store, &["diff", &a, &other])["libraries"];
    assert_eq!(
        libraries["added"],
        serde_json::json!(["libother.so"]),
        "{libraries}"
    );
    assert_eq!(
        libraries["removed"],
        serde_json::json!(["libver.so"]),
        "{libraries}"
    );
    assert_eq!(libraries["reordered"], false, "{libraries}");
    // The same library with no versions: a reference with none binds to
    // the library's default version, which neither build states, so the
    // rows are keyed by name and proven neither the same nor another, and
    // the summary lists once the imports that have a version in one build
    // only.
    let plain = fixture("ver_use_plain.so");
    let same_code = rows(&store, &a, &plain, "same_code", &[], &names);
    for function in ["t_call", "t_efn", "t_addr", "t_tab"] {
        assert!(
            same_code.contains_key(function),
            "{function}: {same_code:?}"
        );
    }
    assert!(rows(&store, &a, &plain, "identical", &[], &names).contains_key("t_keep"));
    let summary = zword(&store, &["diff", &a, &plain]);
    assert!(summary["libraries"].is_null(), "{summary}");
    let versions = &summary["import_versions"];
    assert_eq!(versions["count"], 3, "{versions}");
    let mut listed: Vec<String> = versions["imports"]
        .as_array()
        .unwrap()
        .iter()
        .map(|import| {
            assert_eq!(import["old"], serde_json::json!(["VERS_A"]), "{import}");
            assert_eq!(import["new"], serde_json::json!([""]), "{import}");
            import["name"].as_str().unwrap().to_owned()
        })
        .collect();
    listed.sort();
    assert_eq!(listed, ["efn", "ext", "tab"]);
    // Builds that both ask for versions note none.
    assert!(zword(&store, &["diff", &a, &b])["import_versions"].is_null());
}

#[test]
fn one_image_importing_a_name_at_two_versions_keys_each_call_by_its_own() {
    let scratch = Scratch::new("bindiff-data-import-two-versions");
    let store = scratch.0.join("store");
    let one = fixture("ver_two_1.so");
    let names = symbols(&one);
    // Build 1 calls ext at the new version from f and at the old from g;
    // build 2 calls the old from both, build 3 the new from both. Each
    // call is keyed by the version of the entry it goes through.
    for (other, moved, kept) in [("ver_two_2.so", "f", "g"), ("ver_two_3.so", "g", "f")] {
        let other = fixture(other);
        let changed = rows(&store, &one, &other, "changed", &[], &names);
        assert!(changed.contains_key(moved), "{other}: {changed:?}");
        let identical = rows(&store, &one, &other, "identical", &[], &names);
        for function in [kept, "k"] {
            assert!(
                identical.contains_key(function),
                "{other}: {function}: {identical:?}"
            );
        }
        // Every entry asks for a version: nothing is keyed by name alone.
        assert!(zword(&store, &["diff", &one, &other])["import_versions"].is_null());
    }
}

#[test]
fn a_call_with_no_version_leaves_the_versioned_calls_of_that_name_keyed_by_version() {
    let scratch = Scratch::new("bindiff-data-import-mixed-versions");
    let store = scratch.0.join("store");
    let (one, two) = (fixture("ver_mix_1.so"), fixture("ver_mix_2.so"));
    let names = symbols(&one);
    // f and g swap the two versions of ext they call; build 2 also calls
    // ext with no version, from h. That call is keyed by name, and the
    // swap still shows.
    let changed = rows(&store, &one, &two, "changed", &[], &names);
    for function in ["f", "g"] {
        assert!(changed.contains_key(function), "{function}: {changed:?}");
    }
    let summary = zword(&store, &["diff", &one, &two]);
    let listed = &summary["import_versions"]["imports"];
    assert_eq!(listed[0]["name"], "ext", "{summary}");
    assert_eq!(
        listed[0]["new"],
        serde_json::json!(["", "VERS_NEW", "VERS_OLD"]),
        "{summary}"
    );
}

#[test]
fn rivals_that_do_the_same_are_paired_and_a_call_to_one_compares_by_what_it_does() {
    let scratch = Scratch::new("bindiff-data-throwers");
    let store = scratch.0.join("store");
    let one = fixture("throwers_1.dll");
    // Two helpers of one shape, each throwing its own type (cl, x64): their
    // code differs only in the constructor they call and the throw
    // information they pass, which holds image-relative addresses that
    // move with the layout. g_check_first calls the first, g_check_second
    // the second. Without the throw information read for what it names,
    // nothing tells the helpers apart and neither is paired.
    let (first, second) = ("0x1800010e0", "0x180001110");
    let pairs = |new: &str, view: &str| -> Vec<(String, String, String)> {
        let answer = zword(
            &store,
            &["diff", &one, new, "--view", view, "--limit", "256"],
        );
        answer["rows"]
            .as_array()
            .unwrap_or_else(|| panic!("{answer}"))
            .iter()
            .filter_map(|row| {
                Some((
                    row["old"]["name"].as_str().unwrap_or("").to_owned(),
                    row["old"]["address"].as_str()?.to_owned(),
                    row["new"]["address"].as_str()?.to_owned(),
                ))
            })
            .collect()
    };
    // A caller whose call compares through its helper's pair: identical,
    // or the same code for its text alone. g_check_first's message lies
    // back to back with g_check_second's, which nothing proves apart from
    // it, so its text is not proven whole.
    let call_proven = |new: &str, caller: &str| {
        if pairs(new, "identical")
            .iter()
            .any(|(name, _, _)| name == caller)
        {
            return true;
        }
        let answer = zword(
            &store,
            &["diff", &one, new, "--view", "same_code", "--limit", "256"],
        );
        answer["rows"].as_array().is_some_and(|rows| {
            rows.iter().any(|row| {
                row["old"]["name"] == caller && row["unproven"] == serde_json::json!(["text_end"])
            })
        })
    };
    // Build 2 moves the data while the code stays the same: each helper
    // pairs with its own, and the callers' calls compare through them.
    // (The helpers themselves are not shown identical: the copy
    // constructors their throw information names are rivals that set
    // other tables.)
    let two = fixture("throwers_2.dll");
    let identical = pairs(&two, "identical");
    let mut paired = identical.clone();
    paired.extend(pairs(&two, "changed"));
    paired.extend(pairs(&two, "same_code"));
    for helper in [first, second] {
        assert!(
            paired
                .iter()
                .any(|(_, old, new)| old == helper && new == helper),
            "{helper}: {paired:?}"
        );
    }
    for caller in ["g_check_first", "g_check_second"] {
        assert!(call_proven(&two, caller), "{caller}: {identical:?}");
    }
    // Build 3 has the first helper throw another type of the same shape:
    // the type's name tells the helpers apart, so the first pairs with its
    // own and is changed. g_check_first's code is the same and its call
    // compares through that pair, whose row shows the change.
    let three = fixture("throwers_3.dll");
    let mut same = pairs(&three, "identical");
    same.extend(pairs(&three, "same_code"));
    assert!(!same.iter().any(|(_, old, _)| old == first), "{same:?}");
    assert!(
        pairs(&three, "changed")
            .iter()
            .any(|(_, old, new)| old == first && new == first),
        "{same:?}"
    );
    assert!(call_proven(&three, "g_check_first"), "{same:?}");
}

#[test]
fn a_call_into_rivals_that_all_do_the_same_runs_the_same_code() {
    let scratch = Scratch::new("bindiff-data-twins");
    let store = scratch.0.join("store");
    for optimisation in ["O0", "O2"] {
        let old = fixture(&format!("twins_{optimisation}_base.elf"));
        let names = symbols(&old);
        let view = |edit: &str, view: &str| {
            let new = fixture(&format!("twins_{optimisation}_{edit}.elf"));
            rows(&store, &old, &new, view, &["--no-names"], &names)
        };
        // Without names ma and mb stay rivals; both do the same, so
        // whichever the table gives t_twin, the same code runs.
        let unmatched = zword(
            &store,
            &[
                "diff",
                &old,
                &fixture(&format!("twins_{optimisation}_move.elf")),
                "--no-names",
                "--view",
                "unmatched",
            ],
        );
        assert_eq!(
            unmatched["counts"]["ambiguous_groups"], 1,
            "{optimisation}: {unmatched}"
        );
        let identical = view("move", "identical");
        assert!(
            identical.contains_key("t_twin"),
            "{optimisation}: {identical:?}"
        );
        // mb now does something else: which one t_twin reaches matters.
        let identical = view("differ", "identical");
        let same = view("differ", "same_code");
        assert!(
            !identical.contains_key("t_twin") && !same.contains_key("t_twin"),
            "{optimisation}: {identical:?} {same:?}"
        );
    }
}

#[test]
fn an_import_thunk_pairs_only_with_a_thunk_of_the_same_import() {
    // g calls x_b in build 1 and x_c in build 2; the stub or thunk each
    // calls holds the same bytes at the same place, but jumps through the
    // slot of another import. f calls x_a in both.
    for (ext, a, b, c) in [
        ("so", "x_a@plt", "x_b@plt", "x_c@plt"),
        ("dll", "x_a", "x_b", "x_c"),
    ] {
        let scratch = Scratch::new(&format!("bindiff-data-plt-pair-{ext}"));
        let store = scratch.0.join("store");
        let (one, two) = (
            fixture(&format!("plt_pair_1.{ext}")),
            fixture(&format!("plt_pair_2.{ext}")),
        );
        let names = |view: &str| -> Vec<(String, String)> {
            let answer = zword(
                &store,
                &[
                    "diff",
                    &one,
                    &two,
                    "--view",
                    view,
                    "--limit",
                    "256",
                    "--show-runtime",
                ],
            );
            answer["rows"]
                .as_array()
                .unwrap_or_else(|| panic!("{answer}"))
                .iter()
                .map(|row| {
                    let name = |side: &str| {
                        row[side]["name"]
                            .as_str()
                            .or(row["name"].as_str())
                            .unwrap_or_default()
                            .to_owned()
                    };
                    (name("old"), name("new"))
                })
                .collect()
        };
        let mut pairs = names("identical");
        pairs.extend(names("changed"));
        pairs.extend(names("same_code"));
        for (old, new) in &pairs {
            assert!(
                (old == b) == (new == b) && (old == c) == (new == c),
                "{ext}: {old} paired with {new}: {pairs:?}"
            );
        }
        assert!(
            pairs.iter().any(|(old, new)| old == a && new == a),
            "{ext}: {pairs:?}"
        );
        assert!(
            names("changed").iter().any(|(old, _)| old == "g"),
            "{ext}: {pairs:?}"
        );
        let removed = names("removed");
        assert!(
            removed.iter().any(|(old, _)| old == b),
            "{ext}: {removed:?}"
        );
        let added = names("added");
        assert!(added.iter().any(|(_, new)| new == c), "{ext}: {added:?}");
    }
}

/// Every row of `view` as (old name, old address, new name, new address),
/// absent sides empty and zero.
fn plt_rows(store: &Path, one: &str, two: &str, view: &str) -> Vec<(String, u64, String, u64)> {
    let args = ["diff", one, two, "--view", view, "--limit", "256"];
    let answer = zword(store, &[&args[..], &["--show-runtime"]].concat());
    answer["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("{answer}"))
        .iter()
        .map(|row| {
            let side = |side: &str| {
                let name = row[side]["name"]
                    .as_str()
                    .or(row["name"].as_str())
                    .unwrap_or_default()
                    .to_owned();
                let address = row[side]["address"]
                    .as_str()
                    .or(row["address"].as_str())
                    .and_then(|text| u64::from_str_radix(text.trim_start_matches("0x"), 16).ok())
                    .unwrap_or_default();
                (name, address)
            };
            let (old, new) = (side("old"), side("new"));
            (old.0, old.1, new.0, new.1)
        })
        .collect()
}

/// The pairs of the identical, changed and same-code views.
fn plt_pairs(store: &Path, one: &str, two: &str) -> Vec<(String, u64, String, u64)> {
    let mut pairs = plt_rows(store, one, two, "identical");
    pairs.extend(plt_rows(store, one, two, "changed"));
    pairs.extend(plt_rows(store, one, two, "same_code"));
    pairs
}

#[test]
fn a_lazy_plt_entry_pairs_only_with_the_entry_of_the_same_import() {
    // Beside .plt.sec (ld.bfd, objects built for IBT) and in ld.lld's IBT
    // PLT, the lazy-binding entries (push N, jump to the header) stand
    // apart from the stubs and have no name. Each binds the import of row
    // N of .rela.plt, whose slot holds the entry's address until the
    // loader binds it. g calls x_b in build 1 and x_c in build 2; f calls
    // x_a in both. The entries, by address, and the imports they bind
    // (from the fixtures' .rela.plt and .got.plt). In plt_def_ibt the
    // functions are the library's own exports (d_a, d_b, d_c), which its
    // calls reach through the PLT since another module may interpose them:
    // each entry binds the slot of one of them, as an import's entry does.
    type Entries = [(u64, &'static str); 2];
    let cases: [(&str, Entries, Entries); 3] = [
        (
            "plt_pair_ibt",
            [(0x1010, "x_a"), (0x1020, "x_b")],
            [(0x1010, "x_c"), (0x1020, "x_a")],
        ),
        (
            "plt_pair_lld",
            [(0x1450, "x_a"), (0x1460, "x_b")],
            [(0x1450, "x_a"), (0x1460, "x_c")],
        ),
        (
            "plt_def_ibt",
            [(0x1010, "d_b"), (0x1020, "d_a")],
            [(0x1010, "d_c"), (0x1020, "d_a")],
        ),
    ];
    for (stem, old_entries, new_entries) in cases {
        let (a, b, c) = match stem {
            "plt_def_ibt" => ("d_a", "d_b", "d_c"),
            _ => ("x_a", "x_b", "x_c"),
        };
        let scratch = Scratch::new(&format!("bindiff-data-{stem}"));
        let store = scratch.0.join("store");
        let (one, two) = (
            fixture(&format!("{stem}_1.so")),
            fixture(&format!("{stem}_2.so")),
        );
        let import = |entries: &Entries, address: u64| {
            entries
                .iter()
                .find(|(at, _)| *at == address)
                .map(|(_, import)| *import)
        };
        let pairs = plt_pairs(&store, &one, &two);
        for (_, old, _, new) in &pairs {
            let (left, right) = (import(&old_entries, *old), import(&new_entries, *new));
            assert!(
                left == right,
                "{stem}: {old:#x} ({left:?}) paired with {new:#x} ({right:?}): {pairs:?}"
            );
        }
        let at = |entries: &Entries, name: &str| {
            entries
                .iter()
                .find(|(_, import)| *import == name)
                .map(|(at, _)| *at)
                .unwrap()
        };
        assert!(
            pairs
                .iter()
                .any(|(_, old, _, new)| *old == at(&old_entries, a) && *new == at(&new_entries, a)),
            "{stem}: {pairs:?}"
        );
        let removed = plt_rows(&store, &one, &two, "removed");
        assert!(
            removed
                .iter()
                .any(|(_, old, _, _)| *old == at(&old_entries, b)),
            "{stem}: {removed:?}"
        );
        let added = plt_rows(&store, &one, &two, "added");
        assert!(
            added
                .iter()
                .any(|(_, _, _, new)| *new == at(&new_entries, c)),
            "{stem}: {added:?}"
        );
    }
}

#[test]
fn a_call_through_a_slot_of_the_image_s_own_export_compares_by_what_it_binds() {
    // c_f calls the library's own export o_f through the PLT (ld.bfd's
    // .plt.sec for IBT, and a lazy .plt) or, built with -fno-plt, through
    // the GOT. In build 2, o_f is an import of the same name (ibt, lazy),
    // or the export moves from version node V1 to V2 (ver, nopltver): the
    // call's bytes are the same, but it reaches another function. c_g
    // calls o_g, which no build changes.
    for stem in [
        "own_call_ibt",
        "own_call_lazy",
        "own_call_ver",
        "own_call_nopltver",
    ] {
        let scratch = Scratch::new(&format!("bindiff-data-{stem}"));
        let store = scratch.0.join("store");
        let (one, two) = (
            fixture(&format!("{stem}_1.so")),
            fixture(&format!("{stem}_2.so")),
        );
        let identical = rows_by_name(&store, &one, &two, "identical");
        let changed = rows_by_name(&store, &one, &two, "changed");
        assert!(
            changed
                .get("c_f")
                .is_some_and(|kinds| kinds.iter().any(|kind| kind == "call_targets")),
            "{stem}: identical {identical:?} changed {changed:?}"
        );
        assert!(
            identical.contains_key("c_g"),
            "{stem}: identical {identical:?} changed {changed:?}"
        );
    }
}

#[test]
fn an_import_with_a_version_in_one_build_only_is_proven_neither_the_same_nor_another() {
    let status = |one: &str, two: &str| {
        let scratch = Scratch::new(&format!("bindiff-data-{one}-{two}"));
        let store = scratch.0.join("store");
        let (one, two) = (fixture(one), fixture(two));
        let mut status = HashMap::new();
        for view in ["identical", "same_code", "changed"] {
            for (name, _) in rows_by_name(&store, &one, &two, view) {
                status.insert(name, view);
            }
        }
        status
    };
    let check = |one: &str, two: &str, names: &[&str], expected: &'static str| {
        let rows = status(one, two);
        for name in names {
            assert_eq!(
                rows.get(*name),
                Some(&expected),
                "{one} {two} {name}: {rows:?}"
            );
        }
    };
    // The same library source, linked with no version (n), in version node
    // V1 (v1), or with all but i_y moved to V2 (v2). An unversioned
    // reference binds to the default version, or to a library with none,
    // and the image does not say which; a V1 reference binds to V1. So the
    // code that reaches the import, in any way, is the same code at best:
    // a call, a tail call, a read of the slot by mov, cmp or test, a read
    // of the variable and of the thread-local one.
    let moved = [
        "c_x", "t_x", "r_x", "q_x", "s_x", "c_w", "g_d", "g_a", "g_t",
    ];
    let kept = ["c_y", "r_y"];
    for mode in ["plt", "lazy", "noplt"] {
        let build = |version: &str| format!("imp_ver_{mode}_{version}.so");
        let (n, v1, v2) = (build("n"), build("v1"), build("v2"));
        for (one, two) in [(&n, &v1), (&v1, &n), (&v2, &n)] {
            check(one, two, &moved, "same_code");
            check(one, two, &kept, "same_code");
            check(one, two, &["k"], "identical");
        }
        // Another version is another symbol, and an equal one the same;
        // so is the name at no version in both builds.
        check(&v1, &v2, &moved, "changed");
        check(&v1, &v2, &kept, "identical");
        check(&v1, &v2, &["k"], "identical");
        for same in [&n, &v1] {
            check(same, same, &moved, "identical");
            check(same, same, &kept, "identical");
        }
        // The image defines what it imported: not a matter of versions.
        for one in [&n, &v1] {
            check(one, &build("d"), &["c_x"], "changed");
        }
    }
    // The stub of such an import is the same code too, where the code goes
    // through one.
    for mode in ["plt", "lazy"] {
        check(
            &format!("imp_ver_{mode}_n.so"),
            &format!("imp_ver_{mode}_v1.so"),
            &["i_x@plt", "i_y@plt"],
            "same_code",
        );
    }
}

#[test]
fn a_copied_variable_and_a_stub_s_address_compare_by_the_version_of_the_import() {
    // A program with a fixed base names the copy the loader makes of an
    // imported variable (a COPY relocation gives its name and version) and
    // takes the address of an import as that of its stub, in code and in
    // its own tables. The bytes are the same for any version, and what they
    // name is as for a slot.
    let readers = ["d_r", "d_a", "a_m", "r_x", "q_x", "t_x", "t_d"];
    for symbols in ["sym", "strip"] {
        let build = |version: &str| fixture(&format!("imp_exe_{symbols}_{version}"));
        // The functions' addresses are the same in every build of a kind
        // (the stripped ones have no names).
        let names = self::symbols(&fixture("imp_exe_sym_v1"));
        let check = |one: &str, two: &str, functions: &[&str], view: &str| {
            let scratch = Scratch::new(&format!("bindiff-data-{symbols}-{one}-{two}"));
            let store = scratch.0.join("store");
            let found = rows(&store, &build(one), &build(two), view, &[], &names);
            for function in functions {
                assert!(
                    found.contains_key(*function),
                    "{symbols} {one} {two} {function} not {view}: {found:?}"
                );
            }
        };
        for (one, two) in [("n", "v1"), ("v1", "n"), ("n", "v2")] {
            check(one, two, &readers, "same_code");
            check(one, two, &["k"], "identical");
        }
        // Of the functions that only return an address, nothing but the
        // names tells which is which once each address is another.
        let told = if symbols == "sym" {
            &readers[..]
        } else {
            &["d_r", "a_m", "q_x"]
        };
        check("v1", "v2", told, "changed");
        check("v1", "v2", &["k"], "identical");
        check("v1", "v1", &readers[..5], "identical");
    }
}

/// The status of every function two fixtures share, by its name.
fn statuses(one: &str, two: &str) -> HashMap<String, &'static str> {
    let scratch = Scratch::new(&format!("bindiff-data-{one}-{two}"));
    let store = scratch.0.join("store");
    let (one, two) = (fixture(one), fixture(two));
    let mut status = HashMap::new();
    for view in ["identical", "same_code", "changed"] {
        for (name, _) in rows_by_name(&store, &one, &two, view) {
            status.insert(name, view);
        }
    }
    status
}

#[test]
fn an_address_outside_a_copied_variable_is_not_proven_when_its_version_changed() {
    // u_end and u_left use the end of e_points, which is the end of the
    // image, and u_table a table that holds it; u_back compares against an
    // address before e_records, in data of the program's own; u_below,
    // u_above and u_far index e_table from an address below the image's
    // data, past the image, and far past it. v1 and v2 have the same code
    // at the same addresses, so only the version of the copy differs.
    let outside = [
        "u_end", "u_left", "u_table", "u_back", "u_below", "u_above", "u_far",
    ];
    let of = |one: &str, two: &str| statuses(&format!("imp_end_{one}"), &format!("imp_end_{two}"));
    let found = of("v1", "v2");
    for name in outside {
        assert!(
            matches!(found.get(name), Some(&("same_code" | "changed"))),
            "v1 v2 {name}: {found:?}"
        );
    }
    for name in ["k_none", "k_own"] {
        assert_eq!(found.get(name), Some(&"identical"), "{name}: {found:?}");
    }
    for (one, two) in [("n", "v1"), ("v1", "n"), ("n", "v2")] {
        let found = of(one, two);
        for name in outside {
            assert_ne!(
                found.get(name),
                Some(&"identical"),
                "{one} {two} {name}: {found:?}"
            );
        }
        for name in ["k_none", "k_own"] {
            assert_eq!(found.get(name), Some(&"identical"), "{name}: {found:?}");
        }
    }
    // The same versions, or none, on both sides prove what they did.
    for build in ["n", "v1", "v2"] {
        let found = of(build, build);
        for name in ["u_end", "u_left", "u_table", "u_back", "k_none"] {
            assert_eq!(
                found.get(name),
                Some(&"identical"),
                "{build} {name}: {found:?}"
            );
        }
    }
}

#[test]
fn no_constant_folded_into_a_copied_variable_makes_its_address_proven() {
    // The displacement or immediate of each f_ function is the address of a
    // copied variable less a constant: negative, zero, small enough for one
    // byte, as small as a field's offset, or below any address. The builds
    // hold the same numbers, so only the version of the copy differs.
    let folded = [
        "f_negative",
        "f_0xc620",
        "f_0x100",
        "f_0x10",
        "f_0",
        "f_minus_0x10",
        "f_0_taken",
        "f_0x40_taken",
        "f_field_0x90",
        "f_field_0x10",
        "f_field_minus_0x90",
        "f_store",
        "f_taken",
        "f_call",
        "f_added",
        "f_compared",
    ];
    // Small numbers, near fields and places in the function's own frame are
    // not such addresses. (k_frame_pointer indexes its array at more than a
    // byte's distance from RBP, and an index may be a distance from there.)
    let own = ["k_small", "k_minus_one", "k_scaled", "k_frame"];
    for (one, two) in [("v1", "v2"), ("n", "v1"), ("v1", "n"), ("n", "v2")] {
        let found = statuses(&format!("imp_fold_{one}"), &format!("imp_fold_{two}"));
        for name in folded {
            assert!(
                matches!(found.get(name), Some(&("same_code" | "changed"))),
                "{one} {two} {name}: {found:?}"
            );
        }
        for name in own {
            assert_eq!(
                found.get(name),
                Some(&"identical"),
                "{one} {two} {name}: {found:?}"
            );
        }
    }
    // The same versions, or none, on both sides prove what they did.
    for build in ["n", "v1", "v2"] {
        let found = statuses(&format!("imp_fold_{build}"), &format!("imp_fold_{build}"));
        for name in ["f_negative", "f_0", "f_field_0x90", "f_added", "k_small"] {
            assert_eq!(
                found.get(name),
                Some(&"identical"),
                "{build} {name}: {found:?}"
            );
        }
    }
}

#[test]
fn a_copied_variable_folded_beside_the_stack_register_or_below_zero_is_not_proven() {
    // exe: d_rest, d_rest_frame and d_sum add e_bytes less a constant to an
    // address in their own frame, so the sum stands beside RSP or RBP. pie
    // and rip: d_sum, d_number and d_word take a RIP-relative address below
    // zero. The code names e_bytes in every one.
    let folded = ["d_rest", "d_rest_frame", "d_sum", "d_number", "d_word"];
    // Places at constant offsets in a large frame, and an argument on the
    // stack.
    let own = ["k_places", "k_places_frame", "k_arguments", "find"];
    for kind in ["exe", "pie", "rip"] {
        let of = |one: &str, two: &str| {
            statuses(
                &format!("imp_dist_{kind}_{one}"),
                &format!("imp_dist_{kind}_{two}"),
            )
        };
        for (one, two) in [("v1", "v2"), ("n", "v1"), ("v1", "n"), ("n", "v2")] {
            let found = of(one, two);
            for name in folded {
                assert!(
                    matches!(found.get(name), Some(&("same_code" | "changed"))),
                    "{kind} {one} {two} {name}: {found:?}"
                );
            }
            for name in own {
                assert_eq!(
                    found.get(name),
                    Some(&"identical"),
                    "{kind} {one} {two} {name}: {found:?}"
                );
            }
        }
        // The same versions, or none, on both sides prove what they did.
        for build in ["n", "v1", "v2"] {
            let found = of(build, build);
            for name in ["d_rest", "d_number", "d_word", "k_places"] {
                assert_eq!(
                    found.get(name),
                    Some(&"identical"),
                    "{kind} {build} {name}: {found:?}"
                );
            }
        }
    }
}

#[test]
fn two_versions_of_a_copied_variable_that_changed_places_are_told_apart() {
    // Each program copies vers@V1 and vers@V2; t_far reads one of them in a,
    // the other in b, through the same number.
    let found = statuses("imp_two_a", "imp_two_b");
    for name in ["t_far", "t_near"] {
        assert!(
            matches!(found.get(name), Some(&("same_code" | "changed"))),
            "{name}: {found:?}"
        );
    }
    assert_eq!(found.get("k_none"), Some(&"identical"), "{found:?}");
    let found = statuses("imp_two_a", "imp_two_a");
    assert_eq!(found.get("t_far"), Some(&"identical"), "{found:?}");
}

#[test]
fn copies_a_version_reorders_leave_their_readers_unproven_not_changed() {
    // GNU ld orders the copies by a hash of their names, the version
    // included. Each function reads one array, from its start, from its
    // end or up to its end, where another array starts in one build and
    // none, or yet another, in the other.
    let arrays = ["first", "second", "third", "fourth", "fifth"];
    for kind in ["exe", "pie"] {
        let of = |one: &str, two: &str| {
            statuses(
                &format!("imp_many_{kind}_{one}"),
                &format!("imp_many_{kind}_{two}"),
            )
        };
        for (one, two) in [("n", "v1"), ("v1", "n"), ("n", "v2")] {
            let found = of(one, two);
            for array in arrays {
                for form in ["sum", "all", "tot"] {
                    let name = format!("{form}_{array}");
                    assert_eq!(
                        found.get(&name),
                        Some(&"same_code"),
                        "{kind} {one} {two} {name}: {found:?}"
                    );
                }
            }
        }
        let (changed, same) = (of("v1", "v2"), of("v1", "v1"));
        for array in arrays {
            for form in ["sum", "all", "tot"] {
                let name = format!("{form}_{array}");
                assert_ne!(
                    changed.get(&name),
                    Some(&"identical"),
                    "{kind} {name}: {changed:?}"
                );
                assert_eq!(
                    same.get(&name),
                    Some(&"identical"),
                    "{kind} {name}: {same:?}"
                );
            }
        }
    }
}

#[test]
fn a_got_slot_of_the_image_s_own_export_proves_a_reference_only_bound_alike() {
    // Built with -fno-plt, c_f and c_g call the library's own exports o_f
    // and o_g through GOT slots, c_r takes o_f's address from its slot,
    // and c_n reads the variable o_n through its slot. Every build has the
    // same code at the same addresses; the slots' relocations differ.
    let status = |one: &str, two: &str| {
        let scratch = Scratch::new(&format!("bindiff-data-{one}-{two}"));
        let store = scratch.0.join("store");
        let (one, two) = (fixture(one), fixture(two));
        let mut status = HashMap::new();
        for view in ["identical", "same_code", "changed"] {
            for (name, _) in rows_by_name(&store, &one, &two, view) {
                status.insert(name, view);
            }
        }
        status
    };
    // Each slot names the same symbol at no version in both builds (o_f's
    // body changes): bound alike, so every reader is identical.
    let both = status("own_got_np_1.so", "own_got_np_2.so");
    for name in ["c_f", "c_g", "c_r", "c_n"] {
        assert_eq!(both.get(name), Some(&"identical"), "{name}: {both:?}");
    }
    // The same source with a version script: o_f@@V1 against o_f. An
    // unversioned reference and a versioned one are not looked up alike,
    // so no reader is proven the same, nor another.
    for (one, two) in [
        ("own_got_np_1.so", "own_got_ver_1.so"),
        ("own_got_ver_1.so", "own_got_np_1.so"),
    ] {
        let rows = status(one, two);
        for name in ["c_f", "c_g", "c_r", "c_n"] {
            assert_eq!(
                rows.get(name),
                Some(&"same_code"),
                "{one} {two} {name}: {rows:?}"
            );
        }
    }
    // Bound to its own definitions (-Bsymbolic, RELATIVE slots) against
    // slots another module may interpose (GLOB_DAT): neither.
    for (one, two) in [
        ("own_got_np_1.so", "own_got_bsym_1.so"),
        ("own_got_bsym_1.so", "own_got_np_1.so"),
    ] {
        let rows = status(one, two);
        for name in ["c_f", "c_g", "c_r", "c_n"] {
            assert_eq!(
                rows.get(name),
                Some(&"same_code"),
                "{one} {two} {name}: {rows:?}"
            );
        }
    }
    // o_f and o_n move from version node V1 to V2: the slots bind other
    // symbols, so their readers are changed; c_g's o_g stays in V1.
    let moved = status("own_got_ver_1.so", "own_got_ver_2.so");
    for name in ["c_f", "c_r", "c_n"] {
        assert_eq!(moved.get(name), Some(&"changed"), "{name}: {moved:?}");
    }
    assert_eq!(moved.get("c_g"), Some(&"identical"), "{moved:?}");
}

#[test]
fn every_read_of_a_slot_of_the_image_s_own_export_compares_by_what_it_binds() {
    // GCC reads such a slot as an operand of whatever uses the address:
    // cmp, and, sub, add, push, movq, movhps, vmovq, vpinsrq, vmovddup, and
    // a mov of the low 4 bytes. The code of every build has the same bytes;
    // only what the loader puts in the slots differs, so each reader
    // compares as the plain mov of the slot does.
    let forms = [
        "cmp", "pair", "push", "and", "test", "low", "cmpd", "subd", "addd", "paird",
    ];
    for build in ["o2", "v3"] {
        let status = |one: &str, two: &str| {
            let scratch = Scratch::new(&format!("bindiff-data-read-{build}-{one}-{two}"));
            let store = scratch.0.join("store");
            let one = fixture(&format!("own_read_{build}_{one}.so"));
            let two = fixture(&format!("own_read_{build}_{two}.so"));
            let mut status = HashMap::new();
            for view in ["identical", "same_code", "changed"] {
                for (name, _) in rows_by_name(&store, &one, &two, view) {
                    status.insert(name, view);
                }
            }
            status
        };
        let mut moved: Vec<String> = forms.iter().map(|form| format!("r_{form}_f")).collect();
        moved.extend(["r_two_f".to_owned(), "r_twod_f".to_owned()]);
        let kept: Vec<String> = forms.iter().map(|form| format!("r_{form}_g")).collect();
        let check = |one: &str, two: &str, names: &[String], expected: &str| {
            let rows = status(one, two);
            for name in names {
                assert_eq!(
                    rows.get(name),
                    Some(&expected),
                    "{build} {one} {two} {name}: {rows:?}"
                );
            }
        };
        let all: Vec<String> = moved.iter().chain(&kept).cloned().collect();
        // One build against itself: the slots bind alike.
        check("np", "np", &all, "identical");
        check("ver_1", "ver_1", &all, "identical");
        // o_f and o_n move from V1 to V2; o_g and o_m stay.
        check("ver_1", "ver_2", &moved, "changed");
        check("ver_1", "ver_2", &kept, "identical");
        // A version on one side only, and GLOB_DAT against RELATIVE:
        // neither the same nor another.
        for (one, two) in [
            ("np", "ver_1"),
            ("ver_1", "np"),
            ("np", "bsym"),
            ("bsym", "np"),
        ] {
            check(one, two, &all, "same_code");
        }
    }
}

#[test]
fn an_exported_indirect_function_compares_by_what_its_slot_binds() {
    // Another module may interpose an exported indirect function as any
    // other export, so its version, and whether its slot is bound by name,
    // decide what a call through the slot or the PLT, or a read of the
    // slot, reaches; the resolver, which no build changes, does not.
    for build in ["noplt", "plt"] {
        for (one, two, expected, other) in [
            ("np", "np", "identical", "identical"),
            ("ver_1", "ver_1", "identical", "identical"),
            ("ver_1", "ver_2", "changed", "identical"),
            ("np", "ver_1", "same_code", "same_code"),
            ("ver_1", "np", "same_code", "same_code"),
            ("np", "bsym", "same_code", ""),
            ("bsym", "np", "same_code", ""),
        ] {
            let scratch = Scratch::new(&format!("bindiff-data-ifunc-{build}-{one}-{two}"));
            let store = scratch.0.join("store");
            let old = fixture(&format!("own_ifunc_{build}_{one}.so"));
            let new = fixture(&format!("own_ifunc_{build}_{two}.so"));
            let mut status = HashMap::new();
            for view in ["identical", "same_code", "changed"] {
                for (name, _) in rows_by_name(&store, &old, &new, view) {
                    status.insert(name, view);
                }
            }
            for name in ["i_call", "i_cmp", "i_tail"] {
                assert_eq!(
                    status.get(name),
                    Some(&expected),
                    "{build} {one} {two} {name}: {status:?}"
                );
            }
            // With a PLT, -Bsymbolic calls o_g directly: another call.
            if !other.is_empty() {
                assert_eq!(
                    status.get("i_other"),
                    Some(&other),
                    "{build} {one} {two}: {status:?}"
                );
            }
        }
    }
}

#[test]
fn a_unique_symbol_stays_bound_by_name_in_a_symbolic_library() {
    // The loader binds a symbol to the first definition in the library's
    // scope, but where the symbol and that definition are both unique, to
    // the unique definition the process already uses. The scope starts at
    // the program, and that of a -Bsymbolic library at the library itself:
    // there a unique symbol may still bind another module's unique
    // definition, and any other symbol is the library's own (a RELATIVE
    // slot). The readers' code is the same, but where the lookups differ
    // they may reach different variables.
    for (one, two, expected) in [
        ("uniq_np", "uniq_np", "identical"),
        ("uniq_bsym", "uniq_bsym", "identical"),
        // A program with "extern int o_u" holds a copy of the variable
        // that is not unique. The default library binds to the copy, the
        // -Bsymbolic one to its own: after the program sets o_u to 100,
        // u_read gives 700 in one and 35 in the other.
        ("uniq_np", "uniq_bsym", "same_code"),
        ("uniq_bsym", "uniq_np", "same_code"),
        // The library's own on both sides.
        ("weak_bsym", "plain_bsym", "identical"),
        // By name in the library's scope on both sides.
        ("weak_np", "plain_np", "identical"),
        ("uniq_bsym", "plain_bsym", "same_code"),
        ("plain_bsym", "uniq_bsym", "same_code"),
        ("uniq_bsym", "weak_bsym", "same_code"),
        ("uniq_np", "weak_np", "same_code"),
        ("plain_np", "uniq_np", "same_code"),
        ("plain_np", "plain_bsym", "same_code"),
    ] {
        let scratch = Scratch::new(&format!("bindiff-data-unique-{one}-{two}"));
        let store = scratch.0.join("store");
        let old = fixture(&format!("own_unique_{one}.so"));
        let new = fixture(&format!("own_unique_{two}.so"));
        let rows = rows_by_name(&store, &old, &new, expected);
        for name in ["u_cmp", "u_sub", "u_take", "u_read", "u_pair", "u_push"] {
            assert!(rows.contains_key(name), "{one} {two} {name}: {rows:?}");
        }
    }
}

#[test]
fn a_call_moved_from_an_indirect_function_to_its_resolver_is_changed() {
    // r_get's resolver is r_pick. Build 2 calls r_pick itself, through its
    // own slot, and gets the address of the implementation that build 1
    // runs: another callee, however little is proven of either slot.
    for link in ["np", "bsym"] {
        for (one, two, expected) in [(1, 1, "identical"), (1, 2, "changed"), (2, 1, "changed")] {
            let scratch = Scratch::new(&format!("bindiff-data-resolver-{link}-{one}-{two}"));
            let store = scratch.0.join("store");
            let old = fixture(&format!("own_resolver_{link}_{one}.so"));
            let new = fixture(&format!("own_resolver_{link}_{two}.so"));
            let rows = rows_by_name(&store, &old, &new, expected);
            for name in ["r_call", "r_cond"] {
                assert!(
                    rows.contains_key(name),
                    "{link} {one} {two} {name}: {rows:?}"
                );
            }
        }
    }
}

#[test]
fn a_jump_through_an_unproven_slot_compares_by_the_function_it_holds() {
    // Linked by gold, with a version script in one build only. The jumps
    // go to the same functions of the library's own, looked up at a version
    // in one build and at none in the other: neither the same nor changed.
    for (one, two, expected) in [
        ("np", "np", "identical"),
        ("np", "ver", "same_code"),
        ("ver", "np", "same_code"),
    ] {
        let scratch = Scratch::new(&format!("bindiff-data-tail-{one}-{two}"));
        let store = scratch.0.join("store");
        let old = fixture(&format!("own_tail_{one}.so"));
        let new = fixture(&format!("own_tail_{two}.so"));
        let rows = rows_by_name(&store, &old, &new, expected);
        for name in ["t_cond", "t_switch", "t_cmpf", "t_cmpg"] {
            assert!(rows.contains_key(name), "{one} {two} {name}: {rows:?}");
        }
    }
}

#[test]
fn a_table_reached_through_a_slot_of_the_image_s_own_export_is_what_the_slot_binds() {
    // The library exports the tables ot_ops and ot_ints, and its own code
    // takes their addresses from GOT slots. ot_low jumps through ot_ops
    // under a range check, ot_any and ot_both call any entry, ot_less and
    // ot_mask read ot_ints at an index.
    let status = |one: &str, two: &str| {
        let scratch = Scratch::new(&format!("bindiff-data-table-{one}-{two}"));
        let store = scratch.0.join("store");
        let one = fixture(&format!("own_table_{one}.so"));
        let two = fixture(&format!("own_table_{two}.so"));
        let mut status = HashMap::new();
        for view in ["identical", "same_code", "changed"] {
            for (name, _) in rows_by_name(&store, &one, &two, view) {
                status.insert(name, view);
            }
        }
        status
    };
    let readers = ["ot_low", "ot_any", "ot_both", "ot_less", "ot_mask"];
    for (one, two, expected) in [
        ("np", "np", "identical"),
        ("bsym", "bsym", "identical"),
        // Another symbol: ot_ops@V1 and ot_ints@V1, or @V2.
        ("ver_1", "ver_2", "changed"),
        // A version on one side only, and GLOB_DAT against RELATIVE: the
        // range check and the mask prove nothing of another module's table.
        ("np", "ver_1", "same_code"),
        ("ver_1", "np", "same_code"),
        ("np", "bsym", "same_code"),
        ("bsym", "np", "same_code"),
    ] {
        let rows = status(one, two);
        for name in readers {
            assert_eq!(
                rows.get(name),
                Some(&expected),
                "{one} {two} {name}: {rows:?}"
            );
        }
    }
    // ot_ops[5] and ot_ints[2] change. The check of ot_low, and that of the
    // tail call in ot_both, are not of the calls of any entry.
    let rows = status("np", "np_edit");
    for name in ["ot_any", "ot_both", "ot_less", "ot_mask"] {
        assert_eq!(rows.get(name), Some(&"changed"), "{name}: {rows:?}");
    }
    assert_eq!(rows.get("ot_none"), Some(&"identical"), "{rows:?}");
}

#[test]
fn a_stub_of_one_name_at_another_version_is_another_import() {
    // f calls x_v@V1 in builds 1 and 3 and x_v@V2 in build 2; build 3's g
    // calls x_v@V2 too. Every stub is named x_v@plt. The stubs, by
    // address (from the fixtures' .rela.plt): build 1 0x1350 (V1), build 2
    // 0x1350 (V2), build 3 0x1400 (V1) and 0x1410 (V2).
    let scratch = Scratch::new("bindiff-data-plt-ver");
    let store = scratch.0.join("store");
    let (one, two, three) = (
        fixture("plt_ver_1.so"),
        fixture("plt_ver_2.so"),
        fixture("plt_ver_3.so"),
    );
    let pairs = plt_pairs(&store, &one, &two);
    assert!(
        !pairs.iter().any(|(old, ..)| old == "x_v@plt"),
        "1-2: {pairs:?}"
    );
    let removed = plt_rows(&store, &one, &two, "removed");
    assert!(
        removed.iter().any(|(old, ..)| old == "x_v@plt"),
        "1-2: {removed:?}"
    );
    let added = plt_rows(&store, &one, &two, "added");
    assert!(
        added.iter().any(|(_, _, new, _)| new == "x_v@plt"),
        "1-2: {added:?}"
    );
    let changed = plt_rows(&store, &one, &two, "changed");
    assert!(
        changed.iter().any(|(old, ..)| old == "f"),
        "1-2: {changed:?}"
    );
    let identical = plt_rows(&store, &one, &three, "identical");
    let stubs: Vec<_> = plt_pairs(&store, &one, &three)
        .into_iter()
        .filter(|(old, ..)| old == "x_v@plt")
        .collect();
    assert_eq!(
        stubs,
        vec![("x_v@plt".to_owned(), 0x1350, "x_v@plt".to_owned(), 0x1400)],
        "1-3"
    );
    assert!(
        identical
            .iter()
            .any(|(old, at, ..)| old == "x_v@plt" && *at == 0x1350)
            && identical.iter().any(|(old, ..)| old == "f"),
        "1-3: {identical:?}"
    );
    let added = plt_rows(&store, &one, &three, "added");
    assert!(
        added
            .iter()
            .any(|(_, _, new, at)| new == "x_v@plt" && *at == 0x1410),
        "1-3: {added:?}"
    );
}

#[test]
fn thunks_of_one_import_pair_with_each_other() {
    // w is one jump through x_a's slot (an MSVC dllimport tail call, a gcc
    // -fno-plt wrapper in a stripped object), beside the linker's thunk
    // or stub that c calls x_a through: two thunks of one import on each
    // side. Only c differs between the builds; no thunk is added or
    // removed, and every thunk pairs as identical.
    for stem in ["thunk_wrap_%.dll", "thunk_wrap_%.so"] {
        let scratch = Scratch::new("bindiff-data-thunk-wrap");
        let store = scratch.0.join("store");
        let (one, two) = (
            fixture(&stem.replace('%', "1")),
            fixture(&stem.replace('%', "2")),
        );
        for view in ["removed", "added"] {
            let rows = plt_rows(&store, &one, &two, view);
            assert!(rows.is_empty(), "{stem} {view}: {rows:?}");
        }
        let changed = plt_rows(&store, &one, &two, "changed");
        assert!(
            changed.len() == 1 && changed[0].0 == "c",
            "{stem}: {changed:?}"
        );
    }
}

#[test]
fn thunks_of_one_import_in_unequal_numbers_pair_as_many_as_they_can() {
    // Build 3 adds w2, a second wrapper of x_a with w's bytes, in a
    // stripped object: the old wrapper pairs with one of the new, and only
    // the other is added.
    let scratch = Scratch::new("bindiff-data-thunk-wrap-unequal");
    let store = scratch.0.join("store");
    let (one, three) = (fixture("thunk_wrap_1.so"), fixture("thunk_wrap_3.so"));
    let removed = plt_rows(&store, &one, &three, "removed");
    assert!(removed.is_empty(), "removed: {removed:?}");
    let added = plt_rows(&store, &one, &three, "added");
    assert_eq!(added.len(), 1, "added: {added:?}");
    let changed = plt_rows(&store, &one, &three, "changed");
    assert!(changed.is_empty(), "changed: {changed:?}");
}

#[test]
fn an_ifunc_stub_pairs_only_with_the_stub_of_its_resolvers_pair() {
    // ia and ib call the stubs of two local indirect functions. Build 2
    // swaps their resolvers: the stubs keep their place and bytes, but ia
    // now runs what ib did. Without names, the resolvers pair by their
    // code, so each stub pairs with the stub of the same resolver and
    // neither caller is identical. With names, the indirect functions'
    // own symbols may pair y_i with y_i: ia then calls the same function,
    // which is not identical. Build 3 changes ic only: the stubs pair with the
    // stubs of the same resolvers, and the callers stay identical.
    for linker in ["bfd", "gold", "clang", "lld"] {
        let scratch = Scratch::new(&format!("bindiff-data-ifunc-{linker}"));
        let store = scratch.0.join("store");
        let build = |edit: u32| fixture(&format!("ifunc_swap_{linker}_{edit}.so"));
        let (one, two, three) = (build(1), build(2), build(3));
        let names = symbols(&one);
        let identical = rows(&store, &one, &two, "identical", &["--no-names"], &names);
        for caller in ["ia", "ib"] {
            assert!(
                !identical.contains_key(caller),
                "{linker} --no-names: {caller} identical: {identical:?}"
            );
        }
        let identical = rows(&store, &one, &two, "identical", &[], &names);
        for (caller, callee) in [("ia", ["y_i", "res_i"]), ("ib", ["y_j", "res_j"])] {
            assert!(
                !identical.contains_key(caller)
                    || !callee.iter().any(|name| identical.contains_key(*name)),
                "{linker}: {caller} and what it calls identical: {identical:?}"
            );
        }
        let identical = rows(&store, &one, &three, "identical", &[], &names);
        for caller in ["ia", "ib"] {
            assert!(
                identical.contains_key(caller),
                "{linker}: {caller} not identical: {identical:?}"
            );
        }
        for view in ["removed", "added"] {
            let rows = plt_rows(&store, &one, &three, view);
            assert!(rows.is_empty(), "{linker} {view}: {rows:?}");
        }
    }
}

#[test]
fn an_import_of_another_dll_is_another_import() {
    // The same source and imports, linked against plt_pair_lib.c built as
    // ppl.dll (build 1) and as ppm.dll (build 3): the thunks hold the same
    // bytes, but jump to functions of another DLL, and f and g call them.
    let scratch = Scratch::new("bindiff-data-plt-dll");
    let store = scratch.0.join("store");
    let (one, three) = (fixture("plt_pair_1.dll"), fixture("plt_pair_3.dll"));
    let pairs = plt_pairs(&store, &one, &three);
    for thunk in ["x_a", "x_b"] {
        assert!(
            !pairs.iter().any(|(old, ..)| old == thunk),
            "{thunk}: {pairs:?}"
        );
    }
    let changed = plt_rows(&store, &one, &three, "changed");
    for caller in ["f", "g"] {
        assert!(
            changed.iter().any(|(old, ..)| old == caller),
            "{caller}: {changed:?}"
        );
    }
    let removed = plt_rows(&store, &one, &three, "removed");
    let added = plt_rows(&store, &one, &three, "added");
    for thunk in ["x_a", "x_b"] {
        assert!(
            removed.iter().any(|(old, ..)| old == thunk)
                && added.iter().any(|(_, _, new, _)| new == thunk),
            "{thunk}: {removed:?} {added:?}"
        );
    }
}

#[test]
fn a_table_the_code_indexes_is_the_same_only_when_all_of_it_is() {
    // t_index and t_sum index t_tab (t_sum from the image base under
    // MSVC), t_third reads t_tab[3] alone, and build 2 changes t_tab[5]:
    // the bytes from t_tab to the entry t_third reads are the same, the
    // table is not. A symbol gives the table's size (gcc); nothing does in
    // the PE image, where equal bytes prove nothing past them.
    for ext in ["so", "dll"] {
        let scratch = Scratch::new(&format!("bindiff-data-lut-{ext}"));
        let store = scratch.0.join("store");
        let (one, two) = (
            fixture(&format!("lut_1.{ext}")),
            fixture(&format!("lut_2.{ext}")),
        );
        let names = |view: &str| -> Vec<String> {
            let answer = zword(
                &store,
                &["diff", &one, &two, "--view", view, "--limit", "256"],
            );
            answer["rows"]
                .as_array()
                .unwrap_or_else(|| panic!("{answer}"))
                .iter()
                .map(|row| row["old"]["name"].as_str().unwrap_or_default().to_owned())
                .collect()
        };
        let (identical, changed, same) = (names("identical"), names("changed"), names("same_code"));
        for indexer in ["t_index", "t_sum"] {
            assert!(
                !identical.iter().any(|name| name == indexer),
                "{ext} {indexer}: {identical:?}"
            );
            if ext == "so" {
                assert!(
                    changed.iter().any(|name| name == indexer),
                    "{ext} {indexer}: {changed:?}"
                );
            } else {
                assert!(
                    changed.iter().chain(&same).any(|name| name == indexer),
                    "{ext} {indexer}: {changed:?} {same:?}"
                );
            }
        }
        assert!(
            identical.iter().any(|name| name == "t_third"),
            "{ext}: {identical:?}"
        );
    }
}

#[test]
fn a_switch_table_is_the_same_only_through_every_entry_its_range_check_admits() {
    // wide_sw's range check admits 580 entries, and the builds differ only
    // in two of them past the 512th; narrow_sw's small switch is the same.
    for compiler in ["gcc", "clang"] {
        let scratch = Scratch::new(&format!("bindiff-data-wide-{compiler}"));
        let store = scratch.0.join("store");
        let (one, two) = (
            fixture(&format!("wide_{compiler}_base.so")),
            fixture(&format!("wide_{compiler}_edit.so")),
        );
        let identical = rows_by_name(&store, &one, &two, "identical");
        assert!(
            !identical.contains_key("wide_sw") && identical.contains_key("narrow_sw"),
            "{compiler}: {identical:?}"
        );
    }
}

#[test]
fn text_whose_address_is_taken_compares_up_to_its_terminator_and_says_so() {
    // f_short and f_long pass the same text in both builds, "ok" and
    // "hello"; f_word passes other text in the edit; f_pick indexes four
    // bytes that start as one character of text, and the edit changes a
    // byte after its NUL. Text is compared up to its NUL, which is all
    // of it only if code reads no further: each row resting on text says
    // so, f_pick's too, whose change past the NUL is not seen.
    const TERMINATOR: &str = "text is read up to its terminator";
    for suffix in ["", "_n"] {
        let scratch = Scratch::new(&format!("bindiff-data-short-text{suffix}"));
        let store = scratch.0.join("store");
        let (one, two) = (
            fixture(&format!("short_text_base{suffix}.so")),
            fixture(&format!("short_text_edit{suffix}.so")),
        );
        let view = |view: &str| -> Vec<Value> {
            let answer = zword(
                &store,
                &["diff", &one, &two, "--view", view, "--limit", "256"],
            );
            answer["rows"]
                .as_array()
                .unwrap_or_else(|| panic!("{answer}"))
                .clone()
        };
        let identical = view("identical");
        let row = |rows: &[Value], name: &str| {
            rows.iter().find(|row| row["old"]["name"] == name).cloned()
        };
        // The pool of text ends at f_pick's table, which nothing proves
        // apart from it: where the text is not known to be all its place
        // holds, the row is the same code at most.
        let same_code = view("same_code");
        for name in ["f_short", "f_long"] {
            match row(&identical, name) {
                Some(found) => {
                    assert_eq!(found["assumes"], serde_json::json!([TERMINATOR]), "{found}")
                }
                None => assert!(row(&same_code, name).is_some(), "{name}: {same_code:?}"),
            }
        }
        let changed = view("changed");
        assert!(row(&changed, "f_word").is_some(), "{changed:?}");
        if row(&changed, "f_pick").is_none() {
            let found = row(&identical, "f_pick")
                .or_else(|| row(&same_code, "f_pick"))
                .unwrap_or_else(|| panic!("f_pick: no row"));
            assert_eq!(found["assumes"], serde_json::json!([TERMINATOR]), "{found}");
        }
    }
}

#[test]
fn an_address_whose_low_bytes_read_as_text_is_a_pointer_not_text() {
    // pt_take only takes the address of pt_table, a read-only table that
    // holds pt_target's address with no relocation to say so (a
    // position-dependent executable). In the base pt_target lies at
    // 0x410050, whose bytes read as "P" and a NUL; in the edit it lies at
    // 0x410080. Only pt_target moved: pt_take's table points to the same
    // function, and no text changed.
    let scratch = Scratch::new("bindiff-data-ptr-text");
    let store = scratch.0.join("store");
    let (old, new) = (fixture("ptr_text_base.elf"), fixture("ptr_text_edit.elf"));
    let names = symbols(&old);
    let changed = rows(&store, &old, &new, "changed", &[], &names);
    assert!(!changed.contains_key("pt_take"), "{changed:?}");
    let identical = rows(&store, &old, &new, "identical", &[], &names);
    assert!(
        identical.contains_key("pt_take") && identical.contains_key("pt_target"),
        "{identical:?}"
    );
}

#[test]
fn a_symbol_s_size_bounds_no_object_of_a_linker_set_and_is_a_stated_assumption() {
    // rule_val walks the linker set "rules" from its start, where the
    // first rule's symbol is one rule's size; the edit changes the second
    // rule. rule_weight indexes a table only its symbol's size bounds.
    // kv_find and kv_weight are the same, but a linker script gathers
    // their set into ".kv.set" between bounds of its own.
    for (set, walk, table) in [
        ("rules", "rule_val", "rule_weight"),
        ("kvset", "kv_find", "kv_weight"),
    ] {
        for compiler in ["gcc", "clang"] {
            for suffix in ["", "_n"] {
                let scratch = Scratch::new(&format!("bindiff-data-{set}-{compiler}{suffix}"));
                let store = scratch.0.join("store");
                let (one, two) = (
                    fixture(&format!("{set}_{compiler}_base{suffix}.so")),
                    fixture(&format!("{set}_{compiler}_edit{suffix}.so")),
                );
                let answer = zword(
                    &store,
                    &["diff", &one, &two, "--view", "identical", "--limit", "256"],
                );
                let rows = answer["rows"]
                    .as_array()
                    .unwrap_or_else(|| panic!("{answer}"));
                let row = |name: &str| rows.iter().find(|row| row["old"]["name"] == name);
                assert!(row(walk).is_none(), "{set} {compiler}{suffix}: {answer}");
                if suffix == "_n" {
                    let weight = row(table).unwrap_or_else(|| panic!("{answer}"));
                    assert_eq!(
                        weight["assumes"],
                        serde_json::json!([OBJECT_ASSUMPTION]),
                        "{set} {compiler}: {weight}"
                    );
                }
                // The counts tally the identical rows that rest on each
                // assumption, so a reader of the counts alone sees them.
                let resting = |assumption: &str| {
                    rows.iter()
                        .filter(|row| {
                            row["assumes"]
                                .as_array()
                                .is_some_and(|all| all.iter().any(|one| one == assumption))
                        })
                        .count()
                };
                let summary = zword(&store, &["diff", &one, &two, "--view", "summary"]);
                for assumption in [OBJECT_ASSUMPTION, "text is read up to its terminator"] {
                    let expected = resting(assumption);
                    assert_eq!(
                        summary["assumed_counts"][assumption]["identical"]
                            .as_u64()
                            .unwrap_or(0),
                        expected as u64,
                        "{set} {compiler}{suffix}: {summary}"
                    );
                    assert_eq!(
                        answer["assumed_counts"], summary["assumed_counts"],
                        "{set} {compiler}{suffix}"
                    );
                }
                if suffix == "_n" {
                    assert!(
                        summary["assumed_counts"][OBJECT_ASSUMPTION]["identical"]
                            .as_u64()
                            .is_some_and(|count| count >= 1),
                        "{set} {compiler}: {summary}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_assumption_counts_tally_rows_and_leave_out_parts_folded_into_them() {
    // ct_up and ct_down keep their rare paths in .cold parts that read
    // tables only their symbols' sizes bound; the edit changes ct_other
    // alone. A part's pair is folded into its owner's row, so the tally of
    // each class counts exactly the rows of that class resting on each
    // assumption, not the parts' pairs too.
    for suffix in ["", "_n"] {
        let scratch = Scratch::new(&format!("bindiff-data-cold-tally{suffix}"));
        let store = scratch.0.join("store");
        let (one, two) = (
            fixture(&format!("cold_tally_base{suffix}.so")),
            fixture(&format!("cold_tally_edit{suffix}.so")),
        );
        let summary = zword(&store, &["diff", &one, &two, "--view", "summary"]);
        if suffix == "_n" {
            assert!(
                summary["counts"]["parts"]
                    .as_u64()
                    .is_some_and(|parts| parts >= 2),
                "{summary}"
            );
        }
        for class in ["identical", "same_code"] {
            let answer = zword(
                &store,
                &["diff", &one, &two, "--view", class, "--limit", "256"],
            );
            let rows = answer["rows"]
                .as_array()
                .unwrap_or_else(|| panic!("{answer}"));
            for assumption in [OBJECT_ASSUMPTION, "text is read up to its terminator"] {
                let resting = rows
                    .iter()
                    .filter(|row| {
                        row["assumes"]
                            .as_array()
                            .is_some_and(|all| all.iter().any(|one| one == assumption))
                    })
                    .count();
                assert_eq!(
                    summary["assumed_counts"][assumption][class]
                        .as_u64()
                        .unwrap_or(0),
                    resting as u64,
                    "{class} {assumption}{suffix}: {summary} {answer}"
                );
                if suffix == "_n" && class == "identical" && assumption.starts_with("objects") {
                    assert!(resting >= 2, "{answer}");
                }
            }
        }
    }
}

#[test]
fn a_call_to_an_import_and_a_call_to_the_images_own_copy_of_it_differ() {
    let scratch = Scratch::new("bindiff-data-static-copy");
    let store = scratch.0.join("store");
    let (one, two) = (fixture("static_copy_1.so"), fixture("static_copy_2.so"));
    let names = symbols(&one);
    // f calls ext_copy through the import in build 1 and the image's own
    // ext_copy in build 2: other code runs, whatever the name says. g calls
    // the same import in both.
    let changed = rows(&store, &one, &two, "changed", &[], &names);
    assert!(changed.contains_key("f"), "{changed:?}");
    let identical = rows(&store, &one, &two, "identical", &[], &names);
    assert!(identical.contains_key("g"), "{identical:?}");
}

#[test]
fn data_read_from_an_image_without_section_headers_is_never_called_identical() {
    let scratch = Scratch::new("bindiff-data-headerless");
    let store = scratch.0.join("store");
    let (old, new) = (fixture("headerless_1.so"), fixture("headerless_2.so"));
    // The image gives no names; the functions by address (the same in
    // both builds): t_float, t_table, and t_plain, which reads nothing.
    let (t_float, t_table, t_plain) = ("0x840", "0x850", "0x670");
    let addresses = |view: &str| -> Vec<String> {
        let answer = zword(
            &store,
            &["diff", &old, &new, "--view", view, "--limit", "256"],
        );
        answer["rows"]
            .as_array()
            .unwrap_or_else(|| panic!("{answer}"))
            .iter()
            .filter_map(|row| Some(row["old"]["address"].as_str()?.to_owned()))
            .collect()
    };
    // The constant and the table lie in the executable segment, and no
    // section says where they end: their bytes are not compared, so the
    // functions that read them may be the same code, never identical.
    let identical = addresses("identical");
    for function in [t_float, t_table] {
        assert!(
            !identical.iter().any(|at| at == function),
            "{function}: {identical:?}"
        );
    }
    let same_code = addresses("same_code");
    let changed = addresses("changed");
    for function in [t_float, t_table] {
        assert!(
            same_code.iter().chain(&changed).any(|at| at == function),
            "{function}: {same_code:?} {changed:?}"
        );
    }
    assert!(identical.iter().any(|at| at == t_plain), "{identical:?}");
}

#[test]
fn the_headers_of_an_image_mapped_executable_start_no_function() {
    let scratch = Scratch::new("bindiff-data-headers");
    let store = scratch.0.join("store");
    let (old, new) = (fixture("headerless_1.so"), fixture("headerless_2.so"));
    // The executable segment starts at the ELF header: no row is a
    // function there, in either build.
    for view in ["changed", "same_code", "identical", "added", "removed"] {
        let answer = zword(
            &store,
            &["diff", &old, &new, "--view", view, "--limit", "256"],
        );
        for row in answer["rows"]
            .as_array()
            .unwrap_or_else(|| panic!("{answer}"))
        {
            for side in [&row["old"], &row["new"], row] {
                assert_ne!(side["address"].as_str(), Some("0x0"), "{view}: {row}");
            }
        }
    }
}

#[test]
fn an_image_without_section_headers_finds_its_functions_from_the_dynamic_symbols() {
    let scratch = Scratch::new("bindiff-data-headerless-lld");
    let store = scratch.0.join("store");
    let (old, new) = (
        fixture("headerless_lld_1.so"),
        fixture("headerless_lld_2.so"),
    );
    // lld maps the code from the file's start, with no unwind index and no
    // entry: only the dynamic symbol table says where functions start.
    // Every exported function but t_plain changes.
    let listed = |view: &str| -> Vec<String> {
        let answer = zword(
            &store,
            &["diff", &old, &new, "--view", view, "--limit", "256"],
        );
        answer["rows"]
            .as_array()
            .unwrap_or_else(|| panic!("{answer}"))
            .iter()
            .filter_map(|row| row["old"]["address"].as_str().map(str::to_owned))
            .collect()
    };
    let changed: Vec<String> = [listed("changed"), listed("same_code")].concat();
    for address in [
        "0x830", "0x850", "0x870", "0x890", "0x8b0", "0x900", "0x950", "0x9a0", "0x9b0", "0x9c0",
        "0x9e0", "0x9f0",
    ] {
        assert!(
            changed.iter().any(|row| row == address),
            "{address}: {changed:?}"
        );
    }
    assert!(listed("identical").iter().any(|row| row == "0x820"));
    assert!(!changed.iter().any(|row| row == "0x0"), "{changed:?}");
    // gold's images of the same source keep .eh_frame_hdr, so all that is
    // left undecoded there is read-only data and padding: no warning.
    let (gold_old, gold_new) = (fixture("headerless_1.so"), fixture("headerless_2.so"));
    let summary = zword(&store, &["diff", &gold_old, &gold_new]);
    assert!(summary["warnings"].is_null(), "{summary}");
    // The same images with every symbol local: nothing finds the code, and
    // the diff says so instead of reporting nothing changed.
    let (old, new) = (
        fixture("headerless_local_1.so"),
        fixture("headerless_local_2.so"),
    );
    let summary = zword(&store, &["diff", &old, &new]);
    let warnings = summary["warnings"]
        .as_array()
        .unwrap_or_else(|| panic!("{summary}"));
    assert!(
        warnings.iter().any(|warning| warning
            .as_str()
            .is_some_and(|text| text.starts_with("old: ") && text.contains("not decoded"))),
        "{summary}"
    );
}

#[test]
fn a_build_compared_with_itself_is_identical() {
    let scratch = Scratch::new("bindiff-data-same");
    let store = scratch.0.join("store");
    for optimisation in ["O0", "O2"] {
        let old = fixture(&format!("places_{optimisation}_base.elf"));
        for extra in [&[][..], &["--no-names"][..]] {
            let mut args = vec!["diff", old.as_str(), old.as_str()];
            args.extend_from_slice(extra);
            let summary = zword(&store, &args);
            assert_eq!(summary["counts"]["changed"], 0, "{optimisation}: {summary}");
            assert!(
                summary["counts"]["identical"].as_u64().unwrap() >= 15,
                "{optimisation}: {summary}"
            );
        }
    }
}

#[test]
fn a_pair_whose_data_starts_with_other_bytes_lists_the_place() {
    let scratch = Scratch::new("bindiff-data-place");
    let store = scratch.0.join("store");
    for optimisation in ["O0", "O2"] {
        let old = fixture(&format!("places_{optimisation}_base.elf"));
        let new = fixture(&format!("places_{optimisation}_winit.elf"));
        let pair = zword(
            &store,
            &[
                "diff",
                &old,
                &new,
                "--view",
                "pair",
                "--function",
                "t_winit",
            ],
        );
        assert_eq!(
            pair["pair"]["changes"],
            serde_json::json!(["data"]),
            "{pair}"
        );
        for side in ["added", "removed"] {
            let items = pair["code"]["data"][side]["items"].as_array().unwrap();
            assert!(
                items
                    .iter()
                    .any(|item| item.as_str().unwrap().starts_with("gw (0x")),
                "{optimisation} {side}: {pair}"
            );
        }
    }
}

#[test]
fn a_changed_value_the_code_reads_from_read_only_memory_is_a_changed_constant() {
    let scratch = Scratch::new("bindiff-data-table");
    let store = scratch.0.join("store");
    for optimisation in ["O0", "O2"] {
        let old = fixture(&format!("places_{optimisation}_base.elf"));
        let new = fixture(&format!("places_{optimisation}_table.elf"));
        let pair = zword(
            &store,
            &[
                "diff",
                &old,
                &new,
                "--view",
                "pair",
                "--function",
                "t_table",
            ],
        );
        assert_eq!(
            pair["pair"]["changes"],
            serde_json::json!(["constants"]),
            "{optimisation}: {pair}"
        );
        for side in ["added", "removed"] {
            let items = pair["code"]["constants"][side]["items"].as_array().unwrap();
            assert!(
                items
                    .iter()
                    .any(|item| item.as_str().unwrap().starts_with("squares")),
                "{optimisation} {side}: {pair}"
            );
            assert_eq!(
                pair["code"]["data"][side]["total"], 0,
                "{optimisation}: {pair}"
            );
        }
    }
}

#[test]
fn a_field_read_at_another_offset_of_a_register_is_changed_however_its_data_maps() {
    // Every reader of a structure through a pointer reads one member 8
    // bytes further on: the displacement is a changed operand, which no
    // mapping of places forgives.
    let scratch = Scratch::new("bindiff-data-displacement");
    let store = scratch.0.join("store");
    let (old, new) = (
        fixture("shifts_O2_base.elf"),
        fixture("shifts_O2_field.elf"),
    );
    let names = symbols(&old);
    for extra in [&[][..], &["--no-names"][..]] {
        let changed = rows(&store, &old, &new, "changed", extra, &names);
        let same = rows(&store, &old, &new, "same_code", extra, &names);
        let identical = rows(&store, &old, &new, "identical", extra, &names);
        for field in ["id", "size", "flags", "owner", "count", "limit"] {
            let function = format!("record_{field}");
            assert!(
                !same.contains_key(&function) && !identical.contains_key(&function),
                "{extra:?}: {function} is not changed"
            );
            if extra.is_empty() {
                let kinds = changed
                    .get(&function)
                    .unwrap_or_else(|| panic!("{function} is not changed: {changed:?}"));
                assert!(
                    kinds.iter().any(|kind| kind == "operands"),
                    "{function}: {kinds:?}"
                );
            }
        }
    }
}

#[test]
fn a_cold_part_of_a_paired_function_is_shown_with_its_changes_in_its_owner_s_row() {
    let scratch = Scratch::new("bindiff-data-fold");
    let store = scratch.0.join("store");
    for optimisation in ["O0", "O2"] {
        let old = fixture(&format!("places_{optimisation}_base.elf"));
        let new = fixture(&format!("places_{optimisation}_cold.elf"));
        let names = symbols(&old);
        for view in ["changed", "same_code", "identical"] {
            let listed = rows(&store, &old, &new, view, &[], &names);
            assert!(
                !listed.contains_key("t_cold.cold"),
                "{optimisation} {view}: {listed:?}"
            );
            // The change sits only in the cold part, and the owner's row
            // says what it is, not only that a part differs.
            if view == "changed" {
                let kinds = &listed["t_cold"];
                for kind in ["instructions", "cold_part"] {
                    assert!(
                        kinds.iter().any(|listed| listed == kind),
                        "{optimisation}: {kinds:?}"
                    );
                }
            }
        }
        let summary = zword(&store, &["diff", &old, &new, "--view", "summary"]);
        let counts = &summary["counts"];
        assert!(counts["parts"].as_u64().unwrap() >= 1, "{summary}");
        assert_eq!(
            counts["matched"].as_u64().unwrap(),
            ["parts", "identical", "same_code", "changed"]
                .iter()
                .map(|key| counts[key].as_u64().unwrap())
                .sum::<u64>(),
            "{summary}"
        );
    }
}

/// The row of one function in a view, by its old name.
fn row_of(answer: &Value, names: &HashMap<u64, String>, function: &str) -> Option<Value> {
    answer["rows"].as_array()?.iter().find_map(|row| {
        let address =
            u64::from_str_radix(row["old"]["address"].as_str()?.trim_start_matches("0x"), 16)
                .ok()?;
        (names.get(&address).map(String::as_str) == Some(function)).then(|| row.clone())
    })
}

#[test]
fn a_call_to_a_function_with_no_pair_compares_what_that_function_reads() {
    let scratch = Scratch::new("bindiff-data-ucall");
    let store = scratch.0.join("store");
    for optimisation in ["O0", "O2"] {
        let old = fixture(&format!("places_{optimisation}_base.elf"));
        let new = fixture(&format!("places_{optimisation}_ucall.elf"));
        let names = symbols(&old);
        let view = |view: &str| {
            zword(
                &store,
                &[
                    "diff",
                    &old,
                    &new,
                    "--view",
                    view,
                    "--limit",
                    "256",
                    "--no-names",
                ],
            )
        };
        // Without names ka and kb have the same instructions, but they
        // read globals that start with other values: each pairs with its
        // own, and the call goes to other code.
        let changed = view("changed");
        let row = row_of(&changed, &names, "t_ucall")
            .unwrap_or_else(|| panic!("{optimisation}: t_ucall is not changed: {changed}"));
        assert_eq!(row["class"], "changed", "{optimisation}: {row}");
        // t_utab reads the same table of ka and kb in both builds, each
        // entry the function paired with the one before.
        let identical = view("identical");
        assert!(
            row_of(&identical, &names, "t_utab").is_some(),
            "{optimisation}: t_utab is not identical: {identical}"
        );
    }
}

#[test]
fn a_function_whose_cold_part_changes_is_changed() {
    let scratch = Scratch::new("bindiff-data-cold");
    let store = scratch.0.join("store");
    for optimisation in ["O0", "O2"] {
        let old = fixture(&format!("places_{optimisation}_base.elf"));
        let names = symbols(&old);
        // Stripped, t_cold.cold follows t_cold and the index gives it to
        // t_cold's extent: its own instructions change. t_coldb's block
        // falls in u_rare's extent: code it jumps into in another function,
        // which the pairing does not show it reaches.
        for (edit, function, stripped, kind) in [
            ("cold", "t_cold", "", "cold_part"),
            ("coldb", "t_coldb", "", "cold_part"),
            ("cold", "t_cold", "_s", "instructions"),
            ("coldb", "t_coldb", "_s", "may_enter_changed_part"),
            // Only an immediate of the bare block changes.
            ("coldi", "t_coldb", "", "cold_part"),
            ("coldi", "t_coldb", "_s", "may_enter_changed_part"),
        ] {
            let old = fixture(&format!("places_{optimisation}_base{stripped}.elf"));
            let new = fixture(&format!("places_{optimisation}_{edit}{stripped}.elf"));
            for extra in [&[][..], &["--no-names"][..]] {
                let changed = rows(&store, &old, &new, "changed", extra, &names);
                let kinds = changed.get(function).unwrap_or_else(|| {
                    panic!(
                        "{optimisation}{stripped} {extra:?}: {function} is not changed: {changed:?}"
                    )
                });
                assert!(
                    kinds.iter().any(|listed| listed == kind),
                    "{optimisation}{stripped} {extra:?}: {function}: {kinds:?}"
                );
            }
        }
    }
}

#[test]
fn code_a_function_jumps_to_alone_is_compared_as_its_part() {
    // cl_one and cl_two keep no frame, and gcc moves the rare path of each
    // to a .cold part whose unwind row reads as a function's own. Only
    // cl_one jumps to its part, and nothing else enters it, so the part is
    // cl_one's code: the edit changes only that part, and cl_one's row is
    // changed for it, stripped or matched without names.
    let scratch = Scratch::new("bindiff-data-cold-leaf");
    let store = scratch.0.join("store");
    let names = symbols(&fixture("cold_leaf_base_n.so"));
    for (old, new, extra) in [
        ("cold_leaf_base.so", "cold_leaf_edit.so", &[][..]),
        (
            "cold_leaf_base_n.so",
            "cold_leaf_edit_n.so",
            &["--no-names"][..],
        ),
    ] {
        let (old, new) = (fixture(old), fixture(new));
        let changed = rows(&store, &old, &new, "changed", extra, &names);
        let kinds = changed
            .get("cl_one")
            .unwrap_or_else(|| panic!("{old} {extra:?}: cl_one is not changed: {changed:?}"));
        assert!(
            kinds.iter().any(|kind| kind == "cold_part"),
            "{old} {extra:?}: {kinds:?}"
        );
        assert!(!changed.contains_key("cl_one.cold"), "{changed:?}");
        let identical = rows(&store, &old, &new, "identical", extra, &names);
        assert!(
            identical.contains_key("cl_two"),
            "{old} {extra:?}: {identical:?}"
        );
        assert!(!identical.contains_key("cl_one"), "{identical:?}");
    }
}

#[test]
fn code_only_one_functions_conditional_jump_enters_is_compared_as_its_own() {
    // ce_one and ce_two keep no frame, and gcc moves the rare path of each
    // to a .cold part that returns by itself, with an unwind row that
    // reads as a function's own. The edit changes ce_one's part, so ce_one
    // is neither identical nor the same code. It changes ce_leaf too, a
    // function ce_tail ends in a tail call to. gcc also enters a cold part
    // by such a jump (see cold_entry.c), and an image without a dynamic
    // section does not say which it is, so ce_tail is the same code, not
    // identical. In a stripped
    // position-dependent executable no proof ties the part to its
    // function: the part keeps its row, and ce_one, whose conditional jump
    // is all that enters it, may run changed code. With symbols the part's
    // name ties it (also when functions are matched without names), so
    // ce_one's row lists what differs in the part.
    let scratch = Scratch::new("bindiff-data-cold-exit");
    let store = scratch.0.join("store");
    let names = symbols(&fixture("cold_exit_base_n.elf"));
    for (old, new, extra, tied) in [
        ("cold_exit_base.elf", "cold_exit_edit.elf", &[][..], false),
        (
            "cold_exit_base_n.elf",
            "cold_exit_edit_n.elf",
            &["--no-names"][..],
            true,
        ),
    ] {
        let (old, new) = (fixture(old), fixture(new));
        let changed = rows(&store, &old, &new, "changed", extra, &names);
        let kinds = changed
            .get("ce_one")
            .unwrap_or_else(|| panic!("{old} {extra:?}: ce_one is not changed: {changed:?}"));
        let has = |kind: &str| kinds.iter().any(|other| other == kind);
        if tied {
            // lea became imul in the part.
            assert!(
                has("cold_part") && has("instructions") && !has("may_enter_changed_part"),
                "{old} {extra:?}: {kinds:?}"
            );
        } else {
            // The bytes of ce_one's own row are the same.
            assert_eq!(kinds, &["may_enter_changed_part"], "{old} {extra:?}");
        }
        assert_eq!(
            changed.contains_key("ce_one.cold"),
            !tied,
            "{old} {extra:?}: {changed:?}"
        );
        assert!(
            changed.contains_key("ce_leaf"),
            "{old} {extra:?}: {changed:?}"
        );
        for view in ["identical", "same_code"] {
            let listed = rows(&store, &old, &new, view, extra, &names);
            assert!(
                !listed.contains_key("ce_one"),
                "{old} {extra:?} {view}: {listed:?}"
            );
            for (same, expected) in [("ce_two", "identical"), ("ce_tail", "same_code")] {
                assert_eq!(
                    listed.contains_key(same),
                    view == expected,
                    "{old} {extra:?} {view} {same}: {listed:?}"
                );
            }
        }
    }
}

#[test]
fn a_cold_part_with_no_pair_is_compared_with_the_one_its_functions_pair_enters() {
    // The .cold parts of tw_a, tw_b, tw_c and tw_d are the same two
    // instructions, so the matching leaves those of tw_b, tw_c and tw_d a
    // tie. That is no change in tw_b: what its jump enters is compared.
    let scratch = Scratch::new("bindiff-data-cold-twin");
    let store = scratch.0.join("store");
    let row = |old: &str, new: &str, names: &str, function: &str| {
        let (old, new) = (fixture(old), fixture(new));
        let names = symbols(&fixture(names));
        let found: Vec<(&str, Vec<String>)> = ["identical", "same_code", "changed"]
            .into_iter()
            .filter_map(|view| {
                let mut listed = rows(&store, &old, &new, view, &[], &names);
                Some((view, listed.remove(function)?))
            })
            .collect();
        assert_eq!(found.len(), 1, "{old} {new} {function}: {found:?}");
        found.into_iter().next().unwrap()
    };
    let base = "cold_twin_value_base.elf";
    let names = "cold_twin_value_base_n.elf";
    // The part has no pair here; else this proves nothing.
    for view in ["identical", "same_code", "changed"] {
        let listed = rows(
            &store,
            &fixture(base),
            &fixture(base),
            view,
            &[],
            &symbols(&fixture(names)),
        );
        assert!(!listed.contains_key("tw_b.cold"), "{view}: {listed:?}");
        assert!(view != "changed" || listed.is_empty(), "{listed:?}");
    }
    // One file compared with itself: both parts are xor eax,eax; ret.
    for function in ["tw_a", "tw_b"] {
        assert_eq!(row(base, base, names, function).0, "identical");
    }
    // Each part returns the address of an object that nothing else names,
    // so nothing proves the two objects correspond: neither where they are
    // the same (one file) nor where they are not (the edit), and both hold
    // zeros. Never identical, and no change is proven either.
    let base = "cold_twin_place_base.elf";
    let names = "cold_twin_place_base_n.elf";
    for new in [base, "cold_twin_place_edit.elf"] {
        assert_eq!(row(base, new, names, "tw_b").0, "same_code", "{new}");
    }
    // The part of tw_b returns 1 instead of 0, its head is the same: too
    // unlike to pair, and proven different.
    let (view, kinds) = row(
        "cold_twin_alone_base.elf",
        "cold_twin_alone_edit.elf",
        "cold_twin_alone_base_n.elf",
        "tw_b",
    );
    assert_eq!(view, "changed");
    assert!(
        kinds.iter().any(|kind| kind == "may_enter_changed_part"),
        "{kinds:?}"
    );
    let same = row(
        "cold_twin_alone_base.elf",
        "cold_twin_alone_edit.elf",
        "cold_twin_alone_base_n.elf",
        "tw_a",
    );
    assert_eq!(same.0, "identical");
}

#[test]
fn a_function_a_symbol_names_leaves_those_that_jump_there_unproven() {
    // clang ends ct_one and ct_two in a conditional tail call to ct_many,
    // which the edit changes. Their own code is the same, so with a symbol
    // that names ct_many they are not changed; but such a name may also
    // stand on a cold part of theirs (see the test below), so they are not
    // proven identical either. Stripped, nothing tells ct_many from a cold
    // part, so they may enter changed code.
    let scratch = Scratch::new("bindiff-data-cond-tail");
    let store = scratch.0.join("store");
    let names = symbols(&fixture("cond_tail_base_n.elf"));
    for (suffix, view) in [("_n", "same_code"), ("", "changed")] {
        let old = fixture(&format!("cond_tail_base{suffix}.elf"));
        let new = fixture(&format!("cond_tail_edit{suffix}.elf"));
        let changed = rows(&store, &old, &new, "changed", &[], &names);
        assert!(changed.contains_key("ct_many"), "{old}: {changed:?}");
        for other in ["changed", "same_code", "identical"] {
            let listed = rows(&store, &old, &new, other, &[], &names);
            for caller in ["ct_one", "ct_two"] {
                assert_eq!(
                    listed.contains_key(caller),
                    other == view,
                    "{old} {other} {caller}: {listed:?}"
                );
            }
        }
    }
    // Nothing changed: they are identical. (Stripped, nothing else proves
    // which object their stores name.)
    let old = fixture("cond_tail_base_n.elf");
    let identical = rows(&store, &old, &old, "identical", &[], &names);
    for caller in ["ct_one", "ct_two"] {
        assert!(identical.contains_key(caller), "{identical:?}");
    }
}

#[test]
fn another_functions_name_on_a_cold_part_hides_no_change() {
    // The edit changes the value cn_run passes and returns on its rare path
    // (and what cn_cold and cn_called, the same code, do), all of it outside
    // cn_run's own bytes: its conditional jump enters that code. The name
    // there is another function's: cn_empty, which has no code, so that the
    // part follows at its address; or cn_cold, into which gold folded the
    // part, being the same code; or cn_called, which is also called.
    // cn_run runs other code in the two builds, so it is never identical;
    // where the part's own symbol is left, it is changed. cn_plain, which
    // the edit does not touch, is not changed, nor is anything in a build
    // compared with itself; with symbols, which name the object cn_plain
    // stores to, it is identical, and so is cn_run in the build itself.
    let scratch = Scratch::new("bindiff-data-cold-name");
    let store = scratch.0.join("store");
    for (kind, stripped, views) in [
        // All symbols: cn_empty and cn_run.cold at one address.
        ("empty", "_n", &["changed"][..]),
        // Only cn_empty is left, in .dynsym.
        ("empty", "", &["changed", "same_code"][..]),
        // Only cn_cold is left at the part's address.
        ("fold", "_n", &["changed", "same_code"][..]),
        // No symbols: only the jump enters the part.
        ("fold", "", &["changed"][..]),
        // cn_called is called too, with symbols or without.
        ("called", "_n", &["changed", "same_code"][..]),
        ("called", "", &["changed", "same_code"][..]),
    ] {
        let old = fixture(&format!("cold_name_{kind}_base{stripped}.elf"));
        let names = if (kind, stripped) == ("empty", "") {
            dynamic_symbols(&old)
        } else {
            symbols(&fixture(&format!("cold_name_{kind}_base_n.elf")))
        };
        let new = fixture(&format!("cold_name_{kind}_edit{stripped}.elf"));
        for view in ["changed", "same_code", "identical"] {
            let listed = rows(&store, &old, &new, view, &[], &names);
            if !views.contains(&view) {
                assert!(!listed.contains_key("cn_run"), "{old} {view}: {listed:?}");
            }
            if view == "changed" {
                assert!(!listed.contains_key("cn_plain"), "{old}: {listed:?}");
            }
        }
        for build in [&old, &new] {
            let changed = rows(&store, build, build, "changed", &[], &names);
            assert!(changed.is_empty(), "{build}: {changed:?}");
        }
        if stripped == "_n" {
            for (build, function) in [(&new, "cn_plain"), (&old, "cn_run")] {
                let identical = rows(&store, &old, build, "identical", &[], &names);
                assert!(identical.contains_key(function), "{build}: {identical:?}");
            }
        }
    }
}

#[test]
fn a_cold_part_an_unconditional_jump_or_a_table_enters_hides_no_change() {
    // The edit changes the cold parts of cj_base (entered by unconditional
    // jumps) and cj_table (entered by its switch's table alone), so neither
    // is ever identical; with the parts' names they are changed. cj_leaf
    // changes too. cj_tail, cj_frame and cj_maybe tail-call it by the kind of
    // jump that enters cj_base's part, so they are not proven identical, and
    // not changed: gold folds, and GNU ld's image has no dynamic section,
    // so nothing shows that its linker does not (see cold_order.c for one
    // that has). That holds with symbols too: a part may have lost its own
    // name and show another. cj_calm has no edit.
    let scratch = Scratch::new("bindiff-data-cold-jump");
    let store = scratch.0.join("store");
    for (kind, stripped) in [("ld", "_n"), ("ld", ""), ("fold", "_n"), ("fold", "")] {
        let names = symbols(&fixture(&format!("cold_jump_{kind}_base_n.elf")));
        let old = fixture(&format!("cold_jump_{kind}_base{stripped}.elf"));
        let new = fixture(&format!("cold_jump_{kind}_edit{stripped}.elf"));
        let [changed, same_code, identical] = ["changed", "same_code", "identical"]
            .map(|view| rows(&store, &old, &new, view, &[], &names));
        for owner in ["cj_base", "cj_table"] {
            assert!(!identical.contains_key(owner), "{old}: {identical:?}");
        }
        // gold drops the name of the part it folds into cj_zero.
        for (owner, named) in [("cj_base", kind == "ld"), ("cj_table", true)] {
            let view = if named && stripped == "_n" {
                &changed
            } else {
                &same_code
            };
            assert!(view.contains_key(owner), "{old} {owner}: {view:?}");
        }
        assert!(changed.contains_key("cj_leaf"), "{old}: {changed:?}");
        for caller in ["cj_tail", "cj_frame", "cj_maybe"] {
            assert!(same_code.contains_key(caller), "{old}: {same_code:?}");
        }
        assert!(!changed.contains_key("cj_calm"), "{old}: {changed:?}");
        for build in [&old, &new] {
            let changed = rows(&store, build, build, "changed", &[], &names);
            assert!(changed.is_empty(), "{build}: {changed:?}");
        }
    }
}

#[test]
fn a_jump_into_a_cold_part_that_looks_like_a_tail_call_hides_no_change() {
    // The edit changes the cold parts of ce2_wait, which jumps there without
    // a branch or call before, and of ce2_flags, which does so right behind
    // a pop. With the parts' names both are changed; stripped, nothing says
    // whose the parts are, and neither is identical. ce2_leaf changes too:
    // ce2_framed tail-calls it behind a `leave`, which only an epilogue has,
    // so its own code is all of it and it stays identical.
    let scratch = Scratch::new("bindiff-data-cold-entry");
    let store = scratch.0.join("store");
    let names = symbols(&fixture("cold_entry_base_n.elf"));
    for (stripped, view) in [("_n", "changed"), ("", "same_code")] {
        let old = fixture(&format!("cold_entry_base{stripped}.elf"));
        let new = fixture(&format!("cold_entry_edit{stripped}.elf"));
        let listed = rows(&store, &old, &new, view, &[], &names);
        for owner in ["ce2_wait", "ce2_flags"] {
            assert!(listed.contains_key(owner), "{old} {owner}: {listed:?}");
        }
        let changed = rows(&store, &old, &new, "changed", &[], &names);
        assert!(changed.contains_key("ce2_leaf"), "{old}: {changed:?}");
        let identical = rows(&store, &old, &new, "identical", &[], &names);
        assert!(identical.contains_key("ce2_framed"), "{old}: {identical:?}");
    }
}

#[test]
fn a_jump_to_a_function_not_next_in_the_unwind_table_is_a_tail_call() {
    // gcc writes the FDE of a cold part right behind its function's, and GNU
    // ld keeps that order. The edit changes ct_far, which ct_past_far
    // tail-calls past the FDE of ct_mid, and ct_near, whose FDE is right
    // before ct_past_near's, which tail-calls it; ct_near never goes to
    // ct_past_near, so that is no part of it. Both callers are unchanged
    // code. It also changes the cold part of ct_wait, the next FDE, and so
    // ct_wait. gold folds equal code, and then the FDE at the target may be
    // another function's: no tail call is proven there.
    let scratch = Scratch::new("bindiff-data-cold-order");
    let store = scratch.0.join("store");
    for (kind, stripped) in [("ld", "_n"), ("ld", ""), ("fold", "_n"), ("fold", "")] {
        let names = symbols(&fixture(&format!("cold_order_{kind}_base_n.elf")));
        let old = fixture(&format!("cold_order_{kind}_base{stripped}.elf"));
        let new = fixture(&format!("cold_order_{kind}_edit{stripped}.elf"));
        let [changed, same_code, identical] = ["changed", "same_code", "identical"]
            .map(|view| rows(&store, &old, &new, view, &[], &names));
        for function in ["ct_far", "ct_near"] {
            assert!(changed.contains_key(function), "{old}: {changed:?}");
        }
        let callers = if kind == "ld" { &identical } else { &same_code };
        for caller in ["ct_past_far", "ct_past_near"] {
            assert!(callers.contains_key(caller), "{old} {caller}: {callers:?}");
        }
        assert!(changed.contains_key("ct_wait"), "{old}: {changed:?}");
        assert!(identical.contains_key("ct_mid"), "{old}: {identical:?}");
    }
}

#[test]
fn a_jump_through_a_slot_of_the_programs_own_may_enter_the_function() {
    // cs_run goes to its cold part by `jmp *slot(%rip)` through a static
    // variable alone, and the part jumps back to cs_run's start: that is no
    // tail call, and the edit changes the code it goes to. The part's own
    // bytes are the same.
    let scratch = Scratch::new("bindiff-data-cold-slot");
    let store = scratch.0.join("store");
    let names = symbols(&fixture("cold_slot_base_n.elf"));
    for stripped in ["_n", ""] {
        let old = fixture(&format!("cold_slot_base{stripped}.elf"));
        let new = fixture(&format!("cold_slot_edit{stripped}.elf"));
        let [changed, same_code] =
            ["changed", "same_code"].map(|view| rows(&store, &old, &new, view, &[], &names));
        assert!(changed.contains_key("cs_run"), "{old}: {changed:?}");
        assert!(
            same_code.contains_key("cs_run.cold"),
            "{old}: {same_code:?}"
        );
    }
}

#[test]
fn a_tail_call_through_a_static_pointer_hides_no_change_in_a_table() {
    // ht_idle reads a constant table whose first entries are its own
    // address, and leaves by `jmp *slot(%rip)`. The table is no jump table:
    // the edit changes a number behind those entries, so ht_idle, the same
    // code, is changed.
    let scratch = Scratch::new("bindiff-data-hook-table");
    let store = scratch.0.join("store");
    let names = symbols(&fixture("hook_table_base_n.elf"));
    for stripped in ["_n", ""] {
        let old = fixture(&format!("hook_table_base{stripped}.elf"));
        let new = fixture(&format!("hook_table_edit{stripped}.elf"));
        let changed = rows(&store, &old, &new, "changed", &[], &names);
        assert!(changed.contains_key("ht_idle"), "{old}: {changed:?}");
    }
}

#[test]
fn a_linker_that_folds_is_not_taken_for_gnu_ld_by_its_layout() {
    // lld folded the cold part of ct_two into that of ct_one, so ct_two's
    // jump goes past the FDE of ct_mid, and -Ttext gives the image GNU ld's
    // order of sections. The edit changes the part, so ct_two is not
    // identical.
    let scratch = Scratch::new("bindiff-data-cold-text");
    let store = scratch.0.join("store");
    let names = symbols(&fixture("cold_text_base_n.elf"));
    for stripped in ["_n", ""] {
        let old = fixture(&format!("cold_text_base{stripped}.elf"));
        let new = fixture(&format!("cold_text_edit{stripped}.elf"));
        let identical = rows(&store, &old, &new, "identical", &[], &names);
        assert!(!identical.contains_key("ct_two"), "{old}: {identical:?}");
        assert!(identical.contains_key("ct_mid"), "{old}: {identical:?}");
    }
}

#[test]
fn a_cold_part_that_shows_another_functions_name_hides_no_change() {
    // The object cx_switch is in lost its local symbols before the link, so
    // its cold part, which the edit changes, shows only the name of cx_none,
    // a function without code at the same address. The other object's part
    // kept its name, which says nothing about this one.
    let scratch = Scratch::new("bindiff-data-cold-mixed");
    let store = scratch.0.join("store");
    let (old, new) = (
        fixture("cold_mixed_base.elf"),
        fixture("cold_mixed_edit.elf"),
    );
    let names = symbols(&old);
    assert!(names.values().any(|name| name == "cx_other.cold"));
    assert!(!names.values().any(|name| name == "cx_switch.cold"));
    let same_code = rows(&store, &old, &new, "same_code", &[], &names);
    assert!(same_code.contains_key("cx_switch"), "{same_code:?}");
    // With both objects' symbols the part is cx_switch's by name.
    let (old, new) = (
        fixture("cold_mixed_base_n.elf"),
        fixture("cold_mixed_edit_n.elf"),
    );
    let changed = rows(&store, &old, &new, "changed", &[], &symbols(&old));
    assert!(changed.contains_key("cx_switch"), "{changed:?}");
}

#[test]
fn zeros_a_linker_puts_behind_a_cold_part_are_no_code_of_it() {
    // Only cp_main and the new cp_added differ; the part of cp_last is the
    // last one in the old build alone, with gold's zeros behind it.
    let scratch = Scratch::new("bindiff-data-cold-pad");
    let store = scratch.0.join("store");
    let names = symbols(&fixture("cold_pad_base_n.elf"));
    for stripped in ["_n", ""] {
        let old = fixture(&format!("cold_pad_base{stripped}.elf"));
        let new = fixture(&format!("cold_pad_edit{stripped}.elf"));
        for (old, new) in [(&old, &new), (&new, &old)] {
            let base = symbols(&fixture(if old.contains("base") {
                "cold_pad_base_n.elf"
            } else {
                "cold_pad_edit_n.elf"
            }));
            let changed = rows(&store, old, new, "changed", &[], &base);
            for function in ["cp_first", "cp_last", "cp_last.cold"] {
                assert!(!changed.contains_key(function), "{old}: {changed:?}");
            }
            assert!(changed.contains_key("cp_main"), "{old}: {changed:?}");
        }
        let identical = rows(&store, &old, &new, "identical", &[], &names);
        assert!(identical.contains_key("cp_last"), "{old}: {identical:?}");
    }
}

#[test]
fn the_same_jump_over_another_distance_is_no_change() {
    // jw_mid grows between jw_near and the function it jumps to, so that
    // the jump needs a distance of four bytes instead of one.
    let scratch = Scratch::new("bindiff-data-jump-width");
    let store = scratch.0.join("store");
    let names = symbols(&fixture("jump_width_base_n.elf"));
    for stripped in ["_n", ""] {
        let old = fixture(&format!("jump_width_base{stripped}.elf"));
        let new = fixture(&format!("jump_width_edit{stripped}.elf"));
        let identical = rows(&store, &old, &new, "identical", &[], &names);
        for function in ["jw_near", "jw_sink"] {
            assert!(identical.contains_key(function), "{old}: {identical:?}");
        }
        let changed = rows(&store, &old, &new, "changed", &[], &names);
        assert!(changed.contains_key("jw_mid"), "{old}: {changed:?}");
    }
}

#[test]
fn twins_that_differ_in_the_distance_of_a_jump_still_pair() {
    // jt_near and jt_far read different tables and are the same code but for
    // the distance of their jump. The edit changes both tables, so both are
    // changed, each paired with itself, and jt_main, which calls them as
    // before, is identical.
    let scratch = Scratch::new("bindiff-data-jump-twins");
    let store = scratch.0.join("store");
    let names = symbols(&fixture("jump_twins_base_n.elf"));
    for stripped in ["_n", ""] {
        let old = fixture(&format!("jump_twins_base{stripped}.elf"));
        let new = fixture(&format!("jump_twins_edit{stripped}.elf"));
        let changed = rows(&store, &old, &new, "changed", &[], &names);
        for function in ["jt_near", "jt_far"] {
            assert!(changed.contains_key(function), "{old}: {changed:?}");
        }
        let identical = rows(&store, &old, &new, "identical", &[], &names);
        assert!(identical.contains_key("jt_main"), "{old}: {identical:?}");
    }
}

#[test]
fn code_a_function_jumps_to_that_jumps_back_into_it_is_compared_as_its_own() {
    // jb_one and jb_two both jump to the block jb_rare, which jumps back
    // into the middle of jb_one: nothing ties the block to one function as
    // a part, but jb_one runs it as its own code. The edit changes only the
    // block, so jb_one is not identical or the same code.
    let scratch = Scratch::new("bindiff-data-jump-back");
    let store = scratch.0.join("store");
    let names = symbols(&fixture("jump_back_base_n.so"));
    for (old, new, extra) in [
        ("jump_back_base.so", "jump_back_edit.so", &[][..]),
        (
            "jump_back_base_n.so",
            "jump_back_edit_n.so",
            &["--no-names"][..],
        ),
    ] {
        let (old, new) = (fixture(old), fixture(new));
        for view in ["identical", "same_code"] {
            let listed = rows(&store, &old, &new, view, extra, &names);
            assert!(
                !listed.contains_key("jb_one"),
                "{old} {extra:?} {view}: {listed:?}"
            );
        }
        let changed = rows(&store, &old, &new, "changed", extra, &names);
        assert!(
            changed.contains_key("jb_one"),
            "{old} {extra:?}: {changed:?}"
        );
    }
}

#[test]
fn the_same_slot_of_one_class_pairs_functions_of_the_same_code() {
    let scratch = Scratch::new("bindiff-data-vtable");
    let store = scratch.0.join("store");
    for optimisation in ["O0", "O2"] {
        let old = fixture(&format!("places_{optimisation}_base.elf"));
        let names = symbols(&old);
        // Without names a_one and b_one (and a_two and b_two) have the
        // same code and nothing calls them: only the virtual tables of
        // their classes tell them apart.
        for (edit, changed_slot) in [("base", None), ("vslot", Some("b_two"))] {
            let new = fixture(&format!("places_{optimisation}_{edit}.elf"));
            let answer = |view: &str| {
                zword(
                    &store,
                    &[
                        "diff",
                        &old,
                        &new,
                        "--view",
                        view,
                        "--limit",
                        "256",
                        "--no-names",
                    ],
                )
            };
            let identical = answer("identical");
            let changed = answer("changed");
            for function in ["a_one", "a_two", "b_one", "b_two"] {
                let (row, class) = if Some(function) == changed_slot {
                    (row_of(&changed, &names, function), "changed")
                } else {
                    (row_of(&identical, &names, function), "identical")
                };
                let row = row.unwrap_or_else(|| {
                    panic!("{optimisation} {edit}: {function} is not {class}: {changed}")
                });
                assert_eq!(row["basis"], "vtable_slot", "{optimisation} {edit}: {row}");
            }
        }
    }
}

#[test]
fn a_tie_with_one_candidate_on_each_side_is_a_pair() {
    let scratch = Scratch::new("bindiff-data-tie");
    let store = scratch.0.join("store");
    for optimisation in ["O0", "O2"] {
        let old = fixture(&format!("places_{optimisation}_base.elf"));
        for edit in EDITS {
            let new = fixture(&format!("places_{optimisation}_{edit}.elf"));
            let answer = zword(
                &store,
                &[
                    "diff",
                    &old,
                    &new,
                    "--view",
                    "unmatched",
                    "--limit",
                    "256",
                    "--no-names",
                ],
            );
            for group in answer["rows"].as_array().unwrap() {
                let (olds, news) = (
                    group["old"].as_array().unwrap().len(),
                    group["new"].as_array().unwrap().len(),
                );
                assert!(
                    olds > 1 || news > 1,
                    "{optimisation} {edit}: a group of one and one: {group}"
                );
            }
        }
    }
}

#[test]
fn a_call_through_a_pair_its_caller_made_is_not_proven() {
    // f_sel calls w_one in build 1 and w_two in build 2. Without names
    // the two have the same code (each writes a global of its own), so
    // only f_sel's call ties w_one to w_two: that pairing rests on f_sel's
    // call and cannot prove the call unchanged. r_all's code is its own
    // alone, so its pairing proves c_all's call, though what r_all reads
    // is not proven.
    let scratch = Scratch::new("bindiff-data-callee-twins");
    let store = scratch.0.join("store");
    let (old, new) = (fixture("callee_twins_1.elf"), fixture("callee_twins_2.elf"));
    let names = symbols(&old);
    let identical = rows(&store, &old, &new, "identical", &["--no-names"], &names);
    for function in ["f_sel", "w_one", "w_two"] {
        assert!(
            !identical.contains_key(function),
            "{function} is identical: {identical:?}"
        );
    }
    assert!(identical.contains_key("c_all"), "{identical:?}");
    let same_code = zword(
        &store,
        &[
            "diff",
            &old,
            &new,
            "--view",
            "same_code",
            "--limit",
            "256",
            "--no-names",
        ],
    );
    let row = row_of(&same_code, &names, "f_sel").unwrap_or_else(|| panic!("{same_code}"));
    assert_eq!(row["unproven"], serde_json::json!(["calls"]), "{row}");
    let row = row_of(&same_code, &names, "r_all").unwrap_or_else(|| panic!("{same_code}"));
    assert_eq!(row["basis"], "exact_code", "{row}");
}

#[test]
fn pairs_the_callers_choose_among_twins_do_not_map_data_alone() {
    // Without names, wb_set and wc_set have the same code, and so do
    // wb_add and wc_add: f_sel's calls alone pair the b writers of build 1
    // with the c writers of build 2, and those two pairs are the only ones
    // that say b became c. Their votes do not prove it, so neither pair
    // is identical.
    let scratch = Scratch::new("bindiff-data-twin-fields");
    let store = scratch.0.join("store");
    let (old, new) = (fixture("twin_fields_1.elf"), fixture("twin_fields_2.elf"));
    let names = symbols(&old);
    let identical = rows(&store, &old, &new, "identical", &["--no-names"], &names);
    for function in ["wb_set", "wb_add"] {
        assert!(
            !identical.contains_key(function),
            "{function} is identical: {identical:?}"
        );
    }
}

#[test]
fn readers_that_switch_to_another_zero_global_do_not_blame_its_writers() {
    let scratch = Scratch::new("bindiff-data-maj");
    let store = scratch.0.join("store");
    for optimisation in ["O0", "O2"] {
        let old = fixture(&format!("places_{optimisation}_base.elf"));
        let new = fixture(&format!("places_{optimisation}_maj.elf"));
        let names = symbols(&old);
        let changed = rows(&store, &old, &new, "changed", &["--no-names"], &names);
        let identical = rows(&store, &old, &new, "identical", &["--no-names"], &names);
        for writer in ["w1", "w2"] {
            assert!(
                !changed.contains_key(writer),
                "{optimisation}: {writer} is changed: {changed:?}"
            );
        }
        for reader in ["t_maj", "r_a", "r_b", "r_c"] {
            assert!(
                !identical.contains_key(reader),
                "{optimisation}: {reader} is identical"
            );
        }
    }
}

#[test]
fn an_identical_pair_shows_no_pseudocode_difference() {
    let scratch = Scratch::new("bindiff-data-text");
    let store = scratch.0.join("store");
    let old = fixture("places_O2_base.elf");
    let new = fixture("places_O2_winit.elf");
    let pair = zword(
        &store,
        &["diff", &old, &new, "--view", "pair", "--function", "u_sum"],
    );
    assert_eq!(pair["pair"]["class"], "identical", "{pair}");
    assert_eq!(pair["pseudocode_diff"]["equal"], true, "{pair}");
}

#[test]
fn a_number_that_is_also_a_mapped_address_stays_a_number_in_the_text() {
    let scratch = Scratch::new("bindiff-data-number");
    let store = scratch.0.join("store");
    let (old, new) = (fixture("bounds_base.so"), fixture("bounds_bound.so"));
    let pair = zword(
        &store,
        &[
            "diff",
            &old,
            &new,
            "--view",
            "pair",
            "--function",
            "t_bound",
        ],
    );
    assert_eq!(pair["pair"]["class"], "changed", "{pair}");
    let lines: Vec<&str> = pair["pseudocode_diff"]["hunk_lines"]
        .as_array()
        .unwrap_or_else(|| panic!("{pair}"))
        .iter()
        .filter_map(|line| line["text"].as_str())
        .collect();
    // decompile shows the comparison with the number (0x2000, or 0x2001
    // as compiled); so must the diff, on
    // both sides of the changed line.
    for kind in ["-", "+"] {
        assert!(
            pair["pseudocode_diff"]["hunk_lines"]
                .as_array()
                .unwrap()
                .iter()
                .any(|line| line["kind"] == kind
                    && line["text"]
                        .as_str()
                        .is_some_and(|text| (text.contains("0x2000") || text.contains("0x2001")))),
            "{lines:#?}"
        );
    }
    assert!(
        lines.iter().all(|line| !line.contains("data_")),
        "{lines:#?}"
    );
}

/// One pair of the numbers fixtures: its class and the hunk lines that
/// differ ("-" and "+" lines).
fn numbers_pair(
    store: &Path,
    old: &str,
    new: &str,
    function: &str,
) -> (String, Vec<String>, Value) {
    let path = |name: &str| fixture(&format!("../bindiff_numbers/{name}"));
    let reply = zword(
        store,
        &[
            "diff",
            &path(old),
            &path(new),
            "--view",
            "pair",
            "--function",
            function,
            "--limit",
            "256",
        ],
    );
    let class = reply["pair"]["class"]
        .as_str()
        .unwrap_or_else(|| panic!("{old} {new} {function}: {reply}"))
        .to_owned();
    let lines = reply["pseudocode_diff"]["hunk_lines"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|line| line["kind"] == "-" || line["kind"] == "+")
        .map(|line| {
            format!(
                "{}{}",
                line["kind"].as_str().unwrap(),
                line["text"].as_str().unwrap()
            )
        })
        .collect();
    (class, lines, reply)
}

#[test]
fn an_address_printed_as_one_number_reads_as_data_and_a_number_stays_a_number() {
    let scratch = Scratch::new("bindiff-data-numbers");
    let store = scratch.0.join("store");
    // A table address plus an index offset, which decompile prints as one
    // number: a stripped PIE (lea of the table, then [reg+reg+0x10]) and
    // MSVC (lea of the image base, then [reg+reg+rva]). The data moves
    // only: no line differs.
    for (old, new, function, numbers) in [
        ("pies_a", "pies_b", "0x1180", ["0x2030", "0x3030"]),
        ("pies_a", "pies_b", "0x1200", ["0x2030", "0x3030"]),
        (
            "pe_a.dll",
            "pe_b.dll",
            "f_addr",
            ["0x18000e2f0", "0x18000f2f0"],
        ),
    ] {
        let (_, lines, reply) = numbers_pair(&store, old, new, function);
        for number in numbers {
            assert!(
                !lines.iter().any(|line| line.contains(number)),
                "{old} {new} {function}: {lines:?} {reply}"
            );
        }
    }
    // A compare constant equal to the address of the table the function
    // also reads, both moved: changed, and the constant shows.
    let (class, lines, reply) = numbers_pair(&store, "pie_h", "pie_i", "f_w");
    assert_eq!(class, "changed", "{reply}");
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with('-') && line.contains("0x8020"))
            && lines
                .iter()
                .any(|line| line.starts_with('+') && line.contains("0x9020")),
        "{lines:?}"
    );
    // A 64-bit constant no base relocation patches is a number: when it
    // changes, the pair is changed and the line shows it.
    let (class, lines, reply) = numbers_pair(&store, "pe_d.dll", "pe_e.dll", "f_both64");
    assert_eq!(class, "changed", "{reply}");
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with('-') && line.contains("18000e2f0"))
            && lines
                .iter()
                .any(|line| line.starts_with('+') && line.contains("18000f2f0")),
        "{lines:?}"
    );
    // An identical pair has equal text: a table moved inside a named
    // object whose bytes there are the same.
    for function in ["f_addr", "f_both"] {
        let (class, lines, reply) = numbers_pair(&store, "exe_a", "exe_b", function);
        assert!(
            class != "identical" || lines.is_empty(),
            "{function}: {lines:?} {reply}"
        );
    }
    // A compare constant in the mapped range shows as a number on both
    // sides.
    for (old, new, removed, added) in [
        ("so_a", "so_c", "0x2000", "0x2001"),
        ("exe_a", "exe_c", "0x2000", "0x2001"),
    ] {
        let (class, lines, reply) = numbers_pair(&store, old, new, "f_both");
        assert_eq!(class, "changed", "{old} {new}: {reply}");
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with('-') && line.contains(removed))
                && lines
                    .iter()
                    .any(|line| line.starts_with('+') && line.contains(added)),
            "{old} {new}: {lines:?}"
        );
    }
    // The constant equals the table's address in each build.
    let (class, lines, reply) = numbers_pair(&store, "so_d", "so_e", "f_both");
    assert_eq!(class, "changed", "{reply}");
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with('-') && line.contains("== 0x"))
            && lines
                .iter()
                .any(|line| line.starts_with('+') && line.contains("== 0x")),
        "{lines:?}"
    );
}

#[test]
fn a_field_or_element_read_behind_a_global_shows_its_offset_on_both_sides() {
    let scratch = Scratch::new("bindiff-data-fields");
    let store = scratch.0.join("store");
    // Each function reads another field or element of the same global:
    // changed, the text is not equal, and both offsets show as numbers
    // (`&gs + 0x4` and `&gs + 0x8`, or the value of a GOT slot plus 8
    // and 0xc), never as a renumbered `off_<n>` on one side or both.
    for (old, new) in [
        ("fld_so_a", "fld_so_b"),
        ("fld_pie_a", "fld_pie_b"),
        ("fld_exe_a", "fld_exe_b"),
        ("fld_pe_a.dll", "fld_pe_b.dll"),
    ] {
        for function in ["f_fld", "f_idx", "f_two"] {
            let (class, lines, reply) = numbers_pair(&store, old, new, function);
            let case = format!("{old} {new} {function}");
            assert_eq!(class, "changed", "{case}: {reply}");
            assert_ne!(
                reply["pseudocode_diff"]["equal"], true,
                "{case}: {lines:?} {reply}"
            );
            assert!(
                lines.iter().any(|line| line.starts_with('-'))
                    && lines.iter().any(|line| line.starts_with('+'))
                    && !lines.iter().any(|line| line.contains("off_")),
                "{case}: {lines:?}"
            );
        }
    }
}

/// Pairs of a view as (old name, new name), named by each side's symbols.
fn named_pairs(
    store: &Path,
    old: &str,
    new: &str,
    view: &str,
    extra: &[&str],
) -> Vec<(String, String)> {
    // A stripped build (`_les_`) is named by the build it was linked
    // with symbols from (`_le_`): the same addresses.
    let named = |path: &str| symbols(&path.replace("_les_", "_le_"));
    let (old_names, new_names) = (named(old), named(new));
    let mut args = vec!["diff", old, new, "--view", view, "--limit", "256"];
    args.extend_from_slice(extra);
    let answer = zword(store, &args);
    let name = |names: &HashMap<u64, String>, row: &Value| {
        let address = u64::from_str_radix(
            row["address"].as_str().unwrap().trim_start_matches("0x"),
            16,
        )
        .unwrap();
        names
            .get(&address)
            .cloned()
            .unwrap_or_else(|| format!("{address:#x}"))
    };
    answer["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("{answer}"))
        .iter()
        .map(|row| (name(&old_names, &row["old"]), name(&new_names, &row["new"])))
        .collect()
}

#[test]
fn virtual_tables_of_compiled_classes_pair_their_slots_and_never_hide_a_shift() {
    let scratch = Scratch::new("bindiff-data-classes");
    let store = scratch.0.join("store");
    for visibility in ["hidden", "default"] {
        for optimisation in ["O0", "O2"] {
            let build =
                |edit: &str| fixture(&format!("classes_{visibility}_{optimisation}_{edit}.so"));
            let base = build("base");
            let case = format!("{visibility} {optimisation}");
            // Without names the slot functions are twins: only their
            // tables pair them, directly or through the loader's slots.
            let summary = zword(&store, &["diff", &base, &base, "--no-names"]);
            assert!(
                summary["counts"]["by_basis"]["vtable_slot"]
                    .as_u64()
                    .is_some_and(|count| count > 0),
                "{case}: {summary}"
            );
            // A slot pair proves which function a slot holds, not the data
            // it reads: same_code unless other pairs prove that.
            let pairs: Vec<_> = ["identical", "same_code"]
                .into_iter()
                .flat_map(|view| named_pairs(&store, &base, &base, view, &["--no-names"]))
                .collect();
            for (old, new) in &pairs {
                assert_eq!(old, new, "{case}: base against itself");
            }
            // One twin of each class, the second named by two letters.
            for twin in ["_ZN5Shape4sideEi", "_ZN2Ox4seedEi"] {
                assert!(
                    pairs.iter().any(|(old, _)| old == twin),
                    "{case}: {twin} unpaired in {pairs:?}"
                );
            }
            // A shifted or swapped table pairs other functions, which then
            // read other data: changed, never identical or the same code.
            // The code that installs a changed table, or loads a changed
            // table of pointers (through the GOT when it is exported), is
            // never identical: with names it is changed.
            // The constructor installs Shape's table, or make_shape where
            // the constructor is inlined.
            let names = symbols(&base);
            let installer = ["_ZN5ShapeC2Ev", "_ZN5ShapeC1Ev"]
                .into_iter()
                .find(|name| names.values().any(|known| known == name))
                .unwrap_or("make_shape");
            for (edit, users) in [
                ("vins", &[installer][..]),
                ("vswap", &[][..]),
                ("ops", &["t_ops"][..]),
            ] {
                let new = build(edit);
                for extra in [&[][..], &["--no-names"][..]] {
                    for view in ["identical", "same_code"] {
                        let pairs = named_pairs(&store, &base, &new, view, extra);
                        for (old, new) in &pairs {
                            assert_eq!(old, new, "{case} {edit} {extra:?}: {view} pair");
                        }
                        for user in users {
                            assert!(
                                view == "same_code" && !extra.is_empty()
                                    || !pairs.iter().any(|(old, _)| old == user),
                                "{case} {edit} {extra:?}: {user} is {view}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_hidden_table_read_through_a_relative_got_slot_is_compared_by_what_it_holds() {
    let scratch = Scratch::new("bindiff-data-hidden-got");
    let store = scratch.0.join("store");
    for optimisation in ["O0", "O2"] {
        let base = fixture(&format!("hidden_{optimisation}_base.so"));
        let new = fixture(&format!("hidden_{optimisation}_ops.so"));
        // The entries of the table trade places: the function that reads
        // the table through the slot is changed, never identical.
        let pair = zword(
            &store,
            &[
                "diff",
                &base,
                &new,
                "--view",
                "pair",
                "--function",
                "t_hidden",
            ],
        );
        assert_eq!(pair["pair"]["class"], "changed", "{optimisation}: {pair}");
        for view in ["identical", "same_code"] {
            let pairs = named_pairs(&store, &base, &new, view, &[]);
            assert!(
                !pairs.iter().any(|(old, _)| old == "t_hidden"),
                "{optimisation}: t_hidden is {view}"
            );
        }
        // Without names it is never identical either.
        let pairs = named_pairs(&store, &base, &new, "identical", &["--no-names"]);
        assert!(
            !pairs.iter().any(|(old, _)| old == "t_hidden"),
            "{optimisation}: t_hidden is identical without names"
        );
    }
}

#[test]
fn a_thread_local_variable_is_compared_by_which_it_is_and_its_initial_value() {
    let scratch = Scratch::new("bindiff-data-tls");
    let store = scratch.0.join("store");
    for optimisation in ["O0", "O2"] {
        for model in [
            "gd_{}.so",
            "ie_{}.so",
            "ld_{}.so",
            "desc_{}.so",
            "ldesc_{}.so",
            "le_{}.elf",
            "les_{}.elf",
        ] {
            let build =
                |edit: &str| fixture(&format!("tls_{optimisation}_{}", model.replace("{}", edit)));
            let base = build("base");
            let case = format!("{optimisation} {model}");
            // The same build: the reader pairs, and is never changed.
            let same = named_pairs(&store, &base, &base, "changed", &[]);
            assert!(same.is_empty(), "{case}: {same:?}");
            // Another variable read, or another initial value, of a
            // variable or of an element read with an index: never
            // identical, with names or without.
            for (edit, reader) in [
                ("tread", "t_tls"),
                ("tval", "t_tls"),
                ("tz", "t_zero"),
                ("tarr", "t_arr"),
            ] {
                let new = build(edit);
                for extra in [&[][..], &["--no-names"][..]] {
                    let identical = named_pairs(&store, &base, &new, "identical", extra);
                    assert!(
                        !identical.iter().any(|(old, _)| old == reader),
                        "{case} {edit} {extra:?}: {reader} is identical"
                    );
                }
            }
            // A reader of a variable with no initial value whose
            // neighbour's initial value changes stays what it was.
            let identical = named_pairs(&store, &base, &build("tval"), "identical", &[]);
            let same_code = named_pairs(&store, &base, &build("tval"), "same_code", &[]);
            assert!(
                identical
                    .iter()
                    .chain(&same_code)
                    .any(|(old, _)| old == "t_zero"),
                "{case}: t_zero changed"
            );
        }
    }
}

#[test]
fn a_body_a_linker_folded_maps_its_places_the_same_way_under_each_name() {
    let scratch = Scratch::new("bindiff-data-folded");
    let store = scratch.0.join("store");
    // The old build folds g_fld into f_fld and g_idx into f_idx (MSVC's
    // default /OPT:ICF, lld and gold --icf=all); the new one reads the
    // next field or element, whose bytes are equal, in f_fld, f_idx and
    // f_w2, while g_fld and g_idx still read the first. The folded body
    // under the name g_idx says the old place is the new first element,
    // so no reader of the moved place is identical.
    for (build, readers) in [
        ("pe", &["f_fld", "f_idx", "f_w2"][..]),
        ("lld", &["f_fld", "f_idx", "f_w2"][..]),
        ("gold", &["f_fld"][..]),
    ] {
        let extension = if build == "pe" { "dll" } else { "so" };
        let base = fixture(&format!("folded_{build}_base.{extension}"));
        let next = fixture(&format!("folded_{build}_next.{extension}"));
        for function in readers {
            let reply = zword(
                &store,
                &[
                    "diff",
                    &base,
                    &next,
                    "--view",
                    "pair",
                    "--function",
                    function,
                ],
            );
            assert_ne!(
                reply["pair"]["class"], "identical",
                "{build} {function}: {reply}"
            );
        }
        // An identical pair lists no kind of change.
        for (old, new) in [(&base, &next), (&base, &base)] {
            let answer = zword(
                &store,
                &["diff", old, new, "--view", "identical", "--limit", "256"],
            );
            for row in answer["rows"]
                .as_array()
                .unwrap_or_else(|| panic!("{answer}"))
            {
                let changes = row["changes"].as_array().map_or(0, Vec::len);
                assert_eq!(changes, 0, "{build}: {row}");
            }
        }
    }
}

#[test]
fn an_instruction_prefix_is_part_of_what_the_code_does() {
    let scratch = Scratch::new("bindiff-data-prefix");
    let store = scratch.0.join("store");
    // Each function differs from the other build in one prefix only:
    // notrack on an indirect call or jump (which drops the indirect
    // branch check), lock, gs, xacquire, rep. None is identical; the same
    // build is.
    for optimisation in ["O0", "O2"] {
        let base = fixture(&format!("prefix_{optimisation}_base.so"));
        let edited = fixture(&format!("prefix_{optimisation}_prefix.so"));
        let identical = named_pairs(&store, &base, &edited, "identical", &[]);
        for function in ["nc", "nj", "lk", "sg", "hl", "rp"] {
            assert!(
                !identical.iter().any(|(old, _)| old == function),
                "{optimisation}: {function} is identical: {identical:?}"
            );
        }
        let same = named_pairs(&store, &base, &base, "identical", &[]);
        for function in ["nc", "nj", "lk", "sg", "hl", "rp"] {
            assert!(
                same.iter().any(|(old, _)| old == function),
                "{optimisation}: {function} is not identical to itself: {same:?}"
            );
        }
    }
}

#[test]
fn an_avx512_operand_decoration_is_part_of_what_the_code_does() {
    let scratch = Scratch::new("bindiff-data-decor");
    let store = scratch.0.join("store");
    // Each function differs from the other build in one decoration only:
    // the rounding mode, a broadcast element in place of a full load,
    // zeroing in place of merging, suppressed exceptions, a mask. None is
    // identical; the same build is.
    let functions = ["rc", "bc", "mz", "sa", "em"];
    for compiler in ["gcc", "clang"] {
        for optimisation in ["O0", "O2"] {
            let case = format!("{compiler} {optimisation}");
            let base = fixture(&format!("decor_{compiler}_{optimisation}_base.so"));
            let edited = fixture(&format!("decor_{compiler}_{optimisation}_decor.so"));
            let identical = named_pairs(&store, &base, &edited, "identical", &[]);
            // clang compiles both comparisons of sa to the same code.
            for function in functions
                .iter()
                .filter(|function| compiler != "clang" || **function != "sa")
            {
                assert!(
                    !identical.iter().any(|(old, _)| old == function),
                    "{case}: {function} is identical: {identical:?}"
                );
            }
            let same = named_pairs(&store, &base, &base, "identical", &[]);
            for function in functions {
                assert!(
                    same.iter().any(|(old, _)| old == function),
                    "{case}: {function} is not identical to itself: {same:?}"
                );
            }
        }
    }
}

#[test]
fn a_pair_is_found_by_a_name_annotated_in_a_stripped_build() {
    let scratch = Scratch::new("bindiff-data-annotated");
    let store = scratch.0.join("store");
    let (old, new) = (
        fixture("places_O2_base_s.elf"),
        fixture("places_O2_cold_s.elf"),
    );
    // The stripped builds keep the addresses of the builds with symbols.
    let address = symbols(&fixture("places_O2_cold.elf"))
        .into_iter()
        .find_map(|(address, name)| (name == "t_glob").then_some(address))
        .unwrap();
    let pair = |side: &str| {
        zword(
            &store,
            &[
                "diff",
                &old,
                &new,
                "--view",
                "pair",
                "--function",
                "parse_globals",
                "--side",
                side,
            ],
        )
    };
    assert_eq!(pair("new")["status"], "not_found", "no such name yet");
    let annotated = zword(
        &store,
        &[
            "annotate",
            &new,
            "--kind",
            "function_name",
            "--address",
            &format!("{address:#x}"),
            "--value",
            "parse_globals",
        ],
    );
    assert_eq!(annotated["status"], "applied", "{annotated}");
    let found = pair("new");
    assert_eq!(
        found["pair"]["new"]["address"],
        format!("{address:#x}"),
        "{found}"
    );
    // The name belongs to the new build only.
    assert_eq!(pair("old")["status"], "not_found");
}

#[test]
fn an_imported_mangled_name_is_found_and_printed_demangled() {
    let scratch = Scratch::new("bindiff-data-imported-name");
    let store = scratch.0.join("store");
    let stripped = fixture("places_O2_base_s.elf");
    let names = symbols(&fixture("places_O2_base.elf"));
    let at = |wanted: &str| {
        names
            .iter()
            .find_map(|(address, name)| (name == wanted).then_some(*address))
            .unwrap()
    };
    let (address, first, second) = (at("t_glob"), at("t_order"), at("t_store"));
    // One mangled name, and one local name two functions carry (as two
    // files' static functions do), which is stored told apart by address.
    let list = scratch.0.join("names.nm");
    std::fs::write(
        &list,
        format!(
            "{address:016x} T _ZN6parser9take_globEv\n{first:016x} t _ZL4helpv.part.0\n{second:016x} t _ZL4helpv.part.0\n"
        ),
    )
    .unwrap();
    let imported = zword(
        &store,
        &["interop-import", &stripped, list.to_str().unwrap()],
    );
    assert_eq!(imported["status"], "applied", "{imported}");
    let text = zword(&store, &["decompile", &stripped, "_ZN6parser9take_globEv"]);
    let pseudocode = text["pseudocode"]
        .as_str()
        .unwrap_or_else(|| panic!("{text}"));
    assert!(pseudocode.contains("parser::take_glob("), "{pseudocode}");
    assert!(!pseudocode.contains("_ZN6parser"), "{pseudocode}");
    // find_function finds a name as pseudocode prints it, and a repeated
    // name at each function that carries it.
    let addresses = |query: &str| {
        let found = zword(&store, &["find-function", &stripped, query]);
        let matches = &found["annotated_matches"];
        assert_eq!(matches["match"], "as_shown", "{query}: {found}");
        let mut listed: Vec<String> = matches["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["address"].as_str().unwrap().to_owned())
            .collect();
        listed.sort();
        listed
    };
    assert_eq!(addresses("parser::take_glob"), [format!("{address:#x}")]);
    let mut both = vec![format!("{first:#x}"), format!("{second:#x}")];
    both.sort();
    assert_eq!(addresses("_ZL4helpv.part.0"), both);
}

#[test]
fn a_name_several_functions_carry_is_ambiguous_in_a_pair_lookup() {
    let scratch = Scratch::new("bindiff-data-names");
    let store = scratch.0.join("store");
    let pair = |old: &str, new: &str, function: &str| {
        zword(
            &store,
            &["diff", old, new, "--view", "pair", "--function", function],
        )
    };
    // Two overloads print as ov: neither is picked; the mangled name of
    // one finds it.
    let (base, new) = (fixture("names_base.so"), fixture("names_new.so"));
    let ov = pair(&base, &new, "ov");
    assert_eq!(ov["status"], "ambiguous", "{ov}");
    assert_eq!(ov["total"], 2, "{ov}");
    let one = pair(&base, &new, "_Z2ovd");
    assert_eq!(one["pair"]["class"], "changed", "{one}");
    // Stripped builds with their symbol lists imported: the file-local
    // helper of two units is ambiguous by its stored and its printed name;
    // calc, which only the list names, is found by either.
    let (base, new) = (fixture("names_base_s.so"), fixture("names_new_s.so"));
    for (build, list) in [(&base, "names_base.nm"), (&new, "names_new.nm")] {
        let imported = zword(&store, &["interop-import", build, &fixture(list)]);
        assert_eq!(imported["status"], "applied", "{imported}");
    }
    for name in ["_ZL6helperi", "helper"] {
        let helper = pair(&base, &new, name);
        assert_eq!(helper["status"], "ambiguous", "{name}: {helper}");
        assert_eq!(helper["total"], 2, "{name}: {helper}");
    }
    let calc = symbols(&fixture("names_base.so"))
        .into_iter()
        .find_map(|(address, name)| (name == "_Z4calci").then_some(address))
        .unwrap();
    for name in ["_Z4calci", "calc"] {
        let found = pair(&base, &new, name);
        assert_eq!(
            found["pair"]["old"]["address"],
            format!("{calc:#x}"),
            "{name}: {found}"
        );
    }
    let text = zword(&store, &["decompile", &base, "calc"]);
    assert_eq!(text["address"], format!("{calc:#x}"), "{text}");
    // A callee both builds name alike by import reads as that name in the
    // pair's pseudocode, not as its pair number.
    let caller = pair(&base, &new, "use_calc");
    let lines: Vec<&str> = caller["pseudocode_diff"]["hunk_lines"]
        .as_array()
        .unwrap_or_else(|| panic!("{caller}"))
        .iter()
        .filter_map(|line| line["text"].as_str())
        .collect();
    assert!(
        lines.iter().any(|line| line.contains("calc("))
            && !lines.iter().any(|line| line.contains("fn_")),
        "{lines:?}"
    );
}

#[test]
fn a_callee_that_changes_to_another_function_printed_alike_shows_as_a_changed_call() {
    let scratch = Scratch::new("bindiff-data-moves");
    let store = scratch.0.join("store");
    let pair = |old: &str, new: &str, function: &str| {
        zword(
            &store,
            &["diff", old, new, "--view", "pair", "--function", function],
        )
    };
    let calls = |reply: &Value, side: &str| -> Vec<String> {
        reply["code"]["calls"][side]["items"]
            .as_array()
            .unwrap_or_else(|| panic!("{reply}"))
            .iter()
            .map(|item| item.as_str().unwrap().to_owned())
            .collect()
    };
    // `both` calls one unit's file-local helper in the base build and the
    // other unit's in the new one; f calls ov(int), then ov(long); h calls
    // ovu(int), then ovu(unsigned), whose symbols differ but print alike.
    // Each callee pairs with its own copy, so the call changes pair: the
    // call lists and the text show it, whether the names come from the
    // tables or only from an imported symbol list.
    let check = |base: &str, new: &str| {
        for function in ["both", "f", "h"] {
            let reply = pair(base, new, function);
            assert_eq!(reply["status"], "partial", "{function}: {reply}");
            let (removed, added) = (calls(&reply, "removed"), calls(&reply, "added"));
            assert_eq!(removed.len(), 1, "{function}: {reply}");
            assert_eq!(added.len(), 1, "{function}: {reply}");
            assert_ne!(removed, added, "{function}: {reply}");
            assert_eq!(
                reply["pseudocode_diff"]["equal"], false,
                "{function}: {reply}"
            );
            let lines: Vec<&str> = reply["pseudocode_diff"]["hunk_lines"]
                .as_array()
                .unwrap_or_else(|| panic!("{reply}"))
                .iter()
                .filter(|line| line["kind"] != " ")
                .filter_map(|line| line["text"].as_str())
                .collect();
            // ovu is called through its import: it reads with its symbol.
            let printed = match function {
                "both" => "helper/fn_",
                "f" => "ov/fn_",
                _ => "ovu/_Z3ovu",
            };
            assert!(
                lines.iter().any(|line| line.contains(printed)),
                "{function}: {lines:?}"
            );
        }
    };
    check(&fixture("moves_base.so"), &fixture("moves_new.so"));
    let (base, new) = (fixture("moves_base_s.so"), fixture("moves_new_s.so"));
    for (build, list) in [(&base, "moves_base.nm"), (&new, "moves_new.nm")] {
        let imported = zword(&store, &["interop-import", build, &fixture(list)]);
        assert_eq!(imported["status"], "applied", "{imported}");
    }
    check(&base, &new);
}

#[test]
fn a_residue_leaves_out_only_the_changes_made_the_same_way() {
    let scratch = Scratch::new("bindiff-data-residue");
    let store = scratch.0.join("store");
    let (s, x, y) = (
        fixture("residue_S.so"),
        fixture("residue_X.so"),
        fixture("residue_Y.so"),
    );
    // The residue: Y against the shared build S.
    let residue = zword(&store, &["diff", &y, &s]);
    let id = residue["diff_id"].as_str().unwrap().to_owned();
    let changed = |extra: &[&str]| -> Vec<String> {
        let mut args = vec!["diff", &x, &s, "--view", "changed"];
        args.extend_from_slice(extra);
        let reply = zword(&store, &args);
        let mut names: Vec<String> = reply["rows"]
            .as_array()
            .unwrap_or_else(|| panic!("{reply}"))
            .iter()
            .map(|row| row["old"]["name"].as_str().unwrap().to_owned())
            .collect();
        names.sort();
        names
    };
    assert_eq!(changed(&[]), ["f_diff", "f_only", "f_ptrs", "f_same"]);
    // Every function that differs in the residue is left out, f_diff too,
    // though X changes it in another way than Y does.
    assert_eq!(changed(&["--except-changed-in", &id]), ["f_only"]);
    // Only the changes both diffs make the same way are left out: f_ptrs
    // reads a table whose pointers name the same functions in each build,
    // the table as long as its symbol says, which the reply states.
    assert_eq!(
        changed(&["--except-changed-in", &id, "--except-same-change"]),
        ["f_diff", "f_only"]
    );
    let reply = zword(
        &store,
        &[
            "diff",
            &x,
            &s,
            "--view",
            "changed",
            "--except-changed-in",
            &id,
            "--except-same-change",
        ],
    );
    assert_eq!(reply["filters"]["except_same_change"], true, "{reply}");
    assert_eq!(
        reply["filters"]["assumes"],
        serde_json::json!([OBJECT_ASSUMPTION]),
        "{reply}"
    );
}

/// The rows of X against S by old name: all of them (`None`), or with the
/// residue (Y against S) left out, every change of it or (`Some(true)`)
/// only the changes made the same way.
fn residue_rows(prefix: &str, ext: &str, same: Option<bool>) -> Vec<String> {
    let scratch = Scratch::new(&format!("bindiff-data-{prefix}"));
    let store = scratch.0.join("store");
    let [s, x, y] = ["S", "X", "Y"].map(|build| fixture(&format!("{prefix}_{build}.{ext}")));
    let residue = zword(&store, &["diff", &y, &s]);
    let id = residue["diff_id"].as_str().unwrap().to_owned();
    let mut args = vec!["diff", &x, &s, "--view", "changed"];
    if let Some(same) = same {
        args.extend_from_slice(&["--except-changed-in", &id]);
        if same {
            args.push("--except-same-change");
        }
    }
    let reply = zword(&store, &args);
    let mut names: Vec<String> = reply["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("{reply}"))
        .iter()
        .map(|row| row["old"]["name"].as_str().unwrap().to_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn a_static_object_named_alike_in_many_units_is_unproven_where_the_units_move() {
    // Four units each have a static object of one name that only the
    // unit's constructor passes on. The same objects linked in the reverse
    // order move every object, and the name places none of them: each
    // constructor is the same code, never changed. Unit 2's constructor
    // changed is changed, and only it.
    for compiler in ["gcc", "clang"] {
        let file = |build: u32| fixture(&format!("unit_init_{compiler}_{build}.so"));
        let names = symbols(&file(1));
        let scratch = Scratch::new(&format!("bindiff-data-unit-init-{compiler}"));
        let store = scratch.0.join("store");
        let changed = rows(&store, &file(1), &file(2), "changed", &[], &names);
        assert!(changed.is_empty(), "{compiler} 1->2: {changed:?}");
        let changed = rows(&store, &file(1), &file(3), "changed", &[], &names);
        assert_eq!(
            changed.keys().collect::<Vec<_>>(),
            ["ui_init_2"],
            "{compiler} 1->3: {changed:?}"
        );
    }
}

#[test]
fn a_copy_of_one_function_in_many_units_is_keyed_by_what_it_reads_not_where_it_lies() {
    // Six units each have their own copies of two static objects, of the
    // two functions that return them and of an entry that points to
    // those, all named alike; each unit's constructor passes its entry on.
    // Only the last two units hold data the mapping anchors on. Unit 2
    // gaining an array moves the objects after it: no copy of the
    // functions pairs, and where the mapping puts the object a copy reads
    // proves nothing of which copy it is, so no constructor changed. Unit
    // 3's copy changed shows on its constructor, and only there.
    for compiler in ["gcc", "clang"] {
        let file = |build: u32| fixture(&format!("unit_iface_{compiler}_{build}.so"));
        let names = symbols(&file(1));
        let scratch = Scratch::new(&format!("bindiff-data-unit-iface-{compiler}"));
        let store = scratch.0.join("store");
        let changed = rows(&store, &file(1), &file(2), "changed", &[], &names);
        assert!(changed.is_empty(), "{compiler} 1->2: {changed:?}");
        let changed = rows(&store, &file(1), &file(3), "changed", &[], &names);
        assert_eq!(
            changed.keys().collect::<Vec<_>>(),
            ["ui_init_3"],
            "{compiler} 1->3: {changed:?}"
        );
    }
}

#[test]
fn rival_copies_told_apart_only_by_where_their_objects_lie_pair_by_it() {
    // Six units each have an initializer that passes on the unit's own
    // copy of a function freeing the unit's own object (`lea <copy>; jmp
    // <shared>`), with the initializers together and the copies after
    // them. Without names, the initializers are rivals of one code, and
    // so are the copies, which no pair names yet when the initializers
    // are chosen among: where the mapping puts the object each copy
    // reads is all that tells them apart. Unit 2 gaining an array moves
    // the objects after it. Each initializer pairs with its own.
    let file = |build: u32| fixture(&format!("unit_fin_gcc_{build}.so"));
    let (old_names, new_names) = (symbols(&file(1)), symbols(&file(2)));
    let scratch = Scratch::new("bindiff-data-unit-fin");
    let store = scratch.0.join("store");
    let mut pairs = Vec::new();
    for view in ["identical", "same_code", "changed"] {
        let answer = zword(
            &store,
            &[
                "diff",
                &file(1),
                &file(2),
                "--no-names",
                "--view",
                view,
                "--limit",
                "256",
            ],
        );
        let address = |side: &Value| {
            u64::from_str_radix(side["address"].as_str()?.trim_start_matches("0x"), 16).ok()
        };
        for row in answer["rows"]
            .as_array()
            .unwrap_or_else(|| panic!("{answer}"))
        {
            if let (Some(old), Some(new)) = (address(&row["old"]), address(&row["new"])) {
                pairs.push((old_names.get(&old).cloned(), new_names.get(&new).cloned()));
            }
        }
    }
    for unit in 1..=6 {
        let name = Some(format!("uf_init_{unit}"));
        assert!(
            pairs.contains(&(name.clone(), name)),
            "uf_init_{unit}: {pairs:?}"
        );
    }
}

#[test]
fn zeros_a_section_holds_in_its_file_read_as_the_zeros_past_it() {
    // Eight units each have an object of one name that the unit's
    // dynamic initializer builds. The objects start in the zeros the
    // section's file bytes end with and run on past them. Unit 3 gaining
    // an array moves the objects after it past the file's bytes, which
    // the loader fills with the same zeros: no initializer changed. Unit
    // 3's own object is followed by the array after a gap where it was
    // followed by the next object: what lies past its bytes is not
    // proven the same, so its initializer is the same code, unproven.
    // Unit 5's argument changed is changed, and only it.
    let scratch = Scratch::new("bindiff-data-unit-init-pe");
    let store = scratch.0.join("store");
    let file = |build: u32| fixture(&format!("unit_init_pe_{build}.dll"));
    let names = HashMap::new();
    let changed = rows(&store, &file(1), &file(2), "changed", &[], &names);
    assert!(changed.is_empty(), "1->2: {changed:?}");
    let same_code = rows(&store, &file(1), &file(2), "same_code", &[], &names);
    assert!(same_code.contains_key("0x180001060"), "1->2: {same_code:?}");
    let changed = rows(&store, &file(1), &file(3), "changed", &[], &names);
    assert_eq!(
        changed.keys().collect::<Vec<_>>(),
        ["0x1800010a0"],
        "1->3: {changed:?}"
    );
}

#[test]
fn a_writable_table_whose_last_element_changes_or_goes_is_changed() {
    // A table in writable data: its last element going from 5 to 0, and
    // then that zero element dropped, change what the code reading and
    // writing it reaches, with names or without.
    let scratch = Scratch::new("bindiff-data-data-tail");
    let store = scratch.0.join("store");
    let file = |build: u32| fixture(&format!("data_tail_{build}.so"));
    let names = symbols(&file(1));
    for (old, new) in [(1, 2), (2, 3)] {
        for extra in [&[][..], &["--no-names"][..]] {
            let changed = rows(&store, &file(old), &file(new), "changed", extra, &names);
            let mut keys: Vec<&String> = changed.keys().collect();
            keys.sort();
            assert_eq!(
                keys,
                ["dt_get", "dt_put"],
                "{old}->{new} {extra:?}: {changed:?}"
            );
        }
    }
}

#[test]
fn a_writable_table_that_ends_sooner_with_no_size_is_not_identical() {
    // The builds of the test above stripped: with no size for the table,
    // it runs to the next place either way, and the zero element dropped
    // leaves the bytes that are not zero alike. Nothing says what lies
    // past them is the same, so the code reading the table is not
    // identical.
    let scratch = Scratch::new("bindiff-data-data-tail-stripped");
    let store = scratch.0.join("store");
    let file = |build: u32| fixture(&format!("data_tail_s{build}.so"));
    // Stripping moves no code: the unstripped build's names label rows.
    let names = symbols(&fixture("data_tail_2.so"));
    let identical = rows(&store, &file(2), &file(3), "identical", &[], &names);
    let mut others = rows(&store, &file(2), &file(3), "same_code", &[], &names);
    others.extend(rows(&store, &file(2), &file(3), "changed", &[], &names));
    for name in ["dt_get", "dt_put"] {
        assert!(
            !identical.contains_key(name) && others.contains_key(name),
            "2->3 {name}: {identical:?} {others:?}"
        );
    }
}

#[test]
fn a_data_name_of_two_places_proves_neither() {
    // Two units each hold a static helper and the static state it writes,
    // under the same names. Build 2 moves use() to the other unit, so it
    // calls the other helper and writes the other state: use is not
    // identical, with names or without.
    let scratch = Scratch::new("bindiff-data-unit-twin");
    let store = scratch.0.join("store");
    let (one, two) = (fixture("unit_twin_1.so"), fixture("unit_twin_2.so"));
    let names = symbols(&one);
    for extra in [&[][..], &["--no-names"][..]] {
        let identical = rows(&store, &one, &two, "identical", extra, &names);
        assert!(
            !identical.contains_key("use"),
            "{extra:?}: use identical: {identical:?}"
        );
    }
}

#[test]
fn a_change_is_the_same_only_where_the_callees_and_data_it_names_are_the_same() {
    // Static functions and tables of one name in two units: f_move and
    // f_tbl have the same instructions in X and Y, but call or read the
    // statics of another unit, whose code differs. f_named calls a
    // function whose name is unique and whose code is the same.
    assert_eq!(
        residue_rows("residue_units", "so", None),
        ["f_move", "f_named", "f_tbl"]
    );
    assert!(residue_rows("residue_units", "so", Some(false)).is_empty());
    assert_eq!(
        residue_rows("residue_units", "so", Some(true)),
        ["f_move", "f_tbl"]
    );
    // An import of one name from another library is another callee:
    // f_imp calls foo from la.dll in X and from lb.dll in Y; f_bar calls
    // bar from la.dll in both.
    assert_eq!(residue_rows("residue_imp", "dll", None), ["f_bar", "f_imp"]);
    assert!(residue_rows("residue_imp", "dll", Some(false)).is_empty());
    assert_eq!(residue_rows("residue_imp", "dll", Some(true)), ["f_imp"]);
}

#[test]
fn another_diff_that_shares_a_build_keeps_or_leaves_out_rows() {
    let scratch = Scratch::new("bindiff-data-against");
    let store = scratch.0.join("store");
    let (base, order, glob) = (
        fixture("places_O2_base.elf"),
        fixture("places_O2_order.elf"),
        fixture("places_O2_glob.elf"),
    );
    // A: what the glob edit changed. B: from the order edit to the glob
    // edit, which changes t_order and t_glob. The two share the glob build.
    let a = zword(&store, &["diff", &base, &glob]);
    let a_id = a["diff_id"].as_str().unwrap().to_owned();
    let changed = |extra: &[&str]| -> Vec<String> {
        let mut args = vec!["diff", &order, &glob, "--view", "changed"];
        args.extend_from_slice(extra);
        let reply = zword(&store, &args);
        let mut names: Vec<String> = reply["rows"]
            .as_array()
            .unwrap_or_else(|| panic!("{reply}"))
            .iter()
            .map(|row| row["old"]["name"].as_str().unwrap().to_owned())
            .collect();
        names.sort();
        names
    };
    assert_eq!(changed(&[]), ["t_glob", "t_order"]);
    assert_eq!(changed(&["--also-changed-in", &a_id]), ["t_glob"]);
    assert_eq!(changed(&["--except-changed-in", &a_id]), ["t_order"]);
    // Recorded names leave rows out the same way.
    let recorded = scratch.0.join("residue.txt");
    let written = zword(
        &store,
        &[
            "diff",
            &base,
            &glob,
            "--view",
            "changed",
            "--names-out",
            recorded.to_str().unwrap(),
        ],
    );
    assert_eq!(written["names"]["written"], 1, "{written}");
    assert_eq!(
        changed(&["--except-names", recorded.to_str().unwrap()]),
        ["t_order"]
    );
    let summary = zword(&store, &["diff", &order, &glob, "--also-changed-in", &a_id]);
    assert_eq!(summary["filtered_counts"]["changed"], 1, "{summary}");
    // A diff that shares no build cannot be joined.
    let other = zword(
        &store,
        &[
            "diff",
            &fixture("places_O0_base.elf"),
            &fixture("places_O0_glob.elf"),
        ],
    );
    let refused = zword(
        &store,
        &[
            "diff",
            &order,
            &glob,
            "--view",
            "changed",
            "--also-changed-in",
            other["diff_id"].as_str().unwrap(),
        ],
    );
    assert_eq!(refused["status"], "unsupported", "{refused}");
}

#[test]
fn a_names_file_with_no_names_leaves_nothing_out_and_says_so() {
    let scratch = Scratch::new("bindiff-data-filter-no-names");
    let store = scratch.0.join("store");
    let (a, s) = (fixture("filters_A.elf"), fixture("filters_S.elf"));
    let changed = |extra: &[&str]| {
        let mut args = vec!["diff", &a, &s, "--view", "changed"];
        args.extend_from_slice(extra);
        zword(&store, &args)
    };
    let unfiltered = changed(&[]);
    let total = unfiltered["total"].as_u64().unwrap();
    assert!(total > 0, "{unfiltered}");
    assert!(unfiltered["filters"].is_null(), "{unfiltered}");
    // Notes only, as --names-out writes for names several functions carry.
    let notes = scratch.0.join("notes.names");
    std::fs::write(
        &notes,
        "# not recorded, several functions of the old build carry it: helper at 0x1000\n\
         # not recorded, several functions of the new build carry it: helper at 0x1010\n",
    )
    .unwrap();
    let empty = scratch.0.join("empty.names");
    std::fs::write(&empty, "\n").unwrap();
    for (path, note_lines) in [(&notes, 2), (&empty, 0)] {
        let reply = changed(&["--except-names", path.to_str().unwrap()]);
        assert_eq!(reply["total"], total, "{reply}");
        let filters = &reply["filters"];
        assert_eq!(filters["except_names"], 0, "{reply}");
        assert_eq!(filters["except_names_notes"], note_lines, "{reply}");
        assert_eq!(filters["total_before_filters"], total, "{reply}");
        assert!(
            filters["note"]
                .as_str()
                .is_some_and(|note| note.contains("no row is left out by name")),
            "{reply}"
        );
    }
}

#[test]
fn a_name_several_functions_carry_is_neither_recorded_nor_used_to_leave_rows_out() {
    let scratch = Scratch::new("bindiff-data-filter-names");
    let store = scratch.0.join("store");
    let build = |name: &str| fixture(&format!("filters_{name}.elf"));
    let (a, s, c, s2) = (build("A"), build("S"), build("C"), build("S2"));
    let rows = |reply: &Value| -> Vec<(String, String)> {
        reply["rows"]
            .as_array()
            .unwrap_or_else(|| panic!("{reply}"))
            .iter()
            .map(|row| {
                (
                    row["old"]["name"].as_str().unwrap_or_default().to_owned(),
                    row["old"]["address"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                )
            })
            .collect()
    };
    let sc = zword(&store, &["diff", &s, &c]);
    let sc_id = sc["diff_id"].as_str().unwrap().to_owned();
    // Two static functions named helper are in every build: S->C's
    // changed helper is not recorded as a name, only noted.
    let list = scratch.0.join("sc.names");
    let recorded = zword(
        &store,
        &[
            "diff",
            &s,
            &c,
            "--view",
            "changed",
            "--names-out",
            list.to_str().unwrap(),
        ],
    );
    assert_eq!(
        recorded["names"]["path"],
        list.to_str().unwrap(),
        "{recorded}"
    );
    let text = std::fs::read_to_string(&list).unwrap();
    let names: Vec<&str> = text.lines().filter(|line| !line.starts_with('#')).collect();
    assert!(
        names.contains(&"f_sc") && !names.contains(&"helper"),
        "{text}"
    );
    assert!(
        text.lines()
            .any(|line| line.starts_with('#') && line.contains("helper")),
        "{text}"
    );
    // A->S filtered by those names leaves out what the filter by S->C
    // leaves out; the other unit's helper, which changes only A->S, stays.
    let by_diff = zword(
        &store,
        &[
            "diff",
            &a,
            &s,
            "--view",
            "changed",
            "--except-changed-in",
            &sc_id,
        ],
    );
    let by_names = zword(
        &store,
        &[
            "diff",
            &a,
            &s,
            "--view",
            "changed",
            "--except-names",
            list.to_str().unwrap(),
        ],
    );
    assert_eq!(rows(&by_names), rows(&by_diff), "{by_names}");
    assert!(
        rows(&by_names).iter().any(|(name, _)| name == "helper"),
        "{by_names}"
    );
    assert_eq!(
        by_names["filters"]["total_before_filters"],
        zword(&store, &["diff", &a, &s, "--view", "changed"])["total"],
        "{by_names}"
    );
    // A name written by hand that several functions carry leaves none of
    // them out, and the reply counts them.
    let helper = scratch.0.join("helper.names");
    std::fs::write(&helper, "helper\n").unwrap();
    let kept = zword(
        &store,
        &[
            "diff",
            &a,
            &s,
            "--view",
            "changed",
            "--except-names",
            helper.to_str().unwrap(),
        ],
    );
    assert!(
        rows(&kept).iter().any(|(name, _)| name == "helper"),
        "{kept}"
    );
    assert_eq!(kept["filters"]["names_left_out"], 0, "{kept}");
    assert!(
        kept["filters"]["names_not_left_out"].as_u64().unwrap() >= 1,
        "{kept}"
    );
    // The unmatched view applies the filters: S->C without names has one
    // group of S's f_sc, f_gone and f_new against C's f_sc and f_new; none
    // of them differs in S->S2, and all of them are listed by name.
    let groups = |extra: &[&str]| {
        let mut args = vec!["diff", &s, &c, "--no-names", "--view", "unmatched"];
        args.extend_from_slice(extra);
        zword(&store, &args)
    };
    assert_eq!(groups(&[])["total"], 1, "{}", groups(&[]));
    let ss2 = zword(&store, &["diff", &s, &s2, "--no-names"]);
    let ss2_id = ss2["diff_id"].as_str().unwrap().to_owned();
    let also = groups(&["--also-changed-in", &ss2_id]);
    assert_eq!(also["total"], 0, "{also}");
    assert_eq!(also["filters"]["total_before_filters"], 1, "{also}");
    let group_names = scratch.0.join("group.names");
    std::fs::write(&group_names, "f_sc\nf_gone\nf_new\n").unwrap();
    let named = groups(&["--except-names", group_names.to_str().unwrap()]);
    assert_eq!(named["total"], 0, "{named}");
    // A diff_id that is not 64 hexadecimal digits is refused.
    for id in ["a", "é", &"0".repeat(63)] {
        let refused = zword(&store, &["diff", &a, &s, "--also-changed-in", id]);
        assert_eq!(refused["status"], "error", "{id}: {refused}");
    }
}

#[test]
fn a_pair_in_a_row_that_changes_a_register_too_is_counted_as_partly_explained() {
    let scratch = Scratch::new("bindiff-data-shifts-mix");
    let store = scratch.0.join("store");
    let (base, new) = (fixture("shifts_mix_base.so"), fixture("shifts_mix_new.so"));
    let reply = zword(&store, &["diff", &base, &new, "--view", "shifts"]);
    assert_eq!(reply["operand_pairs_read"], 3, "{reply}");
    // g_reg stores another register and nothing else: in no row.
    assert_eq!(reply["operand_pairs_unexplained"], 1, "{reply}");
    assert_eq!(
        reply["unexplained_examples"][0]["old"]["name"], "g_reg",
        "{reply}"
    );
    // g_mix's constant grows by one (a row) and it stores another
    // register (no row); g_one's constant alone grows.
    let mix = reply["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("{reply}"))
        .iter()
        .find(|row| row["kind"] == "immediate" && row["delta"] == "0x1")
        .unwrap_or_else(|| panic!("{reply}"));
    assert_eq!(mix["examples"][0]["old"]["name"], "g_mix", "{reply}");
    assert_eq!(reply["operand_pairs_partly_explained"], 1, "{reply}");
    assert_eq!(
        reply["partly_explained_examples"][0]["old"]["name"], "g_mix",
        "{reply}"
    );
}

#[test]
fn a_memory_operand_changed_beside_a_row_is_counted_whatever_its_base() {
    let scratch = Scratch::new("bindiff-data-shifts-memory");
    let store = scratch.0.join("store");
    let (base, new) = (fixture("shifts_mem_base.so"), fixture("shifts_mem_new.so"));
    let reply = zword(&store, &["diff", &base, &new, "--view", "shifts"]);
    // Each function's constant grows by one; each also changes a memory
    // operand: the size of a RIP-relative one, the index of one with no
    // base, the segment of one, the size of one with a base.
    assert_eq!(reply["operand_pairs_read"], 4, "{reply}");
    assert_eq!(reply["operand_pairs_unexplained"], 0, "{reply}");
    assert_eq!(reply["operand_pairs_partly_explained"], 4, "{reply}");
    let mut named: Vec<&str> = reply["partly_explained_examples"]
        .as_array()
        .unwrap_or_else(|| panic!("{reply}"))
        .iter()
        .filter_map(|example| example["old"]["name"].as_str())
        .collect();
    named.sort_unstable();
    assert_eq!(
        named,
        ["h_abs_index", "h_ripsize", "h_seg", "h_size"],
        "{reply}"
    );
}

#[test]
fn a_shift_is_found_whichever_encoding_its_operand_has_and_the_rest_is_counted() {
    let scratch = Scratch::new("bindiff-data-shifts-encoding");
    let store = scratch.0.join("store");
    let (base, new) = (fixture("shifts_enc_base.so"), fixture("shifts_enc_new.so"));
    let reply = zword(&store, &["diff", &base, &new, "--view", "shifts"]);
    let rows = reply["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("{reply}"));
    let row = |kind: &str, delta: &str| -> &Value {
        rows.iter()
            .find(|row| row["kind"] == kind && row["delta"] == delta)
            .unwrap_or_else(|| panic!("no {kind} {delta} in {reply}"))
    };
    // `cmp rdi, 100` (a one-byte immediate) to `cmp rdi, 200` (four).
    let bound = row("immediate", "0x64");
    assert_eq!(bound["pairs"], 4, "{bound}");
    assert_eq!(bound["old_from"], "0x64", "{bound}");
    // `[rdi+0x78]` (a one-byte displacement) to `[rdi+0x88]` (four).
    assert_eq!(row("member_offset", "0x10")["pairs"], 2, "{reply}");
    // 0x7fffffff to 0x80000000 is one more at 32 bits.
    assert_eq!(row("immediate", "0x1")["old_from"], "0x7fffffff", "{reply}");
    // Two pairs are too few to say that the member moved: they are listed for
    // the offset that each has alone, too.
    let (one_sided, shifts): (Vec<&Value>, Vec<&Value>) =
        rows.iter().partition(|row| row["kind"] == "one_sided");
    assert_eq!(shifts.len(), 3, "{reply}");
    assert_eq!(one_sided.len(), 1, "{reply}");
    assert_eq!(one_sided[0]["pairs"], 2, "{reply}");
    assert_eq!(
        one_sided[0]["new_only"],
        json!({"member_offsets": ["0x88"]}),
        "{reply}"
    );
    // `a - b` to `b - a` changes only registers: read, in no row, counted.
    assert_eq!(reply["operand_pairs_read"], 8, "{reply}");
    assert_eq!(reply["operand_pairs_unexplained"], 1, "{reply}");
    assert_eq!(
        reply["unexplained_examples"][0]["old"]["name"], "r_sub",
        "{reply}"
    );
}

#[test]
fn every_shift_is_listed_and_paged_and_immediates_read_at_their_width() {
    let scratch = Scratch::new("bindiff-data-shifts-many");
    let store = scratch.0.join("store");
    let (base, new) = (
        fixture("shifts_many_base.so"),
        fixture("shifts_many_new.so"),
    );
    // 70 constants changed by 1..70, a member and a table slot moved by 8,
    // an lea addend moved by 0x10, and a 32-bit -8 changed to 8: 73 rows.
    // Of the slots and members that moved, three slots and three members are
    // each used by two pairs, too few to call it a move: 6 more.
    let mut rows = Vec::new();
    let mut offset = 0;
    loop {
        let page = zword(
            &store,
            &[
                "diff",
                &base,
                &new,
                "--view",
                "shifts",
                "--limit",
                "50",
                "--offset",
                &offset.to_string(),
            ],
        );
        assert_eq!(page["total"], 73 + 6, "{page}");
        rows.extend(
            page["rows"]
                .as_array()
                .unwrap_or_else(|| panic!("{page}"))
                .clone(),
        );
        match page["next_offset"].as_u64() {
            Some(next) => offset = next as usize,
            None => break,
        }
    }
    let two_pairs =
        |row: &&Value| row["pairs"] == 2 && row["as_far_as_moves_elsewhere"] == json!(["0x8"]);
    assert_eq!(rows.iter().filter(two_pairs).count(), 6);
    assert_eq!(rows.len(), 73 + 6);
    let row = |kind: &str, delta: &str| -> &Value {
        rows.iter()
            .find(|row| row["kind"] == kind && row["delta"] == delta)
            .unwrap_or_else(|| panic!("no {kind} {delta} in {rows:?}"))
    };
    assert_eq!(row("member_offset", "0x8")["pairs"], 12);
    assert_eq!(row("call_slot", "0x8")["pairs"], 6);
    assert_eq!(row("member_offset", "0x10")["pairs"], 1);
    for delta in 1..=70 {
        row("immediate", &format!("{delta:#x}"));
    }
    // `mov eax, -8` to `mov eax, 8` is a change of 16, the same row as the
    // constant that grew by 16.
    let sixteen = row("immediate", "0x10");
    assert_eq!(sixteen["pairs"], 2, "{sixteen}");
    assert_eq!(sixteen["old_from"], "-0x8", "{sixteen}");
}

/// The names of the old functions of a row's examples.
fn examples_of(row: &Value) -> Vec<&str> {
    let examples = row["examples"].as_array();
    examples
        .unwrap_or_else(|| panic!("{row}"))
        .iter()
        .map(|example| example["old"]["name"].as_str().unwrap_or("-"))
        .collect()
}

#[test]
fn a_slot_or_member_only_one_function_uses_is_told_from_what_moved_and_was_inlined() {
    let scratch = Scratch::new("bindiff-data-one-sided");
    for (at, (old, new)) in [
        ("one_sided_base.so", "one_sided_new.so"),
        ("one_sided_s_base.so", "one_sided_s_new.so"),
        ("one_sided_base.dll", "one_sided_new.dll"),
    ]
    .into_iter()
    .enumerate()
    {
        let store = scratch.0.join(format!("store{at}"));
        let (base, next) = (fixture(old), fixture(new));
        let reply = zword(&store, &["diff", &base, &next, "--view", "shifts"]);
        let rows = reply["rows"]
            .as_array()
            .unwrap_or_else(|| panic!("{reply}"));
        let one_sided = |likely: Value| -> Vec<&Value> {
            rows.iter()
                .filter(|row| row["kind"] == "one_sided" && row["likely"] == likely)
                .collect()
        };
        // v1 (slot 1) to v3 (slot 4 in the new build), c (0x18) to e (0x30
        // there): no virtual function or member that was added moves these.
        let open = one_sided(Value::Null);
        let of = |name: &str| open.iter().find(|row| examples_of(row) == [name]);
        let slot = of("other_slot").unwrap_or_else(|| panic!("{old}: {reply}"));
        assert_eq!(slot["old_only"], json!({"call_slots": ["0x8"]}), "{slot}");
        assert_eq!(slot["new_only"], json!({"call_slots": ["0x20"]}), "{slot}");
        let member = of("other_member").unwrap_or_else(|| panic!("{old}: {reply}"));
        let offsets = |offset: &str| json!({ "member_offsets": [offset] });
        assert_eq!(member["old_only"], offsets("0x18"), "{member}");
        assert_eq!(member["new_only"], offsets("0x30"), "{member}");
        // v0 to the function added behind it is as far as the others moved,
        // and one pair makes this move. So it is with f, which one function
        // reads: that it moved is not known from one pair.
        let as_far = |name: &str| {
            let row = of(name).unwrap_or_else(|| panic!("{old} {name}: {reply}"));
            assert_eq!(row["as_far_as_moves_elsewhere"], json!(["0x8"]), "{row}");
            [row["old_only"].clone(), row["new_only"].clone()]
        };
        let slots = |slot: &str| json!({ "call_slots": [slot] });
        assert_eq!(as_far("new_slot"), [slots("0x0"), slots("0x8")]);
        assert_eq!(as_far("read_f"), [offsets("0x30"), offsets("0x38")]);
        // Where the tables name no class (built without type information),
        // that v4 moved is known from one pair, too. There the constructor is
        // in `make`, which alone stores f.
        if old.ends_with(".so") {
            assert_eq!(open.len(), 4, "{old}: {reply}");
        } else {
            assert_eq!(as_far("call_4"), [slots("0x20"), slots("0x28")]);
            assert_eq!(as_far("make"), [Value::Null, offsets("0x38")]);
            assert_eq!(open.len(), 6, "{old}: {reply}");
        }
        for row in [slot, member] {
            assert!(row["as_far_as_moves_elsewhere"].is_null(), "{row}");
        }
        // The code of helper is in the one function that called it. It
        // reads the three numbers behind 0x120 bytes.
        let inlined = one_sided(json!("inlined"));
        assert_eq!(inlined.len(), 1, "{old}: {reply}");
        assert_eq!(examples_of(inlined[0]), ["inlines"], "{old}: {reply}");
        assert_eq!(
            inlined[0]["new_only"],
            json!({"member_offsets": ["0x120", "0x124", "0x128"]}),
            "{old}: {reply}"
        );
        assert!(inlined[0]["old_only"].is_null(), "{old}: {reply}");
        assert_eq!(inlined[0]["callees"].as_array().map(Vec::len), Some(1));
        // Other registers and another order are no difference, and what the
        // added function and member moved is none to read.
        // Nor is a slot whose function waits in the frame for its argument.
        let named = |row: &&Value| {
            let examples = examples_of(row);
            examples.contains(&"registers") || examples.contains(&"kept")
        };
        assert!(!open.iter().chain(&inlined).any(named), "{old}: {reply}");
        let counts = &reply["one_sided"];
        assert_eq!(counts["unexplained"], open.len(), "{old}: {counts}");
        assert_eq!(counts["inlined"], 1, "{old}: {counts}");
        assert_eq!(counts["pairs_not_read"], 0, "{old}: {counts}");
        // The row of one function is found by its name; what moved is known
        // from the others, which the filter leaves out.
        for (name, rows) in [("other_slot", 1), ("call_1a", 0)] {
            let by_name = [
                "diff",
                &base,
                &next,
                "--view",
                "shifts",
                "--name-contains",
                name,
            ];
            let reply = zword(&store, &by_name);
            let open = reply["rows"].as_array().map(|rows| {
                let open = |row: &&Value| row["kind"] == "one_sided" && row["likely"].is_null();
                rows.iter().filter(open).count()
            });
            assert_eq!(open, Some(rows), "{old} {name}: {reply}");
        }
    }
}

#[test]
fn every_form_of_a_member_is_compared_and_an_address_in_the_image_or_the_frame_is_none() {
    let scratch = Scratch::new("bindiff-data-one-sided-forms");
    for (at, kind) in ["so", "dll"].into_iter().enumerate() {
        let store = scratch.0.join(format!("store{at}"));
        let base = fixture(&format!("one_sided_forms_base.{kind}"));
        let next = fixture(&format!("one_sided_forms_new.{kind}"));
        let reply = zword(&store, &["diff", &base, &next, "--view", "shifts"]);
        let rows: Vec<&Value> = reply["rows"]
            .as_array()
            .unwrap_or_else(|| panic!("{reply}"))
            .iter()
            .filter(|row| row["kind"] == "one_sided" && row["likely"].is_null())
            .collect();
        let row = |key: &str, old: &str, new: &str, pairs: u64| {
            let found = rows.iter().find(|row| {
                row["old_only"] == json!({ key: [old] }) && row["new_only"] == json!({ key: [new] })
            });
            let found = found.unwrap_or_else(|| panic!("{kind} {old} {new}: {reply}"));
            assert_eq!(found["pairs"], pairs, "{kind}: {found}");
            *found
        };
        // names.push to users.push, and the address of one passed on.
        let addresses = row("addresses", "0x40", "0x58", 2);
        let mut named = examples_of(addresses);
        named.sort_unstable();
        assert_eq!(named, ["argument", "method"], "{kind}");
        // q[7] to q[9] where the exception is caught: no jump goes there, and
        // in the .so file the object is in RBP, which is no frame pointer.
        row("member_offsets", "0xa8", "0xb8", 1);
        // a to b in five pairs, as far as x moved in three: another move.
        let other = row("member_offsets", "0x20", "0x28", 5);
        assert_eq!(other["as_far_as_moves_elsewhere"], json!(["0x8"]));
        // cl unrolls the loop whose step goes from 5 to 7 numbers of four
        // bytes, and reads the next one at that distance.
        let unrolled = u64::from(kind == "dll");
        if unrolled == 1 {
            let steps = row("member_offsets", "0x14", "0x1c", 1);
            assert_eq!(examples_of(steps), ["steps"]);
        }
        // Nothing of the numbers, the frame that grew, the table of the
        // switch and the array, which lie elsewhere, and of the table whose
        // ends are counted from each other.
        assert_eq!(rows.len() as u64, 3 + unrolled, "{kind}: {reply}");
        let counts = &reply["one_sided"];
        assert_eq!(counts["unexplained"], 8 + unrolled, "{kind}: {counts}");
        assert_eq!(counts["moved"], 3, "{kind}: {counts}");
        assert_eq!(counts["inlined"], 0, "{kind}: {counts}");
        // That `numbers` adds others is counted.
        let unproven = counts["pairs_with_unproven_addresses"].as_u64();
        assert!(unproven >= Some(1), "{kind}: {counts}");
    }
}

#[test]
fn a_function_in_two_unwind_rows_is_read_whole_and_a_step_of_a_loop_is_no_member() {
    let scratch = Scratch::new("bindiff-data-one-sided-rows");
    for (at, kind) in ["so", "dll"].into_iter().enumerate() {
        let store = scratch.0.join(format!("store{at}"));
        let base = fixture(&format!("one_sided_rows_base.{kind}"));
        let next = fixture(&format!("one_sided_rows_new.{kind}"));
        let reply = zword(&store, &["diff", &base, &next, "--view", "shifts"]);
        let mut rows: Vec<(Value, Value, Vec<String>)> = reply["rows"]
            .as_array()
            .unwrap_or_else(|| panic!("{reply}"))
            .iter()
            .filter(|row| row["kind"] == "one_sided")
            .map(|row| {
                let names = examples_of(row);
                let mut names: Vec<String> = names.iter().map(ToString::to_string).collect();
                names.sort_unstable();
                (row["old_only"].clone(), row["new_only"].clone(), names)
            })
            .collect();
        rows.sort_by_key(|row| row.2.clone());
        // `kept`, `steps` and `until` have no row.
        let of = |key: &str, old: &str, new: &str, names: &[&str]| {
            let names: Vec<String> = names.iter().map(ToString::to_string).collect();
            let old = if old.is_empty() {
                Value::Null
            } else {
                json!({ key: [old] })
            };
            (old, json!({ key: [new] }), names)
        };
        // `inner` is in `outer` in the new build, with another slot.
        let expected = [
            of("addresses", "0x40", "0x58", &["each", "linked"]),
            of("member_offsets", "0x40", "0x48", &["member"]),
            of("call_slots", "", "0x18", &["outer"]),
            of("call_slots", "0x8", "0x18", &["slot"]),
        ];
        assert_eq!(rows, expected, "{kind}: {reply}");
        // cl chains the row with that code to `outer`. It is compared with
        // `inner`, of which it is a part only.
        let not_read = u64::from(kind == "dll");
        let counts = &reply["one_sided"];
        assert_eq!(counts["pairs_not_read"], not_read, "{kind}: {reply}");
    }
}

#[test]
fn one_member_added_to_a_structure_is_one_shift_over_every_reader() {
    let scratch = Scratch::new("bindiff-data-shifts");
    let store = scratch.0.join("store");
    let (base, field) = (
        fixture("shifts_O2_base.elf"),
        fixture("shifts_O2_field.elf"),
    );
    let reply = zword(&store, &["diff", &base, &field, "--view", "shifts"]);
    // Partial only where a build's function index is (as for every view).
    assert!(
        reply["status"] == "complete" || reply["status"] == "partial",
        "{reply}"
    );
    assert_eq!(reply["operand_pairs_read"], 6, "{reply}");
    let top = &reply["rows"][0];
    assert_eq!(top["kind"], "member_offset", "{reply}");
    assert_eq!(top["delta"], "0x8", "{reply}");
    assert_eq!(top["pairs"], 6, "{reply}");
    assert_eq!(top["old_from"], "0x0", "{reply}");
    assert_eq!(top["old_to"], "0x28", "{reply}");
    let examples: Vec<&str> = top["examples"]
        .as_array()
        .unwrap()
        .iter()
        .map(|example| example["old"]["name"].as_str().unwrap())
        .collect();
    assert!(
        examples.iter().all(|name| name.starts_with("record_")),
        "{reply}"
    );
    // No other shift explains as many pairs.
    for row in reply["rows"].as_array().unwrap().iter().skip(1) {
        assert!(row["pairs"].as_u64().unwrap() < 6, "{reply}");
    }
    // Filtered by itself, no changed pair is left to read, and the reply
    // says which filter left them out and how many there were.
    let id = reply["diff_id"].as_str().unwrap().to_owned();
    let filtered = zword(
        &store,
        &[
            "diff",
            &base,
            &field,
            "--view",
            "shifts",
            "--except-changed-in",
            &id,
        ],
    );
    assert_eq!(filtered["changed_pairs"], 0, "{filtered}");
    assert_eq!(filtered["total"], 0, "{filtered}");
    assert_eq!(filtered["filters"]["except_changed_in"], id, "{filtered}");
    assert_eq!(
        filtered["filters"]["changed_pairs_before_filters"], reply["changed_pairs"],
        "{filtered}"
    );
}

#[test]
fn a_shift_inside_a_cold_part_is_the_same_shift_as_in_its_owners_code() {
    let scratch = Scratch::new("bindiff-data-cold-shift");
    let store = scratch.0.join("store");
    let (base, field) = (fixture("coldshift_base.so"), fixture("coldshift_field.so"));
    let reply = zword(&store, &["diff", &base, &field, "--view", "shifts"]);
    let rows = reply["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("{reply}"));
    let top = rows.iter().find(|row| row["kind"] != "one_sided");
    let top = top.unwrap_or_else(|| panic!("{reply}"));
    assert_eq!(top["kind"], "member_offset", "{reply}");
    assert_eq!(top["delta"], "0x8", "{reply}");
    assert_eq!(top["pairs"], 2, "{reply}");
    let mut examples: Vec<&str> = top["examples"]
        .as_array()
        .unwrap()
        .iter()
        .map(|example| example["old"]["name"].as_str().unwrap())
        .collect();
    examples.sort();
    assert_eq!(examples, ["t_cold.cold", "t_hot"], "{reply}");
    // t_cold's own code is the same: it is not read, and is never called
    // unexplained. br2's own code differs in a branch target alone, which
    // no row describes: it is read and unexplained.
    assert_eq!(reply["operand_pairs_read"], 3, "{reply}");
    assert_eq!(reply["operand_pairs_unexplained"], 1, "{reply}");
    assert_eq!(
        reply["unexplained_examples"][0]["old"]["name"], "br2",
        "{reply}"
    );
    assert_eq!(reply["changed_part_pairs"], 1, "{reply}");
    // The changed list still shows one row per function.
    let changed = zword(&store, &["diff", &base, &field, "--view", "changed"]);
    let names: Vec<&str> = changed["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["old"]["name"].as_str().unwrap())
        .collect();
    assert!(!names.contains(&"t_cold.cold"), "{changed}");
    let row = changed["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["old"]["name"] == "t_cold")
        .unwrap_or_else(|| panic!("{changed}"));
    for kind in ["operands", "cold_part"] {
        assert!(
            row["changes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|listed| listed == kind),
            "{row}"
        );
    }
}

#[test]
fn texts_the_decompiler_cut_are_never_equal_and_say_which_side_was_cut() {
    use std::io::Read;
    let scratch = Scratch::new("bindiff-data-cut-texts");
    let store = scratch.0.join("store");
    // 12,000 stores, more than the decompiler prints; the new build
    // changes only the last 100, past the end of both texts.
    let image = |name: &str| {
        let mut bytes = Vec::new();
        flate2::read::GzDecoder::new(
            std::fs::File::open(fixture(&format!("{name}.so.gz"))).unwrap(),
        )
        .read_to_end(&mut bytes)
        .unwrap();
        let path = scratch.0.join(format!("{name}.so"));
        std::fs::write(&path, bytes).unwrap();
        path.to_string_lossy().into_owned()
    };
    let (base, new) = (image("cut_base"), image("cut_new"));
    let reply = zword(
        &store,
        &[
            "diff",
            &base,
            &new,
            "--view",
            "pair",
            "--function",
            "f_tail",
            "--budget-ms",
            "60000",
        ],
    );
    let lines = &reply["pseudocode_diff"];
    assert_eq!(lines["status"], "partial", "{lines}");
    assert_ne!(lines["equal"], true, "{lines}");
    for side in ["old", "new"] {
        assert_eq!(
            lines["texts_cut"][side], "pseudocode output limit reached",
            "{lines}"
        );
    }
    assert!(lines["cut_note"].is_string(), "{lines}");
    // Both texts were cut, at the same place: no line is reported changed.
    assert_eq!(lines["lines_added"], 0, "{lines}");
    assert_eq!(lines["lines_removed"], 0, "{lines}");
}

#[test]
fn a_text_cut_on_one_side_only_ends_with_a_changed_line_saying_so() {
    use std::io::Read;
    let scratch = Scratch::new("bindiff-data-cut-one-side");
    let store = scratch.0.join("store");
    let image = |name: &str| {
        let mut bytes = Vec::new();
        flate2::read::GzDecoder::new(
            std::fs::File::open(fixture(&format!("{name}.so.gz"))).unwrap(),
        )
        .read_to_end(&mut bytes)
        .unwrap();
        let path = scratch.0.join(format!("{name}.so"));
        std::fs::write(&path, bytes).unwrap();
        path.to_string_lossy().into_owned()
    };
    // 12,000 stores, cut by the decompiler, against 11,000, printed whole.
    let (base, short) = (image("cut_base"), image("cut_short"));
    let page = |offset: usize, limit: usize| {
        zword(
            &store,
            &[
                "diff",
                &base,
                &short,
                "--view",
                "pair",
                "--function",
                "f_tail",
                "--budget-ms",
                "60000",
                "--offset",
                &offset.to_string(),
                "--limit",
                &limit.to_string(),
            ],
        )["pseudocode_diff"]
            .clone()
    };
    let first = page(0, 1);
    assert_eq!(first["status"], "partial", "{first}");
    assert_eq!(
        first["texts_cut"]["old"], "pseudocode output limit reached",
        "{first}"
    );
    assert!(first["texts_cut"]["new"].is_null(), "{first}");
    let total = first["total"].as_u64().unwrap() as usize;
    let last = page(total.saturating_sub(20), 20);
    let lines = last["hunk_lines"]
        .as_array()
        .unwrap_or_else(|| panic!("{last}"));
    assert!(
        lines
            .iter()
            .any(|line| line["kind"] == "-"
                && line["text"] == "// cut: pseudocode output limit reached"),
        "{last}"
    );
}

/// `tests/fixtures/tail_wrap` (see its README): the path of one build.
fn tail_wrap(name: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/tail_wrap")
        .join(name)
        .to_string_lossy()
        .into_owned()
}

/// The addresses of the exported functions, by name.
fn exports(path: &str) -> HashMap<String, u64> {
    let bytes = std::fs::read(path).unwrap();
    let file = object::File::parse(&*bytes).unwrap();
    file.exports()
        .unwrap()
        .filter_map(|export| {
            let export = export.unwrap();
            let object::NameOrOrdinal::Name(name) = export.name() else {
                return None;
            };
            let object::ExportTarget::Address { address } = export.target() else {
                return None;
            };
            Some((String::from_utf8_lossy(name).into_owned(), address))
        })
        .collect()
}

#[test]
fn a_function_reached_only_by_a_tail_jump_is_listed_as_its_own_function() {
    let scratch = Scratch::new("bindiff-tail-wrap");
    let store = scratch.0.join("store");
    // tw_wrap ends in a jump to tw_mix, the only reference to it, and the
    // edit changes tw_mix. Nothing proves tw_mix part of tw_wrap (no
    // name; cl gives it an unwind record of its own), so its change is a
    // row of its own and tw_wrap is not changed. cl's record proves it
    // apart. In the stripped gcc build the unwind table does: gcc jumps
    // from a function without a frame to its cold part in the same way (see
    // cold_jump.c), but writes that part's FDE right behind the function's
    // (see cold_order.c). So tw_wrap is identical in both.
    for compiler in ["gcc", "cl"] {
        let suffix = if compiler == "cl" { "dll" } else { "so" };
        let old = tail_wrap(&format!("wrap_{compiler}_base.{suffix}"));
        let new = tail_wrap(&format!("wrap_{compiler}_edit.{suffix}"));
        let mut names: HashMap<u64, String> = exports(&old)
            .into_iter()
            .map(|(name, address)| (address, name))
            .collect();
        if compiler == "gcc" {
            // The build with its symbol table has the same layout.
            let symbols = symbols(&tail_wrap("wrap_gcc_base_n.so"));
            let (&mix, _) = symbols
                .iter()
                .find(|(_, name)| name.as_str() == "tw_mix")
                .unwrap();
            names.insert(mix, "tw_mix".to_owned());
        }
        let listed = rows(&store, &old, &new, "identical", &[], &names);
        assert!(
            listed.contains_key("tw_wrap"),
            "{compiler}: tw_wrap is not identical: {listed:?}"
        );
        let changed = rows(&store, &old, &new, "changed", &[], &names);
        assert!(
            !changed.contains_key("tw_wrap"),
            "{compiler}: tw_wrap is changed: {changed:?}"
        );
        // tw_mix: by its symbol in the gcc build, and in the cl build the
        // one changed row that no export names.
        let mix: Vec<_> = changed
            .iter()
            .filter(|(name, _)| {
                if compiler == "gcc" {
                    name.as_str() == "tw_mix"
                } else {
                    name.starts_with("0x")
                }
            })
            .collect();
        assert!(
            mix.len() == 1 && !mix[0].1.iter().any(|kind| kind == "cold_part"),
            "{compiler}: tw_mix has no row of its own: {changed:?}"
        );
    }
    // cl makes no part here at all.
    let summary = zword(
        &store,
        &[
            "diff",
            &tail_wrap("wrap_cl_base.dll"),
            &tail_wrap("wrap_cl_edit.dll"),
            "--view",
            "summary",
        ],
    );
    assert_eq!(summary["counts"]["parts"].as_u64(), Some(0), "{summary}");
}

#[test]
fn a_part_gcc_names_cold_is_shown_in_its_owner_s_row() {
    let scratch = Scratch::new("bindiff-tail-wrap-cold");
    let store = scratch.0.join("store");
    let old = tail_wrap("wrap_gcc_base_n.so");
    let new = tail_wrap("wrap_gcc_edit_n.so");
    let names = symbols(&old);
    let changed = rows(&store, &old, &new, "changed", &[], &names);
    for owner in ["tw_check", "tw_scan"] {
        let kinds = changed
            .get(owner)
            .unwrap_or_else(|| panic!("{owner} is not changed: {changed:?}"));
        assert!(
            kinds.iter().any(|kind| kind == "cold_part"),
            "{owner}: {kinds:?}"
        );
    }
    assert!(
        changed.contains_key("tw_mix") && !changed.contains_key("tw_wrap"),
        "{changed:?}"
    );
    for view in ["changed", "same_code", "identical"] {
        let listed = rows(&store, &old, &new, view, &[], &names);
        for part in ["tw_check.cold", "tw_scan.cold"] {
            assert!(!listed.contains_key(part), "{view}: {listed:?}");
        }
    }
    let summary = zword(&store, &["diff", &old, &new, "--view", "summary"]);
    assert_eq!(summary["counts"]["parts"].as_u64(), Some(2), "{summary}");
}

/// The rows of a stripped build, named by the build with its symbol table
/// (the same layout).
fn stripped_rows(store: &Path, stem: &str, view: &str) -> HashMap<String, Vec<String>> {
    let names = symbols(&tail_wrap(&format!("{stem}_base_n.so")));
    rows(
        store,
        &tail_wrap(&format!("{stem}_base.so")),
        &tail_wrap(&format!("{stem}_edit.so")),
        view,
        &[],
        &names,
    )
}

#[test]
fn a_stripped_cold_part_whose_unwind_entry_starts_in_its_owner_s_frame_is_shown_in_its_owner_s_row()
{
    let scratch = Scratch::new("bindiff-tail-wrap-stripped");
    let store = scratch.0.join("store");
    // Stripped, no name ties tw_scan.cold to tw_scan; its unwind entry
    // starts in the frame tw_scan set up, and tw_scan alone enters it.
    // tw_check.cold's entry starts as a function's does (tw_check has no
    // frame), but only tw_check's conditional jump enters it: it is
    // tw_check's part too. tw_mix, which tw_wrap's last jump alone enters,
    // is a function of its own.
    let changed = stripped_rows(&store, "wrap_gcc", "changed");
    for owner in ["tw_scan", "tw_check"] {
        let kinds = changed
            .get(owner)
            .unwrap_or_else(|| panic!("{owner} is not changed: {changed:?}"));
        assert!(
            kinds.iter().any(|kind| kind == "cold_part"),
            "{owner}: {kinds:?}"
        );
    }
    assert!(
        changed.contains_key("tw_mix") && !changed.contains_key("tw_wrap"),
        "{changed:?}"
    );
    for view in ["changed", "same_code", "identical"] {
        let listed = stripped_rows(&store, "wrap_gcc", view);
        for part in ["tw_check.cold", "tw_scan.cold"] {
            assert!(!listed.contains_key(part), "{view}: {listed:?}");
        }
    }
}

#[test]
fn a_cold_block_two_functions_enter_is_listed_as_its_own_function() {
    let scratch = Scratch::new("bindiff-tail-wrap-two");
    let store = scratch.0.join("store");
    // tw_two_cold's unwind entry starts in a frame, but two functions
    // enter it: it is neither one's part. Both run it, so its change leaves
    // neither identical, though their own bytes are the same. tw_one_cold,
    // entered by tw_one alone, is tw_one's.
    let changed = stripped_rows(&store, "two_gcc", "changed");
    let kinds = changed
        .get("tw_two_cold")
        .unwrap_or_else(|| panic!("tw_two_cold has no row: {changed:?}"));
    assert!(
        !kinds.iter().any(|kind| kind == "cold_part"),
        "tw_two_cold: {kinds:?}"
    );
    let kinds = changed
        .get("tw_one")
        .unwrap_or_else(|| panic!("tw_one is not changed: {changed:?}"));
    assert!(
        kinds.iter().any(|kind| kind == "cold_part"),
        "tw_one: {kinds:?}"
    );
    assert!(!changed.contains_key("tw_one_cold"), "{changed:?}");
    let identical = stripped_rows(&store, "two_gcc", "identical");
    let same_code = stripped_rows(&store, "two_gcc", "same_code");
    for function in ["tw_two_a", "tw_two_b"] {
        assert!(
            !identical.contains_key(function) && same_code.contains_key(function),
            "{function}: identical {identical:?}, same code {same_code:?}"
        );
    }
    let summary = zword(
        &store,
        &[
            "diff",
            &tail_wrap("two_gcc_base.so"),
            &tail_wrap("two_gcc_edit.so"),
            "--view",
            "summary",
        ],
    );
    assert_eq!(summary["counts"]["parts"].as_u64(), Some(1), "{summary}");
}

#[test]
fn the_lazy_plt_is_no_part_of_a_function_that_tail_calls_an_import() {
    let scratch = Scratch::new("bindiff-tail-wrap-plt");
    let store = scratch.0.join("store");
    // pt_tail ends in a jump to an import's PLT stub and is the same in
    // every build. The linker's unwind entry for the PLT starts in the
    // frame of the PLT's first push, but the PLT is no compiler's code: no
    // function's part, whoever jumps into it.
    for compiler in ["gcc", "clang"] {
        let old = tail_wrap(&format!("plt_{compiler}_base.so"));
        let names: HashMap<u64, String> = exports(&old)
            .into_iter()
            .map(|(name, address)| (address, name))
            .collect();
        for edit in ["E1", "E2"] {
            let new = tail_wrap(&format!("plt_{compiler}_{edit}.so"));
            let identical = rows(&store, &old, &new, "identical", &[], &names);
            assert!(
                identical.contains_key("pt_tail"),
                "{compiler} {edit}: pt_tail is not identical: {identical:?}"
            );
            let summary = zword(&store, &["diff", &old, &new, "--view", "summary"]);
            assert_eq!(
                summary["counts"]["parts"].as_u64(),
                Some(0),
                "{compiler} {edit}: {summary}"
            );
        }
    }
}

#[test]
fn a_part_entered_from_another_part_belongs_to_that_part_s_function_and_bytes_inside_an_instruction_enter_nothing()
 {
    let scratch = Scratch::new("bindiff-tail-wrap-chain");
    let store = scratch.0.join("store");
    // ch_late is entered only from ch_early, ch_early only from ch_owner:
    // both are ch_owner's. ch_other holds the bytes of a jump into ch_late
    // inside its one 64-bit immediate; it does not enter ch_late. The edit
    // changes only ch_late.
    for stem in ["chain_gcc", "chain_gcc_n"] {
        let (old, new) = if stem == "chain_gcc" {
            (
                tail_wrap("chain_gcc_base.so"),
                tail_wrap("chain_gcc_edit.so"),
            )
        } else {
            (
                tail_wrap("chain_gcc_base_n.so"),
                tail_wrap("chain_gcc_edit_n.so"),
            )
        };
        let names = symbols(&tail_wrap("chain_gcc_base_n.so"));
        let changed = rows(&store, &old, &new, "changed", &[], &names);
        let kinds = changed
            .get("ch_owner")
            .unwrap_or_else(|| panic!("{stem}: ch_owner is not changed: {changed:?}"));
        assert!(
            kinds.iter().any(|kind| kind == "cold_part"),
            "{stem}: ch_owner: {kinds:?}"
        );
        assert!(
            !changed.contains_key("ch_other")
                && !changed.contains_key("ch_late")
                && !changed.contains_key("ch_early"),
            "{stem}: {changed:?}"
        );
        let identical = rows(&store, &old, &new, "identical", &[], &names);
        assert!(
            identical.contains_key("ch_other"),
            "{stem}: ch_other is not identical: {identical:?}"
        );
    }
}

#[test]
fn a_part_only_a_jump_table_enters_is_its_function_s_only_when_the_table_is_proven() {
    let scratch = Scratch::new("bindiff-tail-wrap-sanjt");
    let store = scratch.0.join("store");
    // sj_cold3 is entered only through sj_disp3's table, which a range
    // check bounds: it is sj_disp3's. sj_cold2 is entered only through
    // sj_disp2's table, which nothing bounds: it stays a row of its own.
    // sj_cold is entered only through sj_disp's bounded table, but sj_san
    // jumps over two bytes that read as a jump into sj_cold: what those
    // bytes are is not known, so sj_cold has no owner and stays a row of
    // its own, and sj_san, whose bytes may enter it, is not proven the
    // same. sj_mid alone enters sj_cold4, in the middle, where code that
    // no decoding from the part's start reaches jumps back within the
    // part: it is sj_mid's. The edit changes only the four blocks.
    // sj_disp's table is whole (each entry lands in sj_disp or at
    // sj_cold's start, compared by sj_cold's pair), but sj_cold, which it
    // enters and nothing says whose it is, changes: sj_disp is the same
    // code. sj_disp2's has no extent, so sj_disp2 is the same code too.
    let names = symbols(&tail_wrap("sanjt_base_n.so"));
    let may_enter = vec!["may_enter_changed_part".to_string()];
    for stem in ["sanjt", "sanjt_n"] {
        let suffix = if stem == "sanjt" { "" } else { "_n" };
        let old = tail_wrap(&format!("sanjt_base{suffix}.so"));
        let new = tail_wrap(&format!("sanjt_edit{suffix}.so"));
        let changed = rows(&store, &old, &new, "changed", &[], &names);
        let kinds = changed
            .get("sj_disp3")
            .unwrap_or_else(|| panic!("{stem}: sj_disp3 is not changed: {changed:?}"));
        assert!(
            kinds.iter().any(|kind| kind == "cold_part"),
            "{stem}: sj_disp3: {kinds:?}"
        );
        let kinds = changed
            .get("sj_mid")
            .unwrap_or_else(|| panic!("{stem}: sj_mid is not changed: {changed:?}"));
        assert!(
            kinds.iter().any(|kind| kind == "cold_part"),
            "{stem}: sj_mid: {kinds:?}"
        );
        assert!(
            changed.contains_key("sj_cold")
                && changed.contains_key("sj_cold2")
                && !changed.contains_key("sj_cold3")
                && !changed.contains_key("sj_cold4")
                && !changed.contains_key("sj_disp")
                && !changed.contains_key("sj_disp2"),
            "{stem}: {changed:?}"
        );
        assert_eq!(
            changed.get("sj_san"),
            Some(&may_enter),
            "{stem}: {changed:?}"
        );
        let same = rows(&store, &old, &new, "same_code", &[], &names);
        assert!(
            same.contains_key("sj_disp") && same.contains_key("sj_disp2"),
            "{stem}: {same:?}"
        );
        let summary = zword(&store, &["diff", &old, &new, "--view", "summary"]);
        assert_eq!(
            summary["counts"]["parts"].as_u64(),
            Some(2),
            "{stem}: {summary}"
        );
    }
}

#[test]
fn a_part_one_build_folds_and_the_other_leaves_alone_is_compared_by_its_code() {
    let scratch = Scratch::new("bindiff-tail-wrap-igoto");
    let store = scratch.0.join("store");
    // ig_run's rare blocks, which only its computed goto enters, sit in
    // ig_run.cold right after ig_owner.cold. In the base build, bytes of
    // those blocks read as a jump into ig_owner.cold, so that part has no
    // owner there and is a row of its own; in the edit they do not, and it
    // folds into ig_owner. ig_owner and its part are the same code in both
    // builds, and the part's own row pairs with the folded part as
    // unchanged (a part pair, which the lists leave to its owner, where
    // both builds fold it). Only ig_run's blocks change. The part passes
    // "neg", three characters of text whose address alone is taken: ig_owner
    // is identical on the assumption that text is read up to its NUL.
    let names = symbols(&tail_wrap("igoto_base_n.so"));
    for stem in ["igoto", "igoto_n"] {
        let suffix = if stem == "igoto" { "" } else { "_n" };
        let old = tail_wrap(&format!("igoto_base{suffix}.so"));
        let new = tail_wrap(&format!("igoto_edit{suffix}.so"));
        let changed = rows(&store, &old, &new, "changed", &[], &names);
        assert!(
            !changed.contains_key("ig_owner")
                && !changed.contains_key("ig_owner.cold")
                && changed.contains_key("ig_run.cold"),
            "{stem}: {changed:?}"
        );
        let identical = rows(&store, &old, &new, "identical", &[], &names);
        assert!(identical.contains_key("ig_owner"), "{stem}: {identical:?}");
        let same = rows(&store, &old, &new, "same_code", &[], &names);
        assert!(
            !same.contains_key("ig_owner") && !same.contains_key("ig_owner.cold"),
            "{stem}: {same:?}"
        );
    }
}

#[test]
fn a_part_one_build_folds_passes_its_stated_assumption_to_its_owner() {
    let scratch = Scratch::new("bindiff-tail-wrap-igsz");
    let store = scratch.0.join("store");
    // As above, ig_owner.cold is a row of its own in the base build and
    // folds into ig_owner in the edit. It now also indexes ig_w, a table
    // in .rodata whose extent only its symbol's size gives: the part is
    // the same on that assumption, and so is ig_owner, whose row says so
    // (beside the assumption the text it passes is read up to its NUL).
    let answer = zword(
        &store,
        &[
            "diff",
            &tail_wrap("igsz_base_n.so"),
            &tail_wrap("igsz_edit_n.so"),
            "--view",
            "identical",
            "--limit",
            "256",
        ],
    );
    let rows = answer["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("{answer}"));
    let owner = rows
        .iter()
        .find(|row| row["old"]["name"] == "ig_owner")
        .unwrap_or_else(|| panic!("{answer}"));
    assert_eq!(
        owner["assumes"],
        serde_json::json!([OBJECT_ASSUMPTION, "text is read up to its terminator"]),
        "{owner}"
    );
}

#[test]
fn bytes_a_sanitizer_puts_before_a_function_s_code_make_a_part_no_one_s() {
    let scratch = Scratch::new("bindiff-tail-wrap-sanf");
    let store = scratch.0.join("store");
    // clang 16 starts sa_c with a jump over its signature, whose bytes
    // read as a jump into sa_disp.cold; only sa_disp's jump table enters
    // that part. What the bytes are is not known, so the part has no
    // owner: it stays a row of its own, and sa_c, whose bytes may enter
    // it, is not proven the same. The edit changes a case in the part.
    // sa_disp's table, which its range check bounds, has entries in the
    // middle of sa_disp.cold, a function of its own: no extent is proven,
    // and since that part changes, sa_disp may run changed code.
    let names = symbols(&tail_wrap("sanf_base_n.so"));
    let may_enter = vec!["may_enter_changed_part".to_string()];
    for stem in ["sanf", "sanf_n"] {
        let suffix = if stem == "sanf" { "" } else { "_n" };
        let old = tail_wrap(&format!("sanf_base{suffix}.so"));
        let new = tail_wrap(&format!("sanf_edit{suffix}.so"));
        let changed = rows(&store, &old, &new, "changed", &[], &names);
        assert!(changed.contains_key("sa_disp.cold"), "{stem}: {changed:?}");
        assert_eq!(changed.get("sa_c"), Some(&may_enter), "{stem}: {changed:?}");
        assert_eq!(
            changed.get("sa_disp"),
            Some(&may_enter),
            "{stem}: {changed:?}"
        );
        let summary = zword(&store, &["diff", &old, &new, "--view", "summary"]);
        assert_eq!(
            summary["counts"]["parts"].as_u64(),
            Some(0),
            "{stem}: {summary}"
        );
    }
}

/// Every row of every listing view of a diff, read with the
/// classification's worklist or with every pair classified in every round.
fn all_rows(store: &Path, old: &str, new: &str, extra: &[&str], every_round: bool) -> Vec<Value> {
    let mut found = Vec::new();
    for view in [
        "identical",
        "same_code",
        "changed",
        "added",
        "removed",
        "unmatched",
    ] {
        let mut offset = 0;
        loop {
            let offset_text = offset.to_string();
            let mut args = vec![
                "diff",
                old,
                new,
                "--view",
                view,
                "--limit",
                "256",
                "--offset",
                &offset_text,
            ];
            args.extend_from_slice(extra);
            let answer = loop {
                let mut command = Command::new(env!("CARGO_BIN_EXE_zword"));
                command.args(&args).arg("--store").arg(store);
                if every_round {
                    command.env("ZWORD_DIFF_RECLASSIFY_ALL", "1");
                }
                let output = command.output().unwrap();
                assert!(output.status.success(), "{args:?}");
                let value: Value = serde_json::from_slice(&output.stdout).unwrap();
                if value["status"] != "preparing" {
                    break value;
                }
            };
            let rows = answer["rows"].as_array().cloned().unwrap_or_default();
            found.push(serde_json::json!({ "view": view, "rows": rows }));
            match answer["next_offset"].as_u64() {
                Some(next) if next > offset => offset = next,
                _ => break,
            }
        }
    }
    found
}

#[test]
fn classifying_only_what_a_newly_unproven_pair_reaches_gives_every_row_a_full_pass_does() {
    // The classification reclassifies, after its first round, only the
    // pairs whose keys can reach a newly marked pair. Classifying every
    // pair in every round must give the same rows: twins in a call cycle,
    // a chain of twins, twins whose callers choose them, and static data
    // of one name in several units.
    let builds = [
        ("twin_cycle_1.elf", "twin_cycle_2.elf"),
        ("twin_chain_1.elf", "twin_chain_2.elf"),
        ("twin_fields_1.elf", "twin_fields_2.elf"),
        ("callee_twins_1.elf", "callee_twins_2.elf"),
        ("unit_twin_1.so", "unit_twin_2.so"),
        ("unit_init_gcc_1.so", "unit_init_gcc_2.so"),
    ];
    for (one, two) in builds {
        let (one, two) = (fixture(one), fixture(two));
        for extra in [&[][..], &["--no-names"][..]] {
            let worklist = Scratch::new("bindiff-data-worklist");
            let full = Scratch::new("bindiff-data-full-pass");
            let left = all_rows(&worklist.0.join("store"), &one, &two, extra, false);
            let right = all_rows(&full.0.join("store"), &one, &two, extra, true);
            assert_eq!(left, right, "{one} {two} {extra:?}");
        }
    }
}

#[test]
fn a_part_only_its_switch_table_enters_shows_its_change_on_the_switch() {
    // cs_pick.cold starts a frame of its own, so its unwind row alone does
    // not make it a part; only cs_pick's proven table enters it, at its
    // start. The edit changes only the part's code: the change is
    // cs_pick's, stripped or not, and the part has no row of its own.
    let names = symbols(&fixture("cold_switch_1_n.so"));
    for suffix in ["", "_n"] {
        let scratch = Scratch::new(&format!("bindiff-data-cold-switch{suffix}"));
        let store = scratch.0.join("store");
        let (one, two) = (
            fixture(&format!("cold_switch_1{suffix}.so")),
            fixture(&format!("cold_switch_2{suffix}.so")),
        );
        let changed = rows(&store, &one, &two, "changed", &[], &names);
        assert!(
            changed
                .get("cs_pick")
                .is_some_and(|kinds| kinds.iter().any(|kind| kind == "cold_part"))
                && !changed.contains_key("cs_pick.cold"),
            "{suffix}: {changed:?}"
        );
        let identical = rows(&store, &one, &two, "identical", &[], &names);
        assert!(
            !identical.contains_key("cs_pick") && !identical.contains_key("cs_pick.cold"),
            "{suffix}: {identical:?}"
        );
    }
}

#[test]
fn bytes_of_linker_stubs_take_no_part_s_start_as_an_address() {
    // As above, with cs_pick.cold where the lazy .plt entry's `push $0`
    // (68 00 00 00 00), read as an operand relative to the instruction,
    // would name it. Stub bytes name only import slots: the part is still
    // cs_pick's.
    let names = symbols(&fixture("cold_plt_1_n.so"));
    for suffix in ["", "_n"] {
        let scratch = Scratch::new(&format!("bindiff-data-cold-plt{suffix}"));
        let store = scratch.0.join("store");
        let (one, two) = (
            fixture(&format!("cold_plt_1{suffix}.so")),
            fixture(&format!("cold_plt_2{suffix}.so")),
        );
        let changed = rows(&store, &one, &two, "changed", &[], &names);
        assert!(
            changed
                .get("cs_pick")
                .is_some_and(|kinds| kinds.iter().any(|kind| kind == "cold_part"))
                && !changed.contains_key("cs_pick.cold"),
            "{suffix}: {changed:?}"
        );
        let identical = rows(&store, &one, &two, "identical", &[], &names);
        assert!(
            !identical.contains_key("cs_pick") && !identical.contains_key("cs_pick.cold"),
            "{suffix}: {identical:?}"
        );
    }
}

/// `tests/fixtures/gap_order` (see its README): the path of one build.
fn gap_order(name: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/gap_order")
        .join(name)
        .to_string_lossy()
        .into_owned()
}

/// The (old, new) addresses of the paired rows of a diff.
fn paired(store: &Path, old: &str, new: &str, extra: &[&str]) -> Vec<(u64, u64)> {
    let address = |value: &Value| {
        u64::from_str_radix(value.as_str().unwrap().trim_start_matches("0x"), 16).unwrap()
    };
    let mut pairs = Vec::new();
    for view in ["identical", "same_code", "changed"] {
        let mut args = vec!["diff", old, new, "--view", view, "--limit", "256"];
        args.extend_from_slice(extra);
        let answer = zword(store, &args);
        for row in answer["rows"]
            .as_array()
            .unwrap_or_else(|| panic!("{answer}"))
        {
            pairs.push((
                address(&row["old"]["address"]),
                address(&row["new"]["address"]),
            ));
        }
    }
    pairs
}

#[test]
fn a_function_that_moved_far_does_not_hide_the_functions_after_it() {
    let scratch = Scratch::new("bindiff-gap-order");
    let store = scratch.0.join("store");
    // Without names. go_moved moves from the start of the code to its
    // end; go_a0 .. go_a18 keep their order, and between each two of them
    // sits one of go_t0 .. go_t17, all of the same code: only where each
    // sits says which is which, so each pairs with the one in the same
    // place in the other build.
    for (old, new) in [
        ("order_cl_base.dll", "order_cl_edit.dll"),
        ("order_gcc_base.so", "order_gcc_edit.so"),
    ] {
        let (old, new) = (gap_order(old), gap_order(new));
        let pairs = paired(&store, &old, &new, &["--no-names"]);
        let (old_names, new_names) = (exports(&old), exports(&new));
        let pair = |old_name: &str, new_name: &str| (old_names[old_name], new_names[new_name]);
        assert!(
            pairs.contains(&pair("go_moved", "go_moved")),
            "{old}: go_moved: {pairs:x?}"
        );
        for k in 0..18 {
            let twin = format!("go_t{k}");
            assert!(
                pairs.contains(&pair(&twin, &twin)),
                "{old}: {twin}: {pairs:x?}"
            );
        }
    }
}

/// The view that lists each function in the diff of the two builds of the
/// fixture `stem`, with symbols (`_n`) or stripped.
fn views_of(stem: &str, suffix: &str) -> HashMap<String, String> {
    let scratch = Scratch::new(&format!("bindiff-data-{stem}{suffix}"));
    let store = scratch.0.join("store");
    let (one, two) = (
        fixture(&format!("{stem}_base{suffix}.elf")),
        fixture(&format!("{stem}_edit{suffix}.elf")),
    );
    let names = symbols(&fixture(&format!("{stem}_base_n.elf")));
    let mut out = HashMap::new();
    for view in ["identical", "same_code", "changed"] {
        for name in rows(&store, &one, &two, view, &[], &names).into_keys() {
            out.insert(name, view.to_owned());
        }
    }
    out
}

#[test]
fn a_range_check_bounds_no_other_reader_of_the_table() {
    // st_ops[5] changes. st_low calls one of the first four entries alone,
    // under its check; st_any calls any of the eight, and st_both does
    // both: its check is not of its other call.
    for suffix in ["_n", ""] {
        let views = views_of("shared_table", suffix);
        for (name, view) in [
            ("st_low", "identical"),
            ("st_any", "changed"),
            ("st_both", "changed"),
        ] {
            assert_eq!(views[name], view, "{name}{suffix}: {views:?}");
        }
    }
}

#[test]
fn a_table_read_at_an_index_less_a_constant_is_not_the_object_before_it() {
    // bi_words[2] and bi_digits[2] change. bi_get, bi_past and bi_digit
    // read them at an address in or before the object that comes first,
    // which is the same.
    for suffix in ["_n", ""] {
        let views = views_of("biased", suffix);
        for name in ["bi_get", "bi_past", "bi_digit"] {
            assert_ne!(views[name], "identical", "{name}{suffix}: {views:?}");
        }
    }
    // The object before is the same to the code that reads it, and so is
    // bi_same through an index its code bounds; without a bound the index
    // may be one less a constant, which only the source says it is not.
    let views = views_of("biased", "_n");
    for name in ["bi_first", "bi_mask", "bi_check"] {
        assert_eq!(views[name], "identical", "{name}: {views:?}");
    }
    assert_eq!(views["bi_open"], "same_code", "{views:?}");
}

#[test]
fn a_catch_after_a_call_that_never_returns_has_no_bound_of_that_path() {
    // lp_words[1] changes. The catch of lp_catch and lp_check reads it for
    // an argument of 5, at an address in lp_before, which is the same: the
    // mask and the check before the call it is laid after are on another
    // path. lp_mask bounds the index in its catch and reads lp_same alone.
    let views = views_of("landing_pad", "_n");
    for name in ["lp_catch", "lp_check"] {
        assert_ne!(views[name], "identical", "{name}: {views:?}");
    }
    assert_eq!(views["lp_mask"], "identical", "{views:?}");
}

#[test]
fn a_checked_goto_bounds_no_other_reader_of_the_sources_offsets() {
    // Two entries past the range check of the first goto are swapped, which
    // the later gotos of lo_run take and lo_read reads as data. The table
    // of lo_switch is the compiler's.
    let scratch = Scratch::new("bindiff-data-label-offsets");
    let store = scratch.0.join("store");
    for (old, new) in [
        ("label_offsets_base.exe", "label_offsets_edit.exe"),
        ("label_offsets_base_n.elf", "label_offsets_edit_n.elf"),
    ] {
        let (one, two) = (fixture(old), fixture(new));
        let names = symbols(&one);
        let changed = rows(&store, &one, &two, "changed", &[], &names);
        for name in ["lo_run", "lo_read"] {
            assert!(changed.contains_key(name), "{old}: {name}: {changed:?}");
        }
        let identical = rows(&store, &one, &two, "identical", &[], &names);
        assert!(identical.contains_key("lo_switch"), "{old}: {identical:?}");
    }
}

/// Asserts that the only function the diff of two builds in
/// `tests/fixtures/eh_funclets` lists as changed is the one whose decorated
/// name starts with `symbol` in the linker maps beside them.
fn assert_only_change(store: &std::path::Path, old: &str, new: &str, symbol: &str) {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/eh_funclets");
    let address = |build: &str| {
        let map = format!("{dir}/{}.map", build.split('.').next().unwrap());
        let map = std::fs::read_to_string(map).unwrap();
        let line = map
            .lines()
            .find(|line| line.contains(&format!(" {symbol}")))
            .unwrap();
        let address = line.split_whitespace().nth(2).unwrap();
        format!("{:#x}", u64::from_str_radix(address, 16).unwrap())
    };
    let path = |build: &str| format!("{dir}/{build}");
    let answer = zword(
        store,
        &[
            "diff",
            &path(old),
            &path(new),
            "--view",
            "changed",
            "--limit",
            "256",
        ],
    );
    let changed: Vec<(&str, &str)> = answer["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("{answer}"))
        .iter()
        .map(|row| {
            (
                row["old"]["address"].as_str().unwrap(),
                row["new"]["address"].as_str().unwrap(),
            )
        })
        .collect();
    let (before, after) = (address(old), address(new));
    assert_eq!(changed, [(&before[..], &after[..])], "{new}: {answer}");
}

#[test]
fn a_changed_leaf_only_cleanup_funclets_jump_to_is_reported() {
    // `leaf.cpp`: only `~Leaf` differs, and only the jumps of two cleanup
    // funclets reach it. One INT3 separates it from the function before it,
    // or nothing does.
    let scratch = Scratch::new("bindiff-funclet-leaf");
    let store = scratch.0.join("store");
    for name in ["leaf_pad1", "leaf_pad0"] {
        assert_only_change(
            &store,
            &format!("{name}_0.dll"),
            &format!("{name}_1.dll"),
            "??1Leaf@@",
        );
    }
}

#[test]
fn a_change_after_a_leafs_own_debug_break_is_a_change_of_the_leaf() {
    // `breaks.cpp`: only the tail of `joined`, after its `__debugbreak`,
    // differs.
    let scratch = Scratch::new("bindiff-leaf-break");
    let store = scratch.0.join("store");
    assert_only_change(&store, "breaks_0.dll", "breaks_1.dll", "joined ");
}

#[test]
fn a_change_in_the_cold_part_of_a_leaf_is_a_change_of_the_leaf() {
    // `cold.cpp`: only the cold part of `walk` differs, or that of `flag`.
    let scratch = Scratch::new("bindiff-leaf-cold");
    let store = scratch.0.join("store");
    assert_only_change(&store, "cold_0.exe", "cold_1.exe", "?walk@@");
    assert_only_change(&store, "cold_0.exe", "cold_2.exe", "?flag@@");
}

/// The class of each function of two builds of `indirect.c`, by its name in
/// the build with symbols.
fn indirect_classes(
    mode: &str,
    pair: (u32, u32),
    stripped: bool,
    extra: &[&str],
) -> HashMap<String, &'static str> {
    let extension = if mode.starts_with("static") {
        "elf"
    } else {
        "so"
    };
    let scratch = Scratch::new(&format!(
        "bindiff-data-indirect-{mode}-{}-{}-{stripped}-{}",
        pair.0,
        pair.1,
        extra.len()
    ));
    let store = scratch.0.join("store");
    let path =
        |edit: u32, suffix: &str| fixture(&format!("indirect_{mode}_{edit}{suffix}.{extension}"));
    let names = symbols(&path(pair.0, ""));
    let suffix = if stripped { "_s" } else { "" };
    let (old, new) = (path(pair.0, suffix), path(pair.1, suffix));
    let mut classes = HashMap::new();
    for view in ["identical", "same_code", "changed"] {
        for (name, _) in rows(&store, &old, &new, view, extra, &names) {
            classes.insert(name, view);
        }
    }
    classes
}

const INDIRECT_MODES: [&str; 8] = [
    "bsym",
    "local",
    "now",
    "noplt",
    "gold",
    "lld",
    "static",
    "static_pie",
];

/// The functions of `indirect.c` that refer to `G`.
const INDIRECT_USERS: [&str; 6] = ["n_call", "n_tail", "n_cond", "n_cmp", "n_store", "n_table"];

#[test]
fn an_indirect_function_is_not_its_resolver() {
    // Build 2 refers to the resolver where build 1 refers to the indirect
    // function: by a call, a tail call, a jump under a condition, its
    // address in the code and its address in data. One runs the
    // implementation, the other gives its address, in every kind of image.
    for mode in INDIRECT_MODES {
        for pair in [(1, 2), (2, 1)] {
            let classes = indirect_classes(mode, pair, false, &[]);
            for name in INDIRECT_USERS {
                assert_eq!(
                    classes.get(name),
                    Some(&"changed"),
                    "{mode} {pair:?} {name}: {classes:?}"
                );
            }
            for name in ["k_call", "k_pick"] {
                assert_ne!(
                    classes.get(name),
                    Some(&"changed"),
                    "{mode} {pair:?} {name}: {classes:?}"
                );
            }
        }
    }
    // Without names no function need pair, but none is the same.
    for (mode, stripped, extra) in [
        ("local", true, &[][..]),
        ("static", true, &[]),
        ("local", false, &["--no-names"]),
        ("noplt", false, &["--no-names"]),
        ("lld", false, &["--no-names"]),
    ] {
        let classes = indirect_classes(mode, (1, 2), stripped, extra);
        for name in INDIRECT_USERS {
            assert!(
                !matches!(classes.get(name), Some(&"identical" | &"same_code")),
                "{mode} {stripped} {extra:?} {name}: {classes:?}"
            );
        }
        assert_eq!(classes.get("k_pick"), Some(&"identical"), "{classes:?}");
    }
}

#[test]
fn a_function_that_becomes_indirect_changes_its_callers() {
    // n_get is an ordinary function in build 4. Nobody edited its users,
    // but they reach another function, and what n_get's symbol names in
    // the other builds is the resolver.
    for mode in INDIRECT_MODES {
        for pair in [(1, 4), (4, 1)] {
            let classes = indirect_classes(mode, pair, false, &[]);
            for name in INDIRECT_USERS.iter().chain(&["k_call"]) {
                assert_eq!(
                    classes.get(*name),
                    Some(&"changed"),
                    "{mode} {pair:?} {name}: {classes:?}"
                );
            }
        }
        // A direct call of the resolver, and one of the ordinary function.
        let classes = indirect_classes(mode, (2, 4), false, &[]);
        for name in INDIRECT_USERS {
            assert_eq!(
                classes.get(name),
                Some(&"changed"),
                "{mode} {name}: {classes:?}"
            );
        }
        assert_eq!(
            classes.get("k_pick"),
            Some(&"identical"),
            "{mode}: {classes:?}"
        );
    }
}

#[test]
fn users_of_an_unchanged_indirect_function_stay_identical() {
    // Build 6 changes another function. Build 5 changes the resolver, which
    // is its own row's change, as that of any function another calls.
    for (mode, stripped) in INDIRECT_MODES
        .iter()
        .map(|mode| (*mode, false))
        .chain([("local", true), ("static", true)])
    {
        for edit in [1, 5, 6] {
            let classes = indirect_classes(mode, (1, edit), stripped, &[]);
            for name in [
                "n_call", "n_tail", "n_cond", "n_cmp", "n_store", "k_call", "k_two", "n_shared",
            ] {
                assert_eq!(
                    classes.get(name),
                    Some(&"identical"),
                    "{mode} {stripped} {edit} {name}: {classes:?}"
                );
            }
            if edit != 1 {
                let edited = if edit == 5 { "n_pick" } else { "n_other" };
                let names = symbols(&fixture(&match mode {
                    "static" | "static_pie" => format!("indirect_{mode}_1.elf"),
                    _ => format!("indirect_{mode}_1.so"),
                }));
                // The symbols of the resolver's address: its own and those
                // of the indirect functions.
                let address = names
                    .iter()
                    .find(|(_, name)| *name == edited)
                    .map(|(address, _)| *address);
                let shown = address.and_then(|address| names.get(&address));
                if let Some(shown) = shown {
                    assert_eq!(classes.get(shown), Some(&"changed"), "{mode}: {classes:?}");
                }
            }
        }
    }
}

#[test]
fn a_call_between_indirect_functions_of_one_resolver_is_not_proven() {
    // n_shared calls n_two in place of n_get in build 3. n_pick resolves
    // both, and a slot of the image's own says no more than that: another
    // run of the resolver fills it.
    for mode in ["bsym", "local", "now", "gold", "lld", "static"] {
        let classes = indirect_classes(mode, (1, 3), false, &[]);
        assert_eq!(
            classes.get("n_shared"),
            Some(&"same_code"),
            "{mode}: {classes:?}"
        );
        assert_eq!(
            classes.get("n_call"),
            Some(&"identical"),
            "{mode}: {classes:?}"
        );
    }
}

#[test]
fn a_function_that_jumps_through_an_indirect_functions_slot_is_no_stub() {
    // w_one and w_two set the argument of n_get and, built without a PLT,
    // jump through its slot. A call moved from one to the other passes
    // another argument.
    for mode in INDIRECT_MODES {
        let classes = indirect_classes(mode, (1, 3), false, &[]);
        assert_eq!(
            classes.get("n_wrapped"),
            Some(&"changed"),
            "{mode}: {classes:?}"
        );
    }
}

#[test]
fn a_pointer_that_starts_as_an_indirect_function_is_a_place_of_its_own() {
    // n_pointer calls through n_first, and through n_second in build 3. The
    // loader sets both to what n_pick returns, and n_set sets each to
    // another function afterwards.
    for mode in INDIRECT_MODES {
        for (edit, expected) in [(3, "changed"), (6, "identical")] {
            let classes = indirect_classes(mode, (1, edit), false, &[]);
            assert_eq!(
                classes.get("n_pointer"),
                Some(&expected),
                "{mode} {edit}: {classes:?}"
            );
        }
    }
}

#[test]
fn a_call_of_an_indirect_function_is_not_shown_as_a_call_of_its_resolver() {
    let scratch = Scratch::new("bindiff-data-indirect-label");
    let store = scratch.0.join("store");
    let (one, two) = (
        fixture("indirect_local_1.so"),
        fixture("indirect_local_2.so"),
    );
    let answer = zword(
        &store,
        &["diff", &one, &two, "--view", "pair", "--function", "n_call"],
    );
    let calls = |side: &str| {
        answer["code"]["calls"][side]["items"][0]
            .as_str()
            .unwrap_or_default()
    };
    assert!(
        calls("removed").starts_with("indirect function of resolver 0x"),
        "{answer}"
    );
    // The direct call, where the first symbol of the resolver's address is
    // the indirect function's.
    assert!(
        calls("added").starts_with("resolver of n_get (0x"),
        "{answer}"
    );
}

/// The class of each function of two builds of `indirect_deep.c`, by its
/// name in the build with all symbols.
fn deep_classes(mode: &str, pair: (u32, u32), suffix: &str) -> HashMap<String, &'static str> {
    let scratch = Scratch::new(&format!(
        "bindiff-data-indirect-deep-{mode}{suffix}-{}-{}",
        pair.0, pair.1
    ));
    let store = scratch.0.join("store");
    let path =
        |edit: u32, suffix: &str| fixture(&format!("indirect_deep_{mode}_{edit}{suffix}.elf"));
    let names = symbols(&path(pair.0, ""));
    let (old, new) = (path(pair.0, suffix), path(pair.1, suffix));
    let mut classes = HashMap::new();
    for view in ["identical", "same_code", "changed"] {
        for (name, _) in rows(&store, &old, &new, view, &[], &names) {
            classes.insert(name, view);
        }
    }
    classes
}

const DEEP_MODES: [&str; 3] = ["so", "static_pie", "static"];

#[test]
fn a_function_changed_several_pointers_away_changes_its_readers() {
    // The readers reach G through two or three objects, or through two that
    // lead back to each other. Every edit gives them another function: the
    // resolver, an ordinary function, and one ordinary function in place of
    // another.
    for mode in DEEP_MODES {
        for pair in [(1, 2), (2, 1), (1, 4), (4, 1), (2, 4), (4, 5), (5, 4)] {
            let classes = deep_classes(mode, pair, "");
            for name in ["d_dev", "d_bus", "d_held", "d_ring"] {
                assert_eq!(
                    classes.get(name),
                    Some(&"changed"),
                    "{mode} {pair:?} {name}: {classes:?}"
                );
            }
            // Its argument leads there, not its own code.
            assert_eq!(classes.get("use_dev"), Some(&"identical"), "{classes:?}");
            // The number before the one my_mid points to, which d_mid(-2)
            // reads, is another in build 5.
            let expected = if pair.0 == 5 || pair.1 == 5 {
                "changed"
            } else {
                "identical"
            };
            assert_eq!(
                classes.get("d_mid"),
                Some(&expected),
                "{mode} {pair:?}: {classes:?}"
            );
        }
    }
}

#[test]
fn readers_of_unchanged_data_several_pointers_away_stay_identical() {
    // Build 6 changes d_other alone.
    for mode in DEEP_MODES {
        for edit in [1, 6] {
            let classes = deep_classes(mode, (1, edit), "");
            for name in [
                "k_call", "k_two", "d_call", "d_dev", "d_bus", "d_held", "d_ring", "d_mid",
            ] {
                assert_eq!(
                    classes.get(name),
                    Some(&"identical"),
                    "{mode} {edit} {name}: {classes:?}"
                );
            }
        }
        let classes = deep_classes(mode, (1, 6), "");
        assert_eq!(classes.get("d_other"), Some(&"changed"), "{classes:?}");
    }
}

#[test]
fn another_run_of_one_resolver_may_return_another_function() {
    // Build 3 uses n_two in place of n_get. n_pick resolves both and
    // returns its two implementations in turn, so the slots two calls go
    // through hold different functions. n_two is a local symbol: without
    // those (_x) the table names n_get alone, and does not say it is the
    // only one.
    for mode in DEEP_MODES {
        for suffix in ["", "_x"] {
            let classes = deep_classes(mode, (1, 3), suffix);
            assert_eq!(
                classes.get("d_call"),
                Some(&"same_code"),
                "{mode}{suffix}: {classes:?}"
            );
            for name in ["d_dev", "d_bus", "d_held", "d_ring"] {
                let class = classes.get(name).copied();
                // In a static PIE a pointer is a slot of its own. The edit
                // moves none, and the same run of n_pick fills it: it holds
                // the same implementation, which the symbols of the objects
                // on the way to it prove. Elsewhere it names n_get, or the
                // stub of one of the two.
                let expected: &[Option<&str>] = match (mode, suffix) {
                    ("static_pie", "") => &[Some("identical")],
                    _ => &[Some("same_code"), Some("changed")],
                };
                assert!(
                    expected.contains(&class),
                    "{mode}{suffix} {name}: {classes:?}"
                );
            }
        }
    }
}

/// The class of every row, by its old name, with lower limits on the data
/// read and compared (`ZWORD_DIFF_LIMITS`).
fn classes_within(
    limits: &str,
    old: &str,
    new: &str,
    extra: &[&str],
) -> HashMap<String, &'static str> {
    let label: String = format!("{limits}-{old}-{new}")
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let scratch = Scratch::new(&format!(
        "bindiff-data-within-{:x}-{}",
        label.bytes().fold(0u64, |hash, byte| hash
            .wrapping_mul(0x100_0000_01b3)
            .wrapping_add(byte.into())),
        extra.len()
    ));
    let store = scratch.0.join("store");
    let (old, new) = (fixture(old), fixture(new));
    let mut classes = HashMap::new();
    for view in ["identical", "same_code", "changed"] {
        let answer = (0..20)
            .find_map(|_| {
                let output = Command::new(env!("CARGO_BIN_EXE_zword"))
                    .args(["diff", &old, &new, "--view", view, "--limit", "256"])
                    .args(extra)
                    .arg("--store")
                    .arg(&store)
                    .env("ZWORD_DIFF_LIMITS", limits)
                    .output()
                    .unwrap();
                assert!(output.status.success(), "{limits} {old} {new}");
                let answer: Value = serde_json::from_slice(&output.stdout).unwrap();
                (answer["status"] != "preparing").then_some(answer)
            })
            .expect("still preparing");
        for row in answer["rows"].as_array().unwrap() {
            if let Some(name) = row["old"]["name"].as_str() {
                classes.insert(name.to_owned(), view);
            }
        }
    }
    assert!(!classes.is_empty(), "{limits} {old} {new}");
    classes
}

/// The functions of data_graph.c whose data comes to name the copy of an
/// object in build 2.
const GRAPH_EDITED: [&str; 8] = [
    "g_table", "g_ring", "g_copy", "g_member", "g_list", "g_tails", "g_other", "g_runs",
];
/// Those whose data is the same in every build.
const GRAPH_KEPT: [&str; 4] = ["k_table", "k_ring", "k_copy", "k_one"];

#[test]
fn a_pointer_to_a_copy_of_an_object_is_not_a_pointer_to_the_object() {
    // Each edited function's data has one pointer that names, in build 2, a
    // second object that holds the same as the first: `{&a, &a, &b}` becomes
    // `{&a, &b, &b}`, and a ring comes back to a copy of its head, so that a
    // walk until it meets its head goes round again. Builds 1 and 3 differ
    // only in where objects that hold the same lie.
    for mode in DEEP_MODES {
        let path = |edit: u32| format!("data_graph_{mode}_{edit}.elf");
        for pair in [(1, 2), (2, 1), (3, 2), (1, 3), (3, 1), (1, 1), (2, 2)] {
            let classes = classes_within("", &path(pair.0), &path(pair.1), &[]);
            let edited = (pair.0 == 2) != (pair.1 == 2);
            for name in GRAPH_EDITED {
                assert_eq!(
                    classes[name] == "identical",
                    // The slots of a static program are not named by data
                    // whose extent is known.
                    !edited && !(mode == "static" && ["g_table", "g_runs"].contains(&name)),
                    "{mode} {pair:?} {name}: {classes:?}"
                );
                assert!(
                    edited || classes[name] != "changed",
                    "{mode} {pair:?} {name}"
                );
            }
            for name in GRAPH_KEPT {
                if mode == "static" && name == "k_table" {
                    continue;
                }
                assert_eq!(classes[name], "identical", "{mode} {pair:?} {name}");
            }
        }
    }
    // MSVC's image gives no object a size, so none of these is proven.
    for pair in [(1, 2), (2, 1)] {
        let path = |edit: u32| format!("data_graph_{edit}.dll");
        let classes = classes_within("", &path(pair.0), &path(pair.1), &[]);
        for name in GRAPH_EDITED.iter().filter(|name| **name != "g_runs") {
            assert_ne!(classes[*name], "identical", "{pair:?} {name}");
        }
    }
}

#[test]
fn a_call_to_rivals_whose_data_differs_in_shape_is_unproven() {
    // Without names nothing pairs the two functions of `alike`, or those of
    // `unlike`. Both of `alike` do the same: whichever t_alike calls, the
    // same code runs on data of one shape. Those of `unlike` tell whether
    // two entries are one object, and their tables do not agree on that;
    // build 2 has t_unlike call the other one.
    for pair in [(1, 2), (2, 1), (1, 1)] {
        let path = |edit: u32| format!("data_rivals_{edit}.elf");
        let (old, new) = (path(pair.0), path(pair.1));
        let classes = classes_within("", &old, &new, &["--no-names"]);
        assert_eq!(classes["t_alike"], "identical", "{pair:?}: {classes:?}");
        assert_eq!(classes["t_unlike"], "same_code", "{pair:?}: {classes:?}");
        // Data of rivals that is not followed to the end proves nothing.
        for limit in ["graph=0", "graph=2", "graphs=0", "graphs=4"] {
            let classes = classes_within(limit, &old, &new, &["--no-names"]);
            assert_eq!(classes["t_alike"], "same_code", "{limit} {pair:?}");
        }
    }
}

#[test]
fn an_object_read_past_the_limit_is_not_what_one_instruction_reads_of_it() {
    // t_low and t_high read the first number of an object each, which stays
    // the same; t_to_low and t_to_high return a pointer to a pointer to the
    // same objects, whose second numbers change. A table with 4200 pointers
    // into the middle of 64 KB lies between them.
    let classes = classes_within("", "data_limit_1.elf", "data_limit_2.elf", &[]);
    for (name, class) in [
        ("t_low", "identical"),
        ("t_high", "identical"),
        ("t_to_low", "changed"),
        ("t_to_high", "changed"),
        ("t_table", "identical"),
    ] {
        assert_eq!(classes[name], class, "{name}: {classes:?}");
    }
    let classes = classes_within("", "data_limit_1.elf", "data_limit_1.elf", &[]);
    assert!(
        classes.values().all(|class| *class == "identical"),
        "{classes:?}"
    );
}

/// Compares builds of data_graph.c with one limit at each of `values`:
/// what a cut leaves out is never identical where it changed, nor changed
/// where it did not. Returns how many rows each value left unproven of
/// build 1 against itself.
fn within_each(limit: &str, values: &[u32]) -> Vec<usize> {
    let far = ["l_first", "l_word", "l_text", "l_inside", "l_word_inside"];
    let mut unproven = Vec::new();
    for value in values {
        let limits = format!("{limit}={value}");
        for (mode, path) in [
            ("so", "data_graph_so_%.elf"),
            ("static_pie", "data_graph_static_pie_%.elf"),
            ("dll", "data_graph_%.dll"),
        ] {
            let path = |edit: u32| path.replace('%', &edit.to_string());
            let classes = |new: u32| classes_within(&limits, &path(1), &path(new), &[]);
            let own = classes(1);
            assert!(
                own.values().all(|class| *class != "changed"),
                "{limits} {mode}: {own:?}"
            );
            if mode == "so" {
                unproven.push(own.values().filter(|class| **class == "same_code").count());
            }
            let copies = classes(2);
            for name in GRAPH_EDITED
                .iter()
                .filter(|name| copies.contains_key(**name))
            {
                assert_ne!(copies[*name], "identical", "{limits} {mode} {name}");
            }
            // Build 3 lays its objects out in another order, so the limit
            // leaves out others than in build 1. (In MSVC's, objects of no
            // known size are read into the next.)
            if mode != "dll" {
                let moved = classes(3);
                for (name, class) in moved.iter().filter(|(name, _)| !name.contains("calls")) {
                    assert_ne!(*class, "changed", "{limits} {mode} {name}");
                }
            }
            // The code itself reads another number of these objects, or
            // takes the text up to its end.
            let numbers = classes(4);
            for name in far {
                assert_ne!(numbers[name], "identical", "{limits} {mode} {name}");
            }
            for name in ["g_first", "g_text"] {
                assert_eq!(numbers[name], "identical", "{limits} {mode} {name}");
            }
        }
    }
    unproven
}

#[test]
fn data_past_the_limit_of_bytes_is_unproven_for_every_reader() {
    let unproven = within_each("bytes", &[0, 1, 40, 100, 200, 400, u32::MAX]);
    assert!(unproven[0] > unproven[6], "{unproven:?}");
}

#[test]
fn data_past_the_limit_of_places_is_unproven_for_every_reader() {
    let unproven = within_each("places", &[0, 1, 2, 3, 5, 8, 13, 21, u32::MAX]);
    assert!(unproven[0] > unproven[8], "{unproven:?}");
}

#[test]
fn a_ring_past_the_limit_of_a_group_is_unproven_for_every_reader() {
    // The rings have three objects, or four with the copy.
    let unproven = within_each("group", &[1, 2, 3, u32::MAX]);
    assert!(unproven[0] > unproven[3], "{unproven:?}");
}

/// Two builds, and the functions whose code names, or whose data one pointer
/// further on is, data that the source of the second changes.
type FloorCase = (&'static str, u32, &'static [&'static str]);

const FLOOR_CASES: [FloorCase; 12] = [
    ("data_floor_%.elf", 1, &[]),
    ("data_floor_%.elf", 2, &["w_ring", "w_hold", "w_first"]),
    ("data_floor_%.elf", 3, &["w_chain_3"]),
    ("data_floor_%.elf", 4, &["w_mask", "w_to_mask"]),
    ("data_floor_%.elf", 5, &["w_kept", "w_hold_kept"]),
    // MSVC's image gives no object a size: a pointer into the middle of one
    // names what lies there and no more.
    ("data_floor_%.dll", 2, &["w_ring", "w_first"]),
    ("data_floor_%.dll", 3, &["w_chain_3"]),
    ("data_floor_%.dll", 4, &["w_mask", "w_to_mask"]),
    ("data_floor_%.dll", 5, &["w_kept"]),
    (
        "data_cut_%.elf",
        2,
        &["u_own", "u_index", "u_behind", "u_ring"],
    ),
    (
        "data_cut_%.elf",
        3,
        &["u_own", "u_index", "u_same", "u_ring"],
    ),
    ("data_graph_so_%.elf", 2, &[]),
];

#[test]
fn a_change_in_a_ring_past_the_limit_of_a_group_is_found() {
    // The ring has more entries than a group compares, so what leads to it is
    // not proven the same; but both builds read all of it. w_deep returns a
    // pointer to a pointer to the object that points to the changed entry.
    let class = |limits: &str, edit: u32, name: &str| {
        let new = format!("data_floor_{edit}.elf");
        classes_within(limits, "data_floor_1.elf", &new, &[])[name]
    };
    assert_eq!(class("", 2, "w_deep"), "changed");
    assert_eq!(class("", 1, "w_deep"), "same_code");
    // Not where the comparison ends before it.
    assert_eq!(class("graphs=1", 2, "w_deep"), "same_code");
    // A ring within the limit is proven.
    assert_eq!(class("", 2, "w_hold_kept"), "identical");
    assert_eq!(class("group=17", 2, "w_hold_kept"), "same_code");
}

#[test]
fn a_limit_only_ever_turns_the_same_into_unproven() {
    // Each limit from its default down to nothing, by itself and all at once.
    const VALUES: [u32; 6] = [64, 17, 5, 2, 1, 0];
    let one = |limit: &str| VALUES.map(|value| format!("{limit}={value}"));
    let mut shrinking: Vec<Vec<String>> = ["places", "group", "graph", "graphs"]
        .iter()
        .map(|limit| one(limit).to_vec())
        .collect();
    shrinking.push(
        [4096, 640, 200, 64, 8, 0]
            .map(|value| format!("bytes={value}"))
            .to_vec(),
    );
    shrinking.push(
        VALUES
            .map(|value| format!("places={value},group={value},graph={value},graphs={value}"))
            .to_vec(),
    );
    let check = |(path, edit, changed): FloorCase| {
        let (old, new) = (path.replace('%', "1"), path.replace('%', &edit.to_string()));
        for extra in [&[] as &[&str], &["--no-names"]] {
            let whole = classes_within("", &old, &new, extra);
            for limits in &shrinking {
                let mut before = whole.clone();
                for limit in limits {
                    let within = classes_within(limit, &old, &new, extra);
                    for name in changed {
                        let class = within.get(*name).copied();
                        assert!(
                            class == Some("changed") || class.is_none() && !extra.is_empty(),
                            "{limit} {new} {extra:?} {name}: {class:?}"
                        );
                    }
                    for (name, class) in &within {
                        // Without names a limit may leave a function without
                        // its pair, or give it one; its row then says more.
                        let Some(was) = before.get(name) else {
                            assert!(!extra.is_empty(), "{limit} {new} {name}");
                            continue;
                        };
                        assert!(
                            class == was || *class == "same_code",
                            "{limit} {new} {extra:?} {name}: {was} -> {class}"
                        );
                    }
                    before = within;
                }
            }
        }
    };
    let check = &check;
    std::thread::scope(|scope| {
        for case in FLOOR_CASES {
            scope.spawn(move || check(case));
        }
    });
}

#[test]
fn a_change_read_in_data_a_limit_cuts_stays_a_change() {
    // Each function returns the address of an object that leads to a far one
    // (and u_index reads the first object by index). Build 2 changes numbers
    // of the objects before it, build 3 the far one, and build 4 has one
    // object less before the far one, so that a limit leaves the far one out
    // of build 1 alone.
    let numbers = ["u_own", "u_index", "u_behind", "u_ring"];
    let functions = ["u_own", "u_index", "u_same", "u_behind", "u_ring"];
    // MSVC's image gives no object a size, so there the bytes after an
    // object count as its own, and few rows are proven at all.
    for (path, sized) in [("data_cut_%.elf", true), ("data_cut_%.dll", false)] {
        let path = |edit: u32| path.replace('%', &edit.to_string());
        for places in 0..8 {
            let limits = format!("places={places}");
            let classes = |new: u32| classes_within(&limits, &path(1), &path(new), &[]);
            let [own, second, third, fourth] = [1, 2, 3, 4].map(classes);
            let said = |edit: u32| format!("{} {limits}", path(edit));
            for name in functions {
                assert_ne!(own[name], "changed", "{} {name}", said(1));
                assert_ne!(fourth[name], "changed", "{} {name}", said(4));
                assert_ne!(third[name], "identical", "{} {name}", said(3));
            }
            // The objects code names, and those their pointers lead to, are
            // read whatever the limit.
            for name in &numbers[..2] {
                assert_eq!(second[*name], "changed", "{} {name}", said(2));
            }
            for name in &numbers[2..] {
                let class = second[*name];
                assert!(
                    class == "changed" || !sized && class == "same_code",
                    "{} {name}: {class}",
                    said(2)
                );
            }
            if sized {
                assert_ne!(second["u_same"], "changed", "{}", said(2));
                for name in functions.iter().filter(|name| **name != "u_behind") {
                    assert_eq!(third[*name], "changed", "{} {name}", said(3));
                }
            }
        }
    }
}

/// The pair view of one function of the pair_view fixtures (view.cpp and
/// proof.cpp built by GCC 13, GCC 14 and MSVC; `a` is the old build).
fn viewed(store: &Path, build: &str, function: &str, more: &[&str]) -> (Vec<String>, Value) {
    let file = |side: &str| {
        let end = if build.ends_with("msvc") { "dll" } else { "so" };
        fixture(&format!("../pair_view/{build}_{side}.{end}"))
    };
    let (old, new) = (file("a"), file("b"));
    let mut arguments = vec![
        "diff",
        &old,
        &new,
        "--view",
        "pair",
        "--function",
        function,
        "--limit",
        "256",
    ];
    arguments.extend(more);
    let reply = zword(store, &arguments);
    let lines = reply["pseudocode_diff"]["hunk_lines"]
        .as_array()
        .unwrap_or_else(|| panic!("{build} {function}: {reply}"))
        .iter()
        .filter(|line| line["kind"] != " " && line["kind"] != "hunk")
        .map(|line| {
            format!(
                "{}{}",
                line["kind"].as_str().unwrap(),
                line["text"].as_str().unwrap().trim()
            )
        })
        .collect();
    (lines, reply)
}

const VIEWED: [&str; 3] = ["gcc13", "gcc14", "msvc"];

/// `one_more` has one statement more at its start. Everything the source
/// repeats after it is the same code with other variable numbers, so no
/// line of it is a change, and the added call and store are.
#[test]
fn a_statement_added_at_the_start_does_not_change_the_lines_after_it() {
    let scratch = Scratch::new("bindiff-data-view-1");
    let store = scratch.0.join("store");
    for build in VIEWED {
        let (lines, reply) = viewed(&store, build, "one_more", &[]);
        assert!(
            lines.iter().any(|line| line.starts_with('+')
                && line.contains("look")
                && line.contains("0x4d")),
            "{build}: {lines:#?}"
        );
        for same in [
            "= join",
            "field_4 =",
            "field_8 =",
            "struct s_",
            "do {",
            "while (",
        ] {
            assert!(
                !lines.iter().any(|line| line.contains(same)
                    && !line.contains("auto")
                    && !line.contains("one_more")),
                "{build} {same}: {lines:#?}"
            );
        }
        let reply = &reply["pseudocode_diff"];
        assert_eq!(reply["compared"], "aligned", "{build}");
        assert_eq!(reply["equal"], false, "{build}");
        // The flag gives each build's own names back.
        let (raw, reply) = viewed(&store, build, "one_more", &["--raw-lines"]);
        assert_eq!(reply["pseudocode_diff"]["compared"], "raw_lines", "{build}");
        assert!(raw.len() > lines.len(), "{build}: {raw:#?}");
    }
}

/// `join(two, one)` became `join(one, two)`: renaming never hides it.
#[test]
fn exchanged_arguments_are_a_change_of_the_pair_view() {
    let scratch = Scratch::new("bindiff-data-view-2");
    let store = scratch.0.join("store");
    for build in VIEWED {
        let (lines, _) = viewed(&store, build, "exchanged", &[]);
        assert_eq!(lines.len(), 2, "{build}: {lines:#?}");
        let first = |line: &str| {
            line.split_once("join")
                .and_then(|(_, tail)| tail.split_once('('))
                .and_then(|(_, tail)| tail.split_once([',', ')']))
                .map(|(first, _)| first.to_owned())
                .unwrap()
        };
        assert!(lines[0].starts_with('-') && lines[1].starts_with('+'));
        assert_ne!(first(&lines[0]), first(&lines[1]), "{build}: {lines:#?}");
    }
}

/// A callee only the new build has is given by its name, and the message
/// that became another is under strings, on both sides.
#[test]
fn a_new_callee_and_another_message_are_named() {
    let scratch = Scratch::new("bindiff-data-view-3");
    let store = scratch.0.join("store");
    for build in VIEWED {
        let (_, reply) = viewed(&store, build, "gated", &[]);
        let added = reply["code"]["calls"]["added"].to_string();
        assert!(added.contains("allowed"), "{build}: {added}");
        let strings = &reply["code"]["strings"];
        assert_eq!(
            strings["added"]["items"],
            json!(["only the owner may do this"]),
            "{build}: {strings}"
        );
        assert_eq!(
            strings["removed"]["items"],
            json!(["not possible here"]),
            "{build}: {strings}"
        );
    }
}

/// Text both builds use is no change, wherever it lies.
#[test]
fn text_at_a_moved_address_is_no_change() {
    let scratch = Scratch::new("bindiff-data-view-4");
    let store = scratch.0.join("store");
    for build in VIEWED {
        let (lines, reply) = viewed(&store, build, "same_text", &[]);
        assert!(lines.is_empty(), "{build}: {lines:#?}");
        let strings = &reply["code"]["strings"];
        for side in ["added", "removed"] {
            assert_eq!(strings[side]["total"], 0, "{build}: {strings}");
        }
    }
}

/// Rows added at a table's start move every place the function stores to.
/// Nothing tells that from an edit of the function, so its lines stay
/// changes, once each, and one line gives the amount they share.
#[test]
fn offsets_that_all_moved_alike_are_shown_with_one_note() {
    let scratch = Scratch::new("bindiff-data-view-5");
    let store = scratch.0.join("store");
    for build in ["gcc13", "gcc14"] {
        let (lines, reply) = viewed(&store, build, "fill", &[]);
        let notes: Vec<_> = lines
            .iter()
            .filter(|line| line.starts_with("moved_offsets"))
            .collect();
        assert_eq!(notes.len(), 1, "{build}: {lines:#?}");
        assert!(notes[0].contains("moved by +0x10"), "{build}: {notes:?}");
        // Four stores: (5, 17, 26, 38 and four rows more) * 4.
        for (sign, offsets) in [
            ('-', ["0x14", "0x44", "0x68", "0x98"]),
            ('+', ["0x24", "0x54", "0x78", "0xa8"]),
        ] {
            let changed: Vec<_> = lines.iter().filter(|line| line.starts_with(sign)).collect();
            assert_eq!(changed.len(), 4, "{build}: {lines:#?}");
            for offset in offsets {
                let shown = format!("{offset})");
                assert_eq!(
                    changed.iter().filter(|line| line.contains(&shown)).count(),
                    1,
                    "{build} {offset}: {lines:#?}"
                );
            }
        }
        assert_eq!(reply["pseudocode_diff"]["equal"], false);
    }
}

/// `equal` is true only where everything is proven the same: an edit that
/// leaves the instructions or the first bytes alike is shown, or `equal` is
/// null and the summary names what is open, with and without raw lines.
#[test]
fn equal_is_true_only_for_what_is_proven_the_same() {
    let scratch = Scratch::new("bindiff-data-view-6");
    let store = scratch.0.join("store");
    for build in ["proof_gcc13", "proof_gcc14", "proof_stripped", "proof_msvc"] {
        for more in [&[][..], &["--raw-lines"]] {
            for function in ["bump", "sum", "price", "show", "both", "name"] {
                let (lines, reply) = viewed(&store, build, function, more);
                let reply = &reply["pseudocode_diff"];
                let said = format!(
                    "{build} {function} {more:?}: {lines:#?} {}",
                    reply["summary"]
                );
                let not_proven = &reply["summary"]["not_proven"];
                match &reply["equal"] {
                    Value::Bool(false) => assert!(!lines.is_empty(), "{said}"),
                    Value::Null => {
                        assert!(lines.is_empty(), "{said}");
                        assert!(not_proven["total"].as_u64() > Some(0), "{said}");
                    }
                    other => panic!("{other} {said}"),
                }
                // Bytes both builds are known to hold differ here.
                if ["bump", "sum", "price"].contains(&function) {
                    assert_eq!(reply["equal"], false, "{said}");
                }
                if function == "bump" && more.is_empty() {
                    for sign in ['-', '+'] {
                        let count = lines.iter().filter(|line| line.starts_with(sign)).count();
                        assert!(count >= 3, "{said}");
                    }
                }
                // No reason is given: nothing proves one.
                assert!(!said.contains("added or removed"), "{said}");
            }
            let (lines, reply) = viewed(&store, build, "plain", more);
            assert!(lines.is_empty(), "{build}: {lines:#?}");
            assert_eq!(reply["pseudocode_diff"]["equal"], true, "{build} {reply}");
        }
    }
}

/// Builds of the fixtures (of runtime.cc, by the end of their names),
/// written out of them, and their answers by the name of a function's old
/// side: what differs, and why where that is a runtime binding.
struct RuntimeBuilds {
    scratch: Scratch,
    prefix: &'static str,
}

impl RuntimeBuilds {
    fn new(name: &str) -> Self {
        Self::of(name, "runtime_")
    }

    fn of(name: &str, prefix: &'static str) -> Self {
        Self {
            scratch: Scratch::new(name),
            prefix,
        }
    }

    fn image(&self, name: &str) -> String {
        if name.ends_with(".dll") {
            return fixture(name);
        }
        let path = self.scratch.0.join(format!("{name}.so"));
        if !path.exists() {
            let packed = fixture(&format!("{}{name}.so.gz", self.prefix));
            let file = std::fs::File::open(packed).unwrap();
            let mut bytes = flate2::read::GzDecoder::new(file);
            std::io::copy(&mut bytes, &mut std::fs::File::create(&path).unwrap()).unwrap();
        }
        path.to_string_lossy().into_owned()
    }

    fn answer(&self, old: &str, new: &str, extra: &[&str]) -> Value {
        let (old, new) = (self.image(old), self.image(new));
        let mut args = vec!["diff", &old, &new, "--limit", "256"];
        // The default budget of a call is two seconds. A busy machine needs
        // more, and a partial answer is not what these tests are about.
        args.extend_from_slice(&["--budget-ms", "600000"]);
        args.extend_from_slice(extra);
        zword(&self.scratch.0.join("store"), &args)
    }

    /// The changed rows by old name: the kinds of change, and the reasons
    /// of a runtime binding.
    fn changed(&self, old: &str, new: &str, extra: &[&str]) -> HashMap<String, (String, String)> {
        let mut args = vec!["--view", "changed"];
        args.extend_from_slice(extra);
        let answer = self.answer(old, new, &args);
        assert!(answer["next_offset"].is_null(), "{answer}");
        let list = |value: &Value| -> String {
            let list = value.as_array().into_iter().flatten();
            list.map(|kind| kind.as_str().unwrap())
                .collect::<Vec<_>>()
                .join("+")
        };
        answer["rows"]
            .as_array()
            .unwrap_or_else(|| panic!("{answer}"))
            .iter()
            .filter_map(|row| {
                let name = row["old"]["name"].as_str()?.to_owned();
                Some((name, (list(&row["changes"]), list(&row["runtime_binding"]))))
            })
            .collect()
    }
}

/// The functions of runtime.cc that name nothing but the runtime's beside
/// the program's own, which is the same in every build.
const NAMES_THE_RUNTIME: [&str; 6] = [
    "_Z7guardedi",
    "_Z7droppedPi",
    "_Z4bothiPi",
    "_Z13type_of_shapev",
    "_Z7the_rowv",
    "_ZN5ShapeD0Ev",
];
const IMPORTED: &str = "import_against_own_definition";
const BY_NAME: &str = "bound_by_name_against_bound_directly";

#[test]
fn a_runtime_linked_in_or_imported_is_a_change_of_its_own_kind() {
    let builds = RuntimeBuilds::new("bindiff-data-runtime");
    // The runtime's names are imported, bound by name to what the image
    // has, or bound to that directly.
    for (one, other, reason) in [
        ("import", "own", IMPORTED),
        ("import", "hidden", IMPORTED),
        ("own", "hidden", BY_NAME),
    ] {
        for (old, new) in [(one, other), (other, one)] {
            let changed = builds.changed(old, new, &[]);
            for function in NAMES_THE_RUNTIME {
                assert_eq!(
                    changed.get(function),
                    Some(&("runtime_binding".to_owned(), reason.to_owned())),
                    "{old} {new} {function}: {changed:?}"
                );
            }
            assert!(!changed.contains_key("_Z5plaini"), "{old} {new}");
            // Counted apart, among the changed, and left out on request.
            let of_kind = changed.values().filter(|row| row.0 == "runtime_binding");
            let of_kind = of_kind.count();
            let summary = builds.answer(old, new, &["--except-runtime-binding"]);
            let counts = &summary["counts"];
            assert!(counts["runtime_binding"].as_u64() >= Some(of_kind as u64));
            assert_eq!(
                counts["runtime_binding_by_reason"][reason], counts["runtime_binding"],
                "{counts}"
            );
            assert_eq!(
                summary["filtered_counts"]["changed"].as_u64().unwrap()
                    + counts["runtime_binding"].as_u64().unwrap(),
                counts["changed"].as_u64().unwrap(),
                "{summary}"
            );
            assert_eq!(summary["filters"]["except_runtime_binding"], true);
            let left = builds.changed(old, new, &["--except-runtime-binding"]);
            assert_eq!(left.len(), changed.len() - of_kind, "{left:?}");
            assert!(left.values().all(|row| row.0 != "runtime_binding"));
        }
    }
}

/// The pair view of one function of two builds.
fn pair_view(builds: &RuntimeBuilds, old: &str, new: &str, function: &str) -> Value {
    builds.answer(old, new, &["--view", "pair", "--function", function])
}

/// The changed lines of a pair view.
fn changed_lines(view: &Value) -> Vec<String> {
    view["pseudocode_diff"]["hunk_lines"]
        .as_array()
        .unwrap_or_else(|| panic!("{view}"))
        .iter()
        .filter(|line| matches!(line["kind"].as_str(), Some("+" | "-" | "moved")))
        .map(|line| line["text"].to_string())
        .collect()
}

/// What the list proves to be the same but for a binding, the pair view
/// lists as bound in another way, and as no difference of the data or calls.
#[test]
fn the_pair_view_shows_a_runtime_binding_as_one_and_as_no_other_difference() {
    let builds = RuntimeBuilds::new("bindiff-data-runtime-pairs");
    for (old, new) in [
        ("import", "hidden"),
        ("hidden", "import"),
        ("own", "hidden"),
    ] {
        for function in NAMES_THE_RUNTIME {
            let view = pair_view(&builds, old, new, function);
            let code = &view["code"];
            for list in ["calls", "data", "constants", "strings"] {
                for side in ["added", "removed"] {
                    assert_eq!(
                        code[list][side]["total"], 0,
                        "{old} {new} {function} {code}"
                    );
                }
            }
            assert!(code["bindings"]["total"].as_u64() > Some(0), "{code}");
            let lines = changed_lines(&view);
            // What a function of the image takes and returns is read from its
            // code, for one of another library it is not. No line says that a
            // place differs.
            let known = |line: &String| !line.contains("differs");
            assert!(lines.iter().all(known), "{old} {new} {function}: {lines:?}");
            // The binding is a difference all the same.
            assert_eq!(view["pseudocode_diff"]["equal"], false, "{view}");
        }
        // Data that also leads to another change stays different.
        let edited = format!("{new}_edit");
        if new != "import" || old != "own" {
            let view = pair_view(&builds, old, &edited, "_Z14the_edited_rowv");
            for side in ["added", "removed"] {
                assert_eq!(view["code"]["data"][side]["total"], 1, "{view}");
            }
            assert_eq!(view["code"]["bindings"]["total"], 0, "{view}");
        }
    }
}

/// A function of the program's own that one build calls by its name and the
/// other by its address: another module may take its place in the first.
#[test]
fn a_call_bound_by_name_and_one_bound_directly_are_a_kind_of_their_own() {
    let builds = RuntimeBuilds::of("bindiff-data-bound", "bound_");
    let bound = "call_targets+symbol_binding";
    for (old, new) in [("name", "direct"), ("direct", "name")] {
        let changed = builds.changed(old, new, &["--except-runtime-binding"]);
        for function in ["_Z5callsi", "_Z12calls_editedi", "_Z12edited_callsi"] {
            let row = changed.get(function);
            assert_eq!(
                row.map(|row| row.0.as_str()),
                Some(bound),
                "{old} {new} {function}: {changed:?}"
            );
        }
        let answer = builds.answer(old, new, &["--view", "changed"]);
        let row = answer["rows"].as_array().unwrap();
        let row = row.iter().find(|row| row["old"]["name"] == "_Z5callsi");
        assert_eq!(
            row.unwrap()["symbol_binding"],
            serde_json::json!([BY_NAME]),
            "{answer}"
        );
        assert_eq!(answer["counts"]["symbol_binding"], 4, "{answer}");
        // Read-only data the two links leave alone.
        assert!(!changed.contains_key("_Z5readsP4Pair"), "{changed:?}");
        // The code names an address inside the library, and what the two
        // builds have there differs: a row, though no source writes to it.
        for function in ["_Z5stopsv", "_Z12stops_editedv"] {
            let kinds = changed.get(function).map(|row| row.0.as_str());
            assert_eq!(kinds, Some("constants"), "{function}: {changed:?}");
        }
    }
    for (old, new) in [("name", "direct_edit"), ("direct_edit", "name")] {
        let changed = builds.changed(old, new, &[]);
        // The callee changed, and says so itself.
        assert_eq!(changed["_Z12calls_editedi"].0, bound, "{changed:?}");
        for function in [
            "_Z13edited_helperi",
            "_Z12edited_callsi",
            "_Z12other_calleei",
            "_Z5readsP4Pair",
            "_Z12stops_editedv",
        ] {
            let kinds = &changed[function].0;
            assert!(!kinds.contains("symbol_binding"), "{function}: {kinds}");
        }
        // Those come first.
        let answer = builds.answer(old, new, &["--view", "changed"]);
        let rows = answer["rows"].as_array().unwrap();
        let of_kind = |row: &Value| row["symbol_binding"].is_array();
        let first = rows.iter().position(of_kind).unwrap();
        assert!(rows[first..].iter().all(of_kind), "{answer}");
    }
    // The value behind the address.
    let view = pair_view(&builds, "direct", "direct_edit", "_Z5readsP4Pair");
    let lines = changed_lines(&view).join(" ");
    for holds in ["differs, holds 0x6, 0x9 */", "differs, holds 0x1a, 0x8 */"] {
        assert!(lines.contains(holds), "{view}");
    }
}

#[test]
fn an_operator_delete_of_the_program_is_no_runtime_binding() {
    let builds = RuntimeBuilds::new("bindiff-data-runtime-replaced");
    for (old, new) in [
        ("import", "own_replace"),
        ("own_replace", "import"),
        ("hidden", "own_replace"),
        ("own_replace", "hidden"),
    ] {
        let changed = builds.changed(old, new, &["--except-runtime-binding"]);
        for function in ["_Z7droppedPi", "_Z4bothiPi"] {
            assert_eq!(
                changed.get(function).map(|row| row.0.as_str()),
                Some("call_targets+symbol_binding"),
                "{old} {new} {function}: {changed:?}"
            );
        }
        // Its destructor calls it too.
        assert!(changed.contains_key("_ZN5ShapeD0Ev"), "{old} {new}");
        assert!(!changed.contains_key("_Z7guardedi"), "{old} {new}");
    }
}

#[test]
fn a_change_beside_a_runtime_binding_keeps_all_its_kinds() {
    let builds = RuntimeBuilds::new("bindiff-data-runtime-edited");
    for (old, new, calls) in [
        ("import", "hidden_edit", true),
        ("hidden_edit", "import", true),
        ("own", "hidden_edit", true),
        // Built the same way, for what the edit alone changes.
        ("hidden", "hidden_edit", false),
        ("import", "import_edit", false),
    ] {
        let changed = builds.changed(old, new, &["--except-runtime-binding"]);
        let kinds = |function: &str| {
            let row = changed.get(function);
            row.unwrap_or_else(|| panic!("{old} {new} {function}: {changed:?}"))
        };
        assert_eq!(kinds("_Z14the_edited_rowv").0, "data", "{old} {new}");
        let edited = &kinds("_Z6editedi").0;
        assert_eq!(edited.contains("call_targets"), calls, "{edited}");
        assert!(edited != "call_targets", "{old} {new}");
        for function in NAMES_THE_RUNTIME {
            assert!(!changed.contains_key(function), "{old} {new} {function}");
        }
    }
}

#[test]
fn a_runtime_without_symbols_is_not_known() {
    let builds = RuntimeBuilds::new("bindiff-data-runtime-stripped");
    // The build that links the runtime in, hidden, has no names: nothing
    // says that its operator delete is not the program's.
    for (old, new) in [("import", "hidden_s"), ("hidden_s", "import")] {
        let answer = builds.answer(old, new, &[]);
        let counts = &answer["counts"];
        assert!(counts["changed"].as_u64() > Some(0), "{counts}");
        assert_eq!(counts["runtime_binding"], 0, "{counts}");
    }
}

/// Where a link put the program's own functions tells whose they are only
/// between members of one library, and never of what a program may replace.
#[test]
fn array_operators_of_the_program_among_the_runtimes_are_no_runtime_binding() {
    let builds = RuntimeBuilds::of("bindiff-data-replaced", "");
    // Between two archives, and between two functions of one archive that
    // an ordering file names.
    for own in ["replaced_behind", "replaced_ordered"] {
        for (old, new) in [("replaced_import", own), (own, "replaced_import")] {
            let changed = builds.changed(old, new, &["--except-runtime-binding"]);
            for function in ["_Z4dropPi", "_Z4makei"] {
                let kinds = &changed[function].0;
                assert!(kinds.contains("call_targets"), "{old} {new} {kinds}");
            }
        }
    }
    // What the program does not replace is still the runtime's.
    let changed = builds.changed("replaced_import", "replaced_ordered", &[]);
    assert_eq!(changed["_Z7side_ofP5Shape"].0, "runtime_binding");
}

#[test]
fn an_import_from_another_library_is_no_runtime_binding() {
    let builds = RuntimeBuilds::new("bindiff-data-runtime-other");
    // The link found operator delete in a library that has its own.
    for (old, new) in [("other", "hidden"), ("hidden", "other")] {
        let changed = builds.changed(old, new, &["--except-runtime-binding"]);
        assert_eq!(
            changed["_Z7droppedPi"].0, "call_targets+symbol_binding",
            "{old} {new}"
        );
        assert!(!changed.contains_key("_Z7guardedi"), "{old} {new}");
    }
}

/// The functions of handlers.cc whose exceptions the edit treats otherwise,
/// and those it leaves alone; g++ and cl have one more each.
const HANDLES_OTHERWISE: [&str; 4] = ["takes", "swapped", "moved", "quiet"];
const HANDLES_THE_SAME: [&str; 3] = ["kept", "cleans", "plain"];

#[test]
fn a_change_of_what_catches_an_exception_is_a_change_of_the_function() {
    let builds = RuntimeBuilds::of("bindiff-data-handlers", "");
    for (one, edited, more, same) in [
        ("handlers", "handlers_edit", "says", None),
        ("handlers_own", "handlers_own_edit", "says", None),
        // cl also aligns the code behind another call.
        (
            "handlers.dll",
            "handlers_edit.dll",
            "faults",
            Some("faults_kept"),
        ),
        (
            "handlers_fh3.dll",
            "handlers_fh3_edit.dll",
            "faults",
            Some("faults_kept"),
        ),
    ] {
        for (old, new) in [(one, edited), (edited, one)] {
            let changed = builds.changed(old, new, &["--except-runtime-binding"]);
            for function in HANDLES_OTHERWISE.into_iter().chain([more]) {
                let row = changed.get(function);
                let row = row.unwrap_or_else(|| panic!("{old} {new} {function}: {changed:?}"));
                // The older tables need a store of the state in `quiet`.
                let stores = function == "quiet" && old.contains("fh3");
                assert!(
                    stores || row.0.contains("exception_table"),
                    "{old} {new} {function}: {row:?}"
                );
            }
            // Code and tables moved: that alone is no change.
            for function in HANDLES_THE_SAME.into_iter().chain(same) {
                assert!(!changed.contains_key(function), "{old} {new} {function}");
            }
        }
    }
}

#[test]
fn a_changed_handler_beside_a_runtime_binding_is_not_left_out() {
    let builds = RuntimeBuilds::of("bindiff-data-handlers-linkage", "");
    for (old, new) in [
        ("handlers", "handlers_own_edit"),
        ("handlers_own_edit", "handlers"),
    ] {
        let changed = builds.changed(old, new, &["--except-runtime-binding"]);
        for function in HANDLES_OTHERWISE.into_iter().chain(["says"]) {
            let kinds = &changed[function].0;
            assert!(kinds.contains("exception_table"), "{function}: {kinds}");
        }
        for function in HANDLES_THE_SAME {
            assert!(!changed.contains_key(function), "{old} {new} {function}");
        }
    }
    // The type information that a table names, imported or linked in, is no
    // change of the table.
    let changed = builds.changed("handlers", "handlers_own", &[]);
    for function in ["takes", "swapped", "kept"] {
        assert_eq!(changed[function].0, "runtime_binding", "{function}");
    }
}

/// A load that throws, for code built for that, has a handler too.
#[test]
fn a_changed_handler_of_no_call_is_not_left_out() {
    let builds = RuntimeBuilds::of("bindiff-data-noncall", "");
    for (old, new) in [
        ("noncall", "noncall_own_edit"),
        ("noncall_own_edit", "noncall"),
    ] {
        let changed = builds.changed(old, new, &["--except-runtime-binding"]);
        for function in ["loads", "calls"] {
            let kinds = &changed[function].0;
            for kind in ["exception_table", "call_targets"] {
                assert!(kinds.contains(kind), "{old} {new} {function}: {kinds}");
            }
        }
        assert!(!changed.contains_key("same"), "{old} {new}: {changed:?}");
        let changed = builds.changed(old, new, &[]);
        assert_eq!(changed["same"].0, "runtime_binding", "{old} {new}");
    }
}

/// Whose a specialisation of a template of the library is, its arguments
/// say: here the program's, whose two versions differ.
#[test]
fn a_specialisation_for_a_type_of_the_program_is_no_runtime_binding() {
    let builds = RuntimeBuilds::of("bindiff-data-special", "");
    for (old, new) in [
        ("special_import", "special_between"),
        ("special_between", "special_import"),
    ] {
        let changed = builds.changed(old, new, &["--except-runtime-binding"]);
        let kinds = &changed["_Z6hashedPK5Point"].0;
        assert_eq!(kinds, "call_targets+symbol_binding", "{old}");
    }
}

/// What is not proven the same beside a runtime binding is said, and the row
/// is not left out.
#[test]
fn a_runtime_binding_with_a_table_that_is_not_read_is_listed() {
    let builds = RuntimeBuilds::of("bindiff-data-handlers-unread-own", "");
    let unread = builds.scratch.0.join("unread.so");
    let bytes = without_read_tables(&builds.image("handlers"));
    std::fs::write(&unread, bytes).unwrap();
    let (unread, own) = (unread.to_string_lossy(), builds.image("handlers_own"));
    for (old, new) in [(&*unread, &*own), (&*own, &*unread)] {
        let store = builds.scratch.0.join("store");
        let answer = zword(
            &store,
            &[
                "diff",
                old,
                new,
                "--view",
                "changed",
                "--except-runtime-binding",
                "--limit",
                "256",
            ],
        );
        let rows = answer["rows"].as_array().unwrap();
        for function in ["takes", "swapped", "kept"] {
            let row = rows.iter().find(|row| row["old"]["name"] == function);
            let row = row.unwrap_or_else(|| panic!("{function}: {answer}"));
            let kinds = row["changes"].as_array().unwrap();
            assert!(kinds.contains(&Value::from("call_targets")), "{row}");
            assert!(!kinds.contains(&Value::from("runtime_binding")), "{row}");
            let kind = Value::from("runtime_binding_unproven");
            assert!(kinds.contains(&kind), "{row}");
            assert_eq!(row["unproven"], serde_json::json!(["exception_table"]));
        }
        assert!(answer["counts"]["runtime_binding_unproven"].as_u64() >= Some(3));
        // Behind what may be a change, and left out by an option of its own.
        let first = |name: &str| rows.iter().position(|row| row["old"]["name"] == name);
        let unproven = |row: &Value| {
            let kinds = row["changes"].as_array().unwrap();
            kinds.contains(&Value::from("runtime_binding_unproven"))
        };
        let last = rows.iter().rposition(|row| !unproven(row));
        assert!(first("takes") > last, "{answer}");
        let left = zword(
            &store,
            &[
                "diff",
                old,
                new,
                "--view",
                "changed",
                "--except-runtime-binding-unproven",
                "--limit",
                "256",
            ],
        );
        assert_eq!(left["filters"]["except_runtime_binding_unproven"], true);
        let left = left["rows"].as_array().unwrap();
        assert!(!left.iter().any(unproven), "{left:?}");
        // The proven ones have their own option.
        assert!(
            left.iter()
                .any(|row| row["changes"] == serde_json::json!(["runtime_binding"])),
            "{left:?}"
        );
    }
}

/// The image with every row of its exception tables that has types, read
/// through pointers, spoilt.
fn without_read_tables(path: &str) -> Vec<u8> {
    let mut bytes = std::fs::read(path).unwrap();
    let range = {
        let file = object::File::parse(&*bytes).unwrap();
        let section = file.section_by_name(".gcc_except_table").unwrap();
        section.file_range().unwrap()
    };
    let table = &mut bytes[range.0 as usize..(range.0 + range.1) as usize];
    let mut patched = 0;
    for at in 0..table.len() - 3 {
        if table[at] == 0xff && table[at + 1] == 0x9b && table[at + 3] == 0x01 {
            table[at + 3] = 0x81;
            patched += 1;
        }
    }
    assert!(patched > 3, "{patched}");
    bytes
}

#[test]
fn an_exception_table_that_is_not_read_is_unproven() {
    let builds = RuntimeBuilds::of("bindiff-data-handlers-unread", "");
    let whole = builds.image("handlers");
    let bytes = without_read_tables(&whole);
    let unread = builds.scratch.0.join("unread.so");
    std::fs::write(&unread, &bytes).unwrap();
    let unread = unread.to_string_lossy();
    for (old, new) in [(&*whole, &*unread), (&*unread, &*whole)] {
        let store = builds.scratch.0.join("store");
        let answer = zword(
            &store,
            &["diff", old, new, "--view", "same_code", "--limit", "256"],
        );
        for function in ["takes", "swapped", "moved", "kept"] {
            let row = answer["rows"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["old"]["name"] == function)
                .unwrap_or_else(|| panic!("{function}: {answer}"));
            assert_eq!(
                row["unproven"],
                serde_json::json!(["exception_table"]),
                "{row}"
            );
        }
    }
}

/// How the builds of pointers.cc compare with the first of them: each
/// function that one edit leaves out of the identical, by its name or, where
/// the image has none, `other`.
fn pointer_rows(builds: &RuntimeBuilds, edit: &str, suffix: &str) -> HashMap<String, Value> {
    let image = |name: &str| {
        let path = builds.scratch.0.join(format!("{name}{suffix}"));
        if !path.exists() {
            let packed = fixture(&format!("pointers_{name}{suffix}.gz"));
            let mut bytes = flate2::read::GzDecoder::new(std::fs::File::open(packed).unwrap());
            std::io::copy(&mut bytes, &mut std::fs::File::create(&path).unwrap()).unwrap();
        }
        path.to_string_lossy().into_owned()
    };
    let mut found = HashMap::new();
    for view in ["changed", "same_code", "identical"] {
        let answer = zword(
            &builds.scratch.0.join("store"),
            &[
                "diff",
                &image("base"),
                &image(edit),
                "--limit",
                "256",
                "--view",
                view,
            ],
        );
        for row in answer["rows"]
            .as_array()
            .unwrap_or_else(|| panic!("{answer}"))
        {
            match row["old"]["name"].as_str() {
                Some(name) => found.insert(name.to_owned(), row.clone()),
                None if view == "changed" => found.insert("other".to_owned(), row.clone()),
                None => None,
            };
        }
    }
    found
}

/// A pointer of the source to text between the same neighbours names its
/// object, wherever it lies. What the object holds is compared to its end, on
/// either side of the pointer. One into a table, also a virtual one in an
/// object made in place, does not: see
/// `an_address_that_may_be_of_another_object_proves_nothing`.
#[test]
fn a_pointer_the_source_stores_compares_the_object_it_leads_into() {
    let builds = RuntimeBuilds::new("bindiff-data-pointers");
    // By edit, the functions it changes for: those whose code or data it is.
    for (edit, differ) in [
        // Everything lies elsewhere, and another body of an override: the
        // table names the same functions.
        ("moved", &[][..]),
        ("body", &["_ZN6Square4areaEv"]),
        ("grown_class", &[]),
        ("entry", &[]),
        ("grown_table", &[]),
        ("text", &["set_text"]),
    ] {
        let rows = pointer_rows(&builds, edit, ".so");
        for function in ["set_text", "_ZN6Square4areaEv"] {
            let row = &rows[function];
            let class = match differ.contains(&function) {
                true => "changed",
                false => "identical",
            };
            assert_eq!(row["class"], class, "{edit} {function}: {row}");
            assert!(row["writable_data"].is_null(), "{row}");
        }
        // Of a text next to one that changed nothing says that it is no part
        // of the same object.
        let row = &rows["set_pair"];
        if edit == "text" {
            assert_eq!(row["class"], "same_code", "{edit}: {row}");
            assert_eq!(row["unproven"], json!(["text_end"]), "{edit}: {row}");
        } else {
            assert_eq!(row["class"], "identical", "{edit}: {row}");
        }
        // The third row of a table: the address may as well be counted from
        // the start of the object behind it.
        for function in ["set_step", "make_square"] {
            let row = &rows[function];
            // A table with one function more is another in any case.
            if (edit, function) == ("grown_class", "make_square") {
                assert_eq!(row["class"], "changed", "{row}");
                continue;
            }
            assert_eq!(row["class"], "same_code", "{edit}: {row}");
            assert_eq!(row["unproven"], json!(["data"]), "{edit}: {row}");
        }
    }
    // The slot of an override that is gone holds another function, which has
    // a row.
    let rows = pointer_rows(&builds, "slot", ".so");
    assert!(
        rows["make_square"]["class"] == "changed"
            || rows["_ZN6Square5sidesEv"]["class"] == "changed",
        "{rows:?}"
    );
    // Text that differs behind a NUL: all that is known is the text up to it.
    let rows = pointer_rows(&builds, "behind", ".so");
    for function in ["set_pair", "set_text"] {
        assert_eq!(rows[function]["class"], "same_code", "{rows:?}");
        assert_eq!(rows[function]["unproven"], serde_json::json!(["text_end"]));
    }
}

/// The rows of a view of two builds of neighbours.cc, by the old name.
fn neighbour_rows(
    builds: &RuntimeBuilds,
    old: &str,
    new: &str,
    view: &[&str],
) -> HashMap<String, Value> {
    let image = |name: &str| {
        let path = builds.scratch.0.join(name);
        if !path.exists() {
            let packed = std::fs::File::open(fixture(&format!("neighbours_{name}.gz")));
            let mut bytes = flate2::read::GzDecoder::new(packed.unwrap());
            std::io::copy(&mut bytes, &mut std::fs::File::create(&path).unwrap()).unwrap();
        }
        path.to_string_lossy().into_owned()
    };
    let (old, new) = (image(old), image(new));
    let mut args = vec!["diff", &old, &new, "--limit", "256", "--view"];
    args.extend_from_slice(view);
    let answer = zword(&builds.scratch.0.join("store"), &args);
    let rows = answer["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("{answer}"));
    rows.iter()
        .filter_map(|row| Some((row["old"]["name"].as_str()?.to_owned(), row.clone())))
        .collect()
}

/// `names - 8` is the address of a class's virtual table where that lies
/// before `names`: a number the source may store, which leads to another
/// object. Only a constructor or destructor that stores it where its own
/// object has the pointer to a table says that it is one.
#[test]
fn the_address_of_a_virtual_table_is_proven_by_where_a_constructor_stores_it() {
    let builds = RuntimeBuilds::of("bindiff-data-neighbours-tables", "neighbours_");
    let any = [
        "set",
        // The constructors of a class without virtual functions, and of one
        // that keeps the number behind its own pointer.
        "_ZN5PlainC1Ev",
        "_ZN6KeeperC1Ev",
        // The first bytes of an object it does not know the class of.
        "copy_table",
    ];
    let proven = [
        "_ZN4LeftD1Ev",
        "_ZN5RightD0Ev",
        // Two tables, the second counted from the first.
        "_ZN4BothC1Ev",
        "_ZN4BothD1Ev",
        "_ZThn16_N4BothD1Ev",
        "_ZThn16_N4BothD0Ev",
    ];
    let rows = |old, new, view: &[&str]| neighbour_rows(&builds, old, new, view);
    let identical = rows("8.so", "8_edit.so", &["identical"]);
    let same = rows("8.so", "8_edit.so", &["same_code"]);
    for name in any {
        assert_eq!(same[name]["unproven"], json!(["data"]), "{name}");
    }
    for name in proven {
        assert!(identical.contains_key(name), "{name}: {:?}", same.get(name));
    }
    // The same where the names of the runtime are bound in another way.
    let changed = rows("8_import.so", "8_own_edit.so", &["changed"]);
    let same = rows("8_import.so", "8_own_edit.so", &["same_code"]);
    let left = ["changed", "--except-runtime-binding"];
    let left = rows("8_import.so", "8_own_edit.so", &left);
    for name in any {
        let row = left.get(name).or(same.get(name)).expect(name);
        assert_eq!(row["unproven"], json!(["data"]), "{row}");
    }
    for name in proven {
        let kinds = &changed[name]["changes"];
        assert_eq!(*kinds, json!(["runtime_binding"]), "{name}");
        assert!(!left.contains_key(name), "{name}");
    }
}

/// Where an object has the pointer to its virtual table, a program may write
/// what it likes while there is no object: in the `operator delete` a deleting
/// destructor ends with, and before a constructor of a base runs. The number
/// is the address of a table of another class (9), of the class (10, and with
/// the destructor's code in it, 11) or of the base (12), or
/// of the class before another of its constructors makes the object (13), or where the class has a
/// virtual base (14).
#[test]
fn what_a_program_writes_where_an_object_was_or_will_be_is_no_virtual_table() {
    let builds = RuntimeBuilds::of("bindiff-data-neighbours-storage", "neighbours_");
    for (case, function) in [
        (9, "_ZN6MarkedD0Ev"),
        (10, "_ZN6MarkedD0Ev"),
        (11, "_ZN6MarkedD0Ev"),
        (12, "_ZN6MarkedC1Ev"),
        (13, "_ZN6MarkedC1Ev"),
        (14, "_ZN6MarkedC2Ev"),
    ] {
        let (old, new) = (format!("{case}.so"), format!("{case}_edit.so"));
        let rows = |view| neighbour_rows(&builds, &old, &new, &[view]);
        let same = rows("same_code");
        let row = same
            .get(function)
            .unwrap_or_else(|| panic!("{case}: {same:?}"));
        assert_eq!(row["unproven"], json!(["data"]), "{case}: {row}");
        // The destructor writes nothing but the table.
        if case < 12 {
            assert!(rows("identical").contains_key("_ZN6MarkedD1Ev"), "{case}");
        }
    }
}

/// An address strictly inside an object, or a text whose start nothing shows,
/// says not what the code reads through it: what differs may lie before it, or
/// in the object the source counts from. No such pair is identical, and no
/// filter takes it for a binding alone.
#[test]
fn an_address_that_may_be_of_another_object_proves_nothing() {
    let builds = RuntimeBuilds::of("bindiff-data-neighbours", "neighbours_");
    for (old, new) in [
        ("1.so", "1_edit.so"),
        ("2.so", "2_edit.so"),
        ("3.so", "3_edit.so"),
        ("4.so", "4_edit.so"),
        ("5.so", "5_edit.so"),
        ("6.so", "6_edit.so"),
        ("7.so", "7_edit.so"),
        ("8.so", "8_edit.so"),
        ("5_import.so", "5_own_edit.so"),
        ("6_import.so", "6_own_edit.so"),
        ("8_import.so", "8_own_edit.so"),
        ("1.dll", "1_edit.dll"),
        ("2.dll", "2_edit.dll"),
        ("3.dll", "3_edit.dll"),
    ] {
        let row = |view: &[&str]| neighbour_rows(&builds, old, new, view).remove("set");
        assert_eq!(row(&["identical"]), None, "{old} {new}");
        if old.contains("import") {
            let listed = row(&["changed", "--except-runtime-binding"]);
            let listed = listed.unwrap_or_else(|| panic!("{old} {new}"));
            assert_eq!(listed["unproven"], json!(["data"]), "{listed}");
        } else {
            let listed = row(&["same_code"]).unwrap_or_else(|| panic!("{old} {new}"));
            assert!(listed["unproven"].is_array(), "{listed}");
        }
    }
}

/// The same of cl's, where no symbol sizes a table or text.
#[test]
fn a_pointer_into_data_of_no_known_extent_is_not_proven() {
    let builds = RuntimeBuilds::new("bindiff-data-pointers-pe");
    for (edit, changed) in [
        ("moved", None),
        ("body", None),
        ("grown_class", Some("make_square")),
        ("entry", None),
        ("grown_table", None),
        ("text", Some("set_text")),
        ("behind", None),
    ] {
        let rows = pointer_rows(&builds, edit, ".dll");
        for (function, class) in [
            ("make_square", "identical"),
            ("set_step", "same_code"),
            ("set_text", "same_code"),
            ("set_pair", "same_code"),
        ] {
            let row = &rows[function];
            let class = if changed == Some(function) {
                "changed"
            } else {
                class
            };
            assert_eq!(row["class"], class, "{edit} {function}: {row}");
            if class == "same_code" {
                // A small number may read as text: that is not said of it.
                let what = if function == "set_step" {
                    "data"
                } else {
                    "text_end"
                };
                assert_eq!(row["unproven"], serde_json::json!([what]), "{edit} {row}");
            }
        }
    }
}

/// Data a program writes: the same object with the same first contents, which
/// the row says apart from data nobody writes. What writes it otherwise has a
/// row of its own.
#[test]
fn a_reader_of_written_data_is_the_same_and_its_changed_writer_is_listed() {
    const STATE: &str = "same_object_same_initial_content";
    let builds = RuntimeBuilds::new("bindiff-data-written");
    for (suffix, writers) in [
        (
            ".so",
            [
                ("constructor", "_GLOBAL__sub_I_pointers.cc"),
                ("thread", "_ZTH5depth"),
                ("handler", "guarded"),
            ],
        ),
        (
            ".dll",
            [
                ("constructor", "other"),
                ("thread", "other"),
                ("handler", "other"),
            ],
        ),
    ] {
        for (edit, writer) in writers {
            let rows = pointer_rows(&builds, edit, suffix);
            assert_eq!(rows[writer]["class"], "changed", "{edit}{suffix}: {rows:?}");
            for reader in [
                "read_options",
                "give_options",
                "read_failures",
                "read_start",
            ] {
                let row = &rows[reader];
                assert_eq!(row["class"], "identical", "{edit}{suffix} {row}");
                assert_eq!(row["writable_data"], STATE, "{edit}{suffix} {row}");
            }
        }
        // Other first contents are a change of all that names them.
        let rows = pointer_rows(&builds, "initial", suffix);
        for function in ["read_start", "write_start"] {
            assert_eq!(rows[function]["class"], "changed", "{rows:?}");
        }
        assert_eq!(rows["read_options"]["class"], "identical", "{rows:?}");
    }
}

/// The class of each function that `table_rest.c` or one like it exports,
/// between the first build and that of `edit`.
fn table_rest(store: &Path, stem: &str, edit: u32, suffix: &str) -> HashMap<String, String> {
    let old = fixture(&format!("{stem}_0{suffix}"));
    let new = fixture(&format!("{stem}_{edit}{suffix}"));
    let mut classes = HashMap::new();
    for view in ["changed", "same_code", "identical"] {
        let args = ["diff", &old, &new, "--view", view, "--limit", "256"];
        for row in zword(store, &args)["rows"].as_array().unwrap() {
            if let Some(name) = row["old"]["name"].as_str() {
                classes.insert(name.to_owned(), view.to_owned());
            }
        }
    }
    classes
}

#[test]
fn a_caller_moved_to_another_function_of_the_same_code_is_not_identical() {
    // first(), second() and third() each call another function than before,
    // and no function was edited. The functions they call have one code and
    // differ in their data.
    let scratch = Scratch::new("bindiff-data-twin-chain");
    let store = scratch.0.join("store");
    for suffix in [".so", ".dll"] {
        let classes = table_rest(&store, "call_chain", 1, suffix);
        for name in ["first", "second", "third"] {
            assert_ne!(classes[name], "identical", "{suffix} {name}: {classes:?}");
        }
        for name in ["middle_1", "middle_2", "middle_3"] {
            assert_eq!(classes[name], "identical", "{suffix} {name}: {classes:?}");
        }
    }
}

#[test]
fn a_call_to_an_edited_twin_is_proven_where_what_it_holds_says_which_it_is() {
    // The code of both functions of each group was edited alike. In the
    // first list their callers call the other one now.
    let scratch = Scratch::new("bindiff-data-twin-calls");
    let store = scratch.0.join("store");
    for suffix in [".so", ".dll"] {
        let classes = table_rest(&store, "twin_calls", 1, suffix);
        for group in ["swap", "tail", "table", "ring", "moved"] {
            for caller in ["first", "second"] {
                let name = format!("{group}_{caller}");
                assert_ne!(classes[&name], "identical", "{suffix} {name}: {classes:?}");
            }
        }
        // A changed twin says of itself that nothing proves its pair.
        let (old, new) = (
            fixture(&format!("twin_calls_0{suffix}")),
            fixture(&format!("twin_calls_1{suffix}")),
        );
        let changed = zword(
            &store,
            &["diff", &old, &new, "--view", "changed", "--limit", "256"],
        );
        let rows = changed["rows"].as_array().unwrap();
        assert!(
            rows.iter().any(|row| row["pair_unproven"] == "twins"),
            "{suffix}: {changed}"
        );
        // These call what they called, which its own text tells apart.
        for name in ["word_first", "word_second"] {
            assert_eq!(classes[name], "identical", "{suffix} {name}: {classes:?}");
        }
    }
}

#[test]
fn where_a_variable_lies_does_not_say_which_twin_writes_it() {
    // first() adds to the hits in the old build and to the misses in the new
    // one, second() the other way round. A variable went, so that one counter
    // lies where the other lay.
    let scratch = Scratch::new("bindiff-data-twin-counters");
    let store = scratch.0.join("store");
    for suffix in [".so", ".dll"] {
        let classes = table_rest(&store, "twin_counters", 1, suffix);
        for name in ["first", "second"] {
            assert_ne!(classes[name], "identical", "{suffix} {name}: {classes:?}");
        }
        assert_eq!(classes["set_state"], "identical", "{suffix}: {classes:?}");
        let (old, new) = (
            fixture(&format!("twin_counters_0{suffix}")),
            fixture(&format!("twin_counters_1{suffix}")),
        );
        let changed = zword(&store, &["diff", &old, &new, "--view", "changed"]);
        // Both writers, and nothing says which is which.
        let rows = changed["rows"].as_array().unwrap();
        let writers = rows.iter().filter(|row| row["old"]["name"].is_null());
        assert_eq!(writers.clone().count(), 2, "{suffix}: {changed}");
        for row in writers {
            assert_eq!(row["pair_unproven"], "twins", "{suffix}: {changed}");
        }
    }
}

#[test]
fn a_member_s_offset_says_which_it_is_only_in_an_object_of_one_size() {
    let scratch = Scratch::new("bindiff-data-twin-members");
    let store = scratch.0.join("store");
    // The object lost a member: what the hits' offset was is the misses' now,
    // and each caller calls the writer of the other counter.
    let classes = table_rest(&store, "twin_members", 1, "");
    for name in ["first", "second"] {
        assert_ne!(classes[name], "identical", "{name}: {classes:?}");
    }
    let old = fixture("twin_members_0");
    let new = fixture("twin_members_1");
    let changed = zword(&store, &["diff", &old, &new, "--view", "changed"]);
    let rows = changed["rows"].as_array().unwrap();
    let writers = rows.iter().filter(|row| row["old"]["name"].is_null());
    assert_eq!(writers.clone().count(), 2, "{changed}");
    for row in writers {
        assert_eq!(row["pair_unproven"], "twins", "{changed}");
    }
    // The same members, and both callers call what they called.
    let classes = table_rest(&store, "twin_members", 2, "");
    for name in ["first", "second"] {
        assert_eq!(classes[name], "identical", "{name}: {classes:?}");
    }
}

#[test]
fn a_writable_table_that_changed_behind_what_others_read_of_it_is_not_identical() {
    // No symbol says how long the table is, and fifth() reads one element
    // of it on its own. The edit lies behind that element, where all the
    // table's readers and writers reach.
    let scratch = Scratch::new("bindiff-data-table-rest");
    let store = scratch.0.join("store");
    for suffix in [".so", ".dll"] {
        let classes = table_rest(&store, "table_rest", 1, suffix);
        for name in ["step_at", "set_step"] {
            assert_ne!(classes[name], "identical", "{suffix}: {classes:?}");
        }
        // It reads an element that is the same.
        assert_ne!(classes["fifth"], "changed", "{suffix}: {classes:?}");
        // The value before the table is read whole, also through its address.
        assert_eq!(classes["read_level"], "identical", "{suffix}: {classes:?}");
        // The value a list's last node starts with, two pointers away.
        let classes = table_rest(&store, "table_rest", 2, suffix);
        for name in ["weight_behind", "set_head", "weigh_last"] {
            assert_ne!(classes[name], "identical", "{suffix}: {classes:?}");
        }
        assert_eq!(classes["fifth"], "identical", "{suffix}: {classes:?}");
    }
}

#[test]
fn a_thread_s_pointer_is_compared_by_the_text_it_starts_with() {
    let scratch = Scratch::new("bindiff-data-thread-pointer");
    let store = scratch.0.join("store");
    let classes = table_rest(&store, "table_rest", 3, ".so");
    for name in ["current_word", "set_word"] {
        assert_eq!(classes[name], "changed", "{classes:?}");
    }
    assert_eq!(classes["read_level"], "identical", "{classes:?}");
}

#[test]
fn tables_alike_only_at_their_start_place_no_variable_beside_them() {
    // bump() counts in another variable, one total does not point to. The
    // tables around the two hold other data behind their first elements.
    let scratch = Scratch::new("bindiff-data-table-anchors");
    let store = scratch.0.join("store");
    let classes = table_rest(&store, "table_banks", 1, ".so");
    for name in ["look", "look_seven", "peek", "peek_five", "bump"] {
        assert_ne!(classes[name], "identical", "{name}: {classes:?}");
    }
}

#[test]
fn a_call_through_a_variable_reads_nothing_behind_it() {
    // The edit changes one number of the table behind the two variables.
    let scratch = Scratch::new("bindiff-data-slot-hooks");
    let store = scratch.0.join("store");
    let classes = table_rest(&store, "slot_hooks", 1, ".so");
    for name in [
        "call_first",
        "tail_first",
        "call_second",
        "tail_second",
        "set_first",
        "set_second",
    ] {
        assert_eq!(classes[name], "identical", "{name}: {classes:?}");
    }
    assert_ne!(classes["reader"], "identical", "{classes:?}");
}
