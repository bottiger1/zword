//! `zword annotations-carry`: what was saved about one release of a program,
//! at the next one (`tests/fixtures/carry`, by gcc and by MSVC). Where each
//! function is in either release comes from the symbols and exports, which
//! the calls are told not to match by.

mod common;

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    process::Command,
};

use common::Scratch;
use iced_x86::{Decoder, DecoderOptions};
use object::{ExportTarget, NameOrOrdinal, Object, ObjectSection, ObjectSymbol};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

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

/// One release, and where the source's functions are in it.
struct Build {
    path: String,
    bytes: Vec<u8>,
    functions: BTreeMap<String, u64>,
}

impl Build {
    fn new(name: &str) -> Self {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/carry")
            .join(name);
        let bytes = std::fs::read(&path).unwrap();
        let file = object::File::parse(&*bytes).unwrap();
        let mut functions: BTreeMap<String, u64> = file
            .symbols()
            .filter(|symbol| symbol.kind() == object::SymbolKind::Text)
            .filter_map(|symbol| Some((symbol.name().ok()?.to_owned(), symbol.address())))
            .collect();
        for export in file.exports().unwrap() {
            let export = export.unwrap();
            if let (NameOrOrdinal::Name(name), ExportTarget::Address { address }) =
                (export.name(), export.target())
            {
                functions.insert(String::from_utf8(name.to_vec()).unwrap(), address);
            }
        }
        drop(file);
        Self {
            path: path.to_string_lossy().into_owned(),
            bytes,
            functions,
        }
    }

    fn at(&self, name: &str) -> String {
        format!("0x{:x}", self.functions[name])
    }

    fn name_at(&self, address: &str) -> &str {
        let found = self.functions.keys().find(|name| self.at(name) == address);
        found.unwrap_or_else(|| panic!("no function at {address}"))
    }

    /// The address and length of the instruction `index` of a function.
    fn instruction(&self, name: &str, index: usize) -> (String, usize) {
        let file = object::File::parse(&*self.bytes).unwrap();
        let start = self.functions[name];
        let code = file
            .sections()
            .find_map(|section| section.data_range(start, 128).ok().flatten())
            .unwrap();
        let instruction = Decoder::with_ip(64, code, start, DecoderOptions::NONE)
            .into_iter()
            .nth(index)
            .unwrap();
        (format!("0x{:x}", instruction.ip()), instruction.len())
    }
}

struct Pair {
    scratch: Scratch,
    old: Build,
    new: Build,
    /// Whether the diff may match by the names both releases show.
    named: bool,
}

impl Pair {
    fn new(name: &str, extension: &str) -> Self {
        Self {
            scratch: Scratch::new(name),
            old: Build::new(&format!("carry_old.{extension}")),
            new: Build::new(&format!("carry_new.{extension}")),
            named: false,
        }
    }

    fn named(name: &str, extension: &str) -> Self {
        Self {
            named: true,
            ..Self::new(name, extension)
        }
    }

    fn run(&self, args: &[&str]) -> Value {
        zword(&self.scratch.0.join("store"), args)
    }

    /// Run a command that writes a file and reports its progress line by line.
    fn run_to(&self, args: &[&str], file: &Path) {
        let output = Command::new(env!("CARGO_BIN_EXE_zword"))
            .args(args)
            .arg("--store")
            .arg(self.scratch.0.join("store"))
            .arg("--output")
            .arg(file)
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{args:?}: {error}");
    }

    fn annotate(&self, build: &Build, edits: &Value) {
        let edits = edits.to_string();
        let args = [
            "annotate",
            &build.path,
            "--edits",
            &edits,
            "--author",
            "ann",
        ];
        let reply = self.run(&args);
        assert_eq!(reply["status"], "applied", "{reply}");
    }

    fn carry(&self, more: &[&str]) -> Value {
        let mut args = vec!["annotations-carry", &self.old.path, &self.new.path];
        if !self.named {
            args.push("--no-names");
        }
        args.extend(more);
        let reply = self.run(&args);
        let counts = &reply["counts"];
        let sum: u64 = ["carried", "check", "not_carried", "already_there"]
            .iter()
            .map(|outcome| counts[*outcome].as_u64().unwrap())
            .sum();
        let records = counts["records_of_earlier_carries"].as_u64().unwrap_or(0);
        assert_eq!(sum + records, counts["old_entries"], "{reply}");
        reply
    }

    /// The rows of one outcome by the value they carry.
    fn rows(&self, outcome: &str) -> BTreeMap<String, Value> {
        let reply = self.carry(&["--dry-run", "--list", outcome]);
        let rows = reply["rows"].as_array().unwrap().iter();
        rows.map(|row| (row["value"].as_str().unwrap_or("").to_owned(), row.clone()))
            .collect()
    }

    /// The saved entries of a build, by kind and key.
    fn entries(&self, build: &Build) -> BTreeMap<(String, String), Value> {
        let document = self.run(&["annotations-export", &build.path]);
        let entries = document["entries"].as_array().unwrap().iter();
        entries
            .map(|entry| {
                let text = |name: &str| entry[name].as_str().unwrap().to_owned();
                ((text("kind"), text("key")), entry.clone())
            })
            .collect()
    }

    /// Name every function of the old release `was_<name>`.
    fn name_all(&self) {
        let edits: Vec<Value> = self
            .old
            .functions
            .keys()
            .filter(|name| !name.starts_with('_'))
            .map(|name| {
                json!({
                    "kind": "function_name",
                    "address": self.old.at(name),
                    "value": format!("was_{name}"),
                })
            })
            .collect();
        self.annotate(&self.old, &json!(edits));
    }
}

const PAIRS: [&str; 2] = ["so", "dll"];

#[test]
fn names_go_to_the_functions_they_belong_to() {
    for extension in PAIRS {
        let pair = Pair::new(&format!("carry-names-{extension}"), extension);
        pair.name_all();
        let checked = pair.rows("check");
        let left = pair.rows("not_carried");
        let reply = pair.carry(&[]);
        assert_eq!(reply["status"], "applied", "{reply}");
        let entries = pair.entries(&pair.new);
        let mut carried = Vec::new();
        for ((kind, key), entry) in &entries {
            if kind == "function_name" {
                let name = entry["value"].as_str().unwrap();
                assert_eq!(name.strip_prefix("was_"), Some(pair.new.name_at(key)));
                assert_eq!(entry["author"], "ann", "{entry}");
                assert_eq!(entry["by"], "user", "{entry}");
                carried.push(name.to_owned());
            }
        }
        let reason = |name: &str| {
            let row = checked.get(name).or_else(|| left.get(name));
            row.map(|row| row["reason"].as_str().unwrap().to_owned())
        };
        // Not touched by the release: one tells itself from the rest by its
        // code, the others by the text each names. That is no proof.
        assert_eq!(reply["counts"]["carried"], 0, "{reply}");
        for name in ["was_box_area", "was_text_first", "was_text_second"] {
            assert!(carried.contains(&name.to_owned()), "{name}: {carried:?}");
            assert_eq!(checked[name]["level"], "likely", "{extension}");
        }
        assert!(carried.contains(&"was_moved".to_owned()), "{carried:?}");
        // The code differs, and is marked so where the name is carried.
        assert_eq!(reason("was_box_weight").unwrap(), "function_changed");
        assert!(checked.contains_key("was_box_weight"), "{checked:?}");
        assert!(reason("was_changed").is_some());
        // Gone, whatever stands where it was.
        assert!(left.contains_key("was_removed"), "{left:?}");
        // Alike: which is which cannot be told, or whether it is the one
        // that is gone.
        for name in ["twin_first", "twin_second", "lone_first", "lone_second"] {
            let name = format!("was_{name}");
            assert_eq!(left[&name]["reason"], "ambiguous_match", "{left:?}");
            assert!(!left[&name]["candidates"].as_array().unwrap().is_empty());
            assert!(!carried.contains(&name));
        }
        // What needs a check is found among the new release's entries.
        for name in checked.keys() {
            let review = entries
                .iter()
                .find(|((kind, _), entry)| {
                    kind == "carry.review" && entry["value"]["value"] == **name
                })
                .unwrap_or_else(|| panic!("{name}"))
                .1;
            assert_eq!(review["value"]["state"], "open");
            assert_eq!(review["value"]["reason"], checked[name]["reason"]);
            assert_eq!(review["value"]["author"], "ann");
        }
    }
}

#[test]
fn a_second_carry_changes_nothing() {
    for extension in PAIRS {
        let pair = Pair::named(&format!("carry-again-{extension}"), extension);
        pair.name_all();
        let dry = pair.carry(&["--dry-run"]);
        assert_eq!(dry["status"], "dry_run");
        assert_eq!(pair.entries(&pair.new).len(), 0);
        let first = pair.carry(&[]);
        assert_eq!(first["counts"], dry["counts"]);
        assert_eq!(first["revision"], 1);
        let entries = pair.entries(&pair.new);
        let second = pair.carry(&[]);
        assert_eq!(second["status"], "unchanged", "{second}");
        assert_eq!(second["revision"], 1);
        assert!(first["counts"]["carried"].as_u64() > Some(1), "{first}");
        assert_eq!(
            second["counts"]["already_there"],
            first["counts"]["carried"]
        );
        for outcome in ["check", "not_carried"] {
            assert_eq!(second["counts"][outcome], first["counts"][outcome]);
        }
        assert_eq!(pair.entries(&pair.new), entries);
        // One undo takes all of it back: it was one revision.
        let history = pair.run(&[
            "annotations",
            &pair.new.path,
            "--history",
            "--kind",
            "function_name",
            "--address",
            &pair.new.at("box_area"),
        ]);
        assert!(history.to_string().contains("was_box_area"), "{history}");
    }
}

#[test]
fn what_the_new_release_has_is_kept() {
    for extension in PAIRS {
        let pair = Pair::named(&format!("carry-kept-{extension}"), extension);
        pair.name_all();
        pair.annotate(
            &pair.new,
            &json!([
                {"kind": "function_name", "address": pair.new.at("box_area"), "value": "mine"},
                {"kind": "function_name", "address": pair.new.at("text_first"),
                 "value": "was_text_first"},
                // The name of another function here.
                {"kind": "function_name", "address": pair.new.at("added"),
                 "value": "was_text_second"},
            ]),
        );
        let left = pair.rows("not_carried");
        let there = pair.rows("already_there");
        pair.carry(&[]);
        assert_eq!(left["was_box_area"]["reason"], "conflict");
        assert_eq!(left["was_box_area"]["kept_value"], "mine");
        assert_eq!(left["was_text_second"]["reason"], "name_used_elsewhere");
        assert!(there.contains_key("was_text_first"), "{there:?}");
        let entries = pair.entries(&pair.new);
        let name = |function: &str| {
            let key = ("function_name".to_owned(), pair.new.at(function));
            entries.get(&key).map(|entry| entry["value"].clone())
        };
        assert_eq!(name("box_area"), Some(json!("mine")));
        assert_eq!(name("added"), Some(json!("was_text_second")));
        assert_eq!(name("text_second"), None);
    }
}

#[test]
fn comments_and_variables_need_the_same_code() {
    for extension in PAIRS {
        let pair = Pair::new(&format!("carry-lines-{extension}"), extension);
        // The new release has the instruction as far into the function.
        let (old_line, length) = pair.old.instruction("moved", 3);
        let (new_line, new_length) = pair.new.instruction("moved", 3);
        assert_eq!(length, new_length);
        let (changed_line, _) = pair.old.instruction("changed", 3);
        pair.annotate(
            &pair.old,
            &json!([
                {"kind": "function_comment", "address": pair.old.at("moved"), "value": "whole"},
                {"kind": "address_comment", "address": old_line, "value": "line"},
                {"kind": "address_comment", "address": changed_line, "value": "changed line"},
                {"kind": "variable_name", "address": pair.old.at("moved"), "variable": "v2",
                 "value": "running"},
                {"kind": "variable_name", "address": pair.old.at("box_weight"),
                 "variable": "v1", "value": "heavy"},
                {"kind": "note", "key": "plan", "value": "read the sums first"},
                {"kind": "note", "key": "where",
                 "value": format!("starts at {}", pair.old.at("moved"))},
                {"kind": "tag", "key": "seen"},
            ]),
        );
        let checked = pair.rows("check");
        let left = pair.rows("not_carried");
        pair.carry(&[]);
        let entries = pair.entries(&pair.new);
        let value = |kind: &str, key: &str| {
            let key = (kind.to_owned(), key.to_owned());
            entries.get(&key).map(|entry| entry["value"].clone())
        };
        let moved = pair.new.at("moved");
        assert_eq!(value("function_comment", &moved), Some(json!("whole")));
        assert_eq!(
            value("address_comment", &new_line),
            Some(json!("line")),
            "{extension}: {left:?}"
        );
        assert_eq!(value("note", "plan"), Some(json!("read the sums first")));
        assert_eq!(value("tag", "seen"), Some(json!(true)));
        // An address in a text is the old release's.
        let text = format!("starts at {}", pair.old.at("moved"));
        assert_eq!(checked[&text]["reason"], "text_names_an_old_address");
        assert!(left.contains_key("changed line"), "{left:?}");
        let lines = entries.keys().filter(|(kind, _)| kind == "address_comment");
        assert_eq!(lines.count(), 1);
        let variables: Vec<_> = entries
            .keys()
            .filter(|(kind, _)| kind == "variable_name")
            .collect();
        assert_eq!(variables.len(), 1, "{left:?}");
        assert_eq!(variables[0].1, format!("{moved}/v2"));
        // It names the variable of the new release's own text.
        let shown = pair.run(&["decompile", &pair.new.path, &moved]);
        let text = shown["pseudocode"].as_str().unwrap();
        assert!(text.contains("running") && text.contains("line"), "{text}");
        assert!(!text.contains("v2 "), "{text}");
    }
}

/// Make the build's store what a zword of another revision left there: the
/// decompilation `artifact` is that revision's (its text is the same), and the
/// annotations are pinned to it. Returns its file.
fn as_another_revision_left_it(pair: &Pair, build: &Build, artifact: &str) -> PathBuf {
    let hash = |bytes: &[u8]| format!("{:x}", Sha256::digest(bytes));
    let object = pair.scratch.0.join("store/objects");
    let id = hash(&build.bytes);
    let object = object.join(&id[..2]).join(&id);
    let name = format!("decompilation-{artifact}.pack");
    let pack = std::fs::read_dir(object.join("functions")).unwrap();
    let pack = pack
        .map(|function| function.unwrap().path().join(&name))
        .find(|pack| pack.is_file())
        .unwrap();
    // The manifest is before the footer: 8 bytes of magic, 8 of its length.
    let mut bytes = std::fs::read(&pack).unwrap();
    let end = bytes.len() - 16;
    let length = u64::from_le_bytes(bytes[end + 8..].try_into().unwrap());
    let start = end - usize::try_from(length).unwrap();
    let mark = b"+fork/";
    let at = start
        + (bytes[start..end].windows(mark.len()))
            .position(|window| window == mark)
            .unwrap();
    let digit = &mut bytes[at + mark.len()];
    *digit = if *digit == b'9' { b'8' } else { b'9' };
    let other = hash(&bytes[start..end]);
    let made = pack.with_file_name(format!("decompilation-{other}.pack"));
    std::fs::write(&made, &bytes).unwrap();
    for file in std::fs::read_dir(object.join("annotations/v1/log")).unwrap() {
        let file = file.unwrap().path();
        let text = std::fs::read_to_string(&file).unwrap();
        let (body, sum) = text.trim_end().rsplit_once('\n').unwrap();
        assert_eq!(sum, hash(body.as_bytes()));
        let body = body.replace(artifact, &other);
        let sum = hash(body.as_bytes());
        std::fs::write(&file, format!("{body}\n{sum}\n")).unwrap();
    }
    made
}

#[test]
fn a_variable_of_another_revision_is_shown_where_the_text_is_the_same() {
    for extension in PAIRS {
        let pair = Pair::new(&format!("carry-revision-{extension}"), extension);
        let (moved, moved_to) = (pair.old.at("moved"), pair.new.at("moved"));
        let show = |build: &Build, at: &str| pair.run(&["decompile", &build.path, at]);
        let text = |shown: &Value| shown["pseudocode"].as_str().unwrap().to_owned();
        let artifact = show(&pair.old, &moved)["decompilation"]["artifact_id"].clone();
        let artifact = artifact.as_str().unwrap();
        pair.annotate(
            &pair.old,
            &json!([{"kind": "variable_name", "address": moved, "variable": "v2",
                     "value": "running"}]),
        );
        // `v1` is a pointer to the sum in one. In the other it is the sum: only
        // the type of a pointer is shown.
        let own = "struct own { int first; }; typedef unsigned int own_t;";
        let (ty, is_shown) = match extension {
            "so" => ("struct own *", true),
            _ => ("own_t", false),
        };
        let reply = pair.run(&["types-define", &pair.old.path, "--c", own]);
        assert_eq!(reply["status"], "applied", "{reply}");
        let args = ["types-apply", &pair.old.path, "--address", &moved];
        let args = [&args[..], &["--variable", "v1", "--type", ty]].concat();
        let reply = pair.run(&args);
        assert_eq!(reply["status"], "applied", "{reply}");
        let before = show(&pair.old, &moved);
        assert!(text(&before).contains("running"), "{before}");
        assert_eq!(text(&before).contains(ty), is_shown, "{before}");

        let pack = as_another_revision_left_it(&pair, &pair.old, artifact);
        let entries = pair.entries(&pair.old);
        let shown = show(&pair.old, &moved);
        assert_eq!(text(&shown), text(&before));
        assert!(shown["annotations"]["stale_variables"].is_null(), "{shown}");
        // Showing them changed nothing that is saved.
        assert_eq!(pair.entries(&pair.old), entries);
        let away = pack.with_extension("away");
        std::fs::rename(&pack, &away).unwrap();
        let left = pair.carry(&["--dry-run", "--list", "not_carried"]);
        let left: Vec<_> = (left["rows"].as_array().unwrap().iter())
            .map(|row| {
                (
                    row["key"].as_str().unwrap(),
                    row["reason"].as_str().unwrap(),
                )
            })
            .collect();
        for variable in ["v1", "v2"] {
            let key = format!("{moved}/{variable}");
            assert!(
                left.contains(&(key.as_str(), "variable_of_another_text")),
                "{left:?}"
            );
        }
        std::fs::rename(&away, &pack).unwrap();
        pair.carry(&[]);
        let carried = show(&pair.new, &moved_to);
        assert!(text(&carried).contains("running"), "{carried}");
        assert_eq!(text(&carried).contains(ty), is_shown, "{carried}");

        // With no text to compare with, both are reported and not applied.
        std::fs::remove_file(pack).unwrap();
        let shown = show(&pair.old, &moved);
        let note = format!(
            "// not applied, the text of {moved} it was saved on cannot be read in this store: \
             v1 (type {ty}), v2 (name running)"
        );
        let shown_text = text(&shown);
        assert_eq!(shown_text.lines().next(), Some(note.as_str()), "{shown}");
        assert_eq!(shown_text.matches("running").count(), 1, "{shown}");
        assert_eq!(shown_text.matches(ty).count(), 1, "{shown}");
        let stale = &shown["annotations"]["stale_variables"];
        assert_eq!(stale["count"], 2);
        assert_eq!(stale["function"], moved);
        assert_eq!(
            stale["saved"],
            json!([
                {"variable": "v1", "type": ty, "text": "not_readable"},
                {"variable": "v2", "name": "running", "text": "not_readable"},
            ])
        );
        let page = pair.run(&["decompile", &pair.old.path, &moved, "--offset", "3"]);
        assert_eq!(text(&page).lines().next(), Some(note.as_str()), "{page}");
        let rows = pair.scratch.0.join("rows.tsv");
        pair.run_to(&["sweep-export", &pair.old.path], &rows);
        let rows = std::fs::read_to_string(&rows).unwrap();
        let listed: Vec<Value> = rows
            .lines()
            .map(|row| serde_json::from_str(row.split('\t').nth(3).unwrap()).unwrap())
            .filter(|details: &Value| !details["stale_variables"].is_null())
            .collect();
        assert_eq!(listed.len(), 1);
        assert_eq!(&listed[0]["stale_variables"], stale);
    }
}

#[test]
fn a_type_that_differs_is_kept() {
    let pair = Pair::named("carry-types", "so");
    let define = |build: &Build, text: &str| {
        let reply = pair.run(&["types-define", &build.path, "--c", text]);
        assert_eq!(reply["status"], "applied", "{reply}");
    };
    define(
        &pair.old,
        "struct box { int width; int height; }; struct lid { int hinge; }; \
         struct crate { struct box inner; int last; }; \
         union tub { int cold; float hot; };",
    );
    define(
        &pair.new,
        "struct box { int width; int height; int depth; }; struct tub { int cold; };",
    );
    let reply = pair.run(&[
        "types-apply",
        &pair.old.path,
        "--address",
        &pair.old.at("box_area"),
        "--signature",
        "int area(struct box *p)",
    ]);
    assert_eq!(reply["status"], "applied", "{reply}");
    let kept = pair.carry(&["--dry-run", "--kind", "type.struct"]);
    assert_eq!(kept["rows"][0]["key"], "box", "{kept}");
    assert_eq!(kept["rows"][0]["reason"], "conflict");
    // Another kind of type has the tag.
    let kept = pair.carry(&["--dry-run", "--kind", "type.union"]);
    assert_eq!(kept["rows"][0]["key"], "tub", "{kept}");
    assert_eq!(kept["rows"][0]["reason"], "conflict");
    pair.carry(&[]);
    let entries = pair.entries(&pair.new);
    let has = |kind: &str, key: String| entries.contains_key(&(kind.to_owned(), key));
    assert!(has("type.struct", "lid".to_owned()));
    assert!(has("type.function_signature", pair.new.at("box_area")));
    // What rests on the type the new release lays out another way is marked;
    // an entry without an author stays without one.
    let list = pair.run(&["annotations-review", &pair.new.path]);
    let rows = list["rows"].as_array().unwrap();
    for key in ["crate".to_owned(), pair.old.at("box_area")] {
        let row = rows.iter().find(|row| row["old_key"] == key.as_str());
        let row = row.unwrap_or_else(|| panic!("{key}: {list}"));
        assert_eq!(row["reason"], "uses_conflicting_type", "{row}");
        assert_eq!(row["types"], json!(["box"]));
    }
    let lid = &entries[&("type.struct".to_owned(), "lid".to_owned())];
    assert!(lid["author"].is_null(), "{lid}");
}

/// Every entry of the old release is in the new one, or has a review entry
/// there that holds it.
fn nothing_is_lost(pair: &Pair, reply: &Value) {
    let old = pair.entries(&pair.old);
    let new = pair.entries(&pair.new);
    let mut held = BTreeMap::new();
    for ((kind, _), entry) in &new {
        if kind == "carry.review" {
            let value = &entry["value"];
            let text = |name: &str| value[name].as_str().unwrap().to_owned();
            held.insert((text("kind"), text("key")), value.clone());
        }
    }
    let mut in_place = 0;
    for ((kind, key), entry) in &old {
        match held.get(&(kind.clone(), key.clone())) {
            Some(review) => {
                assert_eq!(review["value"], entry["value"], "{review}");
                assert_eq!(review["author"], entry["author"], "{review}");
                assert!(!review["reason"].as_str().unwrap().is_empty());
            }
            None => {
                let there = new.iter().any(|((known, _), new_entry)| {
                    let same = match kind.as_str() {
                        // The text it is pinned to is the new one's.
                        "variable_name" => new_entry["value"]["name"] == entry["value"]["name"],
                        _ => new_entry["value"] == entry["value"],
                    };
                    known == kind && same
                });
                assert!(there, "{kind} {key} is lost");
                in_place += 1;
            }
        }
    }
    let counts = &reply["counts"];
    let sum = |names: [&str; 2]| {
        names
            .iter()
            .map(|name| counts[*name].as_u64().unwrap())
            .sum()
    };
    let (unmarked, marked): (u64, u64) = (
        sum(["carried", "already_there"]),
        sum(["check", "not_carried"]),
    );
    assert_eq!(in_place, unmarked, "{reply}");
    assert_eq!(held.len() as u64, marked, "{reply}");
}

#[test]
fn what_is_not_carried_has_a_review_entry() {
    for extension in PAIRS {
        let pair = Pair::named(&format!("carry-review-{extension}"), extension);
        pair.name_all();
        let (line, _) = pair.old.instruction("changed", 3);
        pair.annotate(
            &pair.old,
            &json!([
                {"kind": "address_comment", "address": line, "value": "a line"},
                {"kind": "global_name", "address": "0x3fff0", "value": "g_total"},
            ]),
        );
        let reply = pair.carry(&[]);
        nothing_is_lost(&pair, &reply);
        let review = |more: &[&str]| {
            let mut args = vec!["annotations-review", &pair.new.path];
            args.extend(more);
            pair.run(&args)
        };
        let all = review(&[]);
        let open = all["open"].as_u64().unwrap();
        assert_eq!(all["total"], open);
        // One the new release does not have is kept, without an address there.
        let rows = all["rows"].as_array().unwrap();
        let removed = rows
            .iter()
            .find(|row| row["value"] == "was_removed")
            .unwrap();
        assert_eq!(removed["old_address"], pair.old.at("removed"));
        assert!(removed["new_function"].is_null() && removed["new_key"].is_null());
        let globals = review(&["--reason", "no_use"]);
        assert_eq!(globals["total"], 1, "{globals}");
        assert_eq!(globals["rows"][0]["value"], "g_total");
        let kinds = review(&["--kind", "address_comment"]);
        assert_eq!(kinds["rows"][0]["value"], "a line", "{kinds}");
        let here = review(&["--address", &pair.new.at("box_weight")]);
        assert_eq!(here["rows"][0]["value"], "was_box_weight", "{here}");

        // The function's own answer says so, and no other's does.
        let text = |name: &str| pair.run(&["decompile", &pair.new.path, &pair.new.at(name)]);
        let shown = text("box_weight");
        assert_eq!(shown["review"]["open"], 1, "{shown}");
        assert!(
            shown["pseudocode"]
                .as_str()
                .unwrap()
                .contains("// review: 1 annotation of the old build to check here"),
            "{shown}"
        );
        let plain = text("box_area");
        assert!(plain.get("review").is_none(), "{plain}");
        assert!(!plain["pseudocode"].as_str().unwrap().contains("// review"));

        // Closed, it stays closed whatever is carried again.
        let key = here["rows"][0]["key"].as_str().unwrap();
        let closed = review(&["--close", key]);
        assert_eq!(closed["status"], "applied", "{closed}");
        assert_eq!(review(&["--close", key])["status"], "unchanged");
        assert_eq!(review(&["--close", "nothing"])["status"], "not_found");
        assert!(text("box_weight").get("review").is_none());
        let again = pair.carry(&[]);
        assert_eq!(again["status"], "unchanged", "{again}");
        assert_eq!(review(&[])["open"], open - 1);
        let closed = review(&["--state", "closed"]);
        assert_eq!(closed["total"], 1);
        assert_eq!(closed["rows"][0]["value"], "was_box_weight");
        // A name given since is a new entry to place.
        pair.annotate(
            &pair.old,
            &json!([{"kind": "function_name", "address": pair.old.at("box_weight"),
                     "value": "was_weighed"}]),
        );
        pair.carry(&[]);
        let here = review(&["--address", &pair.new.at("box_weight")]);
        assert_eq!(here["rows"][0]["value"], "was_weighed", "{here}");
        assert_eq!(here["rows"][0]["reason"], "conflict");
    }
}

#[test]
fn a_moved_member_is_said_of_the_type_and_of_what_uses_it() {
    for extension in PAIRS {
        let pair = Pair::named(&format!("carry-shift-{extension}"), extension);
        let text = "struct box { int width; int height; int weight; int limit; }; \
                    struct lid { int hinge; };";
        let reply = pair.run(&["types-define", &pair.old.path, "--c", text]);
        assert_eq!(reply["status"], "applied", "{reply}");
        for (function, signature) in [
            ("box_weight", "int weigh(struct box *p, int by)"),
            ("box_area", "int area(struct box *p)"),
            ("moved", "int moved(int a, int b)"),
        ] {
            let address = pair.old.at(function);
            let args = ["types-apply", &pair.old.path, "--address", &address];
            let reply = pair.run(&[&args[..], &["--signature", signature]].concat());
            assert_eq!(reply["status"], "applied", "{reply}");
        }
        let reply = pair.carry(&[]);
        nothing_is_lost(&pair, &reply);
        let entries = pair.entries(&pair.new);
        let old = pair.entries(&pair.old);
        // Never changed, whatever moved.
        for name in ["box", "lid"] {
            let key = ("type.struct".to_owned(), name.to_owned());
            assert_eq!(entries[&key]["value"], old[&key]["value"]);
        }
        let list = pair.run(&["annotations-review", &pair.new.path]);
        let row = |key: &str| {
            let mut rows = list["rows"].as_array().unwrap().iter();
            rows.find(|row| row["old_key"] == key)
        };
        // `weight` was at 8 and `limit` at 12; a member of 4 bytes is before
        // them now.
        let kind = row("box").unwrap_or_else(|| panic!("{list}"));
        assert_eq!(kind["reason"], "shifted_members", "{kind}");
        let shifts: Vec<_> = kind["shifts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|shift| (&shift["offset"], &shift["new_offset"]))
            .collect();
        assert_eq!(
            shifts,
            [
                (&json!("0x8"), &json!("0xc")),
                (&json!("0xc"), &json!("0x10"))
            ]
        );
        assert!(row("lid").is_none(), "{list}");
        // Its code is the same, and its type is in doubt all the same.
        let area = row(&pair.old.at("box_area")).unwrap_or_else(|| panic!("{list}"));
        assert_eq!(area["reason"], "uses_shifted_type", "{area}");
        assert_eq!(area["types"], json!(["box"]));
    }
}

#[test]
fn what_was_open_in_the_old_release_stays_open() {
    let pair = Pair::new("carry-chain", "so");
    pair.name_all();
    pair.carry(&[]);
    let document = pair.scratch.0.join("new.json");
    let document = document.to_str().unwrap();
    pair.run(&["annotations-export", &pair.new.path, "--out", document]);
    // From the second release to one that has nothing saved: the first.
    let next = Pair {
        scratch: Scratch::new("carry-chain-next"),
        old: Build::new("carry_new.so"),
        new: Build::new("carry_old.so"),
        named: false,
    };
    next.run(&["annotations-import", &next.old.path, document]);
    next.carry(&[]);
    let list = next.run(&["annotations-review", &next.new.path]);
    let rows = list["rows"].as_array().unwrap();
    let reason = |name: &str| {
        let row = rows.iter().find(|row| row["value"] == name);
        row.map(|row| row["reason"].as_str().unwrap())
    };
    // Never placed, and still to be placed.
    assert!(reason("was_removed").is_some(), "{list}");
    assert_eq!(reason("was_twin_first"), Some("ambiguous_match"));
    assert!(reason("was_box_weight").is_some());
    // Likely in the release between, and not looked at there.
    let area = rows.iter().find(|row| row["value"] == "was_box_area");
    assert_eq!(area.unwrap()["level"], "check", "{list}");
    assert_eq!(area.unwrap()["also"], "not_checked_in_the_old_build");
    let again = next.carry(&[]);
    assert_eq!(again["status"], "unchanged", "{again}");

    // The first release's name is changed, and both steps are repeated.
    pair.annotate(
        &pair.old,
        &json!([{"kind": "function_name", "address": pair.old.at("removed"),
                 "value": "was_put_out"}]),
    );
    pair.carry(&[]);
    std::fs::remove_file(document).unwrap();
    pair.run(&["annotations-export", &pair.new.path, "--out", document]);
    next.run(&["annotations-import", &next.old.path, document]);
    let reply = next.carry(&[]);
    assert_eq!(reply["status"], "applied", "{reply}");
    assert_eq!(reply["open_entries_taken_along"], 1, "{reply}");
    let list = next.run(&["annotations-review", &next.new.path]);
    let rows = list["rows"].as_array().unwrap();
    let count = |name: &str| rows.iter().filter(|row| row["value"] == name).count();
    assert_eq!(
        (count("was_put_out"), count("was_removed")),
        (1, 0),
        "{list}"
    );
    assert_eq!(next.carry(&[])["status"], "unchanged");
}

#[test]
fn a_debug_file_has_one_review_entry() {
    let pair = Pair {
        scratch: Scratch::new("carry-debug"),
        old: Build::new("carry_debug.so"),
        new: Build::new("carry_new.so"),
        named: false,
    };
    let reply = pair.run(&["types-load", &pair.old.path]);
    assert_eq!(reply["status"], "applied", "{reply}");
    pair.annotate(
        &pair.old,
        &json!([{"kind": "function_name", "address": pair.old.at("box_area"),
                 "value": "was_box_area"}]),
    );
    let reply = pair.carry(&[]);
    let given = reply["reasons"]["not_carried"]["from_debug_file"].as_u64();
    // At least a signature of each of the twelve functions and the structure.
    assert!(given.unwrap() > 12, "{reply}");
    let list = pair.run(&[
        "annotations-review",
        &pair.new.path,
        "--reason",
        "from_debug_file",
    ]);
    assert_eq!(list["total"], 1, "{list}");
    assert_eq!(list["rows"][0]["entries"].as_u64(), given);
    let types = pair.entries(&pair.new);
    let kept: Vec<_> = types
        .keys()
        .filter(|(kind, _)| kind.starts_with("type.") && kind != "type.config")
        .collect();
    assert!(kept.is_empty(), "{kept:?}");
    assert_eq!(pair.carry(&[])["status"], "unchanged");
}

/// The part of a function's name the source gives, whichever compiler
/// wrote it.
fn plain_name(name: &str) -> String {
    let at = name.find("may_").or_else(|| {
        ["pays", "waits", "walks"]
            .iter()
            .find_map(|part| name.find(part))
    });
    match at {
        Some(at) if name.starts_with(['_', '?']) => name[at..]
            .chars()
            .take_while(|letter| letter.is_ascii_lowercase() || *letter == '_')
            .collect(),
        _ => name.to_owned(),
    }
}

#[test]
fn a_function_a_number_tells_from_its_siblings_is_not_likely() {
    for extension in PAIRS {
        let pair = Pair {
            scratch: Scratch::new(&format!("carry-siblings-{extension}")),
            old: Build::new(&format!("siblings_old.{extension}")),
            new: Build::new(&format!("siblings_new.{extension}")),
            named: false,
        };
        // The compilers' own functions aside.
        let own = [
            "trim_", "mix_", "call_", "sum_", "shift_", "may_", "pays", "waits", "walks", "say",
            "note", "measure", "deliver", "entry",
        ];
        let edits: Vec<Value> = pair
            .old
            .functions
            .iter()
            .filter(|(name, _)| {
                own.iter().any(|part| plain_name(name).starts_with(part))
                    && !name.starts_with("??")
                    && !name.contains("regular")
            })
            .map(|(name, _)| {
                json!({"kind": "function_name", "address": pair.old.at(name),
                       "value": format!("was_{}", plain_name(name))})
            })
            .collect();
        assert!(edits.len() > 26, "{}", edits.len());
        pair.annotate(&pair.old, &json!(edits));
        let reply = pair.carry(&["--list", "check", "--limit", "256"]);
        assert!(reply["next_offset"].is_null(), "{reply}");
        assert_eq!(reply["counts"]["carried"], 0, "{reply}");
        let mut sure = Vec::new();
        let rows = reply["rows"].as_array().unwrap().iter();
        for row in rows.filter(|row| row["level"] == "likely") {
            let was = row["value"].as_str().unwrap().strip_prefix("was_").unwrap();
            let is = plain_name(pair.new.name_at(row["new_key"].as_str().unwrap()));
            assert_eq!(was, is, "{extension}: {row}");
            sure.push(was.to_owned());
        }
        // A number alone tells these from the others, or nothing does.
        for group in ["trim_", "mix_", "call_", "sum_", "shift_"] {
            let found = sure.iter().find(|name| name.starts_with(group));
            assert_eq!(found, None, "{extension}");
        }
        for name in ["may_sit", "may_eat", "may_leave", "may_smoke"] {
            assert!(!sure.iter().any(|sure| sure == name), "{extension} {name}");
        }
        // Their own numbers, which no size gives, tell these from the others.
        for name in ["waits", "walks"] {
            assert!(
                sure.iter().any(|sure| sure == name),
                "{extension} {name}: {sure:?}"
            );
        }
        // One slot between two such functions is no other's.
        assert!(sure.iter().any(|name| name == "may_ask"), "{extension}");
    }
}

/// Each of the functions `own` names gets a name in the old release; the names
/// that a carry calls likely on the new one, all of which are right. None is
/// carried without a mark.
fn likely(source: &str, extension: &str, own: &[&str]) -> Vec<String> {
    let pair = Pair {
        scratch: Scratch::new(&format!("carry-{source}-{extension}")),
        old: Build::new(&format!("{source}_old.{extension}")),
        new: Build::new(&format!("{source}_new.{extension}")),
        named: false,
    };
    let edits: Vec<Value> = pair
        .old
        .functions
        .keys()
        .filter(|name| own.iter().any(|part| name.starts_with(part)))
        .map(|name| {
            json!({"kind": "function_name", "address": pair.old.at(name),
                   "value": format!("was_{name}")})
        })
        .collect();
    assert!(edits.len() >= own.len(), "{edits:?}");
    pair.annotate(&pair.old, &json!(edits));
    let reply = pair.carry(&["--list", "check", "--limit", "256"]);
    assert!(reply["next_offset"].is_null(), "{reply}");
    assert_eq!(reply["counts"]["carried"], 0, "{reply}");
    let rows = reply["rows"].as_array().unwrap().iter();
    rows.filter(|row| row["level"] == "likely")
        .map(|row| {
            let was = row["value"].as_str().unwrap().strip_prefix("was_").unwrap();
            let is = pair.new.name_at(row["new_key"].as_str().unwrap());
            assert_eq!(was, is, "{extension}: {row}");
            was.to_owned()
        })
        .collect()
}

#[test]
fn a_function_with_the_code_another_one_had_is_not_likely() {
    let own = [
        "room_", "left_", "ring_", "read_", "crumb_", "greet", "leave", "fetch",
    ];
    for extension in PAIRS {
        let sure = likely("swaps", extension, &own);
        // Whatever instructions the compiler chose, a number tells these.
        for group in ["room_", "left_", "ring_", "read_", "crumb_"] {
            let found = sure.iter().find(|name| name.starts_with(group));
            assert_eq!(found, None, "{extension}");
        }
        // Numbers no size gives tell these.
        for name in ["greet", "leave"] {
            assert!(sure.iter().any(|sure| sure == name), "{extension} {name}");
        }
    }
}

#[test]
fn what_marked_functions_prove_is_likely_and_can_be_closed_together() {
    for extension in PAIRS {
        let pair = Pair {
            scratch: Scratch::new(&format!("carry-likely-{extension}")),
            old: Build::new(&format!("likely_old.{extension}")),
            new: Build::new(&format!("likely_new.{extension}")),
            named: false,
        };
        pair.name_all();
        let elsewhere = format!("as {} does", pair.old.at("sweep"));
        pair.annotate(
            &pair.old,
            &json!([
                {"kind": "function_comment", "address": pair.old.at("count_torn"), "value": elsewhere},
                {"kind": "function_comment", "address": pair.old.at("count_lost"), "value": "slow"},
            ]),
        );
        let reply = pair.carry(&["--limit", "256"]);
        // The code of the caller is the same, but the diff does not prove that
        // all it refers to is: it is marked, and so is all that only it proves.
        assert_eq!(reply["counts"]["carried"], 0, "{reply}");
        assert_eq!(reply["check_levels"], json!({"likely": 3, "check": 3}));
        let row = |value: &str| {
            let mut rows = reply["rows"].as_array().unwrap().iter();
            rows.find(|row| row["value"] == value).unwrap().clone()
        };
        for name in ["count_torn", "count_lost"] {
            let row = row(&format!("was_{name}"));
            assert_eq!(row["new_key"], pair.new.at(name), "{row}");
            assert_eq!(row["level"], "likely", "{row}");
        }
        assert_eq!(row("slow")["level"], "likely");
        assert_eq!(row("was_sweep")["level"], "check");
        assert_eq!(row("was_mend")["level"], "check");
        // A second reason to look at it.
        assert_eq!(row(&elsewhere)["level"], "check");
        assert_eq!(row(&elsewhere)["also"], "text_names_an_old_address");

        let review = |more: &[&str]| {
            let mut args = vec!["annotations-review", &pair.new.path];
            args.extend(more);
            pair.run(&args)
        };
        let values = |more: &[&str]| {
            let reply = review(more);
            let rows = reply["rows"].as_array().unwrap().iter();
            let mut values: Vec<String> = rows
                .map(|row| row["value"].as_str().unwrap().to_owned())
                .collect();
            values.sort();
            values
        };
        let list = review(&["--reason", "function_changed"]);
        assert_eq!(list["open_levels"], json!({"likely": 3, "check": 3}));
        assert_eq!(list["levels"], json!({"likely": 0, "check": 1}));
        let likely = ["slow", "was_count_lost", "was_count_torn"];
        assert_eq!(values(&["--level", "likely"]), likely);
        let check = [elsewhere.as_str(), "was_mend", "was_sweep"];
        assert_eq!(values(&["--level", "check"]), check);
        let shown = pair.run(&["decompile", &pair.new.path, &pair.new.at("count_torn")]);
        assert_eq!(shown["review"]["levels"], json!({"likely": 1, "check": 1}));
        let text = shown["pseudocode"].as_str().unwrap();
        assert!(text.contains("(1 likely, 1 check)"), "{text}");

        // One was looked at. The others go together, and come back together.
        let list = review(&[
            "--address",
            &pair.new.at("count_lost"),
            "--kind",
            "function_name",
        ]);
        review(&["--close", list["rows"][0]["key"].as_str().unwrap()]);
        let old = reply["old"]["binary_id"].as_str().unwrap();
        let none = review(&["--close-likely", &"0".repeat(64)]);
        assert_eq!(none["status"], "not_found", "{none}");
        let closed = review(&["--close-likely", old]);
        assert_eq!(closed["status"], "applied", "{closed}");
        assert_eq!(
            (&closed["closed"], &closed["still_open"]),
            (&json!(2), &json!(3))
        );
        assert_eq!(closed["revision"], list["revision"].as_u64().unwrap() + 2);
        assert_eq!(values(&[]), check);
        assert_eq!(review(&["--close-likely", old])["status"], "unchanged");
        assert_eq!(pair.carry(&[])["status"], "unchanged");
        let revision = closed["revision"].to_string();
        let opened = review(&["--reopen-likely", &revision]);
        assert_eq!(opened["reopened"], 2, "{opened}");
        assert_eq!(values(&["--level", "likely"]), ["slow", "was_count_torn"]);
        assert_eq!(values(&["--state", "closed"]), ["was_count_lost"]);
        assert_eq!(
            review(&["--reopen-likely", &revision])["status"],
            "unchanged"
        );

        // An entry that does not say its level is to be looked at.
        let path = pair.scratch.0.join("new.json");
        let path = path.to_str().unwrap();
        pair.run(&["annotations-export", &pair.new.path, "--out", path]);
        let mut document: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        for entry in document["entries"].as_array_mut().unwrap() {
            if entry["kind"] == "carry.review" {
                entry["value"].as_object_mut().unwrap().remove("level");
            }
        }
        std::fs::write(path, document.to_string()).unwrap();
        let store = pair.scratch.0.join("earlier");
        zword(&store, &["annotations-import", &pair.new.path, path]);
        let list = zword(&store, &["annotations-review", &pair.new.path]);
        assert_eq!(list["open_levels"], json!({"likely": 0, "check": 5}));
        let args = ["annotations-review", &pair.new.path, "--close-likely", old];
        assert_eq!(zword(&store, &args)["status"], "unchanged");
    }
}

#[test]
fn what_is_answered_in_the_release_between_is_answered_in_the_next() {
    let pair = Pair::named("carry-three", "so");
    let last = Build::new("carry_debug.so");
    let name = |build: &Build, function: &str, value: &str| {
        pair.annotate(
            build,
            &json!([{"kind": "function_name", "address": build.at(function), "value": value}]),
        );
    };
    let onward = || {
        let args = ["annotations-carry", &pair.new.path, &last.path];
        pair.run(&args)
    };
    // The state of the entries of the last release about each of the names.
    let review = |build: &Build, value: &str| -> Option<Value> {
        let list = pair.run(&["annotations-review", &build.path, "--state", "all"]);
        let mut rows = list["rows"].as_array().unwrap().iter();
        rows.find(|row| row["value"] == value).cloned()
    };
    // Of an entry of the first release, which came by the one between.
    let state = |value: &str| {
        let row = review(&last, value).filter(|row| row["through"].is_string());
        row.map(|row| row["state"].clone())
    };
    // One name is of another function in the release between, and one is of a
    // function that is gone.
    name(&pair.new, "moved", "taken");
    name(&pair.old, "box_area", "taken");
    name(&pair.old, "removed", "was_removed");
    pair.carry(&[]);
    onward();
    assert_eq!(state("taken"), Some(json!("open")));
    assert_eq!(state("was_removed"), Some(json!("open")));

    // The first gets a name that is free and has its place, the second is
    // looked at.
    name(&pair.old, "box_area", "was_box_area");
    let reply = pair.carry(&["--list", "carried"]);
    assert_eq!(reply["rows"][0]["value"], "was_box_area", "{reply}");
    let removed = review(&pair.new, "was_removed").unwrap();
    let close = |build: &Build, action: &str| {
        let key = removed["key"].as_str().unwrap();
        pair.run(&["annotations-review", &build.path, action, key]);
    };
    close(&pair.new, "--close");
    let reply = onward();
    assert_eq!(reply["entries_answered_in_the_old_build"], 2, "{reply}");
    assert_eq!(state("taken"), None);
    assert_eq!(state("was_removed"), Some(json!("closed")));
    assert_eq!(onward()["status"], "unchanged");
    // Opened again in the release between, it is open in both.
    close(&pair.new, "--reopen");
    assert_eq!(onward()["status"], "applied");
    assert_eq!(state("was_removed"), Some(json!("open")));
    close(&pair.new, "--close");
    onward();
    assert_eq!(state("was_removed"), Some(json!("closed")));
    // Opened again there, it stays open.
    close(&last, "--reopen");
    assert_eq!(onward()["status"], "unchanged");
    assert_eq!(state("was_removed"), Some(json!("open")));
}

#[test]
fn what_is_opened_again_in_the_release_between_is_marked_in_the_next() {
    let mut pair = Pair::new("carry-reopened", "so");
    let last = Build::new("carry_debug.so");
    pair.annotate(
        &pair.old,
        &json!([{"kind": "function_name", "address": pair.old.at("box_area"),
                 "value": "was_box_area"}]),
    );
    // Without names the first step is likely, and with them the second is sure.
    let old = pair.carry(&[])["old"]["binary_id"].clone();
    pair.named = true;
    let onward = || pair.run(&["annotations-carry", &pair.new.path, &last.path]);
    let review = |build: &Build, more: &[&str]| {
        pair.run(&[&["annotations-review", &build.path], more].concat())
    };
    let between = |close: bool, revision: &str| {
        let reply = match close {
            true => review(&pair.new, &["--close-likely", old.as_str().unwrap()]),
            false => review(&pair.new, &["--reopen-likely", revision]),
        };
        assert_eq!(reply["status"], "applied", "{reply}");
        reply["revision"].to_string()
    };
    let revision = between(true, "");
    assert_eq!(onward()["counts"]["carried"], 1);
    assert_eq!(review(&last, &[])["open"], 0);

    between(false, &revision);
    let reply = onward();
    assert_eq!(reply["status"], "applied", "{reply}");
    assert_eq!(reply["check_levels"], json!({"likely": 0, "check": 1}));
    let list = review(&last, &[]);
    assert_eq!(list["rows"][0]["reason"], "not_checked_in_the_old_build");
    assert_eq!(list["rows"][0]["new_key"], last.at("box_area"));
    assert_eq!(onward()["status"], "unchanged");

    // Closed in the last one, it stays closed until it is opened once more.
    let key = list["rows"][0]["key"].as_str().unwrap();
    review(&last, &["--close", key]);
    assert_eq!(onward()["status"], "unchanged");
    assert_eq!(review(&last, &[])["open"], 0);
    let revision = between(true, "");
    onward();
    assert_eq!(review(&last, &[])["open"], 0);
    between(false, &revision);
    onward();
    assert_eq!(review(&last, &[])["open"], 1);
    assert_eq!(onward()["status"], "unchanged");
}

#[test]
fn code_callees_and_callers_never_carry_a_name_unmarked() {
    let places = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/carry/numbers.txt");
    let places = std::fs::read_to_string(places).unwrap();
    for extension in PAIRS {
        let mut pair = Pair {
            scratch: Scratch::new(&format!("carry-numbers-{extension}")),
            old: Build::new(&format!("numbers_old.{extension}")),
            new: Build::new(&format!("numbers_new.{extension}")),
            named: true,
        };
        // What the files name, and what they do not.
        let exported: Vec<String> = pair.old.functions.keys().cloned().collect();
        assert_eq!(exported.len(), 9, "{exported:?}");
        let mut hidden = Vec::new();
        for line in places.lines() {
            let [file, name, address] = line.split(' ').collect::<Vec<_>>()[..] else {
                panic!("{line}");
            };
            let address = u64::from_str_radix(&address[2..], 16).unwrap();
            for (which, build) in [("old", &mut pair.old), ("new", &mut pair.new)] {
                if file == format!("numbers_{which}.{extension}") {
                    build.functions.insert(name.to_owned(), address);
                    if which == "old" && name != "block_depth" {
                        hidden.push(name.to_owned());
                    }
                }
            }
        }
        assert_eq!(hidden.len(), 7, "{hidden:?}");
        let edits: Vec<Value> = exported
            .iter()
            .chain(&hidden)
            .map(|name| {
                json!({"kind": "function_name", "address": pair.old.at(name),
                       "value": format!("was_{name}")})
            })
            .collect();
        pair.annotate(&pair.old, &json!(edits));
        let sure = pair.rows("carried");
        assert!(sure.contains_key("was_use_block"), "{sure:?}");
        for (name, row) in &sure {
            let name = name.strip_prefix("was_").unwrap();
            assert!(exported.iter().any(|known| known == name), "{row}");
            assert_eq!(row["new_key"], pair.new.at(name));
        }
        let checked = pair.rows("check");
        // The one that takes the address of the callback, and those that
        // called the score, refer to something else now.
        let against: &[&str] = match extension {
            "so" => &["audio_release"],
            _ => &["audio_release", "actor_score"],
        };
        for name in against {
            if let Some(row) = checked.get(&format!("was_{name}")) {
                assert_eq!(row["level"], "check", "{extension} {row}");
            }
        }
    }
}

#[test]
fn a_name_another_function_can_get_carries_none_unmarked() {
    // What the source gives to other files, each once.
    let global = [
        "sort_items",
        "sort_stock",
        "sort_menu",
        "add_option",
        "add_hook",
        "register_options",
        "install_hooks",
        "area",
        "keep",
        "run_kept",
        "start_4",
        "start_5",
        "start_6",
        "get_4",
        "get_5",
        "get_6",
    ];
    let unnamed = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/carry/names.txt");
    let unnamed = std::fs::read_to_string(unnamed).unwrap();
    for extension in PAIRS {
        let pair = Pair {
            scratch: Scratch::new(&format!("carry-names-{extension}")),
            old: Build::new(&format!("names_old.{extension}")),
            new: Build::new(&format!("names_new.{extension}")),
            named: true,
        };
        let identifier = |name: &str| {
            let name = name.trim_start_matches("_Z").trim_start_matches('?');
            let name = name.trim_start_matches(|c: char| c.is_ascii_digit());
            let known = global.iter().filter(|known| {
                name.strip_prefix(**known).is_some_and(|rest| {
                    !rest.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '_' | '.'))
                })
            });
            known.max_by_key(|known| known.len()).copied()
        };
        // Every function of the source, whether or not the file names it.
        let mut addresses: BTreeSet<String> = pair
            .old
            .functions
            .keys()
            .map(|name| pair.old.at(name))
            .collect();
        for line in unnamed.lines() {
            let (file, address) = line.split_once(' ').unwrap();
            if file == format!("names_old.{extension}") {
                assert!(addresses.insert(address.to_owned()), "{line}");
            }
        }
        assert!(addresses.len() > 18, "{addresses:?}");
        let edits: Vec<Value> = addresses
            .iter()
            .map(|address| {
                json!({"kind": "function_name", "address": address,
                       "value": format!("was_{address}")})
            })
            .collect();
        pair.annotate(&pair.old, &json!(edits));

        let sure = pair.rows("carried");
        let mut found = Vec::new();
        for (value, row) in &sure {
            let old = value.strip_prefix("was_").unwrap();
            let new = row["new_key"].as_str().unwrap();
            // An import's stub has the import's name.
            if !pair
                .old
                .functions
                .keys()
                .any(|name| pair.old.at(name) == old)
            {
                assert_eq!(extension, "so", "{row}");
                continue;
            }
            // The library's own, of one name in every program.
            if pair.old.name_at(old).starts_with("_ZNSt14_Function_baseD") {
                continue;
            }
            let name = identifier(pair.old.name_at(old));
            assert!(name.is_some(), "{extension} {row}");
            assert_eq!(name, identifier(pair.new.name_at(new)), "{row}");
            found.extend(name);
        }
        for name in ["area", "add_option", "keep", "sort_items"] {
            assert!(found.contains(&name), "{extension} {name}: {found:?}");
        }
        if extension != "so" {
            continue;
        }
        // The names the compiler makes and those of static functions are
        // the same in both, and carry with a mark.
        let checked = pair.rows("check");
        let marked = |part: &str| {
            let named = pair.old.functions.iter();
            let marked = named.filter(|(name, _)| name.contains(part) && !name.contains("cold"));
            let marked = marked.map(|(_, address)| &checked[&format!("was_0x{address:x}")]);
            marked.cloned().collect::<Vec<Value>>()
        };
        for (part, count) in [
            ("resetv.lto_priv.", 3),
            ("compare", 1),
            ("register_optionsvENUl", 2),
            ("_M_invoke", 2),
            ("set_fieldIL5Field", 2),
            ("_Z7set_keyIX", 2),
            ("_Z5clearRA5_i", 1),
        ] {
            let rows = marked(part);
            assert!(rows.len() >= count, "{part}: {rows:?}");
            for row in rows {
                assert_eq!(row["match"]["class"], "identical", "{part} {row}");
            }
        }
    }
}

/// Where the variables and virtual tables of `globals.cpp` are in a build, by
/// the names of the source: the files do not say it.
fn variables(build: &str) -> BTreeMap<String, String> {
    let list = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/carry/globals.txt");
    let list = std::fs::read_to_string(list).unwrap();
    let rows = list.lines().map(|line| line.split_whitespace());
    rows.filter_map(|mut row| {
        let (file, name, address) = (row.next()?, row.next()?, row.next()?);
        (file == build).then(|| (name.to_owned(), address.to_owned()))
    })
    .collect()
}

/// Name the variables of the old release, and carry them: each with how sure
/// it must be, and why.
fn variables_become(library: &str, extension: &str, expected: &[(&str, &str, &str)]) {
    let [old, new] = ["old", "new"].map(|release| format!("{library}_{release}.{extension}"));
    let pair = Pair {
        scratch: Scratch::new(&format!("carry-{library}-{extension}")),
        old: Build::new(&old),
        new: Build::new(&new),
        named: true,
    };
    let (olds, news) = (variables(&old), variables(&new));
    let edits: Vec<Value> = expected
        .iter()
        .map(|(name, ..)| {
            json!({"kind": "global_name", "address": olds[*name], "value": format!("was_{name}")})
        })
        .collect();
    pair.annotate(&pair.old, &json!(edits));
    let mut found = BTreeMap::new();
    for outcome in ["carried", "check", "not_carried"] {
        for (name, row) in pair.rows(outcome) {
            let level = row["level"].as_str().unwrap_or(outcome).to_owned();
            let reason = row["reason"].as_str().unwrap_or("").to_owned();
            found.insert(name, (level, reason, row));
        }
    }
    for (name, level, reason) in expected {
        let (is, why, row) = &found[&format!("was_{name}")];
        assert_eq!(
            (is.as_str(), why.as_str()),
            (*level, *reason),
            "{name}: {row}"
        );
        // Where nothing speaks against the place, it is the right one.
        if !["uses_disagree", "order_changed", "no_use"].contains(reason) {
            assert_eq!(row["new_key"], news[*name], "{extension} {name}: {row}");
        }
    }
    // What is written holds together: no two of them come to one place.
    assert_eq!(pair.carry(&[])["status"], "applied");
}

#[test]
fn a_variable_is_where_the_code_that_uses_it_says() {
    for extension in PAIRS {
        let taken = if extension == "so" {
            "class_table_changed"
        } else {
            "only_address_taken"
        };
        variables_become(
            "globals",
            extension,
            &[
                ("plain_level", "likely", "proven_by_uses"),
                ("split_limit", "not_carried", "uses_disagree"),
                ("join_left", "not_carried", "uses_disagree"),
                ("join_right", "not_carried", "uses_disagree"),
                ("swap_first", "check", "order_changed"),
                ("swap_second", "check", "order_changed"),
                ("index_table", "check", "only_address_taken"),
                ("grown_panel", "likely", "proven_by_uses"),
                ("gone_count", "not_carried", "no_use"),
                ("moved_mark", "not_carried", "no_use"),
                ("ring_first", "check", "order_changed"),
                ("ring_second", "check", "order_changed"),
                // Two changed functions still use the old one.
                ("kept_shots", "check", "uses_disagree"),
                // The code takes the address of the slots, where the table of
                // the DLL starts. That of the library goes to the table of a
                // class with a name through the global offset table, and only
                // the class says where that of the other one is.
                if extension == "so" {
                    ("Twin", "likely", "proven_by_uses")
                } else {
                    ("Twin", "check", taken)
                },
                ("Hidden", "check", taken),
                ("Tree", "check", "class_table_changed"),
                // Its name and its one table tell the class, whatever became of
                // the code of its functions.
                ("Drum", "likely", "proven_by_class"),
                // The code of the library goes to its tables through the global
                // offset table; that of the DLL never does.
                if extension == "so" {
                    ("Lamp", "likely", "proven_by_class")
                } else {
                    ("Lamp", "not_carried", "no_use")
                },
                if extension == "so" {
                    ("Horn", "likely", "proven_by_uses")
                } else {
                    ("Horn", "not_carried", "no_use")
                },
            ],
        );
    }
}

#[test]
fn a_variable_with_a_name_of_its_own_needs_a_use_that_agrees() {
    for extension in PAIRS {
        variables_become(
            "globals_named",
            extension,
            &[
                ("own_speed", "carried", ""),
                ("own_here", "check", "uses_disagree"),
                ("own_there", "check", "uses_disagree"),
                ("own_idle", "likely", "name_without_use"),
                // Only a symbol has a size.
                if extension == "so" {
                    ("own_grown", "check", "global_changed")
                } else {
                    ("own_grown", "carried", "")
                },
            ],
        );
    }
}

#[test]
fn a_type_of_a_variable_needs_a_size_that_the_files_show() {
    for (extension, speed, grown) in [
        ("so", (None, None), (Some("check"), Some("global_changed"))),
        // An export of a DLL has no size.
        (
            "dll",
            (Some("likely"), Some("size_not_shown")),
            (Some("likely"), Some("size_not_shown")),
        ),
    ] {
        let [old, new] = ["old", "new"].map(|at| format!("globals_named_{at}.{extension}"));
        let pair = Pair {
            scratch: Scratch::new(&format!("carry-global-size-{extension}")),
            old: Build::new(&old),
            new: Build::new(&new),
            named: true,
        };
        let (olds, news) = (variables(&old), variables(&new));
        for (name, ty) in [("own_speed", "int"), ("own_grown", "int[2]")] {
            let args = ["types-apply", &pair.old.path, "--address", &olds[name]];
            let reply = pair.run(&[&args[..], &["--global", "--type", ty]].concat());
            assert_eq!(reply["status"], "applied", "{reply}");
        }
        let mut rows = pair.carry(&["--dry-run", "--list", "carried"])["rows"].clone();
        let rows = rows.as_array_mut().unwrap();
        let check = pair.carry(&["--dry-run", "--list", "check"]);
        rows.extend(check["rows"].as_array().unwrap().iter().cloned());
        for (name, (level, reason)) in [("own_speed", speed), ("own_grown", grown)] {
            let row = rows.iter().find(|row| row["key"] == olds[name]).unwrap();
            assert_eq!(row["new_key"], news[name], "{row}");
            assert_eq!(row["level"].as_str(), level, "{row}");
            assert_eq!(row["reason"].as_str(), reason, "{row}");
        }
    }
}

#[test]
fn a_type_of_a_variable_whose_members_moved_needs_a_look() {
    let pair = Pair {
        scratch: Scratch::new("carry-global-type"),
        old: Build::new("globals_old.so"),
        new: Build::new("globals_new.so"),
        named: true,
    };
    let (olds, news) = (variables("globals_old.so"), variables("globals_new.so"));
    let text = "struct Panel { int wide; int high; int tone; int tint; };";
    let reply = pair.run(&["types-define", &pair.old.path, "--c", text]);
    assert_eq!(reply["status"], "applied", "{reply}");
    let set = |name: &str, ty: &str| {
        let mut args = vec!["types-apply", &pair.old.path, "--address"];
        args.extend([olds[name].as_str(), "--global", "--type", ty]);
        let reply = pair.run(&args);
        assert_eq!(reply["status"], "applied", "{reply}");
    };
    set("grown_panel", "struct Panel");
    set("plain_level", "int");
    let reply = pair.carry(&["--list", "check"]);
    let row = |name: &str| {
        let rows = reply["rows"].as_array().unwrap();
        let mut rows = rows.iter().filter(|row| row["key"] == olds[name]);
        rows.next()
            .unwrap_or_else(|| panic!("{name}: {reply}"))
            .clone()
    };
    let grown = row("grown_panel");
    assert_eq!(grown["new_key"], news["grown_panel"], "{grown}");
    assert_eq!(grown["level"], "check", "{grown}");
    assert_eq!(grown["also"], "shifted_members", "{grown}");
    // The third member is the fourth in the new release.
    assert_eq!(grown["shifts"][0]["offset"], "0x8", "{grown}");
    assert_eq!(grown["shifts"][0]["new_offset"], "0xc", "{grown}");
    let plain = row("plain_level");
    assert_eq!(plain["new_key"], news["plain_level"], "{plain}");
    assert_eq!(plain["level"], "likely", "{plain}");
}

#[test]
fn a_stated_call_goes_as_far_as_the_weaker_of_call_and_function() {
    let pair = Pair {
        scratch: Scratch::new("carry-call-target"),
        old: Build::new("globals_old.so"),
        new: Build::new("globals_new.so"),
        named: true,
    };
    // The only call of each function goes through a virtual table.
    let call = |build: &Build, name: &str| {
        let file = object::File::parse(&*build.bytes).unwrap();
        let start = build.functions[name];
        let code = file
            .sections()
            .find_map(|section| section.data_range(start, 64).ok().flatten())
            .unwrap();
        let mut code = Decoder::with_ip(64, code, start, DecoderOptions::NONE).into_iter();
        let call = code.find(|code| code.mnemonic() == iced_x86::Mnemonic::Call);
        format!("0x{:x}", call.unwrap().ip())
    };
    let stated = [
        ("use_lamp", "_ZN4Lamp4fadeEi"),
        ("use_horn", "_ZN4Horn4restEi"),
        // This one calls what took the slot.
        ("ask_horn", "_ZN4Horn4blowEi"),
        ("dim_lamp", "retired"),
    ];
    let edits: Vec<Value> = stated
        .iter()
        .map(|(caller, target)| {
            json!({"kind": "call_target", "address": call(&pair.old, caller),
                   "value": pair.old.at(target)})
        })
        .collect();
    pair.annotate(&pair.old, &json!(edits));
    let rows = |outcome: &str| {
        let reply = pair.carry(&["--dry-run", "--list", outcome]);
        let rows = reply["rows"].as_array().unwrap().clone();
        rows.into_iter()
            .map(|row| (row["key"].as_str().unwrap().to_owned(), row))
            .collect::<BTreeMap<String, Value>>()
    };
    let (carried, check, left) = (rows("carried"), rows("check"), rows("not_carried"));
    let of = |rows: &BTreeMap<String, Value>, caller: &str| {
        let row = rows.get(&call(&pair.old, caller));
        row.unwrap_or_else(|| panic!("{caller}: {rows:?}")).clone()
    };
    let lamp = of(&carried, "use_lamp");
    assert_eq!(lamp["new_key"], call(&pair.new, "use_lamp"), "{lamp}");
    assert_eq!(lamp["new_value"], pair.new.at("_ZN4Lamp4fadeEi"), "{lamp}");
    // Another slot is another instruction.
    let horn = of(&left, "use_horn");
    assert_eq!(horn["reason"], "function_changed", "{horn}");
    let asked = of(&check, "ask_horn");
    assert_eq!(asked["reason"], "call_target_moved_in_table", "{asked}");
    let gone = of(&left, "dim_lamp");
    assert_eq!(gone["reason"], "call_target_not_carried", "{gone}");

    // What is saved is the function of the new release, in its own words.
    pair.carry(&[]);
    let entries = pair.entries(&pair.new);
    let key = ("call_target".to_owned(), call(&pair.new, "use_lamp"));
    assert_eq!(entries[&key]["value"], pair.new.at("_ZN4Lamp4fadeEi"));
}

#[test]
fn the_size_of_a_table_is_carried_where_the_table_is_the_same() {
    let pair = Pair {
        scratch: Scratch::new("carry-table-size"),
        old: Build::new("globals_old.so"),
        new: Build::new("globals_new.so"),
        named: true,
    };
    let (olds, news) = (variables("globals_old.so"), variables("globals_new.so"));
    // The offset to the top, the type information and two functions.
    let edits = json!([
        {"kind": "vtable_size", "address": olds["Lamp"], "value": {"name": "_ZTV4Lamp", "size": 32}},
        {"kind": "vtable_size", "address": olds["Horn"], "value": {"name": "_ZTV4Horn", "size": 32}},
    ]);
    pair.annotate(&pair.old, &edits);
    let reply = pair.carry(&["--list", "check"]);
    let row = &reply["rows"][0];
    assert_eq!(reply["counts"]["check"], 1, "{reply}");
    assert_eq!(row["key"], olds["Lamp"], "{row}");
    assert_eq!(row["new_key"], news["Lamp"], "{row}");
    assert_eq!(row["reason"], "proven_by_class", "{row}");
    let reply = pair.carry(&["--list", "not_carried"]);
    assert_eq!(reply["rows"][0]["key"], olds["Horn"], "{reply}");
    assert_eq!(reply["rows"][0]["reason"], "class_table_changed", "{reply}");
}
