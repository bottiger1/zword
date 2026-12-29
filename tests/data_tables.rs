//! Static tables a function names, decoded and compared row by row
//! (`tests/fixtures/data_tables`: `tables.cpp` built by g++ and by MSVC, one
//! build per edit). What is expected of each table is what `tables.cpp`
//! writes in it: the rows, the one row an edit changes, and that no other
//! row is reported changed. The two builds of `init.cpp` fill a table in a
//! static initialiser, `known.cpp` has tables whose rows start-up code
//! changes in ways a reader may miss, and four of sixteen numbers are no
//! table of four rows: none of them may be printed as rows.

mod common;

use std::{path::Path, process::Command};

use common::Scratch;
use serde_json::Value;

/// What every answer says of data the program can write.
const IN_FILE: &str = "values in the file; the program may change them";

fn fixture(name: &str) -> String {
    format!(
        "{}/tests/fixtures/data_tables/{name}",
        env!("CARGO_MANIFEST_DIR")
    )
}

fn run(store: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .args(args)
        .arg("--store")
        .arg(store)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn json(store: &Path, args: &[&str]) -> Value {
    serde_json::from_str(&run(store, args)).unwrap()
}

/// A function's decompiled answer once the function index is built, without
/// which no table is read.
fn decompiled(store: &Path, file: &str, function: &str) -> Value {
    let budget = ["--budget-ms", "60000"];
    let path = fixture(file);
    run(
        store,
        &[&["callers", &path, function], &budget[..]].concat(),
    );
    let answer = json(
        store,
        &[&["decompile", &path, function], &budget[..]].concat(),
    );
    assert!(answer.get("tables_not_read").is_none(), "{answer}");
    answer
}

/// The rows a decompiled function's answer prints of the one table it names.
fn shown(store: &Path, file: &str, function: &str) -> Value {
    let answer = decompiled(store, file, function);
    let tables = answer["tables"]
        .as_array()
        .unwrap_or_else(|| panic!("{file} {function}: {answer}"));
    assert_eq!(tables.len(), 1, "{file} {function}: {tables:?}");
    tables[0].clone()
}

fn rows(table: &Value) -> Vec<String> {
    table["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("{table}"))
        .iter()
        .map(|row| row.as_str().unwrap().to_owned())
        .collect()
}

/// The pair's row and its compared tables.
fn compared(store: &Path, old: &str, new: &str, function: &str) -> (Value, Vec<Value>) {
    let answer = json(
        store,
        &[
            "diff",
            &fixture(old),
            &fixture(new),
            "--view",
            "pair",
            "--function",
            function,
            "--budget-ms",
            "60000",
        ],
    );
    let tables = answer["tables"]["compared"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| panic!("{old} {new} {function}: {answer}"));
    (answer["pair"].clone(), tables)
}

fn list(table: &Value, key: &str) -> Vec<String> {
    table[key]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| row.as_str().unwrap().to_owned())
        .collect()
}

fn has_change(pair: &Value, kind: &str) -> bool {
    pair["changes"]
        .as_array()
        .is_some_and(|changes| changes.iter().any(|change| change == kind))
}

/// The rows of `rows` in `door_describe`. The first one is empty and the map
/// starts behind it. MSVC's image names nothing, so there the table starts
/// where the code points.
const DOOR: [&str; 7] = [
    r#"+0x0 "its_health", +0x8 5, +0x10 1, +0x12 2, +0x14 0.5f"#,
    r#"+0x0 "its_color", +0x8 9, +0xc 4, +0x10 1, +0x12 6"#,
    r#"+0x0 "its_label", +0x8 2, +0xc 8, +0x10 16, +0x12 2"#,
    r#"+0x0 "its_speed", +0x8 1, +0xc 24, +0x10 1, +0x12 6, +0x14 1.25f, +0x20 &speeds"#,
    r#"+0x0 "its_owner", +0x8 13, +0xc 32, +0x10 1, +0x12 2"#,
    r#"+0x0 "Open", +0x10 1, +0x12 8, +0x18 on_open"#,
    r#"+0x0 "Close", +0x10 1, +0x12 8, +0x18 on_close"#,
];

#[test]
fn a_table_is_shown_with_the_rows_its_source_gives() {
    let scratch = Scratch::new("data-tables-shown");
    let store = scratch.0.join("store");
    let door = shown(&store, "tables_base.so", "door_describe");
    let mut expected = vec!["[0] (empty)".to_owned()];
    expected.extend(
        DOOR.iter()
            .enumerate()
            .map(|(at, row)| format!("[{}] {row}", at + 1)),
    );
    assert_eq!(rows(&door), expected);
    assert_eq!(door["record_size"], 0x28);
    // Nothing in the image walks these rows, and the program can write them.
    assert_eq!(door["layout"], "likely");
    let values = door["values"].as_str().unwrap();
    assert_eq!(values, IN_FILE);

    let door = shown(&store, "tables_base.dll", "door_describe");
    let found = rows(&door);
    assert_eq!(found.len(), 7, "{found:?}");
    for (at, (row, expected)) in found.iter().zip(DOOR).enumerate() {
        // Functions and data have no names here.
        let part = expected
            .split(", +0x18 on")
            .next()
            .unwrap()
            .split(", +0x20 &")
            .next()
            .unwrap();
        assert!(row.starts_with(&format!("[{at}] {part}")), "{row}");
        assert_eq!(row.contains("+0x18 fn_"), at >= 5, "{row}");
        assert_eq!(row.contains("+0x20 &"), at == 3, "{row}");
    }

    let angles = [
        r#"[0] +0x0 "left", +0x8 270"#,
        r#"[1] +0x0 "right", +0x8 90"#,
        r#"[2] +0x0 "back", +0x8 180"#,
        r#"[3] +0x0 "front", +0x8 360"#,
        r#"[4] +0x0 "up", +0x8 1"#,
    ];
    // The callee walks the rows, and the table is const.
    let table = shown(&store, "tables_base.so", "sum_angles");
    assert_eq!(rows(&table), angles);
    assert_eq!(table["layout"], "certain", "{table}");
    let values = table["values"].as_str().unwrap();
    assert!(values.starts_with("constant"), "{values}");
    // MSVC's loop takes two rows at a time, which proves no record size, and
    // no symbol says where the table ends.
    let table = shown(&store, "tables_base.dll", "sum_angles");
    assert_eq!(table["layout"], "uncertain", "{table}");
    assert!(table.get("rows").is_none(), "{table}");

    let text = run(
        &store,
        &[
            "decompile",
            &fixture("tables_base.so"),
            "sum_angles",
            "--text",
            "--budget-ms",
            "60000",
        ],
    );
    assert!(
        text.contains(r#"//   [1] +0x0 "right", +0x8 90"#) && text.contains("5 records of 0x10"),
        "{text}"
    );
}

/// The tables of an answer that print rows.
fn with_rows(answer: &Value) -> Vec<Value> {
    answer["tables"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|table| table.get("rows").is_some())
        .cloned()
        .collect()
}

#[test]
fn a_table_filled_as_the_program_starts_prints_no_values() {
    let scratch = Scratch::new("data-tables-initialised");
    let store = scratch.0.join("store");
    for function in ["use_settings", "use_unknown"] {
        let table = shown(&store, "tables_base.so", function);
        assert_eq!(table["layout"], "uncertain", "{table}");
        assert!(table.get("rows").is_none(), "{table}");
        let reason = table["reason"].as_str().unwrap();
        assert!(reason.contains("filled at run time"), "{reason}");
    }
    // MSVC writes what is constant into the file; what comes from another
    // function is stored over the zero there.
    for table in with_rows(&decompiled(&store, "tables_base.dll", "use_unknown")) {
        assert!(rows(&table)[1].ends_with("+0xc 0?"), "{table}");
        assert_eq!(table["values"], IN_FILE, "{table}");
    }
}

/// Start-up code changes these through a loop, a pointer in another object,
/// a function of the image and a function of another image. The answer gives
/// the numbers of the source as what is in the file, claims nothing of the
/// running program, and names the code it found.
#[test]
fn a_table_start_up_code_writes_has_values_of_the_file_only() {
    let scratch = Scratch::new("data-tables-start-up");
    let store = scratch.0.join("store");
    let mut found = 0;
    for kind in ["so", "dll"] {
        let (file, other) = (format!("known_0.{kind}"), format!("known_1.{kind}"));
        for (function, row) in [
            ("use_looped", r#"[0] +0x0 "loop one", +0x8 41, +0xc 1"#),
            ("use_held", r#"[1] +0x0 "held two", +0x8 52, +0xc 2"#),
            ("use_called", r#"[2] +0x0 "call three", +0x8 63, +0xc 3"#),
            ("use_sorted", r#"[0] +0x0 "sort one", +0x8 73, +0xc 1"#),
        ] {
            let answer = decompiled(&store, &file, function);
            assert!(
                !answer.to_string().contains("starts with"),
                "{file} {function}: {answer}"
            );
            let tables = with_rows(&answer);
            assert!(kind == "dll" || tables.len() == 1, "{function}: {answer}");
            for table in &tables {
                assert!(rows(table).iter().any(|shown| shown == row), "{table}");
                assert_eq!(table["values"], IN_FILE, "{file} {function}: {table}");
                assert_eq!(table["layout"], "likely", "{file} {function}: {table}");
                found += list(table, "written_by").len() + list(table, "may_be_written_by").len();
            }
            // The two files hold the same rows. That is no equality.
            let pair = json(
                &store,
                &[
                    "diff",
                    &fixture(&file),
                    &fixture(&other),
                    "--view",
                    "pair",
                    "--function",
                    function,
                    "--budget-ms",
                    "60000",
                ],
            );
            for table in pair["tables"]["compared"].as_array().into_iter().flatten() {
                let status = table["status"].as_str().unwrap();
                assert!(
                    ["same_in_file", "unproven"].contains(&status),
                    "{file} {function}: {table}"
                );
                assert!(table.get("rows_equal").is_none(), "{table}");
            }
            assert!(
                pair["tables"].get("equal_without_rows").is_none(),
                "{file} {function}: {pair}"
            );
        }
    }
    assert!(found >= 4, "no code that writes was named");
    let looped = shown(&store, "known_0.so", "use_looped");
    let by = list(&looped, "written_by");
    assert!(by.len() == 1 && by[0].ends_with(" at start-up"), "{by:?}");
}

/// Of three tables one is only read (`given.cpp`): the function that hands its
/// address on stores elsewhere, which is not said to write the table.
#[test]
fn a_function_that_only_hands_on_a_table_does_not_write_it() {
    let scratch = Scratch::new("data-tables-given");
    let store = scratch.0.join("store");
    let given = shown(&store, "given.so", "use_given");
    assert_eq!(rows(&given).len(), 3, "{given}");
    assert_eq!(list(&given, "written_by"), [""; 0], "{given}");
    for (function, writer) in [("use_stepped", "use_stepped"), ("use_filled", "fill")] {
        let table = shown(&store, "given.so", function);
        let by = list(&table, "written_by");
        assert!(by.len() == 1 && by[0].starts_with(writer), "{table}");
    }
}

/// Code the search does not see stores these at start-up: through a pointer
/// of each thread's own. The answer must not say otherwise.
#[test]
fn a_store_that_is_not_found_is_not_denied() {
    let scratch = Scratch::new("data-tables-hidden");
    let store = scratch.0.join("store");
    let table = shown(&store, "hidden_0.so", "use_hidden");
    assert_eq!(rows(&table)[2], r#"[2] +0x0 "hide three", +0x8 3, +0xc 1"#);
    assert_eq!(table["values"], IN_FILE, "{table}");
    assert_ne!(table["layout"], "certain", "{table}");
    let (_, tables) = compared(&store, "hidden_0.so", "hidden_1.so", "use_hidden");
    assert_eq!(tables[0]["status"], "same_in_file", "{}", tables[0]);
    assert_eq!(tables[0]["rows_same_in_file"], 5, "{}", tables[0]);
    assert!(tables[0].get("rows_equal").is_none(), "{}", tables[0]);
    // The loader makes these read-only before any code of the image runs.
    let table = shown(&store, "hidden_0.so", "use_fixed");
    let values = table["values"].as_str().unwrap();
    assert!(values.starts_with("constant"), "{values}");
    let (_, tables) = compared(&store, "hidden_0.so", "hidden_1.so", "use_fixed");
    assert_eq!(tables[0]["status"], "equal", "{}", tables[0]);
    // Rows of 16 bytes also read as rows of 32: the finer ones are shown.
    let table = shown(&store, "hidden_0.so", "use_grouped");
    assert_eq!(table["record_size"], 0x10, "{table}");
    assert_eq!(table["row_count"], 8, "{table}");
    assert_eq!(table["layout"], "likely", "{table}");
    // Relocated by a function of the image, which runs before that.
    for file in ["hidden_resolver.so", "hidden_exported.so"] {
        let table = shown(&store, file, "use_fixed");
        assert_eq!(table["values"], IN_FILE, "{file}: {table}");
    }
}

/// Start-up code only reads the one, and the program may write the other
/// later: both are shown as what is in the file.
#[test]
fn a_writable_table_is_said_to_hold_values_of_the_file() {
    let scratch = Scratch::new("data-tables-initial");
    let store = scratch.0.join("store");
    let counted = shown(&store, "known_0.so", "use_counted");
    assert_eq!(
        rows(&counted),
        [
            r#"[0] +0x0 "count one", +0x8 81, +0xc 1"#,
            r#"[1] +0x0 "count two", +0x8 82, +0xc 2"#,
            r#"[2] +0x0 "count three", +0x8 83, +0xc 3"#,
        ]
    );
    let values = counted["values"].as_str().unwrap();
    assert_eq!(values, IN_FILE);
    assert!(counted.get("written_by").is_none(), "{counted}");
    let later = shown(&store, "known_0.so", "use_later");
    let by = list(&later, "written_by");
    assert_eq!(by.len(), 1, "{later}");
    assert!(by[0].starts_with("set_later"), "{by:?}");

    let (_, tables) = compared(&store, "known_0.so", "known_1.so", "use_counted");
    assert_eq!(
        list(&tables[0], "changed"),
        [r#"row "count one": +0x8 81 -> 82"#]
    );
    assert_eq!(tables[0]["status"], "changed_in_file", "{}", tables[0]);
    // Equal in both files, which says nothing of what is stored later.
    let (_, tables) = compared(&store, "known_0.so", "known_1.so", "use_later");
    assert_eq!(tables[0]["status"], "same_in_file", "{}", tables[0]);
}

/// The 6 passed with twelve rows of 16 bytes is an identifier: neither 6
/// rows nor records of 32 bytes. Where the C library is told 6 and 32, they
/// are.
#[test]
fn a_number_is_a_count_only_where_its_role_is_known() {
    let scratch = Scratch::new("data-tables-count");
    let store = scratch.0.join("store");
    for file in ["known_0.so", "known_0.dll"] {
        let answer = decompiled(&store, file, "use_levels");
        for table in with_rows(&answer) {
            assert_eq!(table["record_size"], 0x10, "{file}: {table}");
            assert_eq!(table["row_count"], 12, "{file}: {table}");
        }
    }
    // g++ puts its own copy of the search in place of the call.
    let aliases = shown(&store, "known_0.dll", "use_aliases");
    assert_eq!(aliases["layout"], "certain", "{aliases}");
    assert_eq!(aliases["record_size"], 0x20, "{aliases}");
    assert_eq!(
        rows(&aliases)[5],
        r#"[5] +0x0 "alias f", +0x8 11, +0x10 "to f", +0x18 12"#
    );
    for table in with_rows(&decompiled(&store, "known_0.so", "use_aliases")) {
        // Each row reads as two rows of half the size as well.
        assert_eq!(table["layout"], "likely", "{table}");
        let size = table["record_size"].as_u64().unwrap();
        assert!([0x10, 0x20].contains(&size), "{table}");
    }
}

/// `far_away + 5` and `far_away + 6` are two values.
#[test]
fn what_is_added_to_an_import_is_part_of_the_value() {
    let scratch = Scratch::new("data-tables-addend");
    let store = scratch.0.join("store");
    let places = shown(&store, "known_0.so", "use_places");
    assert_eq!(
        rows(&places),
        [
            r#"[0] +0x0 "place a", +0x8 far_away+0x5, +0x10 1"#,
            r#"[1] +0x0 "place b", +0x8 far_away, +0x10 2"#,
            r#"[2] +0x0 "place c", +0x8 far_away+0x9, +0x10 3"#,
        ]
    );
    for (old, new, change) in [
        ("known_0.so", "known_1.so", "far_away+0x5 -> far_away+0x6"),
        ("known_1.so", "known_0.so", "far_away+0x6 -> far_away+0x5"),
    ] {
        let (_, tables) = compared(&store, old, new, "use_places");
        assert_eq!(
            list(&tables[0], "changed"),
            [format!(r#"row "place a": +0x8 {change}"#)]
        );
    }
}

/// The first decompilation of a cold store shows the table too. One whose
/// budget ends before the indexes are there reads none, and says so instead
/// of leaving the table out.
#[test]
fn a_decompilation_without_an_index_says_that_no_table_was_read() {
    let scratch = Scratch::new("data-tables-cold");
    let store = scratch.0.join("store");
    let warm = decompiled(&store, "tables_base.so", "door_describe");
    assert_eq!(warm["tables"].as_array().map(Vec::len), Some(1), "{warm}");
    let address = warm["address"].as_str().unwrap();
    let store = scratch.0.join("cold");
    let args = ["decompile", &fixture("tables_base.so"), address];
    let first = json(&store, &args);
    assert_eq!(first["tables"], warm["tables"], "{first}");
    let bounded = |name: &str, more: &[&str]| {
        let args = [&args[..], &["--budget-ms", "0"], more].concat();
        run(&scratch.0.join(name), &args)
    };
    let cold: Value = serde_json::from_str(&bounded("bounded", &[])).unwrap();
    assert!(cold["tables_not_read"].is_string(), "{cold}");
    assert!(cold.get("tables").is_none(), "{cold}");
    let text = bounded("bounded-text", &["--text"]);
    assert!(text.contains("static tables not read"), "{text}");
    let warm = decompiled(&store, "tables_base.so", address);
    assert_eq!(warm["tables"].as_array().map(Vec::len), Some(1), "{warm}");
}

#[test]
fn a_count_that_does_not_give_the_rows_prints_none() {
    let scratch = Scratch::new("data-tables-uncertain");
    let store = scratch.0.join("store");
    for (file, function) in [
        ("tables_base.so", "first_ints"),
        ("tables_base.dll", "first_ints"),
    ] {
        let answer = decompiled(&store, file, function);
        for table in answer["tables"].as_array().into_iter().flatten() {
            assert_eq!(table["layout"], "uncertain", "{file} {function}: {table}");
            assert!(table["reason"].is_string(), "{table}");
            assert!(table.get("rows").is_none(), "{table}");
        }
    }
    // Eight texts, of which the callee walks four, one at a time.
    let pairs = shown(&store, "tables_base.so", "first_pairs");
    assert_eq!(pairs["record_size"], 8, "{pairs}");
    assert_eq!(rows(&pairs).len(), 8, "{pairs}");
}

/// Both directions of each edit: the rows it changes, and nothing else.
#[test]
fn a_pair_lists_the_rows_that_changed_by_their_key() {
    let scratch = Scratch::new("data-tables-changed");
    let store = scratch.0.join("store");
    for kind in ["so", "dll"] {
        for (edit, function, there, back) in [
            (
                "value",
                "door_describe",
                r#"row "its_label": +0x8 2 -> 8, +0x10 16 -> 260"#,
                r#"row "its_label": +0x8 8 -> 2, +0x10 260 -> 16"#,
            ),
            (
                "sum",
                "sum_angles",
                r#"row "right": +0x8 90 -> 91"#,
                r#"row "right": +0x8 91 -> 90"#,
            ),
        ] {
            let (base, edited) = (
                format!("tables_base.{kind}"),
                format!("tables_{edit}.{kind}"),
            );
            for (old, new, expected) in [(&base, &edited, there), (&edited, &base, back)] {
                let (pair, tables) = compared(&store, old, new, function);
                if kind == "dll" && edit == "sum" {
                    // Its rows are not known there: see above.
                    assert_eq!(tables[0]["status"], "unproven", "{}", tables[0]);
                    continue;
                }
                assert_eq!(tables.len(), 1, "{old} {new}: {tables:?}");
                let status = if edit == "sum" {
                    "changed"
                } else {
                    "changed_in_file"
                };
                assert_eq!(tables[0]["status"], status, "{old} {new}: {}", tables[0]);
                assert_eq!(list(&tables[0], "changed"), [expected], "{old} {new}");
                for key in ["added", "removed", "moved"] {
                    assert!(tables[0].get(key).is_none(), "{old} {new}: {}", tables[0]);
                }
                assert!(has_change(&pair, "data"), "{old} {new}: {pair}");
            }
        }
    }
}

#[test]
fn a_table_that_grew_or_moved_a_row_is_matched_by_key() {
    let scratch = Scratch::new("data-tables-grown");
    let store = scratch.0.join("store");
    // The new member moves the two after it by its 260 bytes.
    for (kind, at) in [("so", 4), ("dll", 3)] {
        let (base, grown) = (format!("tables_base.{kind}"), format!("tables_grow.{kind}"));
        let row = format!(r#"[{at}] +0x0 "its_material", +0x8 8, +0xc 24, +0x10 260, +0x12 2"#);
        let (pair, tables) = compared(&store, &base, &grown, "door_describe");
        assert_eq!(list(&tables[0], "added"), std::slice::from_ref(&row));
        assert_eq!(
            list(&tables[0], "changed"),
            [
                r#"row "its_speed": +0xc 24 -> 284"#,
                r#"row "its_owner": +0xc 32 -> 288"#
            ]
        );
        assert!(list(&tables[0], "removed").is_empty());
        // The rows behind the new one have other indexes now.
        let shifted = |from: usize, to: usize| {
            format!("4 rows: [{from}]..[{}] -> [{to}]..[{}]", from + 3, to + 3)
        };
        assert_eq!(list(&tables[0], "moved"), [shifted(at, at + 1)]);
        assert!(has_change(&pair, "data"), "{pair}");
        let (_, tables) = compared(&store, &grown, &base, "door_describe");
        assert_eq!(list(&tables[0], "removed"), [row]);
        assert_eq!(
            list(&tables[0], "changed"),
            [
                r#"row "its_speed": +0xc 284 -> 24"#,
                r#"row "its_owner": +0xc 288 -> 32"#
            ]
        );
        assert!(list(&tables[0], "added").is_empty());
        assert_eq!(list(&tables[0], "moved"), [shifted(at + 1, at)]);

        let moved = format!("tables_move.{kind}");
        for (old, new) in [(&base, &moved), (&moved, &base)] {
            let (pair, tables) = compared(&store, old, new, "door_describe");
            assert_eq!(tables[0]["status"], "changed_in_file");
            let first = if kind == "so" { 1 } else { 0 };
            let (one, two) = (format!("[{first}]"), format!("[{}]", first + 1));
            let moved = list(&tables[0], "moved");
            assert_eq!(moved.len(), 2, "{}", tables[0]);
            assert!(
                moved[0].ends_with(&format!(": {one} -> {two}")),
                "{moved:?}"
            );
            assert!(
                moved[1].ends_with(&format!(": {two} -> {one}")),
                "{moved:?}"
            );
            for key in ["added", "removed", "changed"] {
                assert!(tables[0].get(key).is_none(), "{}", tables[0]);
            }
            assert!(has_change(&pair, "data"), "{pair}");
        }
    }
}

#[test]
fn what_a_rows_pointers_go_to_is_compared() {
    let scratch = Scratch::new("data-tables-pointers");
    let store = scratch.0.join("store");
    for (edit, there, back) in [
        (
            "handler",
            r#"row "Open": +0x18 on_open -> on_close"#,
            r#"row "Open": +0x18 on_close -> on_open"#,
        ),
        (
            "nested",
            r#"row "its_speed": +0x20 &speeds: its contents differ: +0x28 60 -> 75"#,
            r#"row "its_speed": +0x20 &speeds: its contents differ: +0x28 75 -> 60"#,
        ),
    ] {
        let edited = format!("tables_{edit}.so");
        for (old, new, expected) in [
            ("tables_base.so", edited.as_str(), there),
            (edited.as_str(), "tables_base.so", back),
        ] {
            let (pair, tables) = compared(&store, old, new, "door_describe");
            assert_eq!(list(&tables[0], "changed"), [expected], "{old} {new}");
            assert_eq!(tables[0]["rows_same_in_file"], 6);
            assert!(has_change(&pair, "data"), "{pair}");
        }
    }
    let (_, tables) = compared(
        &store,
        "tables_base.dll",
        "tables_handler.dll",
        "door_describe",
    );
    let changed = list(&tables[0], "changed");
    assert_eq!(changed.len(), 1, "{changed:?}");
    assert!(
        changed[0].starts_with(r#"row "Open": +0x18 fn_"#),
        "{changed:?}"
    );
    // Without a symbol nothing says how long the nested table is: its row is
    // never equal, and what differs is given.
    for new in ["tables_nested.dll", "tables_shift.dll"] {
        let (_, tables) = compared(&store, "tables_base.dll", new, "door_describe");
        let unproven = list(&tables[0], "unproven");
        assert_eq!(unproven.len(), 1, "{unproven:?}");
        assert!(unproven[0].starts_with(r#"row "its_speed": +0x20"#));
        assert_eq!(
            unproven[0].contains("60 -> 75"),
            new.contains("nested"),
            "{unproven:?}"
        );
        assert_eq!(tables[0]["status"], "unproven");
    }
}

/// Everything moved and nothing changed: each pointer differs in the file.
#[test]
fn pointers_that_moved_to_equal_targets_are_equal() {
    let scratch = Scratch::new("data-tables-shifted");
    let store = scratch.0.join("store");
    for (function, count, status, rows) in [
        ("door_describe", 7, "same_in_file", "rows_same_in_file"),
        ("sum_angles", 5, "equal", "rows_equal"),
    ] {
        for (old, new) in [
            ("tables_base.so", "tables_shift.so"),
            ("tables_shift.so", "tables_base.so"),
        ] {
            let (pair, tables) = compared(&store, old, new, function);
            assert_eq!(tables[0]["status"], status, "{function}: {}", tables[0]);
            assert_eq!(tables[0][rows], count, "{function}");
            // The matching itself may report `data` for `sum_angles`: one of
            // its texts has two letters, and reads as a number as well.
            if function == "door_describe" {
                assert!(!has_change(&pair, "data"), "{function}: {pair}");
            }
        }
    }
    // Filled as the program starts: never equal, whatever the files hold.
    for function in ["use_settings", "use_unknown"] {
        let (pair, tables) = compared(&store, "tables_base.so", "tables_shift.so", function);
        assert_eq!(tables[0]["status"], "unproven", "{}", tables[0]);
        assert_eq!(list(&tables[0], "unproven").len(), 1);
        assert!(!has_change(&pair, "data"), "{function}: {pair}");
    }
    let (pair, _) = compared(
        &store,
        "tables_base.dll",
        "tables_shift.dll",
        "door_describe",
    );
    assert!(!has_change(&pair, "data"), "{pair}");
}

/// A two-byte 65 reads as the text "A": what follows it still counts.
#[test]
fn a_short_text_is_told_from_a_small_number() {
    let scratch = Scratch::new("data-tables-short");
    let store = scratch.0.join("store");
    for suffix in ["", "_stripped"] {
        let plain = format!("short_plain{suffix}.so");
        for edit in ["number", "text"] {
            let edited = format!("short_{edit}{suffix}.so");
            for (old, new) in [(&plain, &edited), (&edited, &plain)] {
                let (pair, tables) = compared(&store, old, new, "use_named");
                assert!(has_change(&pair, "data"), "{old} {new}: {pair}");
                let table = &tables[0];
                assert_ne!(table["status"], "equal", "{old} {new}: {table}");
                if edit == "text" {
                    // Its key is what changed: one row went, one came.
                    assert!(list(table, "added")[0].contains("\"u"), "{table}");
                    assert!(list(table, "removed")[0].contains("\"u"), "{table}");
                } else {
                    // Rows one and three share the numbers.
                    let key = if suffix.is_empty() {
                        "changed"
                    } else {
                        "unproven"
                    };
                    assert_eq!(
                        list(table, key).len(),
                        if key == "changed" { 2 } else { 3 },
                        "{table}"
                    );
                }
            }
        }
    }
    // The matching may report `data` here, where only the addresses of texts
    // too short to be told from numbers moved; the rows say what is equal.
    let (_, tables) = compared(&store, "short_plain.so", "short_moved.so", "use_named");
    assert_eq!(tables[0]["status"], "equal", "{}", tables[0]);
}

#[test]
fn a_table_at_an_address_is_printed_with_the_names_of_a_saved_type() {
    let scratch = Scratch::new("data-tables-address");
    let store = scratch.0.join("store");
    let door = shown(&store, "tables_base.so", "door_describe");
    let address = door["address"].as_str().unwrap();
    let answer = json(
        &store,
        &["decompile", &fixture("tables_base.so"), "door_describe"],
    );
    let id = answer["binary_id"]
        .as_str()
        .or(answer["input"]["binary_id"].as_str())
        .unwrap()
        .to_owned();
    let plain = json(
        &store,
        &["read-native-bytes", &id, address, "--rows", "--raw"],
    );
    assert_eq!(plain["rows"].as_array().unwrap().len(), 8, "{plain}");
    // its_color: a pointer, then 9, 4, 1, 6.
    let raw = plain["raw"][2].as_str().unwrap();
    assert!(
        raw.ends_with("0900000004000000 0100060000000000 0000000000000000 0000000000000000"),
        "{raw}"
    );

    run(
        &store,
        &[
            "types-define",
            &id,
            "--c",
            "struct field_row { const char *name; int type; int offset; unsigned short count; \
             short flags; float scale; void *handler; void *choices; };",
        ],
    );
    let typed = json(
        &store,
        &[
            "read-native-bytes",
            &id,
            address,
            "--rows",
            "--record",
            "field_row",
        ],
    );
    assert_eq!(
        typed["rows"][4],
        r#"[4] name="its_speed", type=1, offset=24, count=1, flags=6, scale=1.25f, choices=&speeds"#,
        "{typed}"
    );
    // A size that does not divide the table is refused, not guessed at.
    let refused = json(
        &store,
        &[
            "read-native-bytes",
            &id,
            address,
            "--rows",
            "--record",
            "0x30",
        ],
    );
    assert_eq!(refused["layout"], "uncertain", "{refused}");
    assert!(refused.get("rows").is_none(), "{refused}");
}
