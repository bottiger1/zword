//! `zword annotations-carry`: what was saved about one release of a program,
//! at the next one (`tests/fixtures/carry`, by gcc and by MSVC). Where each
//! function is in either release comes from the symbols and exports, which
//! the calls are told not to match by.

mod common;

use std::{collections::BTreeMap, path::Path, process::Command};

use common::Scratch;
use iced_x86::{Decoder, DecoderOptions};
use object::{ExportTarget, NameOrOrdinal, Object, ObjectSection, ObjectSymbol};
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
}

impl Pair {
    fn new(name: &str, extension: &str) -> Self {
        Self {
            scratch: Scratch::new(name),
            old: Build::new(&format!("carry_old.{extension}")),
            new: Build::new(&format!("carry_new.{extension}")),
        }
    }

    fn run(&self, args: &[&str]) -> Value {
        zword(&self.scratch.0.join("store"), args)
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
        let mut args = vec![
            "annotations-carry",
            &self.old.path,
            &self.new.path,
            "--no-names",
        ];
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
        // code, the others by the text each names.
        for name in ["was_box_area", "was_text_first", "was_text_second"] {
            assert!(carried.contains(&name.to_owned()), "{name}: {carried:?}");
            assert_eq!(reason(name), None, "{extension}");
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
        let pair = Pair::new(&format!("carry-again-{extension}"), extension);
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
        let pair = Pair::new(&format!("carry-kept-{extension}"), extension);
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

#[test]
fn a_type_that_differs_is_kept() {
    let pair = Pair::new("carry-types", "so");
    let define = |build: &Build, text: &str| {
        let reply = pair.run(&["types-define", &build.path, "--c", text]);
        assert_eq!(reply["status"], "applied", "{reply}");
    };
    define(
        &pair.old,
        "struct box { int width; int height; }; struct lid { int hinge; };",
    );
    define(
        &pair.new,
        "struct box { int width; int height; int depth; };",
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
    pair.carry(&[]);
    let entries = pair.entries(&pair.new);
    let has = |kind: &str, key: String| entries.contains_key(&(kind.to_owned(), key));
    assert!(has("type.struct", "lid".to_owned()));
    assert!(has("type.function_signature", pair.new.at("box_area")));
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
fn a_function_a_number_tells_from_its_siblings_is_never_carried_unmarked() {
    for extension in PAIRS {
        let pair = Pair {
            scratch: Scratch::new(&format!("carry-siblings-{extension}")),
            old: Build::new(&format!("siblings_old.{extension}")),
            new: Build::new(&format!("siblings_new.{extension}")),
        };
        // The compilers' own functions aside.
        let own = [
            "trim_", "mix_", "call_", "sum_", "shift_", "may_", "pays", "waits", "walks", "note",
            "measure", "deliver", "entry",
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
        let reply = pair.carry(&["--list", "carried", "--limit", "256"]);
        assert!(reply["next_offset"].is_null(), "{reply}");
        let mut sure = Vec::new();
        for row in reply["rows"].as_array().unwrap() {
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
        // Their own code tells these from the others.
        for name in ["measure", "pays", "waits"] {
            assert!(
                sure.iter().any(|sure| sure == name),
                "{extension} {name}: {sure:?}"
            );
        }
        // One slot between two such functions is no other's.
        assert!(sure.iter().any(|name| name == "may_ask"), "{extension}");
    }
}
