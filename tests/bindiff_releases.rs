//! `zword diff` of two releases of one library, and what makes a real change
//! stand out in it (`tests/fixtures/bindiff_releases`, built by its
//! build.sh). A is built from the known source with other settings than the
//! two releases B and C.

mod common;

use std::{collections::BTreeMap, path::Path, process::Command};

use common::Scratch;
use object::{Object, ObjectSymbol};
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
        // All that is listed is there, and the two releases, built with
        // other settings, do not have the same code: that is no proof.
        ("t_there", "partly"),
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
    assert!(told("t_there")["new"].is_null(), "{reply}");
    let unproven = |name: &str| {
        let why = told(name)["unproven"].as_str().unwrap_or_default();
        why.to_owned()
    };
    assert!(unproven("t_there").contains("not compared"), "{reply}");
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

    // With the diff of the two releases the reason is another, and the flag
    // drops nothing.
    zword(&store, &["diff", &b, &c]);
    let reply = zword(&store, &args);
    let there = &rows(&reply, "old")["t_there"]["in_third_build"];
    assert_eq!(there["status"], "partly", "{there}");
    let why = there["unproven"].as_str().unwrap_or_default();
    assert!(why.contains("differs"), "{there}");
    args.push("--except-already-there");
    let fewer = zword(&store, &args);
    assert_eq!(
        rows(&fewer, "old").keys().collect::<Vec<_>>(),
        all.keys().collect::<Vec<_>>()
    );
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

/// The rows of the work list of three builds, by name, with and without
/// those that are already there.
fn work_list(store: &Path, builds: [&str; 3], proof: bool) -> [BTreeMap<String, Value>; 2] {
    let [ours, old, new] = builds.map(fixture);
    if proof {
        zword(store, &["diff", &old, &new]);
    }
    let residue = zword(store, &["diff", &ours, &old]);
    let id = residue["diff_id"].as_str().unwrap();
    let list = |more: &[&str]| {
        let mut args = vec!["diff", &ours, &new, "--view", "changed", "--limit", "256"];
        args.extend(["--except-changed-in", id, "--except-same-change"]);
        args.extend(more);
        let reply = zword(store, &args);
        rows(&reply, "new")
            .into_iter()
            .map(|(name, row)| (name, row.clone()))
            .collect()
    };
    [list(&[]), list(&["--except-already-there"])]
}

#[test]
fn a_change_the_third_build_has_in_part_is_never_already_there() {
    let changed = [
        "k_args",
        "k_bound",
        "k_check",
        "k_andor",
        "k_addxor",
        "k_clear",
        "k_first",
        "k_which",
        "k_member",
        "k_member2",
        "k_member3",
        "k_float",
        "k_max",
        "k_sign",
        "k_char",
        "k_ret",
        "k_catch",
        "k_catch2",
        "k_limit",
        "k_store",
        "k_ptr",
        "k_swapif",
        "k_loop",
        "k_call",
    ];
    for kind in ["so", "dll"] {
        let names = ["0", "1", "2"].map(|level| format!("kinds_{level}.{kind}"));
        let builds = [&names[0], &names[1], &names[2]].map(String::as_str);
        for proof in [false, true] {
            let scratch = Scratch::new(&format!("bindiff-releases-kinds-{kind}-{proof}"));
            let [all, fewer] = work_list(&scratch.0.join("store"), builds, proof);
            for name in changed {
                // One function with k_loop in the first two, which MSVC's
                // linker folds.
                if (kind, name) == ("dll", "k_bound") {
                    continue;
                }
                let row = all
                    .get(name)
                    .unwrap_or_else(|| panic!("{kind} {name}: {:?}", all.keys()));
                let told = &row["in_third_build"];
                assert!(
                    ["partly", "not_known"]
                        .map(Value::from)
                        .contains(&told["status"]),
                    "{kind} {name}: {told}"
                );
                assert!(told["unproven"].is_string(), "{kind} {name}: {told}");
                assert!(fewer.contains_key(name), "{kind} {name}");
            }
        }
    }
}

#[test]
fn a_change_is_already_there_where_the_two_releases_have_the_same_code() {
    let builds = ["proven_0.so", "proven_1.so", "proven_2.so"];
    let scratch = Scratch::new("bindiff-releases-proven");
    let store = scratch.0.join("store");
    // Nobody compared the two releases yet.
    let [all, fewer] = work_list(&store, builds, false);
    let status = |list: &BTreeMap<String, Value>, name: &str| {
        list[name]["in_third_build"]["status"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert_ne!(status(&all, "p_same"), "already_there", "{all:?}");
    assert!(fewer.contains_key("p_same") && fewer.contains_key("p_more"));
    let [all, fewer] = work_list(&store, builds, true);
    assert_eq!(status(&all, "p_same"), "already_there", "{all:?}");
    assert_ne!(status(&all, "p_more"), "already_there", "{all:?}");
    assert!(!fewer.contains_key("p_same") && fewer.contains_key("p_more"));
}

/// That a function writes to a variable is no assumption the proof rests on,
/// where both releases have the same variable with the same first value: what
/// else writes it is compared on its own. Another first value speaks against
/// it, and so does an assumption of another kind in the same function. (No
/// name says which variable it is, so none of these is said to be there.)
#[test]
fn writing_to_a_variable_is_no_assumption_of_the_proof() {
    for (kind, same) in [
        ("dll", "proven"),
        // The size of the variable is one.
        (
            "so",
            "is the same on an assumption only: an address at an object's start is that object's, and objects are read within their symbol size",
        ),
    ] {
        let names = ["0", "1", "2"].map(|level| format!("state_{level}.{kind}"));
        let builds = [&names[0], &names[1], &names[2]].map(String::as_str);
        let scratch = Scratch::new(&format!("bindiff-releases-state-{kind}"));
        let [all, fewer] = work_list(&scratch.0.join("store"), builds, true);
        for (name, expected) in [
            ("w_steady", same),
            ("w_unset", same),
            ("w_moved", "differs: data"),
        ] {
            let told = &all[name]["in_third_build"];
            assert_ne!(told["status"], "already_there", "{kind} {name}: {told}");
            assert!(fewer.contains_key(name), "{kind} {name}: {fewer:?}");
            let unproven = told["unproven"].as_str().unwrap_or("proven");
            assert!(unproven.ends_with(expected), "{kind} {name}: {told}");
        }
    }
}

#[test]
fn a_function_of_the_programs_in_namespace_std_is_listed() {
    let scratch = Scratch::new("bindiff-releases-library");
    let store = scratch.0.join("store");
    let (old, new) = (fixture("library_1.so"), fixture("library_2.so"));
    let args = ["diff", &old, &new, "--view", "added", "--limit", "256"];
    let added = zword(&store, &args);
    let names = rows(&added, "");
    for name in [
        "use",
        "_ZStlsRSoRKSt6vectorIiSaIiEE",
        "_ZSt9to_stringB5cxx11RKSt6vectorIiSaIiEE",
        "_ZNKSt4hashISt4pairIiiEEclERKS1_.isra.0",
    ] {
        assert!(names.contains_key(name), "{name}: {added}");
    }
    // Members of the library's own templates are counted.
    assert!(
        !names
            .keys()
            .any(|name| name.starts_with("_ZNSt10_Hashtable")),
        "{added}"
    );
    let counted = added["runtime_and_thunks"]["runtime_functions"].as_u64();
    assert!(counted > Some(0), "{added}");
}

#[test]
fn a_new_export_that_a_nameless_function_hides_is_listed() {
    let scratch = Scratch::new("bindiff-releases-exports");
    let store = scratch.0.join("store");
    let (old, new) = (fixture("exports_1.so"), fixture("exports_2.so"));
    let added = zword(&store, &["diff", &old, &new, "--view", "added"]);
    let names = rows(&added, "");
    assert_eq!(
        names.keys().collect::<Vec<_>>(),
        ["fresh_export"],
        "{added}"
    );
    let weak = &names["fresh_export"]["weak_match"];
    assert!(weak["old"]["address"].is_string(), "{added}");
    let summary = zword(&store, &["diff", &old, &new]);
    assert_eq!(summary["weak_matches"], 1, "{summary}");
}

/// The rows of `args`, by the name of the new build's function.
fn rows_of(store: &Path, builds: [&str; 2], args: &[&str]) -> (Value, BTreeMap<String, Value>) {
    let [old, new] = builds.map(fixture);
    let reply = zword(store, &[&["diff", &old, &new], args].concat());
    let rows = rows(&reply, "new")
        .into_iter()
        .map(|(name, row)| (name, row.clone()))
        .collect();
    (reply, rows)
}

#[test]
fn a_moved_virtual_slot_names_the_function_that_was_added() {
    let scratch = Scratch::new("bindiff-releases-slots");
    let store = scratch.0.join("store");
    let builds = ["slots_1.so", "slots_2.so"];
    let (reply, rows) = rows_of(&store, builds, &["--view", "changed"]);
    let slots = |name: &str| -> Vec<(String, String)> {
        rows[name]["explained_by"]["slots"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|slot| {
                let side = |side: &str| slot[side].as_str().unwrap_or_default().to_owned();
                (side("old"), side("new"))
            })
            .collect()
    };
    let moved = |old: &str, new: &str| (old.to_owned(), new.to_owned());
    // Shape: sides at 0, then corners in the new build, area and color.
    let (area, color) = (moved("0x8", "0x10"), moved("0x10", "0x18"));
    for (name, expected) in [
        ("area_of", vec![area.clone()]),
        ("color_of", vec![color.clone()]),
        ("area_and_color", vec![area.clone(), color]),
        ("area_told", vec![area]),
    ] {
        assert_eq!(slots(name), expected, "{name}: {}", rows[name]);
        let explained = &rows[name]["explained_by"];
        assert_eq!(explained["kind"], "virtual_slots_moved");
        assert_eq!(explained["status"], "likely");
        assert_eq!(explained["added"].as_array().map(Vec::len), Some(1));
        let added = &explained["added"][0];
        assert_eq!(added["classes"], 2, "{added}");
        assert_eq!(added["functions"][0]["name"], "_ZN5Shape7cornersEi");
        assert_eq!(added["functions"][0]["slot"], "0x8");
        let rest = texts(&explained["all_but"]);
        assert_eq!(
            rest,
            if name == "area_told" {
                vec!["strings"]
            } else {
                vec![]
            }
        );
    }
    // The number, the function, the structure changed: nothing is explained.
    for name in ["area_scaled", "picked", "called_back", "first_of"] {
        assert!(rows[name]["explained_by"].is_null(), "{}", rows[name]);
    }
    // Here another function is called, in a class that has none added. The
    // code is the same as if it had: so it is never more than likely.
    for row in rows.values().map(|row| &row["explained_by"]) {
        if !row.is_null() {
            assert_eq!(row["status"], "likely");
            assert_eq!(row["unproven"], "the class of the object that is called");
        }
    }
    assert!(rows.contains_key("moved_by_hand"));
    let note = reply["explained_by_note"].as_str().unwrap_or_default();
    assert!(note.contains("not proven"), "{note}");

    let (_, shifts) = rows_of(&store, builds, &["--view", "shifts"]);
    assert_eq!(shifts.len(), 1);
    let [old, new] = builds.map(fixture);
    let shifts = zword(&store, &["diff", &old, &new, "--view", "shifts"]);
    let added = |row: &Value| row["added_virtual_functions"][0]["functions"][0]["name"].clone();
    for row in shifts["rows"].as_array().expect("rows") {
        let is_slot = row["kind"] == "call_slot";
        assert_eq!(added(row) == "_ZN5Shape7cornersEi", is_slot, "{row}");
    }
}

/// The groups of the edits view: the edits, and the new names of the pairs.
fn edit_groups(reply: &Value) -> Vec<(Vec<String>, Vec<String>)> {
    reply["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| {
            let edits = texts(&row["edits"]).into_iter().map(str::to_owned);
            let mut names: Vec<String> = row["functions"]
                .as_array()
                .expect("functions")
                .iter()
                .map(|pair| pair["new"]["name"].as_str().unwrap_or("?").to_owned())
                .collect();
            names.sort();
            assert_eq!(row["pairs"], names.len());
            (edits.collect(), names)
        })
        .collect()
}

#[test]
fn pairs_with_the_same_edit_are_one_row() {
    let scratch = Scratch::new("bindiff-releases-edits");
    let store = scratch.0.join("store");
    let edits = |builds: [&str; 2]| {
        let [old, new] = builds.map(fixture);
        zword(&store, &["diff", &old, &new, "--view", "edits"])
    };
    let owned = |texts: &[&str]| -> Vec<String> { texts.iter().map(|&text| text.into()).collect() };
    let reply = edits(["edits_1.so", "edits_2.so"]);
    // find_below also reads `limit`, which the two releases reach in two
    // ways: that is no edit.
    let scope = (
        owned(&["-call trace", "-call trace_done", "-text find"]),
        owned(&[
            "_Z4findILi5EEii",
            "_Z4findILi6EEii",
            "_Z4findILi7EEii",
            "find_below",
        ]),
    );
    let other = (
        owned(&["+call leap", "-call step"]),
        owned(&["climb", "walk"]),
    );
    assert_eq!(edit_groups(&reply), [scope.clone(), other]);
    // told has another text, and no other pair has that edit.
    assert_eq!(reply["pairs_alone_in_their_edit"], 1);
    assert_eq!(reply["pairs_not_read"], 0);
    assert_eq!(
        reply["common_edits"][0],
        json!({ "edit": "-call trace", "pairs": 4 })
    );
    let total: u64 = ["pairs_alone_in_their_edit", "pairs_without_edit"]
        .iter()
        .map(|key| reply[*key].as_u64().expect("a count"))
        .sum();
    assert_eq!(reply["changed_pairs"].as_u64(), Some(total + 6));

    // Without their names the two functions go by their pairs. `limit` has a
    // name in release 1 alone: that find_below and limit_of no longer use it
    // is not said.
    let reply = edits(["edits_1_stripped.so", "edits_2_stripped.so"]);
    let groups = edit_groups(&reply);
    let mut scope = scope;
    scope.1.pop();
    assert_eq!(groups[0], scope);
    assert_eq!(reply["pairs_not_read"], 2);
    assert!(!reply.to_string().contains("uses limit"), "{reply}");
    let (said, names) = &groups[1];
    assert_eq!(names, &["climb", "walk"]);
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(said[0].starts_with("+call a function without a name (pair "));
    assert!(said[1].starts_with("-call a function without a name (pair "));
}

#[test]
fn a_change_in_a_split_off_part_names_the_part() {
    let scratch = Scratch::new("bindiff-releases-parts");
    let store = scratch.0.join("store");
    let (_, rows) = rows_of(&store, ["edits_1.so", "edits_2.so"], &["--view", "changed"]);
    let row = &rows["split"];
    assert!(texts(&row["changes"]).contains(&"cold_part"), "{row}");
    let parts = row["changed_parts"].as_array().expect("changed parts");
    assert_eq!(parts.len(), 1, "{row}");
    assert_eq!(parts[0]["new"]["name"], "split.part.0");
    assert!(!texts(&parts[0]["changes"]).is_empty());
    // The short half: test the pointer, return zero or go to the part.
    assert_eq!(row["own_code"], "same_instructions");
    // A function that changed itself has no such row.
    assert!(rows["told"]["changed_parts"].is_null());
    assert!(rows["scaled"]["own_code"].is_null());
}

#[test]
fn functions_whose_table_holds_something_else_are_a_list() {
    let scratch = Scratch::new("bindiff-releases-fields");
    let store = scratch.0.join("store");
    let builds = ["fields_1.so", "fields_2.so"];
    let list = |of: &str| format!("_Z4listI4{of}EP3MapPT_");
    let (_, all) = rows_of(&store, builds, &["--view", "changed"]);
    let args = ["--view", "changed", "--changed-data"];
    let (reply, rows) = rows_of(&store, builds, &args);
    // Lamp has another text in its code, and the same table.
    assert!(all.contains_key(&list("Lamp")));
    let expected = ["Bird", "Door", "Frog"].map(list);
    assert_eq!(rows.keys().cloned().collect::<Vec<_>>(), expected);
    // The tables of Fish and Wall begin where another one ends, in both
    // builds, and the code only stores the address, which may be either: they
    // are counted.
    let unsure = reply["filters"]["data_not_compared"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| row["why"] == "a pointer that more than one name fits")
        .expect("a reason");
    assert_eq!(unsure["pairs"], 2, "{unsure}");
    let mut names: Vec<&str> = unsure["examples"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|pair| pair["new"]["name"].as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(names, [list("Fish"), list("Wall")]);
    assert_eq!(reply["filters"]["changed_data"], true);
    assert_eq!(reply["filters"]["total_before_filters"], all.len());
    let data = &rows[&list("Door")]["changed_data"];
    assert_eq!(data.as_array().map(Vec::len), Some(1), "{data}");
    assert_eq!(data[0]["name"], "_ZZ4listI4DoorEP3MapPT_E6fields");
    // Three rows of 32 bytes, then four, which the program may change.
    assert_eq!(
        (&data[0]["old"]["size"], &data[0]["new"]["size"]),
        (&json!(96), &json!(128))
    );
    assert_eq!(data[0]["status"], "changed_in_file");

    // One row says nothing of its length; the same variable of the other
    // instances does, but not where the row is of another type.
    let [old, new] = builds.map(fixture);
    let table = |of: &str| {
        let args = ["--view", "pair", "--function", &list(of)];
        let reply = zword(&store, &[&["diff", &old, &new], &args[..]].concat());
        let tables = reply["tables"]["compared"].as_array().cloned();
        let named = |table: &Value| table["name"].as_str().is_some_and(|n| n.contains("fields"));
        tables.into_iter().flatten().find(named).expect("a table")
    };
    let bird = table("Bird");
    assert_eq!(bird["record_size"], 32, "{bird}");
    assert_eq!(bird["layout"], "likely");
    assert_eq!(texts(&bird["changed"]), ["row \"wings\": +0x8 1 -> 2"]);
    for of in ["Fish", "Frog"] {
        let table = table(of);
        assert_eq!(table["layout"], "uncertain", "{table}");
        assert!(table["record_size"].is_null());
    }
}

#[test]
fn a_moved_slot_is_all_that_changed_only_where_the_rest_is_the_same() {
    let scratch = Scratch::new("bindiff-releases-exchange");
    let store = scratch.0.join("store");
    let builds = ["exchange_1.so", "exchange_2.so"];
    let (_, rows) = rows_of(&store, builds, &["--view", "changed"]);
    // area is at 0x10 where it was at 0x8, and nothing else changed.
    let explained = &rows["only_slot"]["explained_by"];
    let expected = json!([{ "old": "0x8", "new": "0x10" }]);
    assert_eq!(explained["slots"], expected, "{explained}");
    assert!(explained["all_but"].is_null(), "{explained}");
    assert!(explained["not_proven"].is_null(), "{explained}");
    // The same operands go elsewhere: to the other arm, the other argument.
    for name in ["other_way", "swapped", "swapped_data", "swapped_function"] {
        let explained = &rows[name]["explained_by"];
        assert!(
            explained.is_null() || !texts(&explained["all_but"]).is_empty(),
            "{name}: {explained}"
        );
    }
}

/// `names - 8` lies in the object before `names`, which holds the same: what
/// changed is not seen there, and must be said to be unknown. A constructor
/// that stores its class's table is proven to mean that table.
#[test]
fn an_address_inside_another_object_is_not_taken_for_that_object() {
    let scratch = Scratch::new("bindiff-releases-inside");
    let store = scratch.0.join("store");
    let builds = ["inside_1.so", "inside_2.so"];
    let (_, rows) = rows_of(&store, builds, &["--view", "changed"]);
    let explained = &rows["from_one"]["explained_by"];
    assert_eq!(texts(&explained["not_proven"]), ["data"], "{explained}");
    let made = &rows["_ZN3BoxC1EP5Shape"]["explained_by"];
    assert_eq!(made["kind"], "virtual_slots_moved", "{made}");
    assert!(
        made["all_but"].is_null() && made["not_proven"].is_null(),
        "{made}"
    );
    let data = ["--view", "changed", "--changed-data"];
    let (reply, listed) = rows_of(&store, builds, &data);
    let filters = &reply["filters"];
    let why = filters["data_not_compared"].as_array().expect("reasons");
    let names = |why: &Value| -> Vec<String> {
        let examples = why["examples"].as_array().expect("examples").iter();
        examples
            .map(|one| one["old"]["name"].as_str().expect("a name").to_owned())
            .collect()
    };
    let inside = why
        .iter()
        .find(|why| names(why).contains(&"from_one".to_owned()));
    let inside = inside.unwrap_or_else(|| panic!("{filters}"));
    assert_eq!(names(inside), ["from_one"], "{filters}");
    let counted = ["pairs_with_data_not_compared", "pairs_without_changed_data"]
        .map(|count| filters[count].as_u64().expect("a count") as usize);
    assert_eq!(
        listed.len() + counted.iter().sum::<usize>(),
        rows.len(),
        "{filters}"
    );
}

#[test]
fn a_text_is_the_same_only_with_what_follows_its_first_zero_byte() {
    let scratch = Scratch::new("bindiff-releases-texts");
    let store = scratch.0.join("store");
    let builds = ["texts_1.so", "texts_2.so"];
    let (_, rows) = rows_of(&store, builds, &["--view", "changed"]);
    let left_over = |name: &str| {
        let explained = &rows[name]["explained_by"];
        assert_eq!(explained["kind"], "virtual_slots_moved", "{}", rows[name]);
        [&explained["all_but"], &explained["not_proven"]].map(|kinds| texts(kinds).len())
    };
    // The same source, up to the slot. A wide text whose end is that of
    // another is compared to its own end.
    for name in [
        "same_text",
        "same_wide",
        "same_named",
        "text_end",
        "text_16_other",
    ] {
        assert_eq!(left_over(name), [0, 0], "{name}: {}", rows[name]);
    }
    for name in [
        "text_16",
        "text_32",
        "text_16_end",
        "zero_inside",
        "text_list",
        "zero_named",
        "zero_open",
        "in_table",
        "in_open_table",
    ] {
        assert_ne!(left_over(name), [0, 0], "{name}: {}", rows[name]);
    }
    // Where the size is known, the difference is.
    let named = &rows["zero_named"]["explained_by"]["all_but"];
    assert_eq!(texts(named), ["strings"]);
}

/// How many pairs the reply counts as not compared, and for which reasons.
fn not_compared(reply: &Value) -> (u64, Vec<&str>) {
    let filters = &reply["filters"];
    let reasons = filters["data_not_compared"].as_array();
    (
        filters["pairs_with_data_not_compared"]
            .as_u64()
            .expect("a count"),
        reasons
            .into_iter()
            .flatten()
            .filter_map(|row| row["why"].as_str())
            .collect(),
    )
}

#[test]
fn an_edit_is_no_other_name_of_one_address() {
    let scratch = Scratch::new("bindiff-releases-names");
    let store = scratch.0.join("store");
    let edits = |builds: [&str; 2]| {
        let [old, new] = builds.map(fixture);
        zword(&store, &["diff", &old, &new, "--view", "edits"])
    };
    // The one edit that both of its functions have in the source. That many
    // ends where another variable begins is none, nor is that the linker
    // folds two functions in one build only.
    let lists: Vec<String> = [
        "+uses second_list",
        "+uses second_list+0x4",
        "-uses first_list",
        "-uses first_list+0x4",
    ]
    .map(str::to_owned)
    .to_vec();
    let users = vec!["list_product".to_owned(), "list_sum".to_owned()];
    let is_whole = |reply: &Value| {
        let count = |name: &str| reply[name].as_u64().expect("a count");
        let rows = reply["rows"].as_array().expect("rows");
        let listed: u64 = rows.iter().filter_map(|row| row["pairs"].as_u64()).sum();
        let others = [
            "pairs_alone_in_their_edit",
            "pairs_without_edit",
            "pairs_not_read",
            "pairs_with_unsure_names_alone",
        ];
        assert_eq!(
            listed + others.map(count).iter().sum::<u64>(),
            count("changed_pairs")
        );
    };
    for (builds, unsure) in [
        (["names_1.so", "names_2.so"], 3),
        (["names_folded_1.so", "names_folded_2.so"], 4),
    ] {
        let reply = edits(builds);
        assert_eq!(edit_groups(&reply), [(lists.clone(), users.clone())]);
        is_whole(&reply);
        // They are counted where they are left out.
        assert_eq!(reply["pairs_with_unsure_names"], unsure, "{builds:?}");
    }
    // MSVC's linker folds them too.
    let reply = edits(["names_1.dll", "names_2.dll"]);
    assert_eq!(edit_groups(&reply), []);
    is_whole(&reply);
    assert_eq!(reply["pairs_with_unsure_names"], 2);
}

#[test]
fn data_that_is_not_compared_is_counted() {
    let scratch = Scratch::new("bindiff-releases-names-data");
    let store = scratch.0.join("store");
    let args = ["--view", "changed", "--changed-data"];
    let (reply, rows) = rows_of(&store, ["names_1.so", "names_2.so"], &args);
    // order_body goes to the end of body, where tail begins, and does not
    // read tail.
    assert_eq!(rows.keys().collect::<Vec<_>>(), ["row_value", "tail_entry"]);
    let data = &rows["tail_entry"]["changed_data"];
    assert_eq!(data.as_array().map(Vec::len), Some(1), "{data}");
    assert_eq!(data[0]["name"], "tail");
    assert!(data[0]["reached_from"].is_null(), "{data}");
    // rows is the same in both; what it points to is not.
    let data = &rows["row_value"]["changed_data"];
    assert_eq!(data.as_array().map(Vec::len), Some(1), "{data}");
    assert_eq!(data[0]["name"], "listed");
    assert_eq!(data[0]["reached_from"], "rows");
    // The program may write other pointers into open_rows, order_body may
    // read tail, and the rest use another variable or its end.
    let (pairs, reasons) = not_compared(&reply);
    assert_eq!(pairs, 7, "{reasons:?}");
    let written = "what a pointer that the program can write goes to";
    assert!(reasons.contains(&written), "{reasons:?}");
    let [old, new] = ["names_1.so", "names_2.so"].map(fixture);
    let all = zword(&store, &["diff", &old, &new, "--view", "changed"]);
    let changed = all["rows"].as_array().map(Vec::len);
    // Nothing that has changed data is in neither.
    let with_data = all["rows"].as_array().into_iter().flatten();
    let with_data = with_data.filter(|row| texts(&row["changes"]).contains(&"data"));
    assert_eq!(
        with_data.count(),
        rows.len() + pairs as usize,
        "{changed:?}"
    );

    // A PE file gives no sizes of its data: none is compared, and it says so.
    let builds = ["names_1.dll", "names_2.dll"];
    let (reply, rows) = rows_of(&store, builds, &args);
    assert!(rows.is_empty());
    let [old, new] = builds.map(fixture);
    let all = zword(&store, &["diff", &old, &new, "--view", "changed"]);
    let with_data = all["rows"].as_array().into_iter().flatten();
    let with_data = with_data.filter(|row| texts(&row["changes"]).contains(&"data"));
    let (pairs, reasons) = not_compared(&reply);
    assert_eq!((pairs, reasons.len()), (6, 1), "{reasons:?}");
    assert_eq!(with_data.count(), 6);
}

#[test]
fn a_text_with_a_name_is_data() {
    let scratch = Scratch::new("bindiff-releases-named-texts");
    let store = scratch.0.join("store");
    let args = ["--view", "changed", "--changed-data"];
    let changed = |builds: [&str; 2]| {
        let (reply, rows) = rows_of(&store, builds, &args);
        let all = rows_of(&store, builds, &["--view", "changed"]).1;
        // Every pair is a row or in one of the counts.
        let rest = &reply["filters"]["pairs_without_changed_data"];
        let rest = rest.as_u64().expect("a count");
        assert_eq!(
            rows.len() as u64 + not_compared(&reply).0 + rest,
            all.len() as u64
        );
        (reply, rows, all)
    };
    let (reply, rows, all) = changed(["named_texts_1.so", "named_texts_2.so"]);
    let expected = [
        ("all_entries", "entries"),
        ("greet", "greeting"),
        ("greet_more", "greeting"),
    ];
    let found: Vec<(&str, &str)> = rows
        .iter()
        .map(|(name, row)| {
            let data = row["changed_data"].as_array().expect("the data");
            assert_eq!(data.len(), 1, "{row}");
            assert_eq!(data[0]["status"], "changed");
            (name.as_str(), data[0]["name"].as_str().unwrap_or_default())
        })
        .collect();
    assert_eq!(found, expected);
    // show_other has another text, without a name; count and show_kept use
    // nothing that changed.
    assert_eq!(all.len(), 6);
    let (pairs, reasons) = not_compared(&reply);
    assert_eq!((pairs, reasons.len()), (1, 1), "{reasons:?}");
    let of = &reply["filters"]["data_not_compared"][0]["examples"][0]["new"]["name"];
    assert_eq!(of, "show_other");

    // Without sizes and names of data the pairs with another text are counted.
    let (reply, rows, all) = changed(["named_texts_1.dll", "named_texts_2.dll"]);
    assert!(rows.is_empty());
    for name in ["greet", "greet_more", "all_entries", "show_other"] {
        assert!(all.contains_key(name), "{name}");
    }
    assert_eq!(not_compared(&reply).0, 4);
}

#[test]
fn a_constant_without_a_name_that_changed_is_counted() {
    let scratch = Scratch::new("bindiff-releases-constants");
    let store = scratch.0.join("store");
    let args = ["--view", "changed", "--changed-data"];
    let why = |builds: [&str; 2], function: &str| -> Vec<String> {
        let args = [&args[..], &["--name-contains", function]].concat();
        let (reply, rows) = rows_of(&store, builds, &args);
        let (pairs, reasons) = not_compared(&reply);
        let rest = reply["filters"]["pairs_without_changed_data"].as_u64();
        let total = rows.len() as u64 + pairs + rest.expect("a count");
        assert_eq!(total, 1, "{builds:?} {function}: {reply}");
        let row = (!rows.is_empty()).then_some("a row");
        reasons.into_iter().chain(row).map(str::to_owned).collect()
    };
    let constant = "a constant without a name that is another, or that one of the two lacks";
    let switch = "the table of a switch, which holds something else";
    let gcc = ["constants_1.so", "constants_2.so"];
    for (function, expected) in [
        ("scale_float", &[constant][..]),
        ("scale_double", &[constant]),
        ("scale_vector", &[constant]),
        ("one_more", &[constant]),
        ("reordered", &[switch]),
        ("of_thread", &["data without a name"]),
        ("from_list", &["a row"]),
        // The number in the instruction changed, and no data.
        ("same_float", &[]),
        ("same_switch", &[]),
        ("no_data", &[]),
    ] {
        assert_eq!(why(gcc, function), expected, "{function}");
    }
    // Without its symbol the list has no known end.
    let stripped = ["constants_stripped_1.so", "constants_stripped_2.so"];
    assert_eq!(why(stripped, "from_list"), ["data without a name"]);
    assert_eq!(why(stripped, "scale_float"), [constant]);
    let msvc = ["constants_1.dll", "constants_2.dll"];
    for function in ["scale_float", "scale_double", "scale_vector", "one_more"] {
        assert_eq!(why(msvc, function), [constant], "{function}");
    }
    for function in ["same_float", "no_data"] {
        assert_eq!(why(msvc, function), [""; 0], "{function}");
    }
    for function in ["from_list", "of_thread", "reordered"] {
        assert_ne!(why(msvc, function), [""; 0], "{function}");
    }
}

#[test]
fn another_instance_gives_no_record_size_that_the_table_speaks_against() {
    let scratch = Scratch::new("bindiff-releases-sizes");
    let store = scratch.0.join("store");
    let file = fixture("sizes.so");
    let id = zword(&store, &["prepare", &file])["binary_id"].clone();
    let id = id.as_str().expect("an identity").to_owned();
    let bytes = std::fs::read(&file).expect("the fixture");
    let elf = object::File::parse(&*bytes).expect("an ELF file");
    let size = |type_name: &str| {
        let table = elf
            .symbols()
            .find(|symbol| {
                let name = symbol.name().unwrap_or_default();
                name.contains(type_name) && name.ends_with("E4rows")
            })
            .expect("the table");
        let address = format!("0x{:x}", table.address());
        let reply = zword(&store, &["read-native-bytes", &id, &address, "--rows"]);
        reply["record_size"].clone()
    };
    // sizeof(Long) is 32, with a pointer in every second 16 bytes only.
    assert_eq!(size("4Long"), 32);
    for of in 1..=4 {
        assert_eq!(size(&format!("5ShortILi{of}E")), 16);
    }
}
