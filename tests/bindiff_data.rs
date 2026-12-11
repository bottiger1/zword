//! `zword diff` of two builds that differ only in which data one function
//! reads or writes (`tests/fixtures/bindiff_data`, built by its build.sh):
//! another global, the same globals in the other order, a store to another
//! global, another element of a global array or member of a global struct,
//! a read-only table with another value, a table of pointers in the other
//! order, a jump table whose entry lands on another case, a writable
//! global or table that starts with another value, two writable globals
//! whose uses trade places, and large read-only tables changed far from
//! their start. The changed functions must never be reported identical,
//! with names or without, and no other function may be reported changed.

mod common;

use std::{collections::HashMap, path::Path, process::Command};

use common::Scratch;
use object::{Object, ObjectSymbol};
use serde_json::Value;

const EDITS: [&str; 13] = [
    "glob", "order", "store", "elem", "member", "table", "pointers", "cases", "winit", "wtbl",
    "wswap", "big", "bigl",
];

/// The functions an edit changes.
fn changed_by(edit: &str) -> Vec<String> {
    match edit {
        "wswap" => ["t_wswap", "u_p1", "u_p2", "u_q1", "u_q2"]
            .map(str::to_owned)
            .to_vec(),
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
