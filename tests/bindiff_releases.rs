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
