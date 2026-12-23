//! `zword diff` of two releases of one library, and what makes a real change
//! stand out in it (`tests/fixtures/bindiff_releases`, built by its
//! build.sh). A is built from the known source with other settings than the
//! two releases B and C.

mod common;

use std::{collections::BTreeMap, path::Path, process::Command};

use common::Scratch;
use serde_json::{Value, json};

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
        .join("tests/fixtures/bindiff_releases")
        .join(name)
        .to_string_lossy()
        .into_owned()
}

fn rows<'a>(reply: &'a Value, side: &str) -> BTreeMap<String, &'a Value> {
    reply["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("{reply}"))
        .iter()
        .map(|row| {
            let name = match side {
                "" => &row["name"],
                side => &row[side]["name"],
            };
            (name.as_str().unwrap_or_default().to_owned(), row)
        })
        .collect()
}

fn texts(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

#[test]
fn a_change_says_whether_the_third_build_has_it() {
    let scratch = Scratch::new("bindiff-releases-there");
    let store = scratch.0.join("store");
    let (a, b, c) = (
        fixture("there_A.so"),
        fixture("there_B.so"),
        fixture("there_C.so"),
    );
    let residue = zword(&store, &["diff", &a, &b]);
    let id = residue["diff_id"].as_str().unwrap();
    let mut args = vec![
        "diff",
        &a,
        &c,
        "--view",
        "changed",
        "--except-changed-in",
        id,
    ];
    // Without the build the row says nothing.
    let plain = zword(&store, &args);
    assert!(
        rows(&plain, "old")
            .values()
            .all(|row| row["in_third_build"].is_null()),
        "{plain}"
    );
    args.push("--except-same-change");
    let reply = zword(&store, &args);
    let all = rows(&reply, "old");
    let told = |name: &str| {
        let row = all.get(name).unwrap_or_else(|| panic!("{name}: {reply}"));
        &row["in_third_build"]
    };
    for (name, status) in [
        ("t_there", "already_there"),
        ("t_new", "new"),
        ("t_partly", "partly"),
        ("t_limit", "partly"),
        ("t_table", "partly"),
        ("t_text", "partly"),
        // What differs from B is nothing that is named: it is not said to
        // be there, and not said to be new.
        ("t_sides", "not_known"),
        ("t_member", "not_known"),
        ("t_product", "not_known"),
        ("t_args", "not_known"),
    ] {
        assert_eq!(told(name)["status"], status, "{name}: {}", told(name));
    }
    assert_eq!(told("t_there")["function"]["name"], "t_there");
    let there = texts(&told("t_there")["already_there"]);
    for fact in ["+call say", "+text early", "+limit == 0x4d"] {
        assert!(there.contains(&fact), "{there:?}");
    }
    let new = texts(&told("t_partly")["new"]);
    assert_eq!(new, ["+call third"]);
    assert_eq!(texts(&told("t_limit")["new"]).len(), 2, "{reply}");
    assert_eq!(texts(&told("t_table")["new"]), ["~contents_of tab"]);
    assert_eq!(texts(&told("t_text")["new"]), ["+text late"]);
    assert!(!texts(&told("t_sides")["still_differs"]).is_empty());

    // The pair view says the same.
    let pair = zword(
        &store,
        &[
            "diff",
            &a,
            &c,
            "--view",
            "pair",
            "--function",
            "t_new",
            "--except-changed-in",
            id,
            "--except-same-change",
        ],
    );
    assert_eq!(pair["pair"]["in_third_build"]["status"], "new", "{pair}");

    // The flag drops the first kind only.
    args.push("--except-already-there");
    let fewer = zword(&store, &args);
    let mut expected: Vec<&String> = all.keys().filter(|name| *name != "t_there").collect();
    expected.sort();
    assert_eq!(rows(&fewer, "old").keys().collect::<Vec<_>>(), expected);
    assert_eq!(fewer["filters"]["except_already_there"], true, "{fewer}");
}

#[test]
fn a_function_hidden_by_a_match_with_another_name_is_listed_as_added_and_removed() {
    let scratch = Scratch::new("bindiff-releases-weak");
    let store = scratch.0.join("store");
    let (b, c) = (fixture("there_B.so"), fixture("there_C.so"));
    let summary = zword(&store, &["diff", &b, &c]);
    assert_eq!(summary["weak_matches"], 1, "{summary}");
    let added = zword(&store, &["diff", &b, &c, "--view", "added"]);
    let names = rows(&added, "");
    // The runtime's function and the import's stub are counted, not listed.
    assert_eq!(
        names.keys().map(String::as_str).collect::<Vec<_>>(),
        ["brand_new", "new_one"],
        "{added}"
    );
    assert!(names["brand_new"]["weak_match"].is_null(), "{added}");
    assert_eq!(names["new_one"]["weak_match"]["old"]["name"], "gone_one");
    let folded = &added["runtime_and_thunks"];
    assert_eq!(folded["runtime_functions"], 1, "{added}");
    assert_eq!(folded["import_thunks"], 1, "{added}");
    let all = zword(
        &store,
        &["diff", &b, &c, "--view", "added", "--show-runtime"],
    );
    assert_eq!(all["total"], 4, "{all}");
    assert!(rows(&all, "").contains_key("__cxa_example_only"), "{all}");
    let removed = zword(&store, &["diff", &b, &c, "--view", "removed"]);
    let names = rows(&removed, "");
    assert_eq!(names.len(), 1, "{removed}");
    assert_eq!(names["gone_one"]["weak_match"]["new"]["name"], "new_one");
    // The pair stays, and says so too; pairs of one name do not.
    let changed = zword(&store, &["diff", &b, &c, "--view", "changed"]);
    for (name, row) in rows(&changed, "old") {
        let weak = json!(name == "gone_one");
        assert_eq!(
            row["weak_match"] == json!(true),
            weak == json!(true),
            "{row}"
        );
    }
    // Where a build has no name for its function, nothing speaks against
    // the pair.
    let stripped = fixture("there_C_stripped.so");
    let summary = zword(&store, &["diff", &b, &stripped]);
    assert!(
        summary["weak_matches"].is_null() || summary["weak_matches"] == 0,
        "{summary}"
    );
}
