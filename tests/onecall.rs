//! The one-call agent tools through the `zword` binary, each from an empty
//! store and given only a file path, and the run-to-completion sweep.
//!
//! Expected addresses, sizes, and call sites are the literals documented in
//! `common/onecall_fixtures.rs` and `common/native_fixtures.rs`. They are
//! derived from the hand-assembled bytes, not from the tool's output.

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Command, Stdio},
};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

#[path = "common/native_fixtures.rs"]
mod fixtures;
#[path = "common/onecall_fixtures.rs"]
mod onecall_fixtures;

/// The commands whose answers have a brief and a full form.
const SHAPED: [&str; 7] = [
    "find-function",
    "function-at",
    "decompile",
    "xrefs",
    "callers",
    "callees",
    "find-string",
];

/// Run one command against `store`. Returns success and the JSON it printed.
/// A one-call command prints its full answer unless `args` name a detail:
/// these tests check provenance the brief default leaves out.
fn zword(store: &Path, args: &[&str]) -> (bool, Value) {
    let full = SHAPED.contains(&args[0]) && !args.contains(&"--detail");
    zword_as(store, args, full)
}

/// As `zword`, adding `--detail full` only when `full` is set.
fn zword_as(store: &Path, args: &[&str], full: bool) -> (bool, Value) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_zword"));
    command.args(args);
    if full {
        command.args(["--detail", "full"]);
    }
    let output = command
        .arg("--store")
        .arg(store)
        .output()
        .expect("running zword");
    let stdout = String::from_utf8_lossy(&output.stdout);
    if stdout.trim().is_empty() {
        return (output.status.success(), Value::Null);
    }
    let value = serde_json::from_str(stdout.trim()).unwrap_or_else(|error| {
        panic!(
            "{args:?} printed invalid JSON ({error}): {stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        )
    });
    (output.status.success(), value)
}

fn ok(store: &Path, args: &[&str]) -> Value {
    let (success, value) = zword(store, args);
    assert!(success, "{args:?} failed: {value}");
    value
}

/// A fixture file and an empty store beside it.
struct Cold {
    scratch: fixtures::Scratch,
    path: String,
    binary_id: String,
}

impl Cold {
    fn new(name: &str, bytes: &[u8]) -> Self {
        let scratch = fixtures::Scratch::new(name);
        let path = fixtures::write(&scratch.0, bytes);
        Self {
            path: path.to_str().unwrap().to_owned(),
            binary_id: format!("{:x}", Sha256::digest(bytes)),
            scratch,
        }
    }

    fn store(&self, name: &str) -> std::path::PathBuf {
        self.scratch.0.join(name)
    }

    /// Run a one-call command with the file path on a store of its own, so
    /// every task is answered from a cold store.
    fn cold(&self, command: &str, args: &[&str]) -> Value {
        let store = self.store(&format!(
            "store-{command}-{}",
            args.join("-").replace(['/', '\\', ':', ' '], "_")
        ));
        assert!(!store.exists(), "the store must be cold");
        let mut all = vec![command, self.path.as_str()];
        all.extend_from_slice(args);
        let result = ok(&store, &all);
        assert_eq!(result["binary_id"], self.binary_id.as_str(), "{result}");
        assert_eq!(result["input"]["imported"], true, "{result}");
        assert_eq!(result["input"]["path_check"], "full_digest");
        result
    }
}

#[test]
fn explicit_import_reuses_a_verified_snapshot_without_another_staging_copy() {
    let cold = Cold::new("cli-repeat-import", &fixtures::elf64_code(&[0xc3]));
    let store = cold.store("store");
    let first = ok(&store, &["import", &cold.path]);
    assert_eq!(first["binary_id"], cold.binary_id);
    let stored = first["path"].as_str().unwrap();
    assert_eq!(fs::read(stored).unwrap(), fs::read(&cold.path).unwrap());

    // A repeat request must verify and reuse the existing object. If it
    // tries to stage a second copy, the non-directory staging path fails.
    fs::remove_dir(store.join("staging")).unwrap();
    fs::write(store.join("staging"), b"unavailable").unwrap();
    let repeated = ok(&store, &["import", &cold.path]);
    assert_eq!(repeated["binary_id"], first["binary_id"]);
    assert_eq!(repeated["path"], first["path"]);
    assert_eq!(repeated["size"], first["size"]);
    assert_eq!(fs::read(stored).unwrap(), fs::read(&cold.path).unwrap());
}

fn settled(result: &Value) {
    let status = result["status"].as_str().unwrap();
    assert!(
        matches!(status, "complete" | "partial"),
        "expected an answer, not {status}: {result}"
    );
}

#[test]
fn six_tasks_answer_in_one_call_from_a_cold_store_on_elf() {
    let cold = Cold::new("onecall-elf", &onecall_fixtures::elf(fixtures::elf64()));

    // 1. Function by name: exact, an import with its thunk, and demangled.
    let found = cold.cold("find-function", &["main"]);
    settled(&found);
    assert_eq!(found["total"], 1);
    assert_eq!(found["match"], "exact");
    let main = &found["matches"][0];
    assert_eq!(main["name"], "main");
    assert_eq!(main["kind"], "function");
    assert_eq!(main["address"], "0x400100");
    assert_eq!(main["end"], "0x40010d");
    assert_eq!(main["size"], 13);
    assert_eq!(main["extent"], "declared");
    // The symbol table names it: an observed name, and the row says so.
    assert_eq!(main["named_by"], json!(["symbol"]), "{found}");
    assert_eq!(
        main["evidence"],
        json!(["image_entry", "symbol"]),
        "{found}"
    );
    assert!(main.get("name_inferred_from").is_none());
    let puts = cold.cold("find-function", &["puts"]);
    assert_eq!(puts["total"], 2, "{puts}");
    for row in puts["matches"].as_array().unwrap() {
        if row["kind"] == "import" {
            // The slot is named by the import table.
            assert_eq!(row["named_by"], json!(["import_table"]), "{puts}");
        } else {
            // The thunk takes the import's name; no table names the thunk.
            assert!(row.get("named_by").is_none(), "{puts}");
        }
    }
    let kinds: Vec<(&str, &str)> = puts["matches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["kind"].as_str().unwrap(),
                row["address"].as_str().unwrap(),
            )
        })
        .collect();
    assert!(kinds.contains(&("import", "0x700290")), "{kinds:?}");
    assert!(kinds.contains(&("import_thunk", "0x400130")), "{kinds:?}");
    let demangled = cold.cold("find-function", &["core::fmt::write"]);
    assert_eq!(demangled["total"], 1);
    assert_eq!(demangled["matches"][0]["address"], "0x400110");
    assert_eq!(
        demangled["matches"][0]["name"],
        fixtures::RUST_LEGACY_SYMBOL
    );
    // A near miss lists the names that contain the query and says so.
    let near = cold.cold("find-function", &["HELP"]);
    assert_eq!(near["match"], "substring_fallback");
    assert_eq!(near["matches"][0]["name"], "helper");
    assert!(near["note"].as_str().unwrap().contains("contain"));
    let none = cold.cold("find-function", &["no_such_function_name"]);
    assert_eq!(none["total"], 0);
    assert!(none["note"].is_string());

    // 2. Function containing an address: body, entry, and a declared gap.
    let inside = cold.cold("function-at", &["0x400109"]);
    settled(&inside);
    assert_eq!(inside["match"], "body");
    assert_eq!(inside["offset_in_function"], 9);
    assert_eq!(inside["function"]["address"], "0x400100");
    assert_eq!(inside["function"]["name"], "main");
    let helper = cold.cold("function-at", &["0x400110"]);
    assert_eq!(helper["match"], "entry");
    assert_eq!(helper["function"]["name"], "helper");
    let names: Vec<&str> = helper["function"]["names"]
        .as_array()
        .unwrap()
        .iter()
        .map(|name| name.as_str().unwrap())
        .collect();
    assert!(
        names.contains(&"exported_fn") && names.contains(&"helper"),
        "{names:?}"
    );
    // 0x400118 is the first byte after helper's declared 8 bytes.
    let gap = cold.cold("function-at", &["0x400118"]);
    assert_eq!(gap["match"], "gap");
    assert!(gap["function"].is_null());
    assert_eq!(gap["preceding_function"]["address"], "0x400110");
    let below = cold.cold("function-at", &["0x1000"]);
    assert_eq!(below["match"], "none");

    // 3. Whole-function decompilation by name and by an interior address.
    let by_name = cold.cold("decompile", &["main", "--verbose"]);
    assert_eq!(by_name["address"], "0x400100");
    assert_eq!(by_name["function"]["name"], "main");
    // lea, call, ret.
    assert_eq!(by_name["graph"]["instruction_count"], 3);
    assert_eq!(by_name["next_offset"], Value::Null);
    assert_eq!(by_name["complete_text"], true);
    let text = by_name["pseudocode"].as_str().unwrap();
    let line_count = by_name["decompilation"]["line_count"].as_u64().unwrap();
    assert!(line_count > 0);
    // The stored lines, after the `// partial:` line a partial function's
    // text starts with.
    let stored = text
        .lines()
        .filter(|line| !line.starts_with("// partial:"))
        .count();
    assert_eq!(stored as u64, line_count);
    assert_eq!(by_name["lines_returned"], line_count);
    let interior = cold.cold("decompile", &["0x400116"]);
    assert_eq!(interior["address"], "0x400110");
    assert_eq!(interior["address_match"], "body");
    // call, xor, ret.
    assert_eq!(interior["graph"]["instruction_count"], 3);
    let store = cold.store("store-decompile-paging");
    // Paging: one byte of budget returns one line at a time, and the pages
    // concatenate to the whole text.
    let mut paged = String::new();
    let mut offset = 0;
    loop {
        let page = ok(
            &store,
            &[
                "decompile",
                &cold.path,
                "main",
                "--max-bytes",
                "1",
                "--offset",
                &offset.to_string(),
                "--verbose",
            ],
        );
        assert_eq!(page["lines_returned"], 1);
        assert_eq!(page["complete_text"], false);
        paged.push_str(page["pseudocode"].as_str().unwrap());
        match page["next_offset"].as_u64() {
            Some(next) => {
                assert_eq!(next, offset + 1);
                offset = next;
            }
            None => break,
        }
    }
    assert_eq!(paged, text);
    assert_eq!(offset + 1, line_count);

    // 4. References to a function, a string address, and an import.
    let to_helper = cold.cold("xrefs", &["helper"]);
    settled(&to_helper);
    assert_eq!(to_helper["total"], 1, "{to_helper}");
    assert_eq!(to_helper["by_kind"], json!({"call": 1}));
    let row = &to_helper["references"][0];
    assert_eq!(row["kind"], "call");
    assert_eq!(row["source"], "0x400107");
    assert_eq!(row["target"], "0x400110");
    assert_eq!(row["size"], 5);
    assert_eq!(
        row["function"],
        json!({"address": "0x400100", "name": "main"})
    );
    let to_string = cold.cold("xrefs", &["0x600200"]);
    assert_eq!(to_string["total"], 1, "{to_string}");
    assert_eq!(to_string["references"][0]["kind"], "data_address");
    assert_eq!(to_string["references"][0]["source"], "0x400100");
    let to_puts = cold.cold("xrefs", &["puts"]);
    assert_eq!(
        to_puts["by_kind"],
        json!({"call": 1, "indirect_jump_slot": 1}),
        "{to_puts}"
    );
    // The jump through the slot is in the thunk, which a row names `puts`
    // after the import it jumps through, and marks as such.
    let in_thunk = to_puts["references"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["kind"] == "indirect_jump_slot")
        .unwrap();
    assert_eq!(
        in_thunk["function"],
        json!({"address": "0x400130", "name": "puts", "import_thunk": true})
    );

    // 5. Callers and callees.
    let callers = cold.cold("callers", &["helper"]);
    settled(&callers);
    assert_eq!(callers["total"], 1);
    let caller = &callers["callers"][0];
    assert_eq!(caller["address"], "0x400100");
    assert_eq!(caller["name"], "main");
    assert_eq!(caller["via"], "call");
    assert_eq!(caller["call_sites"], json!(["0x400107"]));
    assert_eq!(caller["call_site_count"], 1);
    // The callers of an import are the callers of its thunk, not the thunk.
    let puts_callers = cold.cold("callers", &["puts"]);
    assert_eq!(puts_callers["total"], 1, "{puts_callers}");
    assert_eq!(puts_callers["callers"][0]["name"], "helper");
    assert_eq!(
        puts_callers["callers"][0]["call_sites"],
        json!(["0x400110"])
    );
    let callees = cold.cold("callees", &["main"]);
    assert_eq!(callees["total"], 1);
    assert_eq!(callees["callees"][0]["address"], "0x400110");
    assert_eq!(callees["callees"][0]["name"], "helper");
    assert_eq!(callees["callees"][0]["call_sites"], json!(["0x400107"]));
    let helper_callees = cold.cold("callees", &["0x400112"]);
    assert_eq!(helper_callees["total"], 1, "{helper_callees}");
    assert_eq!(helper_callees["callees"][0]["address"], "0x400130");
    assert_eq!(helper_callees["callees"][0]["name"], "puts");
    assert_eq!(helper_callees["callees"][0]["import_thunk"], true);
    let thunk_callees = cold.cold("callees", &["0x400130"]);
    assert_eq!(thunk_callees["total"], 1, "{thunk_callees}");
    assert_eq!(thunk_callees["callees"][0]["slot_address"], "0x700290");
    assert_eq!(thunk_callees["callees"][0]["name"], "puts");
    assert_eq!(thunk_callees["callees"][0]["via"], "jump_through_slot");
    let none = cold.cold("callers", &["main"]);
    assert_eq!(none["total"], 0);
    assert!(none["note"].as_str().unwrap().contains("not evidence"));

    // 6. String to the functions that reference it.
    let hello = cold.cold("find-string", &["Hello, zword!"]);
    settled(&hello);
    assert_eq!(hello["total"], 1);
    let string = &hello["strings"][0];
    assert_eq!(string["text"], "Hello, zword!");
    assert_eq!(string["address"], "0x600200");
    assert_eq!(string["file_offset"], 0x200);
    assert_eq!(string["byte_length"], 13);
    assert_eq!(string["references_state"], "found");
    assert_eq!(string["references_total"], 1);
    assert_eq!(
        string["functions"],
        json!([{
            "address": "0x400100", "name": "main", "end": "0x40010d",
            "extent": "declared", "confidence": "image_entry",
            "evidence": ["image_entry", "symbol"], "sites": ["0x400100"],
        }])
    );
    // "zword" is in "Hello, zword!" only. Ignoring case adds "Wide Zword".
    assert_eq!(cold.cold("find-string", &["zword"])["total"], 1);
    let folded = cold.cold("find-string", &["zword", "--ignore-case"]);
    assert_eq!(folded["total"], 2, "{folded}");
    let wide = folded["strings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["text"] == "Wide Zword")
        .unwrap();
    assert_eq!(wide["encoding"], "utf16le");
    assert_eq!(wide["references_state"], "none");
    assert_eq!(
        cold.cold("find-string", &["Hello, zword", "--exact"])["total"],
        0
    );
    assert_eq!(
        cold.cold("find-string", &["Hello, zword!", "--exact"])["total"],
        1
    );
    let absent = cold.cold("find-string", &["no such text here"]);
    assert_eq!(absent["total"], 0);
    assert!(absent["note"].is_string());
}

/// Every key of `brief` is in `full` with the same value, apart from the
/// keys only a brief answer has at its top level. Objects are compared key
/// by key and arrays row by row.
fn assert_brief_of(brief: &Value, full: &Value, path: &str) {
    match (brief, full) {
        (Value::Object(brief), Value::Object(full)) => {
            for (key, value) in brief {
                if path.is_empty()
                    && matches!(
                        key.as_str(),
                        // The full answer needs the function index, so it
                        // always reads the tables.
                        "detail" | "partial" | "partial_reasons" | "inferred" | "tables_not_read"
                    )
                {
                    continue;
                }
                let Some(other) = full.get(key) else {
                    panic!("{path}.{key} is in the brief answer only");
                };
                assert_brief_of(value, other, &format!("{path}.{key}"));
            }
        }
        (Value::Array(brief), Value::Array(full)) => {
            assert_eq!(brief.len(), full.len(), "{path}: rows differ");
            for (index, (brief, full)) in brief.iter().zip(full).enumerate() {
                assert_brief_of(brief, full, &format!("{path}[{index}]"));
            }
        }
        _ => assert_eq!(brief, full, "{path}"),
    }
}

/// The default reply is brief: the full answer with keys left out, plus
/// `detail`, the partial sources and what is inferred. It is smaller, it
/// keeps the binary_id only when the call named a path, and `--detail full`
/// returns the full answer. A decompilation at a declared start on a cold
/// store does not build the function index, and its text is the same.
#[test]
fn brief_answers_are_full_answers_with_keys_left_out() {
    let bytes = onecall_fixtures::elf(fixtures::elf64());
    let cold = Cold::new("onecall-brief", &bytes);
    let cases: &[&[&str]] = &[
        &["find-function", "main"],
        &["find-function", "puts"],
        &["find-function", "HELP"],
        &["find-function", "no_such_function_name"],
        &["function-at", "0x400109"],
        &["function-at", "0x400118"],
        &["function-at", "0x1000"],
        &["decompile", "main"],
        &["decompile", "0x400116"],
        &["decompile", "0x400100"],
        &["decompile", "missing_name"],
        &["xrefs", "helper"],
        &["xrefs", "puts"],
        &["xrefs", "0x600200"],
        &["callers", "helper"],
        &["callers", "main"],
        &["callees", "0x400130"],
        &["callees", "main"],
        &["find-string", "Hello, zword!"],
        &["find-string", "zword", "--ignore-case"],
        &["find-string", "no such text here"],
    ];
    for (index, case) in cases.iter().enumerate() {
        let mut args = vec![case[0], cold.path.as_str()];
        args.extend_from_slice(&case[1..]);
        let full_store = cold.store(&format!("brief-full-{index}"));
        let brief_store = cold.store(&format!("brief-brief-{index}"));
        let full = ok(&full_store, &[&args[..], &["--detail", "full"]].concat());
        let (_, brief) = zword(&brief_store, &[&args[..], &["--detail", "brief"]].concat());
        let (_, default) = zword_as(&brief_store, &args, false);
        assert_eq!(brief, default, "{case:?}: brief is the default");
        assert_eq!(brief["status"], full["status"], "{case:?}: {brief}");
        assert_eq!(brief["detail"], "brief", "{case:?}: {brief}");
        assert!(brief.get("input").is_none() && brief.get("index").is_none());
        assert_eq!(brief["binary_id"], cold.binary_id.as_str(), "{case:?}");
        assert_brief_of(&brief, &full, "");
        assert!(
            brief.to_string().len() < full.to_string().len(),
            "{case:?}: {brief}"
        );
        if brief["status"] == "partial" {
            assert!(!brief["partial"].as_array().unwrap().is_empty(), "{brief}");
        }
        if matches!(
            case[0],
            "decompile" | "xrefs" | "callers" | "callees" | "find-string"
        ) && matches!(brief["status"].as_str(), Some("complete" | "partial"))
        {
            assert!(brief["inferred"].is_array(), "{case:?}: {brief}");
        }
        // A decompilation keeps its ID alongside the pins for later reads.
        // The other replies need only return it when called by path.
        let mut by_id = vec![case[0], cold.binary_id.as_str()];
        by_id.extend_from_slice(&case[1..]);
        let (_, again) = zword_as(&brief_store, &by_id, false);
        assert_eq!(again["status"], brief["status"], "{case:?}: {again}");
        if matches!(again["status"].as_str(), Some("complete" | "partial")) {
            if case[0] == "decompile" {
                assert_eq!(again["binary_id"], cold.binary_id.as_str(), "{case:?}");
                assert_eq!(
                    again["decompilation"]["artifact_id"], full["decompilation"]["artifact_id"],
                    "{case:?}"
                );
                assert_eq!(
                    again["decompilation"]["graph_artifact_id"], full["graph"]["artifact_id"],
                    "{case:?}"
                );
            } else {
                assert!(again.get("binary_id").is_none(), "{case:?}: {again}");
            }
        }
    }

    // A declared start on a cold store is decompiled with the function
    // index, which gives its name; the full answer has the same text.
    let store = cold.store("brief-lazy");
    let brief = ok(
        &store,
        &["decompile", &cold.path, "0x400100", "--detail", "brief"],
    );
    assert_eq!(brief["address"], "0x400100");
    assert_eq!(brief["complete_text"], true);
    let index_file = |store: &Path| {
        store
            .join("objects")
            .join(&cold.binary_id[..2])
            .join(&cold.binary_id)
            .join("function-index-v6.zwi")
    };
    assert!(index_file(&store).exists());
    assert_eq!(brief["function"]["name"], "main");
    let full = ok(
        &store,
        &["decompile", &cold.path, "0x400100", "--detail", "full"],
    );
    assert_eq!(full["function"]["name"], "main");
    assert_eq!(brief["pseudocode"], full["pseudocode"]);
    assert_eq!(
        brief["decompilation"]["line_count"],
        full["decompilation"]["line_count"]
    );
    // --text prints the same text.
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .args([
            "decompile",
            &cold.binary_id,
            "0x400100",
            "--text",
            "--store",
        ])
        .arg(&store)
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        full["pseudocode"].as_str().unwrap()
    );
}

#[test]
fn six_tasks_answer_in_one_call_from_a_cold_store_on_pe() {
    let cold = Cold::new("onecall-pe", &onecall_fixtures::pe(fixtures::pe64()));

    let found = cold.cold("find-function", &["pe_helper"]);
    settled(&found);
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(found["matches"][0]["address"], "0x140001010");
    assert_eq!(found["matches"][0]["kind"], "function");
    // "Is it exported?" is answered by the row, brief or full.
    assert_eq!(
        found["matches"][0]["named_by"],
        json!(["pe_export"]),
        "{found}"
    );
    assert!(
        found["matches"][0]["evidence"]
            .as_array()
            .unwrap()
            .contains(&json!("pe_export")),
        "{found}"
    );
    let (_, brief) = zword_as(
        &cold.store("store-find-function-pe_helper"),
        &["find-function", &cold.path, "pe_helper"],
        false,
    );
    assert_eq!(
        brief["matches"][0],
        json!({"address": "0x140001010", "confidence": "symbol_table", "name": "pe_helper",
               "named_by": ["pe_export"], "kind": "function", "section": ".text",
               "decompilable": true}),
        "{brief}"
    );
    assert_eq!(
        cold.cold("find-function", &["pe_entry"])["matches"][0]["address"],
        "0x140001000"
    );

    // No unwind data: pe_entry ends where pe_helper starts.
    let inside = cold.cold("function-at", &["0x140001009"]);
    assert_eq!(inside["match"], "body");
    assert_eq!(inside["function"]["name"], "pe_entry");
    assert_eq!(inside["function"]["address"], "0x140001000");
    assert_eq!(inside["function"]["end"], "0x140001010");
    assert_eq!(inside["function"]["extent"], "next_start");
    assert_eq!(inside["offset_in_function"], 9);

    let decompiled = cold.cold("decompile", &["pe_entry"]);
    assert_eq!(decompiled["address"], "0x140001000");
    // lea, call, ret.
    assert_eq!(decompiled["graph"]["instruction_count"], 3);
    assert_eq!(decompiled["next_offset"], Value::Null);
    assert!(!decompiled["pseudocode"].as_str().unwrap().is_empty());
    let by_address = cold.cold("decompile", &["0x140001011"]);
    assert_eq!(by_address["address"], "0x140001010");
    // xor, ret.
    assert_eq!(by_address["graph"]["instruction_count"], 2);

    let xrefs = cold.cold("xrefs", &["pe_helper"]);
    settled(&xrefs);
    assert_eq!(xrefs["by_kind"], json!({"call": 1}), "{xrefs}");
    assert_eq!(xrefs["references"][0]["source"], "0x140001007");
    assert_eq!(
        xrefs["references"][0]["function"],
        json!({"address": "0x140001000", "name": "pe_entry"})
    );

    let callers = cold.cold("callers", &["0x140001010"]);
    assert_eq!(callers["total"], 1);
    assert_eq!(callers["callers"][0]["name"], "pe_entry");
    assert_eq!(callers["callers"][0]["call_sites"], json!(["0x140001007"]));
    let callees = cold.cold("callees", &["pe_entry"]);
    assert_eq!(callees["total"], 1);
    assert_eq!(callees["callees"][0]["name"], "pe_helper");

    let string = cold.cold("find-string", &["Hello from PE"]);
    settled(&string);
    assert_eq!(string["total"], 1);
    assert_eq!(string["strings"][0]["address"], "0x140002000");
    assert_eq!(
        string["strings"][0]["functions"],
        json!([{
            "address": "0x140001000", "name": "pe_entry", "end": "0x140001010",
            "extent": "next_start", "confidence": "image_entry",
            "evidence": ["image_entry", "pe_export"], "sites": ["0x140001000"],
        }])
    );
}

/// `fixtures::pe64()` with split-out blocks described by chained unwind
/// records (x64 exception handling: an `UNWIND_INFO` with
/// `UNW_FLAG_CHAININFO`, 4, in bits 3..8 of its first byte, is followed by
/// the `RUNTIME_FUNCTION` of the function it continues).
///
/// | address     | bytes          | instruction                  | .pdata unwind |
/// |-------------|----------------|------------------------------|---------------|
/// | 0x140001000 | c3             | parent: ret                  | 0x2100        |
/// | 0x140001020 | e8 1b 00 00 00 | fragment: call 0x140001040   | 0x2110 chained to 0x1000 |
/// | 0x140001025 | c3             | ret                          |               |
/// | 0x140001030 | e8 0b 00 00 00 | fragment: call 0x140001040   | 0x2130 chained to 0x1020 |
/// | 0x140001035 | c3             | ret                          |               |
/// | 0x140001040 | c3             | target: ret                  | 0x2100        |
///
/// 0x1025 + 0x1b = 0x1040 and 0x1035 + 0x0b = 0x1040. Nothing jumps to
/// either fragment, so only the unwind records tie them to the parent; the
/// second reaches it through the first.
fn pe_with_chained_fragments() -> Vec<u8> {
    let mut b = fixtures::pe64();
    let put =
        |b: &mut Vec<u8>, at: usize, bytes: &[u8]| b[at..at + bytes.len()].copy_from_slice(bytes);
    let le32 = |b: &mut Vec<u8>, at: usize, value: u32| put(b, at, &value.to_le_bytes());
    // .text VirtualSize 0x50, .rdata VirtualSize 0x200.
    le32(&mut b, 0x188 + 8, 0x50);
    le32(&mut b, 0x188 + 40 + 8, 0x200);
    put(&mut b, 0x200, &[0xc3]);
    put(&mut b, 0x220, &[0xe8, 0x1b, 0, 0, 0, 0xc3]);
    put(&mut b, 0x230, &[0xe8, 0x0b, 0, 0, 0, 0xc3]);
    put(&mut b, 0x240, &[0xc3]);
    // Unwind records in .rdata (RVA 0x2000 is file 0x400).
    put(&mut b, 0x500, &[0x01, 0, 0, 0]);
    put(&mut b, 0x510, &[0x01 | (4 << 3), 0, 0, 0]);
    for (at, value) in [(0x514, 0x1000), (0x518, 0x1001), (0x51c, 0x2100)] {
        le32(&mut b, at, value);
    }
    put(&mut b, 0x530, &[0x01 | (4 << 3), 0, 0, 0]);
    for (at, value) in [(0x534, 0x1020), (0x538, 0x1026), (0x53c, 0x2110)] {
        le32(&mut b, at, value);
    }
    // Exception directory at RVA 0x2180: four RUNTIME_FUNCTION rows.
    for (row, (begin, end, unwind)) in [
        (0x1000, 0x1001, 0x2100),
        (0x1020, 0x1026, 0x2110),
        (0x1030, 0x1036, 0x2130),
        (0x1040, 0x1041, 0x2100),
    ]
    .into_iter()
    .enumerate()
    {
        le32(&mut b, 0x580 + row * 12, begin);
        le32(&mut b, 0x584 + row * 12, end);
        le32(&mut b, 0x588 + row * 12, unwind);
    }
    // Data directory 3 (exception) of the optional header at 0x98.
    le32(&mut b, 0x98 + 112 + 24, 0x2180);
    le32(&mut b, 0x98 + 112 + 28, 48);
    b
}

#[test]
fn callers_in_split_blocks_name_the_function_their_unwind_chain_names() {
    let cold = Cold::new("onecall-pe-chain", &pe_with_chained_fragments());
    let callers = cold.cold("callers", &["0x140001040"]);
    settled(&callers);
    assert_eq!(callers["total"], 2, "{callers}");
    for (row, fragment, site) in [
        (0, "0x140001020", "0x140001020"),
        (1, "0x140001030", "0x140001030"),
    ] {
        let caller = &callers["callers"][row];
        assert_eq!(caller["address"], fragment, "{callers}");
        assert_eq!(caller["call_sites"], json!([site]));
        assert_eq!(
            caller["fragment_of"],
            json!({"address": "0x140001000", "basis": "pe_chained_unwind"}),
            "{callers}"
        );
    }
    // The parent itself is a function with no fragment_of.
    let at = cold.cold("function-at", &["0x140001000"]);
    assert_eq!(at["function"]["address"], "0x140001000", "{at}");
}

/// `tests/fixtures/pe_chained/split.exe` (see its README): a part of a
/// function keeps its own text under a line naming the function, which also
/// says when the function's graph does not reach the part. The part's status
/// is that of its own text, not the function's.
#[test]
fn chained_unwind_parts_print_as_their_owner_s_part() {
    let bytes =
        fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pe_chained/split.exe"))
            .unwrap();
    let cold = Cold::new("onecall-pe-parts", &bytes);
    let text = |address: &str| {
        let answer = cold.cold("decompile", &[address]);
        settled(&answer);
        answer["pseudocode"].as_str().unwrap().to_owned()
    };
    for part in ["0x140001064", "0x140001074"] {
        let shown = text(part);
        assert!(
            shown.starts_with("// part of sub_140001030: chained unwind record (observed)\n"),
            "{part}: {shown}"
        );
        // The part's own code follows.
        assert!(shown.lines().count() > 1, "{part}: {shown}");
    }
    // The owner shows the main path and the error path.
    let owner = text("0x140001030");
    assert!(owner.contains("sub_140001060(7)"), "{owner}");
    assert!(owner.contains("return 1;"), "{owner}");
    // check leaves for check_slow by a tail jump: check_slow is shown.
    let slow = text("0x140001087");
    let mut lines = slow.lines();
    assert_eq!(
        lines.next(),
        Some(
            "// part of sub_140001050: chained unwind record (observed); not reached by its graph"
        ),
        "{slow}"
    );
    assert!(lines.any(|line| line.contains("sub_140001060(")), "{slow}");
}

/// `tests/fixtures/pe_chained/split.exe` (see its README): an address inside
/// a chained part, past its start, is asked about the function the part
/// belongs to when that function's graph holds it; otherwise, and at the
/// part's own start, the part answers as before.
#[test]
fn an_address_inside_a_chained_part_decompiles_its_owner() {
    let bytes =
        fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pe_chained/split.exe"))
            .unwrap();
    let cold = Cold::new("onecall-pe-part-inside", &bytes);
    for (inside, part) in [
        ("0x140001068", "0x140001064"),
        ("0x140001079", "0x140001074"),
    ] {
        let answer = cold.cold("decompile", &[inside]);
        settled(&answer);
        assert_eq!(answer["address"], "0x140001030", "{answer}");
        assert_eq!(answer["address_match"], "body", "{answer}");
        assert_eq!(answer["unwind_fragment"]["address"], part, "{answer}");
        assert_eq!(
            answer["unwind_fragment"]["basis"], "pe_chained_unwind",
            "{answer}"
        );
        let text = answer["pseudocode"].as_str().unwrap();
        assert!(text.contains("sub_140001060(7)"), "{text}");
    }
    // check's graph leaves for check_slow by a tail jump.
    let slow = cold.cold("decompile", &["0x14000108e"]);
    settled(&slow);
    assert_eq!(slow["address"], "0x140001087", "{slow}");
    assert!(slow.get("unwind_fragment").is_none(), "{slow}");
    let start = cold.cold("decompile", &["0x140001064"]);
    settled(&start);
    assert_eq!(start["address"], "0x140001064", "{start}");
    assert!(start.get("unwind_fragment").is_none(), "{start}");
}

/// `tests/fixtures/pe_static_handlers/handlers.exe` (see its README): a
/// language handler that the image links in itself, which no import or
/// export names, is identified by the handler data of the functions that
/// name it. Its owners then show what that data says, as a named handler's
/// would (an FH3 cleanup state, a C scope table's `__except` and its
/// continuation), under an assumption. Those with a continuation stay
/// partial: the data says what a compiler emitted for some handler, not what
/// the routine does with an exception. Those with a cleanup alone are whole:
/// the text has each of their instructions, and nothing in it rests on the
/// handler. A handler whose owners' data disagree stays
/// unidentified, and its owners partial without the assumption.
#[test]
fn language_handlers_linked_in_are_identified_by_their_owners_data() {
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/pe_static_handlers/handlers.exe"),
    )
    .unwrap();
    let cold = Cold::new("onecall-pe-static-handlers", &bytes);
    let answer = |address: &str| {
        let answer = cold.cold("decompile", &[address]);
        settled(&answer);
        (
            answer["status"].as_str().unwrap().to_owned(),
            answer["pseudocode"].as_str().unwrap().to_owned(),
        )
    };
    // The text says what the identification assumes.
    let assumed = |runtime: &str| {
        format!(
            "the language handler sub_{{}} reads its data as {runtime} does (the data of the functions that name it decodes as that runtime's; its code is not checked)"
        )
    };
    for owner in ["0x140001090", "0x1400010a0"] {
        let (status, text) = answer(owner);
        assert_eq!(status, "complete", "{owner}: {text}");
        assert!(
            text.contains(&assumed("__CxxFrameHandler3").replace("{}", "140001030")),
            "{owner}: {text}"
        );
    }
    for (owner, continuation, value) in [
        ("0x1400010c0", "0x1400010ce", "0xffffffff"),
        ("0x1400010e0", "0x1400010f1", "0xfffffffe"),
    ] {
        let (status, text) = answer(owner);
        assert_eq!(status, "partial", "{owner}: {text}");
        assert!(
            text.contains(&format!(
                "__except (1) continues at exception_continuation_{}",
                &continuation[2..]
            )),
            "{text}"
        );
        assert!(text.contains(&format!("    return {value};\n")), "{text}");
        assert!(
            text.contains(&assumed("__C_specific_handler").replace("{}", "140001040")),
            "{text}"
        );
    }
    for owner in ["0x140001100", "0x140001110"] {
        let (status, text) = answer(owner);
        assert_eq!(status, "partial", "{owner}: {text}");
        assert!(!text.contains("reads its data as"), "{owner}: {text}");
    }
}

/// `tests/fixtures/msvc_fh4_cleanups` (see its README): what a handler that
/// only its owners' data identifies does with an exception leaves a function
/// open where the data names a `catch`. Where it names destructors alone and
/// every byte of the function is code that runs without an exception, or the
/// jump table it reads, the text has all of the function. A partial one says
/// what is missing.
#[test]
fn a_function_with_cleanups_alone_is_whole_whatever_its_handler_is() {
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/msvc_fh4_cleanups/cleanups.dll"),
    )
    .unwrap();
    let cold = Cold::new("onecall-msvc-fh4-cleanups", &bytes);
    for (function, whole) in [
        ("cleanup_only", true),
        ("cleanup_switch", true),
        ("caught", false),
    ] {
        let answer = cold.cold("decompile", &[function]);
        settled(&answer);
        let text = answer["pseudocode"].as_str().unwrap();
        assert_eq!(answer["status"] == "complete", whole, "{function}: {text}");
        assert_eq!(!text.starts_with("// partial: "), whole, "{text}");
        assert!(
            text.contains("reads its data as __CxxFrameHandler4 does"),
            "{text}"
        );
        if !whole {
            assert!(
                text.starts_with(
                    "// partial: source IR coverage is partial: Windows exception metadata: the language handler is identified by its owners' data alone"
                ),
                "{text}"
            );
        }
    }
}

/// `tests/fixtures/surplus_arguments` (see its `surplus.cpp`): registers that
/// hold what the code before a call needed are no arguments of it, and what
/// the source passes is.
#[test]
fn what_the_code_before_a_call_left_is_no_certain_argument() {
    for image in ["surplus.dll", "surplus.so"] {
        let pe = image.ends_with(".dll");
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/surplus_arguments")
                .join(image),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-{image}"), &bytes);
        let store = cold.store("store");
        let line = |function: &str, view: &str, word: &str| {
            let answer = ok(&store, &["decompile", &cold.path, function, view]);
            let text = answer["pseudocode"].as_str().unwrap().to_owned();
            let mut lines = text.lines().filter(|line| line.contains(word));
            let found = lines.next_back();
            found.unwrap_or_else(|| panic!("{text}")).to_owned()
        };
        for view in ["--quiet", "--readable"] {
            // One conversion: the number the call before took is left over.
            for (function, format) in [("tell", "name"), ("tell_part", "%d%%")] {
                let call = line(function, view, format);
                assert!(call.contains("=0x11"), "{call}");
                assert!(!call.contains(", 0x11"), "{call}");
            }
            // Two, and one that takes two: the number the function also
            // stores is passed.
            for (function, format) in [("tell_two", "%d is"), ("tell_wide", "%*d")] {
                let call = line(function, view, format);
                assert!(
                    call.contains(", v1") || call.contains(" * 3"),
                    "{function}: {call}"
                );
                assert!(!call.contains("/*?*/"), "{function}: {call}");
            }
        }
        // The table copied for the call is what the source passes.
        let shown = line("shown", "--quiet", "[3])(");
        assert!(shown.contains(", v1)"), "{shown}");
        if pe {
            // `call [rdx + 8]`, `jmp [r8 + 16]`: the table is there for them.
            let unlock = line("release", "--quiet", "[1])(");
            assert!(unlock.contains("(rcx /* rdx=v2? */)"), "{unlock}");
            let drop = line("release", "--quiet", "[2])(");
            assert!(drop.contains("(rcx, v1 /* r8=v3? */)"), "{drop}");
            let product = line("product", "--quiet", "[1])(");
            assert!(
                product.contains("__multiply_high_64(") && !product.contains("/*?*/"),
                "{product}"
            );
        }
        // The outgoing slots of every call are its arguments, also where
        // the code is in several blocks.
        let straight = cold.cold("decompile", &["straight", "--quiet"]);
        let straight = straight["pseudocode"].as_str().unwrap();
        let whole = |line: &&str| {
            let line = line.replace("/*low 32*/ ", "");
            line.contains(", 1, 2, 3, ") && line.contains(r#""kind""#)
        };
        assert_eq!(straight.lines().filter(whole).count(), 64, "{straight}");
        assert!(!straight.contains("local_"), "{straight}");
    }
}

/// Microsoft x64 passes the Nth argument in the Nth integer register or in
/// XMM N. When a caller sets both registers of a position, the code of a
/// direct callee decides which one it takes: the one it reads at entry.
/// Through a pointer nothing decides, and the function stays partial.
#[test]
fn a_direct_callee_decides_a_position_both_its_registers_claim() {
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/pe_float_positions/positions.exe"),
    )
    .unwrap();
    let cold = Cold::new("onecall-pe-float-positions", &bytes);
    // The quiet view: the comment on calls with inferred arguments is not
    // what this test is about.
    let answer = |address: &str| {
        let answer = cold.cold("decompile", &[address, "--quiet"]);
        settled(&answer);
        (
            answer["status"].as_str().unwrap().to_owned(),
            answer["pseudocode"].as_str().unwrap().to_owned(),
        )
    };
    for (caller, call) in [
        (
            "0x140001080",
            "    sub_140001030(2, /*float*/ rcx->field_20, v1);\n",
        ),
        ("0x1400010c0", "    sub_140001050(2, v1, v1);\n"),
        ("0x140001150", "    sub_140001070(rcx, /*float*/ "),
    ] {
        let (status, text) = answer(caller);
        assert_eq!(status, "complete", "{caller}: {text}");
        // A call whose result the function returns is a statement or a
        // `return` alike.
        assert!(text.contains(call.trim_start()), "{caller}: {text}");
    }
    // Through a pointer: RDX is also what R8 is made from, XMM1 is loaded
    // for the call alone. What the third position holds stays open.
    let (status, text) = answer("0x140001110");
    assert_eq!(status, "partial", "{text}");
    assert!(text.contains("(2, /*float*/ rcx->field_20, v1)"), "{text}");
}

/// `tests/fixtures/float_call_results` (see its README): a floating-point
/// result an earlier call left in XMM0 (and XMM1 under System V), unchanged
/// on every path, is an argument of a direct call whose callee reads that
/// register at entry. A callee through a pointer, one that does not read
/// the register, and a variadic callee's register save area take nothing.
/// Where the result meets a loaded float, the float the callee takes is the
/// join. A double handed to a callee that leaves XMM0 as it was is still
/// there at the return, where it may be the result.
#[test]
fn a_call_s_floating_point_result_is_handed_to_a_callee_that_reads_it() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/float_call_results");
    let elf = Cold::new(
        "onecall-float-handed-elf",
        &fs::read(fixture.join("results.so")).unwrap(),
    );
    let pe = Cold::new(
        "onecall-float-handed-pe",
        &fs::read(fixture.join("results.exe")).unwrap(),
    );
    // The quiet view: the comment on calls with inferred arguments is not
    // what this test is about.
    let answer = |cold: &Cold, address: &str| {
        let answer = cold.cold("decompile", &[address, "--quiet"]);
        settled(&answer);
        (
            answer["status"].as_str().unwrap().to_owned(),
            answer["pseudocode"].as_str().unwrap().to_owned(),
        )
    };
    // chain: scale's product goes on to scale.
    let (status, text) = answer(&pe, "0x140001050");
    assert_eq!(status, "complete", "{text}");
    assert!(
        text.contains(
            "    float v1 = sub_140001030(/*float*/ rcx[0], rcx + 2 /* 8 bytes */);\n    float v2 = sub_140001030(/*float*/ v1, rcx + 4 /* 0x10 bytes */);\n    rcx[1] = v2;\n"
        ),
        "{text}"
    );
    // chain_indirect and chain_unread: nothing takes it.
    for address in ["0x140001080", "0x1400010b0"] {
        let (status, text) = answer(&pe, address);
        assert_eq!(status, "complete", "{address}: {text}");
        assert!(!text.contains("__result_xmm0"), "{address}: {text}");
        assert!(!text.contains("/*xmm0*/"), "{address}: {text}");
    }
    // chain_join: scale's product on one path, a load on the other.
    let (status, text) = answer(&pe, "0x1400010e0");
    assert_eq!(status, "complete", "{text}");
    for line in [
        "    float v1;\n",
        "        v1 = rcx[1];\n",
        "        v1 = sub_140001030(/*float*/ rcx[0], &rcx[2]);\n",
        "    float v2 = sub_140001030(/*float*/ v1, &rcx[4]);\n    rcx[1] = v2;\n",
    ] {
        assert!(text.contains(line), "{text}");
    }
    // chain_loop: a load on the first trip, scale's product after.
    let (status, text) = answer(&pe, "0x140001120");
    assert_eq!(status, "complete", "{text}");
    assert!(
        text.contains(" = sub_140001030(/*float*/ v2, &rcx[2]);\n"),
        "{text}"
    );
    // pass_pair: both of get_pair's results go on to sum_pair.
    let (status, text) = answer(&elf, "0x1350");
    assert_eq!(status, "complete", "{text}");
    for line in [
        "    float v1 = _mm_cvtss_f32((__m128)__result_xmm0());\n    uint128_t v2 = __result_xmm1();\n",
        "(?, /*float*/ v1, /*xmm1*/ v2);\n",
    ] {
        assert!(text.contains(line), "{text}");
    }
    // print_made: report takes one double; XMM1 is not its argument.
    // report leaves XMM0 as it was, so the double is still there at the
    // return: it or report's result may be the result.
    let (status, text) = answer(&elf, "0x1370");
    assert_eq!(status, "partial", "{text}");
    assert!(
        text.contains("floating-point return value is not rendered (at 0x1390)"),
        "{text}"
    );
    assert!(
        text.contains("(rdi, /*double*/ (double)rdi->field_4 /* rsi, rdx, rcx, r8, r9? */);\n"),
        "{text}"
    );
    assert!(!text.contains("xmm1"), "{text}");
    // chain_join: get_one's result on one path, a load on the other.
    // sum_pair also reads XMM1: the entry value on both paths, get_one
    // leaves it alone.
    let (status, text) = answer(&elf, "0x13a0");
    assert_eq!(status, "complete", "{text}");
    assert!(
        text.contains("(?, /*float*/ v1, /*xmm1*/ xmm1);\n"),
        "{text}"
    );
}

/// `tests/fixtures/float_result_proofs` (see its README): a direct call's
/// XMM0 (and XMM1 under System V) is the caller's value where the callee
/// does not use the register at all (a stack probe, a function GCC's
/// `-fipa-ra` knows, and what they call), and its result where it writes
/// it anywhere: a compiler keeps a value there only across a callee that
/// does not use the register. Where the callee's code does not say (an
/// instruction of unknown effect), the value is unknown and the function
/// partial. A call through
/// a pointer or to an import leaves the convention's result. A double
/// that such a call keeps and the function returns may be its result or
/// the call's: the return type is unknown. A variadic callee's save of
/// XMM1 to XMM7 under AL is no read of a parameter, its fixed double still
/// is; a join whose width the callee reads otherwise is shown without one;
/// a parameter handed on in its own position is shown as the XMM
/// register; and where one return holds a double made for it alone, the
/// others return what XMM0 holds.
#[test]
fn a_call_s_result_registers_are_its_result_only_where_its_code_writes_them() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/float_result_proofs");
    let pe = Cold::new(
        "onecall-float-proofs-pe",
        &fs::read(fixture.join("proofs.exe")).unwrap(),
    );
    let elf = Cold::new(
        "onecall-float-proofs-elf",
        &fs::read(fixture.join("proofs.so")).unwrap(),
    );
    // The quiet view: the comment on calls with inferred arguments is not
    // part of the lines compared.
    let answer = |cold: &Cold, address: &str| {
        let answer = cold.cold("decompile", &[address, "--quiet"]);
        settled(&answer);
        (
            answer["status"].as_str().unwrap().to_owned(),
            answer["pseudocode"].as_str().unwrap().to_owned(),
        )
    };
    let expect = |cold: &Cold, address: &str, status: &str, lines: &[&str], absent: &[&str]| {
        let (found, text) = answer(cold, address);
        assert_eq!(found, status, "{address}: {text}");
        for line in lines {
            assert!(text.contains(line), "{address}: {line:?} in {text}");
        }
        for line in absent {
            assert!(!text.contains(line), "{address}: no {line:?} in {text}");
        }
    };
    // The parameter, across a probe and across a callee that writes EAX.
    expect(
        &pe,
        "0x140001100",
        "complete",
        &[
            "    double v1 = sub_1400010e0(/*xmm0*/ xmm0, rsp - 0x2008);\n",
            "    return v1 + 1.0 /* 0x140002000 */;\n",
        ],
        &["__result_xmm0()"],
    );
    expect(
        &pe,
        "0x140001130",
        "complete",
        &[
            "    double v1 = sub_1400010c0(/*xmm0*/ xmm0);\n",
            "    return v1 + 1.0 /* 0x140002000 */;\n",
        ],
        &["__result_xmm0()"],
    );
    // A callee that writes XMM0, one that writes it on one path and keeps
    // it on the other (it uses the register), one through a pointer, an
    // import.
    for (address, result) in [
        ("0x140001160", "sub_140001090(/*double*/ xmm0)"),
        ("0x1400011c0", "sub_1400010f0(rcx)"),
        ("0x140001180", "_mm_cvtsd_f64((__m128d)__result_xmm0())"),
        ("0x1400011a0", "GetTickCount()"),
    ] {
        expect(
            &pe,
            address,
            "complete",
            &[&format!(
                "    double v1 = {result};\n    double v2 = sub_1400010c0(/*double*/ v1);\n"
            )],
            &["uint128_t"],
        );
    }
    // A callee that calls another, neither using XMM0: the parameter, which
    // the header does not carry, so the text is partial.
    expect(
        &pe,
        "0x140001320",
        "partial",
        &[
            "// partial: xmm0 is read before the code sets it, and no recovered parameter carries it\n",
            "sub_1400010c0(/*xmm0*/ xmm0);\n",
        ],
        &["__result_xmm0()"],
    );
    // A callee with an instruction that may write XMM0 or not.
    expect(
        &pe,
        "0x1400013c0",
        "partial",
        &["sub_1400010c0(/*xmm0*/ unknown_xmm0_1400013c4);\n"],
        &["__result_xmm0()"],
    );
    // A callee that calls another and then writes XMM0, and one that
    // writes it with an instruction lifted in part.
    for (address, callee) in [
        ("0x140001360", "sub_140001340"),
        ("0x140001390", "sub_140001380"),
    ] {
        expect(
            &pe,
            address,
            "complete",
            &[&format!(
                "    double v1 = {callee}(rcx);\n    double v2 = sub_1400010c0(/*double*/ v1);\n"
            )],
            &["unknown_xmm0"],
        );
    }
    // The second parameter handed on in its position, not RDX.
    expect(
        &pe,
        "0x140001200",
        "complete",
        &["sub_1400011e0(rcx, /*double*/ xmm1, (uint64_t)(int32_t)rcx * 3, "],
        &["(rcx, rdx"],
    );
    // A value made in EAX and one in XMM0, both for the return.
    expect(
        &pe,
        "0x140001230",
        "partial",
        &["    return /*?*/ (uint32_t)r8 + 1;\n"],
        &["/*double*/", "double sub_"],
    );
    // A constant loaded for one return: the other returns the double it stores.
    expect(
        &pe,
        "0x140001240",
        "complete",
        &[
            "double sub_140001240(uint32_t rcx, int32_t rdx) {\n",
            "    if (rcx != 0) return 3.0 /* 0x140002008 */;\n",
            "    g_140003000 = v1;\n    return v1;\n",
        ],
        &["is not rendered", "/*?*/"],
    );
    // A double a callee that keeps XMM0 reads, still there at the return:
    // the double or the callee's result may be the result.
    expect(
        &pe,
        "0x140001280",
        "partial",
        &["floating-point return value is not rendered (at 0x140001291)"],
        &[],
    );
    // Across a callee that takes RCX, the integer register of its position,
    // and does not use XMM0, the double is no argument and is the result.
    expect(
        &pe,
        "0x1400012a0",
        "complete",
        &[
            "    double v1 = *rcx;\n    sub_1400010b0(rcx);\n",
            "    return v1;\n",
        ],
        &[],
    );
    // System V: XMM1 is the parameter across get, XMM0 across count.
    expect(
        &elf,
        "0x15c0",
        "complete",
        &[
            "    double v1 = sub_1470(?, /*double*/ xmm0);\n    double v2 = sub_1490(?, /*double*/ v1, /*xmm1*/ xmm1);\n",
        ],
        &["__result_xmm1"],
    );
    expect(
        &elf,
        "0x15e0",
        "complete",
        &["sub_14b0(?, /*xmm0*/ xmm0);\n"],
        &["v2 = __result_xmm0"],
    );
    for (address, result) in [
        ("0x1600", "sub_1470(?, /*double*/ xmm0)"),
        ("0x1620", "_mm_cvtsd_f64((__m128d)__result_xmm0())"),
        ("0x1640", "ext(?)"),
        ("0x1660", "sub_14d0(rdi, ?)"),
    ] {
        expect(
            &elf,
            address,
            "complete",
            &[&format!(
                "    double v1 = {result};\n    double v2 = sub_14b0(?, /*double*/ v1);\n"
            )],
            &[],
        );
    }
    // The variadic callee's fixed double, and a variadic callee without one.
    expect(
        &elf,
        "0x1680",
        "complete",
        &["    return /*?*/ sub_14e0(1, /*xmm0*/ v1);\n"],
        &[],
    );
    // sub_1530 keeps XMM0, so XMM0 at the return still holds what
    // sub_1470 left (GCC's -fipa-ra keeps a double there across such a
    // call): its result in RAX settles nothing, and the return type is
    // unknown.
    expect(
        &elf,
        "0x16a0",
        "complete",
        &[
            "// return type: unknown (RAX from sub_1530(), or XMM0 from sub_1470())\n",
            "    return /*?*/ sub_1530(1, 7);\n",
        ],
        &["// partial"],
    );
    // A float join read as a double has no width; read as a float, it is
    // a float.
    expect(
        &elf,
        "0x16c0",
        "complete",
        &["    return /*?*/ sub_15a0(rdi, /*xmm0*/ v1);\n"],
        &["/*float*/", "float sub_"],
    );
    expect(
        &elf,
        "0x16e0",
        "complete",
        &["    return /*?*/ sub_15b0(rdi, /*float*/ v1);\n"],
        &[],
    );
}

/// `tests/fixtures/float_result_proofs` (`more.so`, `pads.so`,
/// `probe.exe`; see its README): the whole code of a callee decides what
/// XMM0 holds after a call to it. A return through a return address the
/// callee overwrote (a retpoline, out of line or inline, or `push; ret`)
/// is a jump through a pointer; a landing pad that writes XMM0 and
/// continues to the return is the callee's code; an imported stack probe
/// keeps every XMM register as the local one does. An argument in XMM2
/// that the callee reads and the text cannot show (kept across an earlier
/// call by `-fipa-ra`), and a System V return whose XMM0 a callee without
/// an answer left while RAX holds nothing the function made, leave the
/// function partial.
#[test]
fn a_callee_s_whole_code_decides_what_its_result_registers_hold() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/float_result_proofs");
    let image = |name: &str, file: &str| Cold::new(name, &fs::read(fixture.join(file)).unwrap());
    let more = image("onecall-float-more-elf", "more.so");
    let pads = image("onecall-float-pads-elf", "pads.so");
    let probe = image("onecall-float-probe-pe", "probe.exe");
    let expect = |cold: &Cold, function: &str, status: &str, lines: &[&str], absent: &[&str]| {
        let answer = cold.cold("decompile", &[function, "--quiet"]);
        settled(&answer);
        let text = answer["pseudocode"].as_str().unwrap();
        assert_eq!(
            answer["status"].as_str().unwrap(),
            status,
            "{function}: {text}"
        );
        for line in lines {
            assert!(text.contains(line), "{function}: {line:?} in {text}");
        }
        for line in absent {
            assert!(!text.contains(line), "{function}: no {line:?} in {text}");
        }
    };
    // Retpolines: what the pointer's callee left.
    for (function, dispatch) in [
        ("k_thunk", "sub_1630(rdi)"),
        ("k_inline", "sub_1660(rdi)"),
        // It leaves XMM0 as it came or sets it: may take one.
        ("k_push", "sub_16a0(rdi, ?)"),
    ] {
        expect(
            &more,
            function,
            "complete",
            &[&format!(
                "    double v1 = {dispatch};\n    double v2 = sub_1600(?, /*double*/ v1);\n"
            )],
            &[],
        );
    }
    // The thunk's return and `push rdi; ret` go where the function sent
    // them, which their texts do not show.
    for (function, at) in [("0x161c", "0x1620"), ("0x16a0", "0x16a6")] {
        expect(
            &more,
            function,
            "partial",
            &[&format!(
                "// partial: block continuation is unresolved (at {at})\n"
            )],
            &[],
        );
    }
    // A store next to the return address: the parameter.
    expect(
        &more,
        "k_store_next",
        "complete",
        &["    sub_16d0(rdi);\n    double v1 = sub_1600(?, /*xmm0*/ xmm0);\n"],
        &[],
    );
    // XMM2 kept across get, which leaves it alone, and read by comb3;
    // comb2 reads only XMM0 and XMM1.
    expect(
        &more,
        "k_three",
        "complete",
        &["    double v2 = sub_1710(?, /*double*/ v1, /*xmm1*/ xmm1, /*xmm2*/ xmm2);\n"],
        &[],
    );
    expect(
        &more,
        "k_two",
        "complete",
        &["    double v2 = sub_1720(?, /*double*/ v1, /*xmm1*/ xmm1);\n"],
        &[],
    );
    // XMM0 restored by FXRSTOR at a return that returns the call's RAX:
    // the callee may keep XMM0, which may then hold the function's own
    // double; with EAX made for the return, complete.
    expect(
        &more,
        "k_unknown_ret",
        "partial",
        &["// partial: floating-point return value is not rendered (at 0x1787)"],
        &["auto "],
    );
    expect(&more, "k_made_ret", "complete", &["    return 1;\n"], &[]);
    // A landing pad that returns 2.0: guarded uses XMM0; plain does not.
    expect(
        &pads,
        "k_pad",
        "complete",
        &["    double v1 = sub_1520(rdi);\n    double v2 = sub_1510(?, /*double*/ v1);\n"],
        &[],
    );
    expect(
        &pads,
        "k_plain",
        "complete",
        &["    sub_1500(rdi);\n    double v1 = sub_1510(?, /*xmm0*/ xmm0);\n"],
        &[],
    );
    // An imported __chkstk keeps the parameter in XMM0. The frame it
    // probes is lowered by its result, a size the text does not know, so
    // the store into it is through no stack object found below the saves
    // and may write the return address: the function is partial.
    expect(
        &probe,
        "0x140001010",
        "partial",
        &["    double v2 = sub_140001000(/*xmm0*/ xmm0, v1);\n"],
        &["v2 = __result_xmm0();\n    uint64_t v3"],
    );
}

/// `tests/fixtures/float_result_proofs` (see its README): a return through
/// a return address the function overwrote, however it reaches it, is a
/// jump through a pointer; `return f()` is decided by what f leaves in RAX
/// where nothing says what it leaves in XMM0; and a stack probe called
/// through its import slot keeps XMM0 too.
#[test]
fn a_return_hands_on_what_its_callee_returns() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/float_result_proofs");
    let image = |name: &str, file: &str| Cold::new(name, &fs::read(fixture.join(file)).unwrap());
    let returns = image("onecall-float-returns-elf", "returns.so");
    let probe = image("onecall-float-probe-slot-pe", "probe.exe");
    let expect = |cold: &Cold, function: &str, status: &str, lines: &[&str]| {
        let answer = cold.cold("decompile", &[function, "--quiet"]);
        settled(&answer);
        let text = answer["pseudocode"].as_str().unwrap();
        assert_eq!(
            answer["status"].as_str().unwrap(),
            status,
            "{function}: {text}"
        );
        for line in lines {
            assert!(text.contains(line), "{function}: {line:?} in {text}");
        }
    };
    // The return address stored through an alias of the stack pointer,
    // in an earlier block, or below it before the stack pointer moves: the
    // caller's XMM0 is what get left.
    for (function, callee) in [
        ("k_alias", "sub_18d0(?)"),
        ("k_earlier", "sub_18e0(rdi)"),
        ("k_below", "sub_1900(?)"),
    ] {
        expect(
            &returns,
            function,
            "complete",
            &[&format!(
                "    double v1 = {callee};\n    double v2 = sub_18b0(?, /*double*/ v1);\n"
            )],
        );
    }
    for (function, at) in [
        ("0x18d0", "0x18dd"),
        ("0x18e0", "0x18ef"),
        ("0x1900", "0x1910"),
    ] {
        expect(
            &returns,
            function,
            "partial",
            &[&format!(
                "// partial: block continuation is unresolved (at {at})"
            )],
        );
    }
    // Stores to the caller's home space and the red zone: the parameter.
    for (function, callee) in [("k_home", "sub_1920"), ("k_red", "sub_1930")] {
        expect(
            &returns,
            function,
            "complete",
            &[&format!(
                "    {callee}(rdi);\n    double v1 = sub_18b0(?, /*xmm0*/ xmm0);\n"
            )],
        );
    }
    // i1 and w1 hand on chains past the depth limit, opaque_int and
    // opaque what follows FXRSTOR: nothing says what they leave in XMM0,
    // which they may keep. A function that calls one and returns may then
    // return its own double: the callee's result is not the function's
    // alone.
    for (function, at) in [
        ("k_int_ret", "0x1ae7"),
        ("k_opaque_int", "0x1b07"),
        ("k_dbl_ret", "0x1af7"),
    ] {
        expect(
            &returns,
            function,
            "partial",
            &[&format!(
                "// partial: floating-point return value is not rendered (at {at})"
            )],
        );
    }
    // A compiler jumps to a callee in tail position only where the source
    // returns its result: the function returns the callee's whole result,
    // whatever its type. So does a return of what a callee through a
    // pointer leaves, the convention's.
    for (function, line) in [
        (
            "k_int_tail",
            "auto sub_1b10(uint64_t rdi) {\n    return sub_1a60(rdi); /* tail call */\n",
        ),
        (
            "k_dbl_tail",
            "auto sub_1b20() {\n    return sub_1ad0(?); /* tail call */\n}",
        ),
        (
            "k_opaque_tail",
            "auto sub_1b30() {\n    return sub_19e0(?); /* tail call */\n}",
        ),
        (
            "k_ptr_ret",
            "// return type: unknown (RAX or XMM0 as the call whose result it returns leaves them)\n/*?*/ auto sub_1b40(uint64_t rdi, uint64_t rsi) {\n    return /*?*/ (*rdi)(rsi);\n}",
        ),
    ] {
        expect(&returns, function, "complete", &[line]);
    }
    // __chkstk through its import slot keeps the parameter in XMM0. The
    // store into the frame it lowers by its result leaves the function
    // partial, as above.
    expect(
        &probe,
        "0x140001040",
        "partial",
        &["sub_140001000(/*xmm0*/ xmm0, v1);\n"],
    );
}

/// `tests/fixtures/float_result_proofs/forwards.so` (see its README): a
/// function whose every exit hands on what a call leaves in the result
/// registers, where nothing says what some of those calls return, returns
/// their whole result, `auto`; one that changes a result register after the
/// call or also returns a value of its own does not: with a direct callee
/// it keeps the unrendered floating-point result, through a pointer the
/// convention's, as does one whose RAX after the call an instruction reads.
#[test]
fn a_function_that_hands_on_whole_results_returns_auto() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/float_result_proofs/forwards.so");
    let cold = Cold::new("onecall-float-forwards-elf", &fs::read(path).unwrap());
    let expect = |function: &str, status: &str, line: &str| {
        let answer = cold.cold("decompile", &[function, "--quiet"]);
        settled(&answer);
        let text = answer["pseudocode"].as_str().unwrap();
        assert_eq!(
            answer["status"].as_str().unwrap(),
            status,
            "{function}: {text}"
        );
        assert!(text.contains(line), "{function}: {line:?} in {text}");
        let forwards = ["k_ptr_tail", "k_two", "k_int_dbl"].contains(&function);
        assert_eq!(text.contains("auto "), forwards, "{function}: {text}");
    };
    expect(
        "k_ptr_tail",
        "complete",
        "auto sub_1720(uint64_t rdi) {\n    return ((**(uint64_t*)(rdi + 0x10))(?)); /* tail call */\n}",
    );
    // Tail jumps hand on the callee's whole result.
    expect("k_two", "complete", "auto sub_1730(uint32_t rdi) {\n");
    expect("k_int_dbl", "complete", "auto sub_1740(uint64_t rdi) {\n");
    for (function, at) in [("k_dbl_rdx", "0x1759"), ("k_mixed", "0x178b")] {
        expect(
            function,
            "partial",
            &format!("// partial: floating-point return value is not rendered (at {at})"),
        );
    }
    // Through a pointer, as before: the convention's result, and RAX read
    // after the call (the callee returns there). EDX cleared for the
    // return proves no second register: a zeroing idiom is what compilers
    // emit for a value nothing reads too.
    expect(
        "k_ptr_rdx",
        "complete",
        "uint64_t sub_1760(uint64_t rdi, uint64_t rsi) {\n",
    );
    expect(
        "k_ptr_kept",
        "complete",
        "uint64_t sub_1770(uint64_t rdi, uint64_t *rsi) {\n",
    );
}

/// `tests/fixtures/float_result_proofs/chains.so` (see its README): a
/// double kept in XMM0 across a call that writes only EAX, below a chain
/// past the depth limit, is not an integer result: the function returns
/// its callee's whole result. A tail call drops no floating-point argument
/// it cannot show. A return thunk is its caller's return, which keeps
/// every register; a return one frame up that is not one leaves what the
/// registers hold unknown, and a return through a thunk of the function's
/// own goes where the text does not show.
#[test]
fn calls_hand_on_results_through_chains_tail_calls_and_return_thunks() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/float_result_proofs/chains.so");
    let cold = Cold::new("onecall-float-chains-elf", &fs::read(path).unwrap());
    let expect = |function: &str, status: &str, lines: &[&str], absent: &[&str]| {
        let answer = cold.cold("decompile", &[function, "--quiet"]);
        settled(&answer);
        let text = answer["pseudocode"].as_str().unwrap();
        assert_eq!(
            answer["status"].as_str().unwrap(),
            status,
            "{function}: {text}"
        );
        for line in lines {
            assert!(text.contains(line), "{function}: {line:?} in {text}");
        }
        for line in absent {
            assert!(!text.contains(line), "{function}: no {line:?} in {text}");
        }
    };
    // h3 keeps w3's double across note, and is shown to leave a double;
    // made_kept keeps a double it made across count; k_h1_tail jumps to h1
    // in tail position.
    for (function, line) in [
        (
            "k_h1_tail",
            "auto k_h1_tail(uint64_t rdi) {\n    return sub_1c20(rdi, ?); /* tail call */\n}",
        ),
        ("k_h3", "auto k_h3(uint32_t rdi) {\n"),
        ("k_made", "auto k_made(uint32_t rdi, uint64_t rsi) {\n"),
    ] {
        expect(function, "complete", &[line], &["uint64_t k_"]);
    }
    // h1, h_after and i1 have no XMM0 answer (h1 and h_after leave either
    // register as the result, i1 is a chain past the depth limit), and the
    // function calls them and returns: if they keep XMM0, what it held
    // (what fill left) is the result.
    for function in ["k_h1", "k_h_after", "k_i1"] {
        expect(
            function,
            "partial",
            &["// partial: floating-point return value is not rendered (at 0x"],
            &["auto "],
        );
    }
    // h1 itself: note's result in RAX settles nothing, since note keeps
    // the double w1 left in XMM0. The body is complete; its return type is
    // unknown.
    expect(
        "0x1c20",
        "complete",
        &[
            "// return type: unknown (RAX from sub_1b90(), or XMM0 from sub_1c10())\n/*?*/ uint64_t sub_1c20(",
            // The value `edi` had, kept in R8 over w1, which writes RDI only.
            "    return /*?*/ sub_1b90(v1)",
        ],
        &["// partial"],
    );
    // i3 to i8 use no XMM register: what reaches the return in XMM0 is the
    // caller's own, and RAX is the result.
    expect(
        "k_i3_tail",
        "complete",
        &["uint64_t k_i3_tail(uint32_t rdi) {\n    return sub_1cd0(rdi); /* tail call */\n}"],
        &[],
    );
    // sink reads d in XMM0. t_direct hands on the d it received, which the
    // tail call shows; past a keeper the tail call does not show it, and
    // the same call not in tail position does.
    expect(
        "t_direct",
        "complete",
        &["    return sub_1d40(rdi * 2, /*xmm0*/ xmm0); /* tail call */\n"],
        &[],
    );
    // Neither `plain` nor `drap` nor `vla` has an instruction on an XMM
    // register, nor a call.
    for (function, callee) in [
        ("t_after_keeper", "sub_1d60"),
        ("k_drap", "sub_1da0"),
        ("k_vla", "sub_1e70"),
    ] {
        expect(
            function,
            "complete",
            &[&format!(
                "    return sub_1d40((uint32_t){callee}(rdi), /*xmm0*/ xmm0); /* tail call */\n"
            )],
            &[],
        );
    }
    for (function, line) in [
        (
            "t_after_keeper_nontail",
            "    double v1 = sub_1d40((uint32_t)sub_1d60(rdi), /*xmm0*/ xmm0);\n",
        ),
        (
            "k_vla2",
            "    double v1 = sub_1d40((uint32_t)sub_1e70(rdi), /*xmm0*/ xmm0);\n",
        ),
    ] {
        expect(function, "complete", &[line], &[]);
    }
    // r_count returns through the return thunk, which keeps d in XMM0 for
    // r_use; k_keep2 hands its double on to the thunk, which is its return.
    expect(
        "k_keep2",
        "partial",
        &[
            "    double v2 = sub_1d90(?, /*xmm0*/ xmm0);\n",
            "// partial: floating-point return value is not rendered (at 0x20db); any code that only computes it is left out\n",
        ],
        &["__result_xmm0();\n    *(uint32_t*)"],
    );
    // skip returns one frame up with nothing stored there: unknown.
    expect(
        "k_skip",
        "partial",
        &["    double v1 = sub_1d40(rdi, /*xmm0*/ unknown_xmm0_2103);\n"],
        &[],
    );
    expect(
        "k_own_thunk",
        "partial",
        &["// partial: block continuation is unresolved (at 0x2124)\n"],
        &[],
    );
}

/// `tests/fixtures/float_result_proofs/guards.so` (see its README): a
/// return whose RAX holds what a stack check computed while XMM0 holds what
/// a callee that may return a double left claims neither register: the
/// body is complete and its return type unknown, with the evidence; a
/// value made in RAX for the return alone is the result.
#[test]
fn a_return_whose_rax_and_xmm0_may_each_be_the_result_is_unclaimed() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/float_result_proofs/guards.so");
    let cold = Cold::new("onecall-float-guards-elf", &fs::read(path).unwrap());
    let expect = |function: &str, status: &str, lines: &[&str]| {
        let answer = cold.cold("decompile", &[function, "--quiet"]);
        settled(&answer);
        let text = answer["pseudocode"].as_str().unwrap();
        assert_eq!(
            answer["status"].as_str().unwrap(),
            status,
            "{function}: {text}"
        );
        for line in lines {
            assert!(text.contains(line), "{function}: {line:?} in {text}");
        }
    };
    for (function, from) in [("k_arr", "sub_1750()"), ("k_arr_ext", "ext_d()")] {
        expect(
            function,
            "complete",
            &[
                &format!("// return type: unknown (RAX = 0, or XMM0 from {from})\n"),
                &format!("/*?*/ uint64_t {function}(uint32_t rdi) {{\n"),
                "    return /*?*/ 0;\n",
            ],
        );
    }
    expect(
        "k_int_arr",
        "complete",
        &[
            "uint64_t k_int_arr(uint32_t rdi) {\n",
            "    return (uint32_t)(sub_16a0((uint32_t)(int8_t)*(uint8_t*)(rsp - 0x28 + v1) /* rsi=v1? */) * 3);\n",
        ],
    );
    expect(
        "k_int_arr_ext",
        "complete",
        &[
            "uint64_t k_int_arr_ext(uint32_t rdi) {\n",
            "    return (uint32_t)(ext_i((uint32_t)(int8_t)*(uint8_t*)(rsp - 0x28 + (rdi & 0xf))) * 3);\n",
        ],
    );
}

/// `tests/fixtures/float_result_proofs/pops.so` and `mixed.so` (see their
/// README): a `pop rax` that releases a slot pushed to align the stack does
/// not set RAX for the return, so a double from a callee with no answer
/// leaves the return unclaimed (its type unknown); an exit handing on a callee that keeps
/// XMM0 (where XMM0 holds what the function had) beside one handing on a
/// callee that may return a double is no forwarding; a constant double
/// written after the call is the result.
#[test]
fn stack_pops_and_kept_xmm0_exits_leave_the_return_unclaimed() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/float_result_proofs");
    let pops = Cold::new(
        "onecall-float-pops-elf",
        &fs::read(fixture.join("pops.so")).unwrap(),
    );
    let mixed = Cold::new(
        "onecall-float-mixed-elf",
        &fs::read(fixture.join("mixed.so")).unwrap(),
    );
    let expect = |cold: &Cold, function: &str, status: &str, lines: &[&str], absent: &[&str]| {
        let answer = cold.cold("decompile", &[function, "--quiet"]);
        settled(&answer);
        let text = answer["pseudocode"].as_str().unwrap();
        assert_eq!(
            answer["status"].as_str().unwrap(),
            status,
            "{function}: {text}"
        );
        for line in lines {
            assert!(text.contains(line), "{function}: {line:?} in {text}");
        }
        for line in absent {
            assert!(!text.contains(line), "{function}: no {line:?} in {text}");
        }
    };
    for function in ["k_pop", "k_pop2"] {
        expect(
            &pops,
            function,
            "complete",
            &[
                "// return type: unknown (RAX set by this function, or XMM0 from g())\n/*?*/ uint64_t ",
                "    return /*?*/ ",
            ],
            &["// partial"],
        );
    }
    expect(
        &mixed,
        "mix_made",
        "partial",
        &["// partial: floating-point return value is not rendered (at 0x"],
        &["auto "],
    );
    // `if (x > 5) { ia(x); return d; } return db(x);`, `db` inlined.
    expect(
        &mixed,
        "mix_entry",
        "complete",
        &[
            "// return type: unknown (XMM0 may hold a double result, or RAX that of a call)\n/*?*/ double mix_entry(",
            "        return /*?*/ _mm_cvtsd_f64((__m128d)xmm0);\n",
            "    return /*?*/ v1 + v1;\n",
        ],
        &["auto "],
    );
    expect(
        &mixed,
        "after_call2",
        "complete",
        &[
            "// return type: unknown (XMM0 may hold a double result, or RAX that of a call)\n/*?*/ double after_call2(uint32_t rdi) {\n",
            "    return /*?*/ ",
        ],
        &["auto "],
    );
}

/// `tests/fixtures/float_result_proofs/wfloat.dll` (see its README): under
/// Microsoft x64 the text shows XMM0 at a return only where the function
/// wrote it for the return alone. Where XMM0 may hold a float or double
/// result the text does not show (what a double callee left, a tail jump
/// to one, the float argument unchanged), the body stays complete and the
/// return type is unknown, or inferred from the callers, with what each
/// register may hold; a function that returns a value it wrote, or whose
/// XMM0 holds no result, is proven and prints as before.
#[test]
fn microsoft_x64_returns_that_may_be_in_xmm0_leave_the_return_type_open() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/float_result_proofs/wfloat.dll");
    let cold = Cold::new("onecall-float-wfloat-pe", &fs::read(path).unwrap());
    let answer = |function: &str, view: &str| {
        let answer = cold.cold("decompile", &[function, view]);
        settled(&answer);
        assert_eq!(answer["status"], "complete", "{function}: {answer}");
        answer
    };
    for (function, line, header, returned) in [
        (
            // RAX holds the address it stored through.
            "w_keep",
            "// return type: unknown (RAX, or XMM0 from imp_d(); RAX looks left over from other work)",
            "/*?*/ uint64_t w_keep(",
            Some("    return /*?*/ v1;\n"),
        ),
        (
            "w_fwd",
            "// return type: unknown (RAX or XMM0 from imp_d())",
            "/*?*/ auto w_fwd(",
            None,
        ),
        (
            // RAX holds the address it stored through.
            "w_same",
            "// return type: unknown (RAX, or its first float argument unchanged; RAX looks left over from other work)",
            "/*?*/ uint64_t w_same(",
            Some("    return /*?*/ v1;\n"),
        ),
        (
            "w_left",
            "// return type: inferred void (RAX, or its first float argument unchanged; no caller reads RAX, RDX or XMM0)",
            "/*?*/ uint64_t w_left(",
            Some("    return /*?*/ v1;\n"),
        ),
    ] {
        let found = answer(function, "--quiet");
        let text = found["pseudocode"].as_str().unwrap();
        assert!(
            text.contains(&format!("{line}\n{header}")),
            "{function}: {text}"
        );
        if let Some(returned) = returned {
            assert!(text.contains(returned), "{function}: {text}");
        }
        let stored = &found["decompilation"]["return_type"];
        let inferred = line.contains("inferred");
        assert_eq!(
            stored["status"],
            if inferred { "inferred" } else { "unknown" },
            "{function}: {found}"
        );
        assert!(
            line.contains(stored["evidence"].as_str().unwrap()),
            "{function}: {found}"
        );
    }
    // The readable view prints the inferred type, marked as a guess.
    let readable = answer("w_left", "--readable");
    let text = readable["pseudocode"].as_str().unwrap();
    assert!(text.contains("void /*~*/ w_left("), "{text}");
    assert!(!text.contains("/*?*/"), "{text}");
    // A float written for the return, or XMM0 holding nothing that may be
    // a result: no line. RAX as `ext_i` left it may be a leftover or the
    // result: the type is unknown, and the text says so with the line and
    // the mark. `w_pos` (no unwind row) returns from a block after its
    // tail jump, entered only by `jbe`, which a function the linker placed
    // there with no padding would look like: unknown too.
    for (function, status) in [
        ("w_zero_or", "proven"),
        ("w_pos", "unknown"),
        ("w_void", "unknown"),
        ("w_int", "proven"),
        ("w_store", "proven"),
    ] {
        let found = answer(function, "--quiet");
        let text = found["pseudocode"].as_str().unwrap();
        let open = status == "unknown";
        assert_eq!(
            text.contains("// return type: unknown ("),
            open,
            "{function}: {text}"
        );
        assert_eq!(text.contains("/*?*/ "), open, "{function}: {text}");
        assert_eq!(
            found["decompilation"]["return_type"]["status"], status,
            "{function}: {found}"
        );
    }
    // A float result the text does not show leaves the function partial,
    // and its header's type is not the result's: the status says unknown,
    // and so does the line.
    let found = cold.cold("decompile", &["w_user", "--quiet"]);
    settled(&found);
    assert_eq!(found["status"], "partial", "{found}");
    let text = found["pseudocode"].as_str().unwrap();
    assert!(
        text.contains("// partial: floating-point return value is not rendered"),
        "{text}"
    );
    assert!(
        text.contains(
            "// return type: unknown (a floating-point result the text does not show)\n/*?*/ "
        ),
        "{text}"
    );
    assert_eq!(
        found["decompilation"]["return_type"],
        json!({
            "status": "unknown",
            "evidence": "a floating-point result the text does not show",
        }),
        "{found}"
    );
}

/// `tests/fixtures/float_result_proofs/split.so` (see its README): a
/// 128-bit store of two pointers joined in XMM0, which the text shows as
/// two 8-byte stores, read the joined value; XMM0 still holding it at the
/// return is no double made for the return alone. A double the function
/// computes after such a store is.
#[test]
fn a_value_a_split_store_read_is_no_result_made_for_the_return() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/float_result_proofs/split.so");
    let cold = Cold::new("onecall-float-split-elf", &fs::read(path).unwrap());
    let answer = |function: &str| {
        let answer = cold.cold("decompile", &[function, "--quiet"]);
        settled(&answer);
        assert_eq!(answer["status"], "complete", "{function}: {answer}");
        answer
    };
    let init = answer("node_init");
    let text = init["pseudocode"].as_str().unwrap();
    assert!(text.contains("field_38 = (uint64_t)&g_3460;"), "{text}");
    assert_eq!(
        init["decompilation"]["return_type"]["status"], "unknown",
        "{init}"
    );
    assert!(
        text.contains("// return type: unknown (XMM0 may hold a double result)\n"),
        "{text}"
    );
    let scale = answer("node_scale");
    let text = scale["pseudocode"].as_str().unwrap();
    assert_eq!(
        scale["decompilation"]["return_type"]["status"], "proven",
        "{scale}"
    );
    assert!(text.contains("return xmm0 * xmm0;"), "{text}");
}

/// `tests/fixtures/float_result_proofs/kept.so` (see its README): a
/// function that calls a callee nothing says anything of XMM0 about and
/// returns its result is no forwarding, whatever XMM0 holds entering it
/// (a double from an earlier call, one the function wrote, or the one it
/// received) and whatever the callee reads: GCC's `-fipa-ra` keeps that
/// double across an int callee. A tail jump to the callee is one: a
/// compiler emits it only where the source returns the callee's result.
#[test]
fn a_callee_without_an_xmm0_answer_is_forwarded_only_by_a_tail_jump() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/float_result_proofs/kept.so");
    let cold = Cold::new("onecall-float-kept-elf", &fs::read(path).unwrap());
    let text = |function: &str, status: &str| {
        let answer = cold.cold("decompile", &[function, "--quiet"]);
        settled(&answer);
        let text = answer["pseudocode"].as_str().unwrap().to_owned();
        assert_eq!(answer["status"], status, "{function}: {text}");
        text
    };
    for function in [
        "h_deep",
        "h_rdrand",
        "mix_ptr",
        "mix_two",
        "v_write",
        "v_through",
        "v_entry",
        "r_keep",
        "r_keep2",
    ] {
        let text = text(function, "partial");
        assert!(
            text.contains("// partial: floating-point return value is not rendered (at 0x"),
            "{function}: {text}"
        );
        assert!(!text.contains("auto "), "{function}: no auto in {text}");
    }
    // Tail jumps to dd1 (a double chain past the limit), to rx (which
    // stores its argument and jumps on to dd1) and to l1 (an int chain
    // past the limit that reads its double argument).
    for function in ["wrap_call", "wrap_read_call"] {
        let text = text(function, "complete");
        assert!(
            text.contains(&format!("auto {function}(double xmm0) {{")),
            "{function}: {text}"
        );
    }
    // The double l1 reads is the one r_fwd received: the tail call shows it.
    let fwd = text("r_fwd", "complete");
    assert!(fwd.contains("auto r_fwd(uint128_t xmm0) {"), "{fwd}");
    assert!(
        fwd.contains("return sub_1cb0(?, /*xmm0*/ xmm0); /* tail call */"),
        "{fwd}"
    );
}

/// `tests/fixtures/float_result_proofs/slots.exe` (see its README): a
/// callee that calls or jumps to the imported stack probe through its
/// import slot keeps the caller's XMM0; one that calls or jumps to another
/// import through its slot leaves the convention's. Each function returns
/// what `scale` leaves, a double in XMM0 or RAX: its return type is
/// unknown.
#[test]
fn a_callee_s_slot_calls_decide_what_its_result_registers_hold() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/float_result_proofs/slots.exe");
    let cold = Cold::new("onecall-float-slots-pe", &fs::read(path).unwrap());
    let expect = |function: &str, status: &str, line: &str| {
        let answer = cold.cold("decompile", &[function, "--quiet"]);
        settled(&answer);
        let text = answer["pseudocode"].as_str().unwrap();
        assert_eq!(
            answer["status"].as_str().unwrap(),
            status,
            "{function}: {text}"
        );
        assert!(text.contains(line), "{function}: {line:?} in {text}");
        assert!(
            // `scale` never writes RAX: what it holds is not its result.
            text.contains(
                "// return type: unknown (RAX as it was before a call that does not write it, \
                 or XMM0 as that call leaves it)\n"
            ),
            "{function}: {text}"
        );
    };
    for (function, callee) in [
        ("0x1400010a0", "sub_140001010"),
        ("0x140001100", "sub_140001040"),
        ("0x140001120", "sub_140001050"),
    ] {
        expect(
            function,
            "complete",
            &format!("    return /*?*/ sub_140001000(/*xmm0*/ xmm0, (uint32_t){callee}(?));\n"),
        );
    }
    for (function, callee) in [("0x1400010e0", "sub_140001080"), ("0x140001140", "Tick")] {
        expect(
            function,
            "complete",
            &format!(
                "    uint32_t v1 = {callee}(?);\n    double v2 = _mm_cvtsd_f64((__m128d)__result_xmm0());\n    return /*?*/ sub_140001000(/*double*/ v2, v1);\n"
            ),
        );
    }
}

/// `tests/fixtures/elf_cold/cold.so` (see its README): a cold part its
/// function jumps into keeps its own text under a line naming the function.
/// So does a part entered only from the function's landing pads: the function's text
/// shows each landing pad as a routine of its own after its body, and the
/// routine of a pad that jumps into the part shows the part's code.
#[test]
fn elf_cold_parts_print_as_their_owner_s_part() {
    let bytes =
        fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/elf_cold/cold.so"))
            .unwrap();
    let cold = Cold::new("onecall-elf-cold", &bytes);
    let text = |address: &str| {
        let answer = cold.cold("decompile", &[address]);
        settled(&answer);
        answer["pseudocode"].as_str().unwrap().to_owned()
    };
    let shown = text("0x1bc5");
    assert!(
        shown.starts_with("// part of check_range: cold part (observed)\n"),
        "{shown}"
    );
    assert!(shown.lines().count() > 1, "{shown}");
    let owner = text("0x1bb4");
    assert!(owner.contains("return 0xffffffff;"), "{owner}");
    for (part, owner, address) in [
        ("0x1a8b", "cleaned", "0x1a50"),
        ("0x1ac3", "guarded", "0x1aa0"),
        ("0x1b58", "unlikely_path", "0x1b00"),
    ] {
        let shown = text(part);
        assert!(
            shown.starts_with(&format!(
                "// part of {owner}: cold part entered from its landing pads (observed)\n"
            )),
            "{shown}"
        );
        let shown = text(address);
        // The functions themselves are not parts.
        assert!(!shown.contains("// part of"), "{shown}");
        assert!(shown.contains("\n// landing pad 0x"), "{shown}");
        assert!(shown.contains("_Unwind_Resume("), "{shown}");
    }
}

/// `tests/fixtures/elf_catch` (see its README): the calls a landing pad
/// with catch clauses covers print as a `try` statement whose clauses are
/// those of the pad's action chain, each going on in the pad's routine
/// with its selector, when they are one run of whole statements; a
/// declaration read after it is made before it. Elsewhere they are marked
/// as a try region. The pad's heading names the types its action chain
/// catches with the selector each gives.
#[test]
fn try_regions_mark_the_calls_their_landing_pads_cover() {
    let bytes =
        fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/elf_catch/catch.so"))
            .unwrap();
    let cold = Cold::new("onecall-elf-catch", &bytes);
    // The quiet view: the comment on calls with inferred arguments is not
    // what this test is about.
    let text = |address: &str| {
        let answer = cold.cold("decompile", &[address, "--quiet"]);
        settled(&answer);
        answer["pseudocode"].as_str().unwrap().to_owned()
    };
    let three = text("0x2090");
    for line in [
        "    uint64_t v1;\n    try { // try region 1\n        v1 = (uint32_t)risky(rdi);\n    } catch (zoo::Animal /*?*/) {\n        __continue_in(landing_pad_20c1); // rdx = 3\n    } catch (char const* /*?*/) {\n        __continue_in(landing_pad_20c1); // rdx = 2\n    } catch (...) {\n        __continue_in(landing_pad_20c1); // rdx = 1\n    }\n    note(rsi, v1);\n",
        "// landing pad 0x20c1 (catch or filter, try region 1): ",
        "// observed: the action chain, in order: zoo::Animal (rdx = 3), char const* (rdx = 2), any type (rdx = 1)\n",
    ] {
        assert!(three.contains(line), "{three}");
    }
    let nested = text("0x2120");
    for line in [
        "// observed: the action chain, in order: Failure (rdx = 2), std::exception (rdx = 1)\n",
        "    } catch (Failure /*?*/) {\n        __continue_in(landing_pad_2169); // rdx = 2\n    } catch (std::exception /*?*/) {\n",
        // The rethrow in the handler is a try of its own, whose pad also
        // runs a cleanup. The image is linked with no library, so nothing
        // proves that its `__cxa_rethrow` does not return.
        "    try { // try region 2\n        v1 = __cxa_rethrow(?);\n    } catch (std::exception /*?*/) {\n        __continue_in(landing_pad_21ab); // rdx = 1\n    } // any other exception goes on in landing_pad_21ab with rdx = 0: cleanups, then unwinding goes on\n",
        "// observed: the action chain, in order: std::exception (rdx = 1), cleanup (rdx = 0)\n",
        // Clang's pad that ends an exception in std::terminate stays a
        // marked region.
        "    // catch-all region 3 covers the calls of the next line: ",
        "// landing pad 0x21b8 (catch or filter, catch-all region 3): ",
    ] {
        assert!(nested.contains(line), "{nested}");
    }
    // The selector dispatch both pads go on in is shown once.
    assert_eq!(
        nested
            .matches("__continue_in(landing_pad_shared_2175);")
            .count(),
        2,
        "{nested}"
    );
    assert_eq!(
        nested.matches("landing_pad_shared_2175(").count(),
        1,
        "{nested}"
    );
    // A call the table does not cover shares the line: the region is not
    // one run of whole statements, and no line is marked.
    let whole = text("0x21c0");
    assert!(
        whole.contains("// observed: the action chain, in order: Failure (rdx = 1)\n"),
        "{whole}"
    );
    assert!(!whole.contains("try {"), "{whole}");
    // The handler goes on in front of `note` with what it caught in `rax`.
    let single = text("0x22a0");
    assert!(
        single.contains("    } catch (Failure /*?*/) {\n        __continue_in(landing_pad_22c2); // rdx = 1\n    } // any other exception goes on in landing_pad_22c2 with rdx = 0: cleanups, then unwinding goes on\n    uint64_t v2 = (uint32_t)__handed_rax(0x22af, v1);\n    note(rsi, v2);\n"),
        "{single}"
    );
    // A catch of every type alone whose handler returns, or rethrows, is
    // a try.
    let any = text("0x22f0");
    assert!(
        any.contains("    try { // catch-all region 1\n        v1 = (uint32_t)risky(rdi);\n    } catch (...) {\n        __continue_in(landing_pad_2312); // rdx = 1\n    }\n"),
        "{any}"
    );
    let again = text("0x2330");
    assert!(
        again.contains("    try { // catch-all region 1\n        return /*?*/ risky(rdi);\n    } catch (...) {\n        __continue_in(landing_pad_2345); // rdx = 1\n    }\n}\n"),
        "{again}"
    );
    // A sweep, whose profile does not store the calls of each line, prints
    // the same.
    let rows = sweep_export(&cold, "store", "rows.tsv", false);
    let (_, _, swept, _) = rows.iter().find(|row| row.0 == "0x2090").unwrap();
    assert!(swept.contains("    try { // try region 1\n"), "{swept}");
}

/// `tests/fixtures/elf_catch` (see its README): a landing pad's routine
/// shows what the preserved registers hold at the calls it covers as the
/// function's text shows it: a parameter by its name, a frame object by
/// its place in the function's frame, also in code several pads go on in,
/// and a pointer to an integer type read through as the text reads it.
#[test]
fn landing_pads_show_the_values_of_their_function() {
    let bytes =
        fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/elf_catch/catch.so"))
            .unwrap();
    let cold = Cold::new("onecall-elf-catch-entry", &bytes);
    // The quiet view: the comment on calls with inferred arguments is not
    // what this test is about.
    let text = |address: &str| {
        let answer = cold.cold("decompile", &[address, "--quiet"]);
        settled(&answer);
        answer["pseudocode"].as_str().unwrap().to_owned()
    };
    // `rbx` holds the second parameter at the call.
    let three = text("0x2090");
    // The pad goes on in the body's code after the try, a call: it ends
    // there and returns nothing of its own.
    let pad = &three[three
        .find("void landing_pad_20c1() {")
        .unwrap_or_else(|| panic!("{three}"))..];
    assert!(pad.contains("__continue_in_body(0x20b9);"), "{three}");
    assert!(
        pad.contains("    uint64_t v1 = __cxa_begin_catch(rax)")
            && pad.contains("    note(rsi, (uint32_t)(int8_t)*(uint8_t*)v1)"),
        "{three}"
    );
    // Each handler sets r14, which the body's code there returns, to its
    // own value (`mov r14d, imm`); rax holds only what `__cxa_end_catch`,
    // which returns nothing, left there.
    for value in ["0xfffffffe", "0xfffffffd", "0xfffffffc"] {
        assert!(
            pad.contains(&format!("__continue_in_body(0x20b9); // r14 = {value}\n")),
            "{three}"
        );
    }
    // No code line reads rbx by its name: the register the routine hands
    // back to the body may be named in the comment after the jump.
    assert!(
        !pad.lines()
            .any(|line| line.split(" // ").next().unwrap().contains("rbx")),
        "{three}"
    );
    // The objects live at `rbp - 0x18` and `rbp - 0x20`, `rbp` being the
    // entry stack pointer minus 8: the function's `rsp - 0x20` and
    // `rsp - 0x28` (callees are given them: memory), in the pads and in the
    // code both go on in.
    let guarded = text("0x2210");
    for line in [
        "    Guard::~Guard(rsp - 0x20);\n",
        "void landing_pad_2272() {\n",
        "void landing_pad_2280() {\n    __continue_in(landing_pad_shared_2283); // rbx = rax\n}\n",
        "void landing_pad_shared_2283() {\n",
        "// inferred: registers it reads before writing hold what the code before it left: shown as the text above shows that value where all such code agrees, else by the register's name; rsp is this function's entry stack pointer, as above\n",
    ] {
        assert!(guarded.contains(line), "{guarded}");
    }
    let pad = &guarded[guarded.find("void landing_pad_2272() {").unwrap()..];
    let (inner, shared) = pad.split_at(pad.find("void landing_pad_2280()").unwrap());
    assert!(inner.contains("Guard::~Guard(rsp - 0x20)"), "{guarded}");
    assert!(shared.contains("Guard::~Guard(rsp - 0x28)"), "{guarded}");
    assert!(!pad.contains("rbp"), "{guarded}");
    // A routine lists no register parameters.
    assert!(
        !pad.contains("landing_pad_shared_2283(uint64_t"),
        "{guarded}"
    );
    // A pointer the function's text declares to an integer type is read
    // as one, element by element, as that text reads it. The handler goes on
    // in front of the return.
    let reads = text("0x2380");
    assert!(
        reads.contains("    return __handed_r14(0x23a3, (v1 + v2 + rdi[1]));\n"),
        "{reads}"
    );
    // The handler returns `values[2]`: it loads it into r14 before
    // `__cxa_end_catch` and goes on in the body's epilogue, which returns
    // r14. The load is shown where it is made, and the jump says r14 holds
    // it.
    let pad = &reads[reads
        .find("void landing_pad_23ab() {")
        .unwrap_or_else(|| panic!("{reads}"))..];
    assert!(pad.contains("    uint64_t v1 = rdi[2];\n"), "{reads}");
    let end_catch = pad.find("__cxa_end_catch(").unwrap();
    assert!(pad.find("rdi[2]").unwrap() < end_catch, "{reads}");
    assert!(
        pad.contains("    __continue_in_body(0x23a3); // r14 = v1\n"),
        "{reads}"
    );
}

/// `tests/fixtures/pad_calls` (see its README): two arms make the same call.
/// Where different cleanups run when it throws, the readable view keeps both
/// calls under their own tests; the call-site table and the text would
/// otherwise not say which cleanup is whose. One cleanup for both lets one
/// condition lead to one call. Two functions of one name are two calls with
/// and without a cleanup.
#[test]
fn equal_calls_with_different_landing_pads_stay_apart() {
    let bytes =
        fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pad_calls/calls.so"))
            .unwrap();
    let cold = Cold::new("onecall-pad-calls", &bytes);
    let rows = sweep_export_with(&cold, "store", "rows.tsv", &["--readable"]);
    let calls = |address: &str, call: &str| {
        let answer = cold.cold("decompile", &[address, "--readable"]);
        settled(&answer);
        let text = answer["pseudocode"].as_str().unwrap().to_owned();
        let row = row_text(&rows, "calls.so", address);
        let count = |text: &str| {
            let at = text.find("(uint32_t rdi, uint32_t rsi) {");
            let text = &text[at.unwrap_or_else(|| panic!("{address}: {text}"))..];
            let body = text.split_once("\n}").unwrap().0;
            (body.matches(call).count(), body.contains("||"))
        };
        // The export prints the same.
        assert_eq!(count(&row), count(&text));
        count(&text)
    };
    assert_eq!(calls("0x500", "may(rsi)"), (2, false));
    assert_eq!(calls("0x560", "may(rsi)"), (2, false));
    assert_eq!(calls("0x5b0", "may(rsi)"), (1, true));
    assert_eq!(calls("0x610", "twice(rsi)"), (2, false));
    assert_eq!(calls("0x680", "twice(rsi)"), (2, false));
}

/// `tests/fixtures/pad_values` (see its README): in `sometimes` the value
/// in ebp is read as 64 bits only under the `if (may(1) > 200)`, and the
/// call behind it (0x479), which runs without that arm as well, throws to
/// the same cleanup. A variable set in the arm holds nothing there when the
/// arm did not run, so the pad reads the register. In `always` the variable
/// is set before each call that reaches the cleanup, which names it. In
/// `kept` the text copies the value to a variable only behind the calls.
#[test]
fn a_landing_pad_names_no_variable_that_a_call_to_it_finds_unset() {
    let bytes =
        fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pad_values/pads.so"))
            .unwrap();
    let cold = Cold::new("onecall-pad-values", &bytes);
    let text = |address: &str| {
        let answer = cold.cold("decompile", &[address, "--quiet"]);
        settled(&answer);
        answer["pseudocode"].as_str().unwrap().to_owned()
    };
    let sometimes = text("0x430");
    let (body, pad) = sometimes.split_once("\nvoid landing_pad_").unwrap();
    assert!(
        body.contains("\n        uint64_t v2 = v1;\n"),
        "{sometimes}"
    );
    assert!(pad.contains("drop((uint32_t)rbp)"), "{sometimes}");
    assert!(!pad.contains("v2"), "{sometimes}");
    let always = text("0x4a0");
    let (body, pad) = always.split_once("\nvoid landing_pad_").unwrap();
    assert!(body.contains("\n    uint64_t v2 = v1;\n"), "{always}");
    assert!(pad.contains("drop((uint32_t)v2)"), "{always}");
    let kept = text("0x510");
    let (body, pad) = kept.split_once("\nvoid landing_pad_").unwrap();
    let copied = body.find(" = v1;\n").unwrap();
    assert!(body.find("may(3)").unwrap() < copied, "{kept}");
    assert!(pad.contains("drop_pair(2, (uint32_t)rbp)"), "{kept}");
}

/// `tests/fixtures/pad_slots` (see its README): a variable in the frame that
/// carries a value between the body and a catch handler, or between two
/// handlers, has one name in both texts. One that only the handler uses, or
/// that the body sets again before it reads it, is a variable of each text.
#[test]
fn a_frame_slot_a_body_and_its_handler_share_has_one_name() {
    let bytes =
        fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pad_slots/slots.so"))
            .unwrap();
    let cold = Cold::new("onecall-pad-slots", &bytes);
    // The body and the routines, without the comment lines.
    let parts = |address: &str, view: &[&str]| {
        let answer = cold.cold("decompile", &[&[address, "--quiet"], view].concat());
        settled(&answer);
        let text = answer["pseudocode"].as_str().unwrap().to_owned();
        let (body, pads) = text.split_once("\n}\n").unwrap();
        (body.to_owned(), pads.to_owned())
    };
    // `kept = (u64)v + 5;` in the handler, `return kept * 2 + 1;` behind it.
    let (body, pads) = parts("0x4c0", &[]);
    assert!(
        body.contains("\n    *(uint64_t*)(rsp - 0x10) = 1;\n"),
        "{body}"
    );
    assert!(
        body.contains("return *(uint64_t*)(rsp - 0x10) * 2 + 1;"),
        "{body}"
    );
    assert!(
        pads.contains("    *(uint64_t*)(rsp - 0x10) = (uint64_t)(int32_t)"),
        "{pads}"
    );
    assert!(!(body + &pads).contains("local_"), "{pads}");
    let (body, pads) = parts("0x4c0", &["--readable"]);
    let (front, _) = pads.split_once(" + 5;").unwrap();
    let (front, _) = front.rsplit_once(" = ").unwrap();
    let name = front.rsplit(' ').next().unwrap();
    assert!(name.starts_with("frame."), "{pads}");
    assert!(body.contains(&format!("\n    {name} = 1;\n")), "{body}");
    assert!(body.contains(&format!("return {name} * 2 + 1;")), "{body}");
    // `kept = a * 3;` is read by the handler alone.
    let (body, pads) = parts("0x5be", &[]);
    assert!(
        body.contains("\n    *(uint64_t*)(rsp - 0x10) = rdi * 3;\n"),
        "{body}"
    );
    assert!(pads.contains(" + *(uint64_t*)(rsp - 0x10);"), "{pads}");
    // `kept = (u64)v + 20;` is read by the other handler, and the 1 the body
    // sets by the same one.
    let (body, pads) = parts("0x605", &[]);
    assert!(
        body.contains("\n    *(uint64_t*)(rsp - 0x20) = 1;\n"),
        "{body}"
    );
    assert!(
        pads.contains("    *(uint64_t*)(rsp - 0x20) = (uint64_t)(int32_t)"),
        "{pads}"
    );
    assert!(pads.contains(" + *(uint64_t*)(rsp - 0x20);"), "{pads}");
    assert!(!(body + &pads).contains("local_"), "{pads}");
    // Nothing crosses: each text has its variables.
    let (body, pads) = parts("0x507", &[]);
    assert!(pads.contains("\n    uint64_t local_10;\n"), "{pads}");
    assert!(!(body + &pads).contains("rsp - "), "{pads}");
    let (body, pads) = parts("0x566", &[]);
    assert!(body.contains("\n    local_10 = rdi + 9;\n"), "{body}");
    assert!(pads.contains("\n    uint64_t local_10;\n"), "{pads}");
    assert!(!(body + &pads).contains("rsp - "), "{pads}");
}

/// `logs` of `tests/fixtures/pad_slots` calls `alloca`, so the depth of its
/// stack at a call is not known. Its handler's two `push`es of arguments are
/// below everything the function has in its frame: they are variables of the
/// handler, and nothing at an offset from the function's `rsp`, where
/// `rsp - 8` and `rsp - 0x10` are the saved `rbp` and `rbx`.
#[test]
fn what_a_handler_pushes_at_an_unknown_depth_is_no_slot_of_the_function() {
    let bytes =
        fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pad_slots/alloca.so"))
            .unwrap();
    let cold = Cold::new("onecall-pad-alloca", &bytes);
    for view in [
        &["0x470", "--quiet"][..],
        &["0x470", "--quiet", "--readable"],
    ] {
        let answer = cold.cold("decompile", view);
        settled(&answer);
        let text = answer["pseudocode"].as_str().unwrap();
        let (body, pads) = text.split_once("\n}\n").unwrap();
        assert!(body.contains("*(uint64_t*)(rsp - 0x10) = rbx;"), "{body}");
        assert!(pads.contains("trace("), "{pads}");
        assert!(!pads.contains("rsp - "), "{pads}");
    }
}

/// `named.so` is `slots.so` with debug information: the variable in the frame
/// has its name of the source in the body and in the handler.
#[test]
fn a_frame_slot_the_debug_information_names_has_that_name_in_the_handler() {
    let bytes =
        fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pad_slots/named.so"))
            .unwrap();
    let cold = Cold::new("onecall-pad-named", &bytes);
    let store = cold.store("store");
    ok(&store, &["types-load", &cold.path, &cold.path]);
    for view in [&[][..], &["--readable"]] {
        let parts = |address: &str| {
            let call = [&["decompile", &cold.path, address, "--quiet"][..], view].concat();
            let answer = ok(&store, &call);
            settled(&answer);
            let text = answer["pseudocode"].as_str().unwrap().to_owned();
            let (body, pads) = text.split_once("\n}\n").unwrap();
            assert!(!text.contains("rsp - "), "{text}");
            (body.to_owned(), pads.to_owned())
        };
        // `kept = (u64)v + 5;`, `return kept * 2 + 1;`
        let (body, pads) = parts("0x520");
        assert!(body.contains("\n    kept = 1;\n"), "{body}");
        assert!(body.contains("return kept * 2 + 1;"), "{body}");
        assert!(pads.contains("\n    kept = (uint64_t)"), "{pads}");
        // `a = kept + (u64)v;`
        let (body, pads) = parts("0x61e");
        assert!(body.contains("\n    kept = a * 3;\n"), "{body}");
        assert!(pads.contains(" + kept;"), "{pads}");
        // `kept = (u64)v + 20;` in one handler, `return kept + (u64)v * 100;`
        // in the other one.
        let (body, pads) = parts("0x665");
        assert!(body.contains("\n    kept = 1;\n"), "{body}");
        assert!(pads.contains("\n    kept = (uint64_t)"), "{pads}");
        assert!(pads.contains(" * 0x64 + kept;"), "{pads}");
    }
}

/// `tests/fixtures/handed_values` (see its README): where a catch handler
/// goes back into the body, a register the handler wrote, or that the body
/// changed between the calls that throw, has a name of its own from there
/// on. The body's lines, the pads and the handlers behind read that name.
#[test]
fn a_register_a_catch_handler_hands_back_has_a_name_of_its_own() {
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/handed_values/handed.so"),
    )
    .unwrap();
    let cold = Cold::new("onecall-handed-values", &bytes);
    // The body up to the place a handler goes on at, the name there, the
    // body behind, and the routines.
    let parts = |address: &str, before: &str| {
        let answer = cold.cold("decompile", &[address, "--quiet"]);
        settled(&answer);
        let text = answer["pseudocode"].as_str().unwrap().to_owned();
        let (body, pads) = text.split_once("\n}\n").unwrap();
        let (front, rest) = body.split_once(" = __handed_rbx(0x").unwrap();
        let (target, rest) = rest.split_once(", ").unwrap();
        let (value, behind) = rest.split_once(");").unwrap();
        assert_eq!(value, before, "{text}");
        let name = front.rsplit(' ').next().unwrap().to_owned();
        assert!(
            !behind.contains(&format!("({before})")) && !behind.contains(&format!(" {before};")),
            "{text}"
        );
        let end = format!("__continue_in_body(0x{target});");
        assert!(pads.contains(&end), "{text}");
        (name, behind.to_owned(), pads.to_owned())
    };
    // `drop` and the return read what `load(b)` gave when `may(1)` threw,
    // and so does the cleanup of `may(2)`.
    for (address, before) in [("0x6a0", "v1"), ("0x740", "rdi")] {
        let (name, behind, pads) = parts(address, before);
        assert!(behind.contains(&format!("drop({name});")), "{behind}");
        assert!(behind.contains(&format!("return {name};")), "{behind}");
        assert!(pads.contains(&format!("drop({name})")), "{pads}");
        assert!(!pads.contains(&format!("drop({before})")), "{pads}");
        assert!(pads.contains("); // rbx = v"), "{pads}");
    }
    let (name, behind, pads) = parts("0x6f0", "v1");
    assert!(behind.contains(&format!("return {name};")), "{behind}");
    assert!(pads.contains(&format!("drop({name})")), "{pads}");
    // The handler of `between` writes no register, so it lists none.
    let (name, behind, pads) = parts("0x7d0", "v1");
    assert!(behind.contains(&format!("drop({name});")), "{behind}");
    assert!(behind.contains(&format!("return {name};")), "{behind}");
    assert!(!pads.contains("// rbx"), "{pads}");

    let text = |address: &str| {
        let answer = cold.cold("decompile", &[address, "--quiet"]);
        settled(&answer);
        answer["pseudocode"].as_str().unwrap().to_owned()
    };
    // The way back to the top of the loop: the first call of the loop finds
    // `load(a)` or what the handler loaded.
    let again = text("0x790");
    let (body, pads) = again.split_once("\n}\n").unwrap();
    assert!(body.contains("return __handed_rbx(0x"), "{again}");
    assert!(!pads.contains("drop(v1)"), "{again}");
    // The throw of `may(2)` goes on at the last call without the sum the
    // text names behind `may(2)`.
    let bypassed = text("0x820");
    let (body, _) = bypassed.split_once("\n}\n").unwrap();
    let (tried, behind) = body.split_once("} catch (").unwrap();
    let (front, _) = tried.split_once(" = (uint32_t)(v1 + 1);\n").unwrap();
    assert!(front.contains("may(2);"), "{bypassed}");
    assert!(behind.contains("may((uint32_t)(v1 + 1));"), "{bypassed}");
    // Nothing the body reads differs.
    let same = text("0x870");
    assert!(!same.contains("__handed_"), "{same}");
    assert!(same.contains("__continue_in_body(0x"), "{same}");
}

/// `tests/fixtures/handed_results` (see its README): where a handler goes back
/// to the body, a register holds what a call left there, on the body's way or
/// on the handler's.
#[test]
fn a_call_result_a_handler_hands_back_has_a_name_of_its_own() {
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/handed_results/results.so"),
    )
    .unwrap();
    let cold = Cold::new("onecall-handed-results", &bytes);
    // The body and the routines of the function, and the address of the body
    // its handler goes on at.
    let parts = |address: &str| {
        let answer = cold.cold("decompile", &[address, "--quiet"]);
        settled(&answer);
        let text = answer["pseudocode"].as_str().unwrap().to_owned();
        let (body, pads) = text.split_once("\n}\n").unwrap();
        let (_, rest) = pads.split_once("__continue_in_body(0x").unwrap();
        let (target, _) = rest.split_once(')').unwrap();
        (body.to_owned(), pads.to_owned(), target.to_owned())
    };
    // `return r + 1` reads `load(a + 7)` or the handler's `load(b)`, which
    // reaches the body through one branch and through three.
    for address in ["0x990", "0xa00"] {
        let (body, pads, target) = parts(address);
        assert!(body.contains("v1 = load(rdi + 7);"), "{body}");
        let read = format!("return __handed_rax(0x{target}, v1) + 1;");
        assert!(body.contains(&read), "{body}");
        assert!(pads.contains("v1 = load("), "{pads}");
        assert!(pads.contains("rax = v1"), "{pads}");
    }
    // Both halves of the result: the first in the register it was moved to,
    // the second where the call left it.
    for (address, second, operator) in [("0xab0", 5, "^"), ("0xad0", 0, "+")] {
        let (body, pads, target) = parts(address);
        assert!(body.contains("v2 = __result_rdx();"), "{body}");
        let read =
            format!("return __handed_rbx(0x{target}, v1) {operator} __handed_rdx(0x{target}, v2);");
        assert!(body.contains(&read), "{body}");
        assert!(pads.contains(&format!("rdx = {second}")), "{pads}");
    }
    let (body, _, target) = parts("0xaf0");
    assert!(body.contains("load_real(rdi);"), "{body}");
    assert!(
        body.contains(&format!("__handed_xmm0(0x{target}, ")),
        "{body}"
    );
    // Case 0 leaves 1 in the register of `v`, but the text does not show the
    // cases: `table[1] = v` and the return may read what one left.
    let (body, pads, target) = parts("0xb30");
    assert!(pads.contains("__jump_indirect("), "{pads}");
    let read = format!("v2 = __handed_rbx(0x{target}, v1);");
    assert!(body.contains(&read), "{body}");
    assert!(
        body.contains(" + 4) = v2;") && body.contains("return v2;"),
        "{body}"
    );
}

/// `tests/fixtures/handed_calls` (see its README): a call of a function of
/// the image itself need not end what the handler has in `rcx`, and the
/// handler's list names the second result of its own call where the body
/// reads it.
#[test]
fn what_a_handler_has_over_and_from_its_calls_is_handed_back() {
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/handed_calls/calls.so"),
    )
    .unwrap();
    let cold = Cold::new("onecall-handed-calls", &bytes);
    let parts = |address: &str| {
        let answer = cold.cold("decompile", &[address, "--quiet"]);
        settled(&answer);
        let text = answer["pseudocode"].as_str().unwrap().to_owned();
        let (body, pads) = text.split_once("\n}\n").unwrap();
        let (_, rest) = pads.split_once("__continue_in_body(0x").unwrap();
        let (target, rest) = rest.split_once(");").unwrap();
        let list = rest.lines().next().unwrap().to_owned();
        (
            body.to_owned(),
            pads.to_owned(),
            target.to_owned(),
            list + ",",
        )
    };
    // `first * 5 + second`: both may be the handler's, `counter * b` and
    // `counter - 3`.
    let (body, pads, target, list) = parts("0x8d0");
    let read = format!(
        "return __handed_rbx(0x{target}, rdi + v1) * 5 + __handed_rcx(0x{target}, v1 ^ rsi);"
    );
    assert!(body.contains(&read), "{body}");
    assert!(list.contains("rcx = v1 - 3,"), "{pads}");
    assert!(list.contains("rbx = v1 * rsi,"), "{pads}");
    // The handler's own `pair_of(b)`: its second half is in the list, in
    // `rdx` or where the handler moved it.
    for (address, reads, listed) in [
        (
            "0x920",
            &["rax", "rdx"][..],
            &["rax = v1,", "rdx = v2,"][..],
        ),
        ("0x960", &["rbx"], &["rbx = v1,"]),
    ] {
        let (body, pads, target, list) = parts(address);
        for read in reads {
            let read = format!("__handed_{read}(0x{target}, ");
            assert!(body.contains(&read), "{body}");
        }
        let second = listed.last().unwrap().split_once(" = ").unwrap().1;
        let result = format!("{} = __result_rdx();", second.trim_end_matches(','));
        assert!(pads.contains(&result), "{pads}");
        for entry in listed {
            assert!(list.contains(entry), "{pads}");
        }
    }
    let (body, pads, target, list) = parts("0x990");
    for (register, value) in [("xmm0", "v2"), ("xmm1", "v3")] {
        let read = format!("__handed_{register}(0x{target}, ");
        assert!(body.contains(&read), "{body}");
        let result = format!("{value} = __result_{register}();");
        assert!(pads.contains(&result), "{pads}");
        assert!(list.contains(&format!("{register} = {value},")), "{pads}");
    }
}

/// `tests/fixtures/pushed_args` (see its README): the unwinder pops the
/// stack arguments a call pushed before it enters the call's landing pad,
/// so a pad addresses the frame objects of its function from the stack
/// pointer the function has after the call, not at it. Indirect calls
/// enter pads too.
#[test]
fn landing_pads_are_entered_with_pushed_arguments_popped() {
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pushed_args/pushed.so"),
    )
    .unwrap();
    let cold = Cold::new("onecall-pushed-args", &bytes);
    let text = |address: &str| {
        let answer = cold.cold("decompile", &[address]);
        settled(&answer);
        answer["pseudocode"].as_str().unwrap().to_owned()
    };
    // The guard is at `rsp + 8` in the body and in the pad: the body's
    // `rsp - 0x10`. The call pushed 16 bytes the pad does not see.
    let pushed = text("0x18e0");
    assert!(
        pushed.contains("    Guard::~Guard(rsp - 0x10);\n"),
        "{pushed}"
    );
    let pad = &pushed[pushed.find("void landing_pad_193d() {").unwrap()..];
    assert!(pad.contains("    Guard::~Guard(rsp - 0x10);\n"), "{pushed}");
    // A shared pad entered from a call with pushed arguments and from one
    // without: both give it the same stack pointer.
    let mixed = text("0x1960");
    let pad = &mixed[mixed.find("void landing_pad_19ca() {").unwrap()..];
    assert!(pad.contains("    Guard::~Guard(rsp - 0x18);\n"), "{mixed}");
    // A pad entered only from an indirect call, which pushed 24 bytes
    // after aligning the stack by 8.
    let indirect = text("0x19e0");
    let pad = &indirect[indirect.find("void landing_pad_1a45() {").unwrap()..];
    assert!(
        pad.contains("    Guard::~Guard(rsp - 0x18);\n"),
        "{indirect}"
    );
}

/// `tests/fixtures/cxx_calls` (see its README): calls through PLT entries
/// whose relocations bind symbols the object defines are named by those
/// symbols, printed as the C++ names they decode to, in the callers and in
/// the entries themselves.
#[test]
fn calls_through_plt_entries_print_the_cxx_names_they_bind() {
    let bytes =
        fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cxx_calls/calls.so"))
            .unwrap();
    let cold = Cold::new("onecall-cxx-calls", &bytes);
    // The quiet view: the comment on calls with inferred arguments is not
    // what this test is about.
    let text = |address: &str| {
        let answer = cold.cold("decompile", &[address, "--quiet"]);
        settled(&answer);
        answer["pseudocode"].as_str().unwrap().to_owned()
    };
    for (address, lines) in [
        (
            "0x1b90",
            &[
                "zoo::Animal::count(rdi, 7);\n",
                "zoo::Animal::count((uint32_t)rdi, 9)",
            ][..],
        ),
        ("0x1bd0", &["    zoo::make_trio(rsp - 0x20, rdi);\n"]),
        ("0x1c40", &["pick_long(rdi, 5);\n", "pick_long(rdi, 6)"]),
        (
            "0x1c70",
            &[
                "    zoo::Animal::Animal(rsp - 0x20, rsi);\n",
                "    zoo::Animal::operator_aS(rdi, rsp - 0x20);\n",
                "zoo::Animal::~Animal(rsp - 0x20);\n",
            ],
        ),
        (
            "0x1cd0",
            &[
                "// name: zoo::Animal::walk\n",
                "    return zoo::Animal::walk(rdi, rsi); /* tail call */\n",
            ],
        ),
    ] {
        let shown = text(address);
        for line in lines {
            assert!(shown.contains(line), "{address}: {shown}");
        }
        assert!(!shown.contains("_Z"), "{shown}");
        assert!(!shown.contains("sub_1d"), "{shown}");
    }
    let plains = text("0x1c00");
    assert_eq!(plains.matches(" plain(").count(), 2, "{plains}");
    // The symbol gives the count when it settles `this` and a hidden
    // result: a destructor takes `this` alone, so the register handed on
    // is shown. A non-const member may be static and may return a class
    // through a hidden pointer: what it is handed on is what the function
    // the entry's relocation binds reads.
    let drop = text("0x1b60");
    assert!(
        drop.contains("    return zoo::Animal::~Animal(rdi); /* tail call */\n"),
        "{drop}"
    );
    for (address, line) in [
        (
            "0x1b70",
            "    return zoo::Animal::walk(rdi, rsi); /* tail call */\n",
        ),
        (
            "0x1b80",
            "    return zoo::Animal::rest(rdi, rsi); /* tail call */\n",
        ),
        (
            "0x1bc0",
            "    return zoo::Animal::operator_aS(rdi, rsi); /* tail call */\n",
        ),
    ] {
        let shown = text(address);
        assert!(shown.contains(line), "{shown}");
    }
}

/// `tests/fixtures/void_returns` (see its README): a result each caller
/// hands on to callers that overwrite it is inferred no result, on ELF and
/// on PE, through returns and through a tail jump: the text keeps the
/// value and claims no type; a result that is read stays, and so does one
/// the function computes for its return alone.
#[test]
fn a_result_handed_on_to_callers_that_ignore_it_is_void() {
    for (file, functions) in [
        (
            "void.so",
            [
                ("0x1480", false),
                ("0x1490", true),
                ("0x14b0", true),
                ("0x14d0", true),
                ("0x14e0", false),
            ],
        ),
        (
            "void.dll",
            [
                ("0x180001010", false),
                ("0x180001020", true),
                ("0x180001050", true),
                ("0x180001070", true),
                ("0x180001080", false),
            ],
        ),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/void_returns")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-void-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", false);
        let row = |address: &str| {
            rows.iter()
                .find(|row| row.0 == address)
                .unwrap_or_else(|| panic!("{file}: no row {address}"))
        };
        for (address, void) in functions {
            let (_, status, text, _) = row(address);
            assert_eq!(status, "complete", "{file} {address}: {text}");
            let name = format!("sub_{}(", address.trim_start_matches("0x"));
            let header = text
                .lines()
                .find(|line| line.contains(&name))
                .unwrap_or_else(|| panic!("{file} {address}: {text}"));
            let expected = if void { "/*?*/ uint64_t " } else { "uint64_t " };
            assert!(header.starts_with(expected), "{file} {address}: {text}");
            assert_eq!(inferred_void(text), void, "{file} {address}: {text}");
        }
    }
}

/// `tests/fixtures/zeroed_args` (see its README): a callee that zeroes
/// an argument register for a call of its own reads only the arguments it
/// uses, so a wrapper that sets no register passes it, and takes, only
/// those, on ELF and on PE.
#[test]
fn a_register_a_callee_zeroes_is_no_argument_of_it() {
    for (file, wrapper, line) in [
        (
            "zeroed.so",
            "0x13d0",
            [
                "/*?*/ uint64_t sub_13d0(uint64_t rdi) {",
                "    sub_13a0(rdi);",
            ],
        ),
        (
            "zeroed.dll",
            "0x180001050",
            [
                "/*?*/ uint64_t sub_180001050(uint64_t rcx) {",
                "    sub_180001020(rcx);",
            ],
        ),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/zeroed_args")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-zeroed-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", false);
        let (_, status, text, _) = rows
            .iter()
            .find(|row| row.0 == wrapper)
            .unwrap_or_else(|| panic!("{file}: no row {wrapper}"));
        assert_eq!(status, "complete", "{file}: {text}");
        for expected in line {
            assert!(
                text.lines().any(|shown| shown == expected),
                "{file}: {text}"
            );
        }
    }
}

/// `tests/fixtures/lifecycle_void` (see its README): a function only the
/// loader calls as far as the image shows, from an ELF lifecycle array, or
/// one the image also calls directly without reading the result, is
/// inferred to return nothing (the line names the array), and its text
/// keeps the value; one whose address is also held elsewhere keeps its
/// result, unknown.
#[test]
fn lifecycle_slots_add_to_unread_direct_calls() {
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/lifecycle_void/life.so"),
    )
    .unwrap();
    let cold = Cold::new("onecall-lifecycle-void", &bytes);
    let rows = sweep_export(&cold, "store", "rows.tsv", false);
    for (address, header, line) in [
        (
            "0x1440",
            "/*?*/ uint64_t note(",
            Some("// return type: unknown (RAX, or its first double argument unchanged)"),
        ),
        (
            "0x1460",
            "/*?*/ uint64_t setup(",
            Some(
                "// return type: inferred void (called only by the loader from its .init_array as far as the image shows)",
            ),
        ),
        (
            "0x1480",
            "/*?*/ uint64_t teardown(",
            Some(
                "// return type: inferred void (RAX, or its first double argument unchanged; called only by the loader from its .fini_array as far as the image shows)",
            ),
        ),
        (
            "0x14a0",
            "/*?*/ uint64_t hooked(",
            Some("// return type: unknown (RAX, or void)"),
        ),
        (
            "0x14b0",
            "/*?*/ uint64_t again(",
            Some(
                "// return type: inferred void (RAX, or its first double argument unchanged; no caller reads RAX, RDX or XMM0)",
            ),
        ),
    ] {
        let (_, status, text, _) = rows
            .iter()
            .find(|row| row.0 == address)
            .unwrap_or_else(|| panic!("no row {address}"));
        assert_eq!(status, "complete", "{address}: {text}");
        assert!(
            text.lines().any(|line| line.starts_with(header)),
            "{address}: {text}"
        );
        match line {
            Some(line) => assert!(text.lines().any(|shown| shown == line), "{address}: {text}"),
            None => assert!(!text.contains("// return type:"), "{address}: {text}"),
        }
    }
}

/// `tests/fixtures/held_result` (see its README): a function whose callers
/// ignore its result still returns one when it writes RAX for its return
/// alone; one that only leaves a call's result there returns nothing.
#[test]
fn a_result_written_for_the_return_alone_survives_unread_callers() {
    let bytes =
        fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/held_result/held.so"))
            .unwrap();
    let cold = Cold::new("onecall-held-result", &bytes);
    let rows = sweep_export(&cold, "store", "rows.tsv", false);
    for (address, header, returned) in [
        ("0x1480", "uint64_t held(", Some("    return v1;")),
        ("0x14b0", "uint64_t one(", Some("    return 1;")),
        ("0x14c0", "/*?*/ uint64_t dropped(", None),
    ] {
        let (_, status, text, _) = rows
            .iter()
            .find(|row| row.0 == address)
            .unwrap_or_else(|| panic!("no row {address}"));
        assert_eq!(status, "complete", "{address}: {text}");
        assert!(
            text.lines().any(|line| line.starts_with(header)),
            "{address}: {text}"
        );
        if let Some(returned) = returned {
            assert!(
                text.lines().any(|line| line == returned),
                "{address}: {text}"
            );
        }
    }
    // The evidence of the inferred type is in the text.
    let dropped = &rows.iter().find(|row| row.0 == "0x14c0").unwrap().2;
    assert!(
        dropped.contains("no caller reads RAX, RDX or XMM0)\n"),
        "{dropped}"
    );
    assert!(!dropped.contains("declared void"), "{dropped}");
    // A call whose callee's reads are a lower bound prints `(?)`, and the
    // caller's declaration says its parameters may be incomplete.
    let via = &rows.iter().find(|row| row.0 == "0x1520").unwrap().2;
    assert!(via.contains("pass_on(?)"), "{via}");
    assert!(
        via.contains("a call shown with `(?)` may take arguments this function received"),
        "{via}"
    );
}

/// `tests/fixtures/symbol_void` (see its README): a tail call of an import
/// whose Itanium symbol says it returns nothing (`operator delete`, through
/// a PLT stub or the GOT) leaves the caller no result; a tail call of a C
/// import that returns a value keeps it. The symbols of functions the image
/// defines prove nothing (identical-code folding may give their code to a
/// function that returns a value): constructors, destructors and a void
/// template that end with another call's result keep it. `relay` is
/// inferred void because its one caller ignores its result.
#[test]
fn a_function_whose_symbol_says_it_returns_nothing_is_void() {
    // note, Box::Box (exported), Box::~Box, Box::~Box (deleting), relay,
    // drop, span, keep<long>.
    let expected = [false, false, false, true, true, true, false, false];
    // relay's `void` rests on its caller: inferred, the value kept.
    let inferred = [false, false, false, false, true, false, false, false];
    let libc = [
        "0x1620", "0x1640", "0x1660", "0x1680", "0x16b0", "0x1720", "0x1740", "0x1760",
    ];
    let nolibc = [
        "0x15e0", "0x1600", "0x1620", "0x1640", "0x1670", "0x16e0", "0x1700", "0x1720",
    ];
    for (file, addresses) in [
        ("box.so", libc),
        ("box_noplt.so", libc),
        ("box_nolibc.so", nolibc),
    ] {
        let functions = addresses.into_iter().zip(expected).zip(inferred);
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/symbol_void")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-symbol-void-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", false);
        for ((address, void), inferred) in functions {
            let (_, status, text, _) = rows
                .iter()
                .find(|row| row.0 == address)
                .unwrap_or_else(|| panic!("{file}: no row {address}"));
            assert_eq!(status, "complete", "{file} {address}: {text}");
            let header = text
                .lines()
                .find(|line| line.ends_with(" {") && line.contains('(') && !line.starts_with(' '))
                .unwrap_or_else(|| panic!("{file} {address}: {text}"));
            assert_eq!(inferred_void(text), inferred, "{file} {address}: {text}");
            if inferred {
                continue;
            }
            assert_eq!(
                header.starts_with("void "),
                void,
                "{file} {address}: {text}"
            );
            if void {
                assert!(!text.contains("return note("), "{file} {address}: {text}");
            }
        }
    }
}

/// `tests/fixtures/void_proofs/rax_copy.so` (see its README): GCC copies
/// `list_unlink`'s first argument to RAX at the entry and reads the copy
/// on every path but one. That path returns with RAX as the copy left it,
/// but the copy is a temporary, not a result: the function returns
/// nothing, and its only caller ignores RAX. `list_reset` sets RAX for its
/// return alone: a result, proven, whatever its caller reads.
#[test]
fn a_register_copy_read_on_another_path_is_no_result() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/void_proofs/rax_copy.so");
    let cold = Cold::new("onecall-void-proofs-rax-copy", &fs::read(path).unwrap());
    let answer = |function: &str| {
        let answer = cold.cold("decompile", &[function, "--quiet"]);
        settled(&answer);
        assert_eq!(answer["status"], "complete", "{function}: {answer}");
        answer
    };
    let found = answer("list_unlink");
    let text = found["pseudocode"].as_str().unwrap();
    assert!(inferred_void(text), "{text}");
    assert!(text.contains("\n/*?*/ uint64_t list_unlink("), "{text}");
    let stored = &found["decompilation"]["return_type"];
    assert_eq!(stored["status"], "inferred", "{found}");
    assert_eq!(stored["type"], "void", "{found}");
    let found = answer("list_reset");
    let text = found["pseudocode"].as_str().unwrap();
    assert!(!text.contains("// return type:"), "{text}");
    assert!(!text.contains("/*?*/"), "{text}");
    assert!(text.contains("\nuint64_t list_reset("), "{text}");
    assert_eq!(
        found["decompilation"]["return_type"]["status"], "proven",
        "{found}"
    );
}

/// `tests/fixtures/void_proofs/shared_tail.dll` (see its README):
/// `init_all`, a function returning nothing, calls `obj_init` twice and
/// jumps to it at its end: a third call, whose result is not proven as
/// `init_all`'s. With the calls gone nothing tells where `obj_init` starts,
/// and the jump takes its code into `init_all`: the RAX that code sets is
/// not proven either. `obj_init` itself sets RAX for its return: proven.
#[test]
fn a_result_set_by_code_another_function_starts_at_is_not_proven() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/void_proofs/shared_tail.dll");
    let calling = fs::read(path).unwrap();
    let mut alone = calling.clone();
    // The two calls, 0x18000100d and 0x18000101e.
    for call in [
        [0x31, 0xd2, 0xe8, 0x2e, 0, 0, 0],
        [0, 0, 0xe8, 0x1d, 0, 0, 0],
    ] {
        let at = alone.windows(7).position(|bytes| bytes == call).unwrap();
        // nop dword [rax+rax]
        alone[at + 2..at + 7].copy_from_slice(&[0x0f, 0x1f, 0x44, 0, 0]);
    }
    for (name, image, evidence, result) in [
        (
            "onecall-void-proofs-tail-call",
            &calling,
            "RAX from sub_180001040()",
            "sub_180001040(&g_180004010, 2); /* tail call */",
        ),
        (
            "onecall-void-proofs-shared-tail",
            &alone,
            "RAX",
            "/*?*/ (uint64_t)&g_180004010;",
        ),
    ] {
        let cold = Cold::new(name, image);
        let answer = |function: &str| {
            let answer = cold.cold("decompile", &[function, "--quiet"]);
            settled(&answer);
            assert_eq!(answer["status"], "complete", "{function}: {answer}");
            answer
        };
        let found = answer("init_all");
        let text = found["pseudocode"].as_str().unwrap();
        // XMM0 is also as `init_all` was entered: the evidence names both.
        assert!(
            text.starts_with(&format!(
                "// return type: unknown ({evidence}, or its first float argument unchanged)\n\
                 /*?*/ uint64_t init_all() {{\n"
            )),
            "{text}"
        );
        assert!(text.contains(&format!("\n    return {result}\n")), "{text}");
        assert_eq!(
            found["decompilation"]["return_type"]["status"], "unknown",
            "{found}"
        );
        let found = answer("0x180001040");
        assert_eq!(
            found["decompilation"]["return_type"]["status"], "proven",
            "{found}"
        );
    }
}

/// `tests/fixtures/return_type_proofs` (see its README): functions whose
/// return type the code leaves open get no proven type, with evidence that
/// says why: a load kept for a volatile read, a partial body, a prototyped
/// callee's double in XMM0, the first double argument returned untouched,
/// a jump into code another function starts at, and no return at all.
/// Before, each was proven. A double computed for the return, a
/// constructor returning `this` and the callers' inferences stay.
#[test]
fn return_types_the_code_leaves_open_are_not_proven() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/return_type_proofs");
    let cases: &[(&str, &[(&str, &str, &str)])] = &[
        (
            "vol_gcc.so",
            &[
                ("v_touch", "unknown", "RAX"),
                ("v_touch64", "unknown", "RAX"),
                ("v_ack", "unknown", "RAX"),
                ("a_touch", "unknown", "RAX"),
                ("i_touch", "unknown", "RAX"),
            ],
        ),
        (
            "vol_clang.so",
            &[("v_touch", "unknown", "RAX"), ("a_touch", "unknown", "RAX")],
        ),
        (
            "vol.dll",
            &[
                ("v_touch", "unknown", "RAX, or void"),
                ("v_touch64", "unknown", "RAX, or void"),
                ("v_ack", "unknown", "RAX, or void"),
            ],
        ),
        (
            "rd_gcc.so",
            &[
                ("r_rdrand", "unknown", "partial: "),
                ("r_rdrand_i", "unknown", "partial: "),
                ("r_rdtsc", "unknown", "RAX"),
                ("r_xchg", "unknown", "RAX"),
            ],
        ),
        (
            "keep_gcc.so",
            &[
                ("k_strtod", "unknown", "XMM0 from strtod()"),
                ("k_comp", "proven", ""),
            ],
        ),
        (
            "keepw2_mingw.dll",
            &[("w_atof", "unknown", "XMM0 from atof()")],
        ),
        (
            "proto_gcc.so",
            &[
                ("d_strtod", "unknown", "XMM0 from strtod()"),
                ("f_strtof", "unknown", "XMM0 from strtof()"),
            ],
        ),
        (
            "flt.dll",
            &[
                ("p_strtod", "unknown", "XMM0 from strtod()"),
                ("p_atof", "unknown", "XMM0 from atof()"),
                ("l_half", "proven", ""),
            ],
        ),
        (
            "arg_gcc.so",
            &[
                (
                    "a_id",
                    "unknown",
                    "void, or its first double argument unchanged",
                ),
                (
                    "a_bump",
                    "unknown",
                    "void, or its first double argument unchanged",
                ),
                (
                    "a_store",
                    "unknown",
                    "void, or its first double argument unchanged",
                ),
                (
                    "a_fid",
                    "unknown",
                    "void, or its first double argument unchanged",
                ),
                (
                    "a_bump_got",
                    "unknown",
                    "RAX, or its first double argument unchanged",
                ),
            ],
        ),
        (
            "jmp.dll",
            &[(
                "vi",
                "unknown",
                "RAX as code another function may start at leaves it",
            )],
        ),
        (
            "noret_gcc.so",
            &[
                ("n_int", "unknown", "never returns"),
                ("n_dbl", "unknown", "never returns"),
                ("n_void", "unknown", "never returns"),
            ],
        ),
        (
            "inf_gcc.so",
            &[
                ("inc", "inferred", "1 call site reads RAX"),
                ("hd", "inferred", "2 call sites read XMM0"),
            ],
        ),
        ("ctor.dll", &[("0x180001000", "proven", "")]),
        (
            "stored.dll",
            &[
                ("inherit", "unknown", "RAX"),
                ("heard", "unknown", "XMM0 may hold a double result"),
                ("plus1", "proven", ""),
                ("twice", "proven", ""),
            ],
        ),
        (
            "wrap.dll",
            &[
                ("0x180001000", "unknown", "RAX, or void"),
                ("say_twice", "proven", ""),
            ],
        ),
        ("leaf.dll", &[("install", "unknown", "RAX")]),
        (
            "adjacent.dll",
            &[(
                "vi",
                "unknown",
                "RAX as code another function may start at leaves it",
            )],
        ),
        (
            "tail.dll",
            &[
                (
                    "vc",
                    "unknown",
                    "RAX as code another function may start at leaves it",
                ),
                (
                    "vd",
                    "unknown",
                    "RAX as code another function may start at leaves it",
                ),
            ],
        ),
        (
            "pair_gcc.so",
            &[
                ("r_ll", "proven", "RAX:RDX written for every return"),
                ("r_dd", "proven", "XMM0:XMM1 written for every return"),
                // gcc compiles a function that returns `struct { double d;
                // long l; }` with the stored double to the same bytes.
                ("r_l", "unknown", "XMM0 may hold a double result"),
                ("r_div", "proven", ""),
                ("r_d", "proven", ""),
            ],
        ),
        (
            "stored_sysv_gcc.so",
            &[("poke", "proven", ""), ("keep", "proven", "")],
        ),
        (
            "pair2_gcc.so",
            &[
                ("v_add", "proven", "XMM0:XMM1 written for every return"),
                ("v_scale", "proven", "XMM0:XMM1 written for every return"),
                ("r_ld", "proven", "RAX and XMM0 written for every return"),
                (
                    "w_some",
                    "proven",
                    "RAX:RDX written for a return and read by a caller",
                ),
                ("use_some", "proven", ""),
                (
                    "w_none",
                    "unknown",
                    "RAX:RDX may hold a two-register result",
                ),
            ],
        ),
        (
            "pair3_O0_gcc.so",
            &[
                ("r_il", "proven", "RAX:RDX written for every return"),
                ("r_fff", "proven", "XMM0:XMM1 written for every return"),
                (
                    "pr_mulhi",
                    "unknown",
                    "RAX:RDX may hold a two-register result",
                ),
                ("x_ffl", "proven", "RAX and XMM0 written for every return"),
            ],
        ),
        (
            "pair3_hard_gcc.so",
            &[
                ("v_copy", "unknown", "RAX, or its first double argument"),
                ("v_store", "unknown", "RAX, or its first double argument"),
                ("s_div", "unknown", "RAX:RDX may hold a two-register result"),
                ("z_hi", "unknown", "RAX:RDX may hold a two-register result"),
                (
                    "z_widen",
                    "unknown",
                    "RAX:RDX may hold a two-register result",
                ),
                ("r_i128", "proven", "RAX:RDX written for every return"),
            ],
        ),
        // `call rax; xor eax, eax; ret`: in an image that clears call-used
        // registers (and in a function whose own return clears RDI) RAX is
        // no result; in one that does not, it is, by assumption.
        (
            "zr_hard_gcc.so",
            &[
                ("i_fwd", "unknown", "RAX = 0, or XMM0 from a call"),
                ("i_arg", "unknown", "RAX = 0, or XMM0 from a call"),
                ("r_zero", "proven", ""),
            ],
        ),
        (
            "zr_mixed_gcc.so",
            &[
                ("i_fwd", "proven", ""),
                ("i_arg", "unknown", "RAX = 0, or XMM0 from a call"),
                ("r_zero", "proven", ""),
                ("h_sum", "proven", ""),
            ],
        ),
        // The image's clears end in VEX `vxorps`: still an image that clears.
        (
            "zravx_gcc.so",
            &[("i_fwd", "unknown", "RAX = 0, or XMM0 from a call")],
        ),
        (
            "zr_plain_gcc.so",
            &[
                ("i_fwd", "unknown", "RAX or XMM0 as the call"),
                ("r_zero", "proven", ""),
            ],
        ),
        ("hidden_elf.so", &[("make", "proven", "")]),
        // A path that runs on with RDX as a call left it shows no value,
        // but RAX is written for the return and both callers read it.
        (
            "buy.dll",
            &[("0x180001000", "unknown", "2 call sites read RAX")],
        ),
    ];
    for (file, functions) in cases {
        let cold = Cold::new(
            &format!("onecall-return-type-proofs-{}", file.replace('.', "-")),
            &fs::read(fixtures.join(file)).unwrap(),
        );
        for (function, status, evidence) in *functions {
            let found = cold.cold("decompile", &[function, "--quiet"]);
            settled(&found);
            let claim = &found["decompilation"]["return_type"];
            assert_eq!(claim["status"], *status, "{file} {function}: {found}");
            let stated = claim["evidence"].as_str().unwrap_or_default();
            assert!(stated.contains(evidence), "{file} {function}: {found}");
            assert!(
                *status == "proven" || !stated.is_empty(),
                "{file} {function}: {found}"
            );
            // An unknown type is never shown as a plain header: the default
            // view prints the line and marks the header.
            if *status == "unknown" {
                let text = found["pseudocode"].as_str().unwrap();
                assert!(
                    text.lines()
                        .zip(text.lines().skip(1))
                        .any(
                            |(line, header)| line.starts_with("// return type: unknown (")
                                && header.starts_with("/*?*/ ")
                        ),
                    "{file} {function}: {text}"
                );
            }
        }
    }
    // `--readable` makes no guess of a type left unknown: a node its
    // callers read is never guessed `void` (`void /*~*/`); the header
    // keeps the unverified mark (`/*?*/`) that a type left unknown has.
    let cold = Cold::new(
        "onecall-return-type-proofs-buy-readable",
        &fs::read(fixtures.join("buy.dll")).unwrap(),
    );
    let found = cold.cold("decompile", &["0x180001000", "--readable", "--quiet"]);
    let text = found["pseudocode"].as_str().unwrap();
    assert!(
        !text.contains("/*~*/")
            && text.contains("// return type: unknown (")
            && text.contains("\n/*?*/ void sub_180001000("),
        "{text}"
    );
    // A result 0 after a call that may leave a double, proven where the
    // image shows no clearing of call-used registers, states what it
    // assumes; a plain `return 0` before the epilogue does not.
    let assumed =
        "RAX cleared before a return after a call is the result, not cleared for hardening";
    for (file, function, states) in [
        ("zr_mixed_gcc.so", "i_fwd", true),
        ("zr_mixed_gcc.so", "r_zero", false),
        ("zr_hard_gcc.so", "r_zero", false),
    ] {
        let cold = Cold::new(
            &format!("onecall-return-type-proofs-{}", file.replace('.', "-")),
            &fs::read(fixtures.join(file)).unwrap(),
        );
        let found = cold.cold("decompile", &[function, "--quiet"]);
        let text = found["pseudocode"].as_str().unwrap();
        assert_eq!(text.contains(assumed), states, "{file} {function}: {text}");
    }
    // Both registers of a proven pair as the code leaves them: the low half
    // of a product both read is assigned before the return, and two floats
    // packed in XMM0 are the whole register, not its low lane.
    let cold = Cold::new(
        "onecall-return-type-proofs-pair3-text",
        &fs::read(fixtures.join("pair3_O2_gcc.so")).unwrap(),
    );
    for (function, shown) in [
        (
            "r_i128",
            "    uint64_t v1 = rdi * rsi;\n    return (zw_rax_rdx){ v1 + 1, ",
        ),
        (
            "r_fff",
            "    return (zw_xmm0_xmm1){ /*xmm0*/ (uint128_t)_mm_setr_ps(_mm_cvtss_f32(xmm0), ",
        ),
    ] {
        let found = cold.cold("decompile", &[function, "--quiet"]);
        let text = found["pseudocode"].as_str().unwrap();
        assert!(text.contains(shown), "{text}");
    }
    // A proven two-register result declares the structure of both
    // registers and returns both.
    let cold = Cold::new(
        "onecall-return-type-proofs-pair-text",
        &fs::read(fixtures.join("pair_gcc.so")).unwrap(),
    );
    for (function, header, returned) in [
        ("r_ll", "zw_rax_rdx r_ll(", "return (zw_rax_rdx){ "),
        (
            "r_dd",
            "zw_xmm0_xmm1 r_dd(",
            "return (zw_xmm0_xmm1){ /*double*/ ",
        ),
    ] {
        let found = cold.cold("decompile", &[function, "--quiet"]);
        let text = found["pseudocode"].as_str().unwrap();
        assert!(
            text.contains(header) && text.contains(returned) && !text.contains("/*?*/"),
            "{text}"
        );
    }
    // A function that never returns says so before its header.
    let cold = Cold::new(
        "onecall-return-type-proofs-noret-text",
        &fs::read(fixtures.join("noret_gcc.so")).unwrap(),
    );
    let found = cold.cold("decompile", &["n_int", "--quiet"]);
    let text = found["pseudocode"].as_str().unwrap();
    assert!(
        text.contains("// return type: unknown (never returns)\n/*?*/ void n_int("),
        "{text}"
    );
}

/// `tests/fixtures/return_type_proofs/crt.dll` and `crt_mt.exe` (see its
/// README), built by cl as a /MD DLL and a /MT EXE: the functions of the
/// real startup tables and those given to `atexit` and `_onexit` have the
/// registered type, though the debug directory's section list and the load
/// configuration's volatile metadata hold their addresses. An `int`
/// function cast into the `void` table keeps the result its code computes,
/// and one also called directly is left to its callers.
#[test]
fn functions_in_real_startup_tables_have_the_registered_type() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/return_type_proofs");
    for (file, base) in [
        ("crt.dll", 0x1_8000_0000_u64),
        ("crt_mt.exe", 0x1_4000_0000),
    ] {
        let cold = Cold::new(
            &format!("onecall-return-type-proofs-{}", file.replace('.', "-")),
            &fs::read(fixtures.join(file)).unwrap(),
        );
        let (exit_void, exit_int) = if base == 0x1_8000_0000 {
            (0x1090, 0x10a0)
        } else {
            (0x1070, 0x10a0)
        };
        for (offset, status, evidence, header) in [
            (0x1000, "proven", "void (*)(void) (_initterm)", "void sub_"),
            (0x1010, "proven", "", "uint64_t sub_"),
            (
                0x1030,
                "proven",
                "int (*)(void) (_initterm_e)",
                "uint64_t sub_",
            ),
            (0x1040, "inferred", "", "/*?*/ void sub_"),
            (0x1050, "proven", "void (*)(void) (_initterm)", "void sub_"),
            (exit_void, "proven", "void (*)(void) (atexit)", "void sub_"),
            (
                exit_int,
                "proven",
                "int (*)(void) (_onexit)",
                "uint64_t sub_",
            ),
        ] {
            let address = format!("{:#x}", base + offset);
            let found = cold.cold("decompile", &[&address, "--quiet"]);
            settled(&found);
            let claim = &found["decompilation"]["return_type"];
            assert_eq!(claim["status"], status, "{file} {address}: {found}");
            let stated = claim["evidence"].as_str().unwrap_or_default();
            if evidence.is_empty() {
                assert!(!stated.contains("C runtime"), "{file} {address}: {found}");
            } else {
                assert!(stated.ends_with(evidence), "{file} {address}: {found}");
            }
            let text = found["pseudocode"].as_str().unwrap();
            assert!(
                text.lines().any(|line| line.starts_with(header)),
                "{file} {address}: {text}"
            );
        }
    }
}

/// `tests/fixtures/void_proofs/crt_registered.dll` (see its README): the
/// functions of the tables the C runtime's `_initterm` and `_initterm_e`
/// call, and those given to `atexit`, have the types those routines
/// declare when the runtime alone reaches them. A function also called
/// elsewhere, one whose address is also stored, one in a table code also
/// reads, and one in a table a routine that is not `_initterm` gets, are
/// not proven.
#[test]
fn functions_the_c_runtime_alone_calls_have_the_registered_type() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/void_proofs/crt_registered.dll");
    let cold = Cold::new(
        "onecall-void-proofs-crt-registered",
        &fs::read(path).unwrap(),
    );
    let answer = |function: &str| {
        let answer = cold.cold("decompile", &[function, "--quiet"]);
        settled(&answer);
        assert_eq!(answer["status"], "complete", "{function}: {answer}");
        answer
    };
    let registered = |function: &str, with: &str, header: &str| {
        let found = answer(function);
        let text = found["pseudocode"].as_str().unwrap();
        assert_eq!(
            found["decompilation"]["return_type"]["status"], "proven",
            "{function}: {found}"
        );
        assert!(
            found["decompilation"]["return_type"]["evidence"]
                .as_str()
                .unwrap()
                .ends_with(with),
            "{function}: {found}"
        );
        assert!(text.contains(header), "{function}: {text}");
        assert!(!text.contains("/*?*/"), "{function}: {text}");
        text.to_owned()
    };
    registered(
        "0x1800011c0",
        "int (*)(void) (_initterm_e)",
        "uint64_t sub_1800011c0() {",
    );
    let init = registered(
        "0x1800011f0",
        "void (*)(void) (_initterm)",
        "void sub_1800011f0() {",
    );
    assert!(init.contains("atexit(sub_180001210); return;"), "{init}");
    registered(
        "0x180001210",
        "void (*)(void) (atexit)",
        "void sub_180001210() {",
    );
    let copy = registered(
        "0x180001220",
        "void (*)(void) (_initterm)",
        "void sub_180001220() {",
    );
    assert!(!copy.contains("return "), "{copy}");
    registered(
        "0x180001230",
        "void (*)(void) (_initterm)",
        "void sub_180001230() {",
    );
    for function in ["0x180001250", "0x180001260", "0x180001290", "0x1800012c0"] {
        let found = answer(function);
        assert_ne!(
            found["decompilation"]["return_type"]["status"], "proven",
            "{function}: {found}"
        );
        assert!(
            found["pseudocode"]
                .as_str()
                .unwrap()
                .contains("return /*?*/ "),
            "{function}: {found}"
        );
    }
}

/// `tests/fixtures/void_proofs` (see its README): counter-examples to
/// `void` and parameter claims. Each function in the table returns a value
/// or takes an argument; a text that declares it `void` or `()` is wrong.
/// The first function of a code segment, whose one caller ignores its
/// result, is inferred `void`.
#[test]
fn functions_that_return_a_value_are_not_declared_void() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/void_proofs");
    for (file, address, header, line) in [
        // Folded with a value-returning function: the template's void
        // symbol is no proof.
        ("icf_s.so", "0x1300", "uint64_t ", "return "),
        ("icf_s.so", "0x12f0", "uint64_t ", "    return /*?*/ v1;"),
        ("icf_ctor_s.so", "0x1320", "uint64_t ", "return "),
        // Reached through a table of 32-bit offsets besides .init_array:
        // the callers the scan sees say `void`, inferred, and the text
        // keeps the value.
        (
            "lifecycle_reltab.so",
            "0x13f0",
            "uint64_t ",
            "    return /*?*/ v1;",
        ),
        // Volatile loads stay in the text.
        ("volatile_drop.so", "0x13e0", "uint64_t ", "g_status"),
        (
            "volatile_drop_lifecycle.so",
            "0x13e0",
            "uint64_t ",
            "g_total",
        ),
        (
            "volatile_drop_lifecycle.so",
            "0x13f0",
            "uint64_t ",
            "    return /*?*/ *(uint64_t*)&plainv",
        ),
        // A register returned unchanged is read: the wrappers take it.
        (
            "returned_arg.so",
            "0x1340",
            "uint64_t low_of(uint64_t rdi)",
            "rdi",
        ),
        (
            "returned_arg.so",
            "0x1350",
            "uint64_t twice(uint64_t rdi)",
            "low_of(rdi)",
        ),
        (
            "returned_arg.so",
            "0x1360",
            "uint64_t same(uint64_t rdi)",
            "low_of(rdi)",
        ),
    ] {
        let bytes = fs::read(dir.join(file)).unwrap();
        let cold = Cold::new(&format!("onecall-void-proofs-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", false);
        let (_, status, text, _) = rows
            .iter()
            .find(|row| row.0 == address)
            .unwrap_or_else(|| panic!("{file}: no row {address}"));
        assert_eq!(status, "complete", "{file} {address}: {text}");
        let declaration = text
            .lines()
            .find(|line| line.ends_with(" {") && line.contains('(') && !line.starts_with(' '))
            .unwrap_or_else(|| panic!("{file} {address}: {text}"));
        // A declaration that claims no type (`/*?*/`) declares no `void`.
        let declaration = declaration.trim_start_matches("/*?*/ ");
        assert!(declaration.starts_with(header), "{file} {address}: {text}");
        assert!(text.contains(line), "{file} {address}: {text}");
        assert!(!text.contains("(?)"), "{file} {address}: {text}");
    }
    // The program header that maps the code segment names its first
    // function: no reference that keeps the result.
    let bytes = fs::read(dir.join("first_function.so")).unwrap();
    let cold = Cold::new("onecall-void-proofs-first", &bytes);
    let rows = sweep_export(&cold, "store", "rows.tsv", false);
    let (_, status, text, _) = rows.iter().find(|row| row.0 == "0x1350").unwrap();
    assert_eq!(status, "complete", "{text}");
    assert!(text.contains("\n/*?*/ uint64_t first() {"), "{text}");
    assert!(inferred_void(text), "{text}");
    // The PE build: the exported wrappers take the argument too.
    let bytes = fs::read(dir.join("returned_arg.dll")).unwrap();
    let cold = Cold::new("onecall-void-proofs-dll", &bytes);
    let rows = sweep_export(&cold, "store", "rows.tsv", false);
    for name in ["twice(", "same("] {
        let (_, _, text, _) = rows
            .iter()
            .find(|row| {
                row.2
                    .lines()
                    .any(|line| line.contains(name) && line.ends_with(" {"))
            })
            .unwrap_or_else(|| panic!("no row declares {name}"));
        let declaration = text
            .lines()
            .find(|line| line.contains(name) && line.ends_with(" {"))
            .unwrap();
        assert!(!declaration.contains(&format!("{name})")), "{text}");
        assert!(!text.contains("(?)"), "{text}");
    }
}

/// `tests/fixtures/stack_objects` (see its README): frame objects of
/// built code on ELF and on PE.
#[test]
fn frame_objects_of_built_code_are_named() {
    for (file, [eight, buffer, indexed, dog, dynamic, aligned], params) in [
        (
            "stack.so",
            ["0x1900", "0x1930", "0x1960", "0x19d0", "0x1b10", "0x1b50"],
            "uint32_t stack_8, uint32_t stack_10) {",
        ),
        (
            "stack.dll",
            [
                "0x180001170",
                "0x1800011b0",
                "0x1800011e0",
                "0x180001250",
                "0x1800013d0",
                "0x180001410",
            ],
            "uint32_t stack_28, uint32_t stack_30, uint32_t stack_38, uint32_t stack_40) {",
        ),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/stack_objects")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-stack-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        let text = |address: &str| {
            let row = rows
                .iter()
                .find(|row| row.0 == address)
                .unwrap_or_else(|| panic!("{file}: no row {address}"));
            assert_eq!(row.1, "complete", "{file} {address}: {}", row.2);
            row.2.clone()
        };
        // The stack parameters read at 32 bits are the header's.
        let eight = text(eight);
        assert!(eight.contains(params), "{file}: {eight}");
        assert!(!eight.contains("rsp + "), "{file}: {eight}");
        // A buffer only callees touch stays memory: nothing bounds what
        // they reach from its address.
        let buffer = text(buffer);
        assert!(!buffer.contains("local_"), "{file}: {buffer}");
        assert!(buffer.contains("(rsp - 0x38, "), "{file}: {buffer}");
        assert!(
            !buffer
                .contains("the size of an object passed by address is bounded by the frame layout"),
            "{file}: {buffer}"
        );
        // The array read at a variable index and everything above it
        // stay memory.
        let indexed = text(indexed);
        assert!(indexed.contains("(rsp - 0x14, 4)"), "{file}: {indexed}");
        assert!(indexed.contains("(rsp - 0x38, 0x20)"), "{file}: {indexed}");
        // The structure a callee fills, read member by member: memory, as
        // the callee may reach beyond it.
        let dog = text(dog);
        assert!(!dog.contains("field_"), "{file}: {dog}");
        assert!(dog.contains("(rsp - 0x18)"), "{file}: {dog}");
        // alloca and a realigned frame leave every frame address raw.
        for address in [dynamic, aligned] {
            let text = text(address);
            assert!(!text.contains("local_"), "{file}: {text}");
        }
    }
}

/// A System V variadic function tests AL, the vector registers its caller
/// used, before it saves them for `va_arg`: the text reads `(uint8_t)rax`
/// and says what AL holds there. `tests/fixtures/variadic` (gcc) and
/// `tests/fixtures/stack_objects` (zig cc).
#[test]
fn a_variadic_prologue_says_what_al_holds() {
    const CLAUSE: &str = "the function is variadic: AL, `(uint8_t)rax` at entry, holds an upper \
                          bound on the number of vector registers its caller passes arguments in";
    for (dir, file, variadic, plain) in [
        // vfsum saves XMM0..XMM7 and vnamed, whose XMM0 is named,
        // XMM1..XMM7; vsum (va_arg of long only) and fixed save none.
        (
            "variadic",
            "va.so",
            &["0x1090", "0x1150"][..],
            &["0x1000", "0x1140"][..],
        ),
        (
            "stack_objects",
            "stack.so",
            &["0x19f0"][..],
            &["0x1900"][..],
        ),
        // Branches on AL before a store of XMM0 that no save area holds:
        // an AL the function set itself (`setp al`), a flag in entry AL,
        // EAX compared with a count.
        (
            "variadic",
            "notva.so",
            &[][..],
            &["0x1000", "0x101e", "0x1027"][..],
        ),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures")
                .join(dir)
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-variadic-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        let text = |address: &str| {
            rows.iter()
                .find(|row| row.0 == address)
                .unwrap_or_else(|| panic!("{file}: no row {address}"))
                .2
                .clone()
        };
        for address in variadic {
            let text = text(address);
            assert!(text.contains("(uint8_t)rax"), "{file} {address}: {text}");
            assert!(text.contains(CLAUSE), "{file} {address}: {text}");
        }
        for address in plain {
            let text = text(address);
            assert!(!text.contains("variadic"), "{file} {address}: {text}");
        }
    }
}

/// `tests/fixtures/saves`: a register saved in a frame slot whose address
/// also derives other stack addresses (a frame pointer indexing a local
/// array within its bounds), restored on every exit, is a save the text
/// does not show, and so is one into a frame realigned before the pushes;
/// one whose slot's address a call is handed stays, and so does one a
/// printed access may reach through a stack address plus a variable part
/// not bounded away from it (`fp[i]` reads the saved RBP at `i == 0`,
/// `fp[i - 1]` at `i == 1`, a byte index, a pointer stepped in a loop, an
/// index into an array RSP was lowered to by a variable size, a frame
/// address kept in a frame slot and read back alike). A
/// slot clang pushes RAX into only to align the stack, which nothing
/// reads, is not shown either.
#[test]
fn saves_beside_a_frame_pointer_or_an_alloca_are_not_shown() {
    for (file, hidden, shown) in [
        (
            "saves_gcc.so",
            &[
                ("fp_buf", "rbp"),
                ("realigned", "rbp"),
                ("realigned", "r12"),
                ("realigned", "r13"),
                ("realigned", "rbx"),
            ][..],
            &[
                ("frame_out", "rbp"),
                ("vla", "rbp"),
                ("fp_index", "rbp"),
                ("fp_below", "rbp"),
                ("fp_lowered", "rbp"),
                ("fp_bytes", "rbp"),
                ("fp_walk", "rbp"),
                ("fp_raised", "rbp"),
                ("fp_kept", "rbp"),
                ("fp_store", "rbp"),
                ("fp_kept_store", "rbp"),
                ("fp_handed", "rbp"),
            ][..],
        ),
        (
            "saves_gcc_o0.so",
            &[][..],
            &[
                ("fp_lowered", "rbp"),
                ("fp_raised", "rbp"),
                ("fp_kept", "rbp"),
                ("fp_store", "rbp"),
                ("fp_kept_store", "rbp"),
                ("fp_handed", "rbp"),
            ][..],
        ),
        (
            "saves_clang.so",
            &[("keep_two", "rax")][..],
            &[
                ("fp_index", "rbp"),
                ("fp_below", "rbp"),
                ("fp_lowered", "rbp"),
                ("fp_bytes", "rbp"),
                ("fp_walk", "rbp"),
                ("fp_raised", "rbp"),
                ("fp_kept", "rbp"),
                ("fp_store", "rbp"),
                ("fp_kept_store", "rbp"),
                ("fp_handed", "rbp"),
            ][..],
        ),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/saves")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-saves-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        let text = |name: &str| {
            rows.iter()
                .find(|row| row.2.contains(&format!(" {name}(")))
                .unwrap_or_else(|| panic!("{file}: no {name}"))
                .2
                .clone()
        };
        for &(name, register) in hidden {
            let text = text(name);
            assert!(
                !text.contains(&format!(" = {register};")),
                "{file} {name}: {text}"
            );
            assert!(text.contains("saves of "), "{file} {name}: {text}");
            assert!(text.contains(register), "{file} {name}: {text}");
        }
        // Nor is a name for the address of a hidden save.
        if file == "saves_gcc.so" {
            let text = text("realigned");
            assert!(!text.contains("(uint64_t *)((rsp &"), "{text}");
        }
        for &(name, register) in shown {
            let text = text(name);
            assert!(
                text.contains(&format!(" = {register};")),
                "{file} {name}: {text}"
            );
        }
    }
}

/// `tests/fixtures/saves`: a store through a frame address that may write
/// the return address, one slot above RBP's saved copy, leaves the
/// function partial: through the frame address kept in a volatile local
/// (`v[1] = x`, `v[0] = x`) or by an index of unknown range from the frame
/// pointer (`fp[i] = x`). A store into a local array by an index bounded
/// to it does not, and neither does a callee handed the frame address,
/// which is assumed to stay within the object it is handed. A store into
/// a local array below the saves by an index of unknown range
/// (`buf[i] = x`), also through its address kept in a volatile local or
/// handed back by a callee, is taken to stay below the saves, as in valid
/// source, and the text states it, with the call assumption for the
/// callee. A frame address cut to 32 bits and extended back
/// (`c ? buf : (long *)(uint32_t)fp`) is not followed: partial.
#[test]
fn a_store_that_may_write_the_return_address_leaves_the_function_partial() {
    const CLAUSE: &str = "indexed stores from an address below the saves stay below them";
    const CALLS: &str = "assuming each call reaches only the objects it is handed";
    for file in ["saves_gcc.so", "saves_clang.so", "saves_gcc_o0.so"] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/saves")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-return-slot-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        let row = |name: &str| {
            rows.iter()
                .find(|row| row.2.contains(&format!(" {name}(")))
                .unwrap_or_else(|| panic!("{file}: no {name}"))
        };
        for name in ["ret_kept", "fp_store", "fp_kept_store", "buf_trunc"] {
            let row = row(name);
            assert_eq!(row.1, "partial", "{file} {name}: {}", row.2);
            assert!(!row.2.contains(CLAUSE), "{file} {name}: {}", row.2);
        }
        for name in [
            "buf_store",
            "fp_handed",
            "buf_index",
            "buf_kept",
            "buf_handed",
        ] {
            let row = row(name);
            assert_eq!(row.1, "complete", "{file} {name}: {}", row.2);
            assert_eq!(
                row.2.contains(CLAUSE),
                matches!(name, "buf_index" | "buf_kept" | "buf_handed"),
                "{file} {name}: {}",
                row.2
            );
            // The clause on a callee's result names the call assumption too.
            assert_eq!(
                row.2.contains(&format!("{CLAUSE}, {CALLS}")),
                name == "buf_handed",
                "{file} {name}: {}",
                row.2
            );
        }
    }
}

/// `tests/fixtures/indexed_frame`: what the text shows by a name of its own
/// is right only while no element of an array of the stack is one of those
/// slots. In `biased_argument` and `biased_home` one is: `count[digit - '0']`
/// is an element of the parameter that is read next, and the constant the
/// compiler folds it to, 48 elements lower, is no object of the frame, so the
/// functions are partial. Beside an index nobody bounds the header says that
/// it stays inside its array (`beside_argument`). Where it is bounded, or
/// nothing is shown apart from the frame, there is nothing to say.
#[test]
fn an_index_that_may_reach_a_named_slot_is_told() {
    const CLAUSE: &str =
        "an index added to the address of a stack object stays inside that object, not proven";
    // What the readable view says where it leaves out the saves.
    const SAVES: &str =
        "an access through a computed stack address stays in the object it starts from";
    const OUTSIDE: &str = "1 frame address with an index starts outside every object of the frame \
                           and may reach a slot shown apart from it";
    for file in ["indexed.dll", "indexed.so"] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/indexed_frame")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-indexed-{file}"), &bytes);
        for (view, flags) in [("stored", "--verbose"), ("readable", "--readable")] {
            let rows = sweep_export_with(&cold, "store", &format!("{view}.tsv"), &[flags]);
            let row = |name: &str| {
                rows.iter()
                    .find(|row| {
                        (row.2.lines()).any(|line| {
                            line.contains(&format!(" {name}(")) && line.ends_with(") {")
                        })
                    })
                    .unwrap_or_else(|| panic!("{file} {view}: no {name}"))
            };
            // GCC keeps the structure of `biased_home` in the frame, with
            // nothing shown apart from it.
            let partial: &[&str] = match file {
                "indexed.dll" => &["biased_argument", "biased_home"],
                _ => &["biased_argument"],
            };
            for &name in partial {
                let row = row(name);
                assert_eq!(row.1, "partial", "{file} {view}: {}", row.2);
                assert!(row.2.contains(OUTSIDE), "{file} {view}: {}", row.2);
                assert!(!row.2.contains(CLAUSE), "{file} {view}: {}", row.2);
            }
            // These arrays are at the lowest byte of the frame. The only call
            // of `probed` is the stack probe, made before the frame is
            // allocated; the loop of `unrolled` steps its index before the
            // stores; the landing pad of `handled` runs in its function's
            // frame.
            let told: &[&str] = match file {
                "indexed.dll" => &["beside_argument", "probed", "unrolled"],
                _ => &["beside_argument", "handled"],
            };
            for &name in told {
                let row = row(name);
                assert_eq!(row.1, "complete", "{file} {view}: {}", row.2);
                assert!(!row.2.contains(OUTSIDE), "{file} {view}: {}", row.2);
                // Once, in either way, and in the landing pad's own header.
                let routines: Vec<&str> = (row.2.split("// landing pad "))
                    .filter(|text| text.contains(" * 4"))
                    .collect();
                assert_eq!(routines.len(), if name == "handled" { 2 } else { 1 });
                for text in routines {
                    let said = text.matches(CLAUSE).count() + text.matches(SAVES).count();
                    assert_eq!(said, 1, "{file} {view}: {text}");
                }
            }
            for name in ["bounded_beside_argument", "alone"] {
                let row = row(name);
                assert_eq!(row.1, "complete", "{file} {view}: {}", row.2);
                assert!(!row.2.contains(CLAUSE), "{file} {view}: {}", row.2);
            }
        }
    }
}

/// `tests/fixtures/vcall_tables` (see its README): the table pointer in the
/// register the call goes through (`mov rdx, [rcx]; call [rdx + 24]`) is a
/// possible argument in both views, as C code that passes an operations
/// table may leave it there too.
#[test]
fn the_table_a_virtual_call_goes_through_is_a_possible_argument() {
    let file = "vtab.dll";
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/vcall_tables")
            .join(file),
    )
    .unwrap();
    let cold = Cold::new("onecall-vcall-tables", &bytes);
    let store = cold.store("store");
    let text = |address: &str, readable: bool| {
        let mut args = vec!["decompile", cold.path.as_str(), address];
        if readable {
            args.push("--readable");
        }
        ok(&store, &args)["pseudocode"].as_str().unwrap().to_owned()
    };
    let plain = text("0x180001020", false);
    assert!(plain.contains("(*v1[3])(rcx /* rdx=v1? */)"), "{plain}");
    assert!(!plain.contains("/*~"), "{plain}");
    let guessed = text("0x180001020", true);
    assert!(guessed.contains("(*v1[3])(rcx /* rdx=v1? */)"), "{guessed}");
    let tail = text("0x180001000", true);
    assert!(tail.contains("(v1, 3, 7, ? /* r9=v2? */)"), "{tail}");
    // A value set past the table: it is an argument.
    let before = text("0x180001060", true);
    assert!(before.contains("(*v1[1])(rcx, v1, 5)"), "{before}");
    // Microsoft compiler output for C operations tables (`ops.dll`).
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/vcall_tables")
            .join("ops.dll"),
    )
    .unwrap();
    let cold = Cold::new("onecall-vcall-ops", &bytes);
    let store = cold.store("store");
    let text = |address: &str, readable: bool| {
        let mut args = vec!["decompile", cold.path.as_str(), address];
        if readable {
            args.push("--readable");
        }
        ok(&store, &args)["pseudocode"].as_str().unwrap().to_owned()
    };
    // `mov rdx, rax; call [rax]`: copied for the call. Slot 0.
    let run = text("0x180001090", true);
    assert!(run.contains("(**v1)(rcx, v1)"), "{run}");
    // `t->stop(o, t, k)`: R8 set for the call from RDX's entry value; the
    // table stays an argument, and the default text is the readable one.
    let stop = text("0x1800010b0", true);
    assert!(stop.contains("(*v1[1])(rcx, v1, rdx)"), "{stop}");
    assert!(
        text("0x1800010b0", false).contains("(*v1[1])(rcx, v1, rdx)"),
        "default"
    );
    // The object read again from memory after a call that may change it.
    let reread = text("0x180001050", true);
    assert!(reread.contains("(**v1)(*rcx, v1)"), "{reread}");
}

#[test]
fn the_readable_view_marks_its_guesses_and_leaves_the_default_text_alone() {
    for (file, [differ, precise, release, counted]) in [
        ("readable.so", ["0x13a0", "0x13b0", "0x13c0", "0x13d0"]),
        (
            "readable.dll",
            ["0x180001000", "0x180001010", "0x180001020", "0x180001030"],
        ),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/readable")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-readable-{file}"), &bytes);
        let store = cold.store("store");
        // The readable view is quiet: it is compared with the quiet view.
        let decompile = |address: &str, readable: bool| {
            let mut args = vec!["decompile", cold.path.as_str(), address];
            args.push(if readable { "--readable" } else { "--quiet" });
            let answer = ok(&store, &args);
            assert_eq!(answer["status"], "complete", "{file} {address}: {answer}");
            answer
        };
        // The mark of a `float` parameter no call shows stands in both views.
        let unmarked = |text: &str| {
            text.replace("xmm0 /*~*/, ", "xmm0, ")
                .replace("xmm1 /*~*/) {", "xmm1) {")
        };
        // A compare without a parity test is `!=` without NaNs.
        let plain = decompile(differ, false);
        let text = plain["pseudocode"].as_str().unwrap();
        assert!(text.contains("islessgreater("), "{file}: {text}");
        assert!(!unmarked(text).contains("/*~"), "{file}: {text}");
        assert!(plain.get("readable").is_none(), "{file}: {plain}");
        let guessed = decompile(differ, true);
        let text = guessed["pseudocode"].as_str().unwrap();
        assert!(
            text.contains("// guesses: 3 marked /*~*/ (compare without NaNs 1, float parameter 2)\nuint64_t sub_"),
            "{file}: {text}"
        );
        assert!(
            text.contains("return (uint64_t)(xmm0 != xmm1) /*~*/;"),
            "{file}: {text}"
        );
        assert_eq!(guessed["readable"]["guesses"], 3, "{file}: {guessed}");
        assert_eq!(
            guessed["readable"]["candidates"]["no_nan_compare"], 1,
            "{file}: {guessed}"
        );
        // The parity test makes `!=` exact: nothing to guess.
        for (address, floats) in [(precise, 2), (release, 0)] {
            let answer = decompile(address, true);
            let text = answer["pseudocode"].as_str().unwrap();
            assert!(
                !unmarked(text)
                    .lines()
                    .skip_while(|line| !line.contains("sub_"))
                    .any(|line| line.contains("/*~")),
                "{file} {address}: {text}"
            );
            assert_eq!(answer["readable"]["guesses"], floats, "{file}: {answer}");
            let counted = "// guesses: 2 marked /*~*/ (float parameter 2)\n";
            assert_eq!(
                text.replace(counted, ""),
                decompile(address, false)["pseudocode"].as_str().unwrap(),
                "{file} {address}"
            );
        }
        // A path that returns nothing: likely void. The code of the other
        // path reads the second field, and so does the text.
        let text = decompile(counted, false)["pseudocode"]
            .as_str()
            .unwrap()
            .to_owned();
        // The type is unknown under both conventions: the header claims
        // none.
        let unclaimed = "/*?*/ ";
        assert!(
            text.contains(&format!("\n{unclaimed}uint64_t sub_")),
            "{file}: {text}"
        );
        let guessed = decompile(counted, true);
        let shown = guessed["pseudocode"].as_str().unwrap();
        assert!(
            shown.contains("// guesses: 1 marked /*~*/ (likely void 1)\nvoid /*~*/ sub_"),
            "{file}: {shown}"
        );
        assert!(shown.contains("field_0 == 0) return;"), "{file}: {shown}");
        assert!(shown.contains("\n    (void)r"), "{file}: {shown}");
        assert!(shown.contains("->field_8;\n}"), "{file}: {shown}");
        // Undone, the guesses give the default text back.
        let undone: String = shown
            .lines()
            .filter(|line| !line.starts_with("// guesses: "))
            .map(|line| {
                line.replace("void /*~*/ ", &format!("{unclaimed}uint64_t "))
                    .replace("(void)", &format!("return {unclaimed}"))
                    + "\n"
            })
            .collect();
        assert_eq!(undone, text, "{file}");
        // An export shows the same view, with the counts in each row.
        let rows = sweep_export_with(&cold, "store-export", "readable.tsv", &["--readable"]);
        let row = |address: &str| {
            rows.iter()
                .find(|row| row.0 == address)
                .unwrap_or_else(|| panic!("{file}: no row {address}"))
        };
        assert_eq!(row(counted).2.trim_end(), shown.trim_end(), "{file}");
        assert_eq!(row(counted).3["readable"]["candidates"]["likely_void"], 1);
        assert_eq!(row(precise).3["readable"]["guesses"], 2);
        let plain = sweep_export_with(&cold, "store-export", "plain.tsv", &[]);
        for (address, _, text, details) in &plain {
            assert!(!unmarked(text).contains("/*~"), "{file} {address}: {text}");
            assert!(details.get("readable").is_none(), "{file} {address}");
        }
    }
}

#[test]
fn a_tail_call_in_a_function_returning_a_vector_returns_the_register() {
    for (file, address, call) in [
        (
            "tail.so",
            "0x13d0",
            "sub_13c0(?, /*float*/ _mm_cvtss_f32(xmm1));",
        ),
        (
            "tail.dll",
            "0x180001010",
            "sub_180001000(/*float*/ _mm_cvtss_f32(xmm1));",
        ),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/vector_tail")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-vector-tail-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", false);
        let row = rows
            .iter()
            .find(|row| row.0 == address)
            .unwrap_or_else(|| panic!("{file}: no row {address}"));
        assert_eq!(row.1, "complete", "{file}: {}", row.2);
        // The callee returns a float, which C does not convert to the
        // `__m128` the function returns: the call is a statement and the
        // return gives the whole register the callee left.
        assert!(
            row.2.contains("/*xmm0*/ __m128 scale("),
            "{file}: {}",
            row.2
        );
        assert!(
            row.2.contains(&format!(
                "{call} return /*xmm0*/ (__m128)__result_xmm0(); /* tail call */"
            )),
            "{file}: {}",
            row.2
        );
    }
}

#[test]
fn conversions_to_int_read_as_signed_print_one_cast() {
    for (file, [below, whole, halve, widen, pass]) in [
        (
            "casts.so",
            ["0x14f0", "0x1510", "0x1530", "0x1540", "0x1560"],
        ),
        (
            "casts.dll",
            [
                "0x180001000",
                "0x180001020",
                "0x180001040",
                "0x180001050",
                "0x180001070",
            ],
        ),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/float_casts")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-casts-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", false);
        let text = |address: &str| {
            let row = rows
                .iter()
                .find(|row| row.0 == address)
                .unwrap_or_else(|| panic!("{file}: no row {address}"));
            assert_eq!(row.1, "complete", "{file} {address}: {}", row.2);
            row.2.clone()
        };
        for row in &rows {
            assert!(!row.2.contains("(int32_t)(int32_t)"), "{file}: {}", row.2);
            assert!(!row.2.contains("(int32_t)(uint32_t)"), "{file}: {}", row.2);
        }
        // A signed compare, a conversion back to float and a signed
        // division read the integer as the signed value it is.
        let below = text(below);
        assert!(below.contains("> (int32_t)xmm0;"), "{file}: {below}");
        let whole = text(whole);
        assert!(whole.contains("(float)(int32_t)xmm0"), "{file}: {whole}");
        let halve = text(halve);
        assert!(halve.contains("((int32_t)xmm0 / r"), "{file}: {halve}");
        let widen = text(widen);
        if file == "casts.so" {
            assert!(widen.contains("return (int32_t)xmm0;"), "{file}: {widen}");
        }
        // Given to a call, the zero-extended bits stay in the default
        // text; the readable view guesses an `int` parameter.
        let pass_text = text(pass);
        assert!(
            pass_text.contains("((uint64_t)(uint32_t)(int32_t)xmm0)"),
            "{file}: {pass_text}"
        );
        let readable = sweep_export_with(
            &cold,
            "store-readable",
            "readable.tsv",
            &["--no-classes", "--no-annotations", "--readable"],
        );
        let row = readable.iter().find(|row| row.0 == pass).unwrap();
        assert!(row.2.contains("((int32_t)xmm0 /*~*/)"), "{file}: {}", row.2);
        assert_eq!(row.3["readable"]["candidates"]["int_argument"], 1, "{file}");
        assert_eq!(
            row.2
                .replace(
                    "// guesses: 2 marked /*~*/ (int argument 1, float parameter 1)\n",
                    ""
                )
                .replace(
                    "((int32_t)xmm0 /*~*/)",
                    "((uint64_t)(uint32_t)(int32_t)xmm0)"
                ),
            pass_text,
            "{file}"
        );
    }
}

/// `tests/fixtures/difftest/repro.c` `rp_pass_mid`: an array element is
/// given to a callee that writes `p[-1]`, which the function then reads.
/// The default text keeps the frame bytes as memory; `--readable` declares
/// the frame as one structure, so the byte the callee writes and the byte
/// the function reads are one member. The text is the same from a fresh
/// store's one call (no callee decompiled yet) as from a sweep: the guess
/// reads the function's own text alone.
#[test]
fn readable_frames_hold_every_byte_a_frame_address_reaches() {
    // The frame runs from the lowest stack pointer the function sets: the
    // Microsoft x64 one allocates the callee's home slots below its own.
    for (file, parameter, below, size) in [
        ("repro.O1.elf", "rdi", "0xc", "0x28"),
        ("repro.O1.dll", "rcx", "0x2c", "0x48"),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/difftest")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-stack-frame-{file}"), &bytes);
        let find = |rows: &[ExportRow]| {
            rows.iter()
                .find(|row| row.2.contains(" rp_pass_mid("))
                .unwrap_or_else(|| panic!("{file}: no rp_pass_mid"))
                .clone()
        };
        let strict = find(&sweep_export(&cold, "store", "rows.tsv", false));
        assert!(
            strict.2.contains("rp_clear_prev(rsp - 0x18)"),
            "{file}: {}",
            strict.2
        );
        assert!(!strict.2.contains("frame"), "{file}: {}", strict.2);
        let readable = find(&sweep_export_with(
            &cold,
            "store-readable",
            "readable.tsv",
            &["--no-annotations", "--readable"],
        ));
        let text = &readable.2;
        let structure = format!(
            "struct frame_rp_pass_mid {{\n    uint8_t pad_0[{below}];\n    uint32_t slot_1c;\n    \
             struct obj_18 obj_18;\n    uint8_t pad_{:x}[0x14];\n}} __attribute__((packed));\n",
            u64::from_str_radix(&below[2..], 16).unwrap() + 8
        );
        let local = format!(
            "    struct frame_rp_pass_mid frame __attribute__((aligned(16))) /*~*/; \
             /*~ {size} bytes from rsp - {size} */\n"
        );
        for line in [
            "struct obj_18 {\n    uint32_t f_0;\n} __attribute__((packed));\n",
            structure.as_str(),
            local.as_str(),
            "    frame.obj_18.f_0 = 1;\n",
            "    rp_clear_prev(&frame.obj_18);\n",
            "    return frame.obj_18.f_0 + frame.slot_1c;\n",
        ] {
            assert!(text.contains(line), "{file}: {text}");
        }
        assert!(
            text.contains(&format!("    frame.slot_1c = {parameter};\n")),
            "{file}: {text}"
        );
        assert!(!text.contains("rsp - 0x18"), "{file}: {text}");
        assert_eq!(
            readable.3["readable"]["candidates"]["stack_frame"], 1,
            "{file}"
        );
        let fresh = cold.store("store-fresh");
        let answer = ok(
            &fresh,
            &[
                "decompile",
                cold.path.as_str(),
                "rp_pass_mid",
                "--no-annotations",
                "--readable",
            ],
        );
        // A row's text ends with the newline of its last line.
        assert_eq!(
            answer["pseudocode"].as_str().map(str::trim_end),
            Some(text.trim_end()),
            "{file}"
        );
    }
}

#[test]
fn scalar_float_code_prints_as_c_operators() {
    for (file, [clamp, below, not_below, pick_equal, pick_differ, scale]) in [
        (
            "float.so",
            ["0x1970", "0x19e0", "0x1a00", "0x1a10", "0x1a30", "0x1ad0"],
        ),
        (
            "float.dll",
            [
                "0x180001050",
                "0x1800010c0",
                "0x1800010e0",
                "0x1800010f0",
                "0x180001110",
                "0x1800011c0",
            ],
        ),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/float_scalar")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-float-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        for row in &rows {
            assert!(
                !row.2.contains("__x86_float_"),
                "{file} {}: {}",
                row.0,
                row.2
            );
            assert!(
                !row.2.contains("__x86_cond_"),
                "{file} {}: {}",
                row.0,
                row.2
            );
            // The compiler tests parity after its compares: no fast
            // floating-point assumption.
            assert!(
                !row.2.contains("fast floating-point"),
                "{file} {}: {}",
                row.0,
                row.2
            );
        }
        let text = |address: &str| {
            let row = rows
                .iter()
                .find(|row| row.0 == address)
                .unwrap_or_else(|| panic!("{file}: no row {address}"));
            assert_eq!(row.1, "complete", "{file} {address}: {}", row.2);
            row.2.clone()
        };
        // `x < 0.0f` is UCOMISS of the constant and x, then JA.
        let clamp = text(clamp);
        assert!(clamp.contains("if (0.0f > xmm0)"), "{file}: {clamp}");
        assert!(clamp.contains("(uint32_t)(int32_t)xmm0"), "{file}: {clamp}");
        assert!(clamp.contains("default MXCSR"), "{file}: {clamp}");
        // SETA, and SETBE as the negation C's `!(a < b)` compiles to.
        let below = text(below);
        assert!(below.contains("(xmm1 > xmm0)"), "{file}: {below}");
        let not_below = text(not_below);
        assert!(not_below.contains("!(xmm1 > xmm0)"), "{file}: {not_below}");
        // JNE and JP to one place is `!=`; JNE then JNP is `==`.
        let pick_equal = text(pick_equal);
        assert!(
            pick_equal.contains("if (xmm0 != xmm1) return 3;"),
            "{file}: {pick_equal}"
        );
        let pick_differ = text(pick_differ);
        assert!(
            pick_differ.contains("if (xmm0 == xmm1) return 4;"),
            "{file}: {pick_differ}"
        );
        // Lanes stored through a pointer are stored as their type, and the
        // field is declared with it.
        let scale = text(scale);
        assert!(scale.contains("    float field_4;\n"), "{file}: {scale}");
        assert!(scale.contains("->field_8 / (double)xmm"), "{file}: {scale}");
        // System V returns the result in XMM0 (`lerp`); XORPS leaves a
        // whole register there.
        if file == "float.so" {
            let lerp = text("0x1920");
            assert!(lerp.contains("float lerp("), "{lerp}");
            let negate = text("0x1ab0");
            assert!(negate.contains("/*xmm0*/ uint128_t negate("), "{negate}");
        }
    }
}

/// A `uint128_t` variable that the text reads only through vector casts to
/// one type is declared with that type: its reads lose the cast, a zero
/// given to it is `_mm_setzero_pd()`, a `uint128_t` variable copied into it
/// is converted. The function is the runtime's large-argument `rem_pio2`,
/// linked into `tests/fixtures/type_flow/dogs.dll`.
#[test]
fn variables_read_only_as_one_vector_type_are_declared_with_it() {
    let bytes =
        fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/type_flow/dogs.dll"))
            .unwrap();
    let cold = Cold::new("onecall-vector-variables", &bytes);
    let rows = sweep_export(&cold, "store", "rows.tsv", true);
    let row = rows
        .iter()
        .find(|row| row.0 == "0x180002730")
        .expect("row 0x180002730");
    let text = &row.2;
    for expected in ["    __m128d v65", "        v37 = 0.0;"] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    let declared = |line: &str, name: &str| {
        line.strip_prefix("    double ")
            .and_then(|names| names.strip_suffix(';'))
            .is_some_and(|names| names.split(", ").any(|one| one == name))
    };
    for name in ["v37", "v73"] {
        assert!(text.lines().any(|line| declared(line, name)), "{text}");
    }
    assert!(!text.contains("(__m128d)0;"), "{text}");
    assert!(!text.contains("_mm_cvtsd_f64((__m128d)v73)"), "{text}");
}

/// Whether `text` claims no return type (`/*?*/` before its declaration)
/// and says the callers infer `void`: the return-types layer's evidence.
fn inferred_void(text: &str) -> bool {
    text.lines()
        .any(|line| line.starts_with("// return type: inferred void ("))
        && text
            .lines()
            .any(|line| line.starts_with("/*?*/ ") && line.ends_with(" {"))
}

/// The text of the row at `address`, which must be complete.
fn complete_row(rows: &[ExportRow], file: &str, address: &str) -> String {
    let row = rows
        .iter()
        .find(|row| row.0 == address)
        .unwrap_or_else(|| panic!("{file}: no row {address}"));
    assert_eq!(row.1, "complete", "{file} {address}: {}", row.2);
    row.2.clone()
}

#[test]
fn system_v_functions_show_a_float_result_and_are_void_only_without_one() {
    let bytes =
        fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/float_calls/calls.so"))
            .unwrap();
    let cold = Cold::new("onecall-float-returns", &bytes);
    let rows = sweep_export(&cold, "store", "rows.tsv", true);
    let text = |address: &str| complete_row(&rows, "calls.so", address);
    // MOVSS from memory, ADDSD: XMM0 holds what only the return reads,
    // shown as such; the type stays unknown (marked) where nothing
    // decides it.
    let get_x = text("0x14d0");
    assert!(get_x.contains("float sub_14d0("), "{get_x}");
    assert!(get_x.contains("return /*?*/ "), "{get_x}");
    let twice = text("0x14e0");
    assert!(twice.contains("double sub_14e0("), "{twice}");
    // The parameter in XMM0 reaches the return: void or the parameter.
    let set_x = text("0x14f0");
    assert!(
        set_x.contains("/*?*/ /*xmm0*/ uint128_t sub_14f0("),
        "{set_x}"
    );
    assert!(set_x.contains("return /*?*/ /*xmm0*/ xmm0;"), "{set_x}");
    // A result made in RAX is the one shown.
    let store_sum = text("0x1500");
    assert!(store_sum.contains("uint64_t sub_1500("), "{store_sum}");
    assert!(store_sum.contains("return 1;"), "{store_sum}");
    // A product that a jump out of the function may pass on as an
    // argument is no certain result.
    let forward = text("0x14c0");
    assert!(forward.contains("/*?*/ float sub_14c0("), "{forward}");
    for row in &rows {
        assert!(!row.2.contains("void "), "{}: {}", row.0, row.2);
    }
}

/// System V floating-point arguments, from `tests/fixtures/float_calls`:
/// without a prototype a call lists them after its integer arguments, up
/// to the last register written for it, a parameter handed on below one
/// included, and a header lists the XMM parameters its body reads.
#[test]
fn system_v_calls_list_floating_point_arguments_after_integer_ones() {
    let bytes =
        fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/float_calls/calls.so"))
            .unwrap();
    let cold = Cold::new("onecall-float-arguments", &bytes);
    let rows = sweep_export(&cold, "store", "rows.tsv", true);
    let text = |address: &str| complete_row(&rows, "calls.so", address);
    let note = "floating-point arguments are listed after integer arguments; their positions are not known";
    for (address, line) in [
        // mix(int, double, const char *, float)
        (
            "0x1530",
            "double sub_1530(int32_t rdi, uint64_t rsi, double xmm0, float xmm1)",
        ),
        ("0x1520", "float sub_1520(float xmm0, float xmm1)"),
        // use_calls: two constants, then a constant and a conversion.
        (
            "0x1560",
            "sub_1530(rdi, rsi, /*double*/ *(double*)&g_270, /*float*/ *(float*)&g_28c)",
        ),
        (
            "0x1560",
            "/*float*/ *(float*)&g_288, /*float*/ (float)(int32_t)(uint32_t)rdi)",
        ),
        // apply and use_hyp hand their parameter on in XMM0 below a
        // constant in XMM1; their integer arguments are not known.
        (
            "0x15b0",
            "return ((*rdi)(?, /*xmm0*/ xmm0, /*double*/ *(double*)&g_278)",
        ),
        (
            "0x15e0",
            "sub_15c0(?, /*double*/ xmm0, /*double*/ *(double*)&g_280)",
        ),
        ("0x1600", "return sub_14c0(rdi, /*float*/ *(float*)&g_28c)"),
    ] {
        let found = text(address);
        assert!(found.contains(line), "{address}: {found}");
        assert!(found.contains(note), "{address}: {found}");
    }
    // A function with no floating-point argument or parameter has no note.
    assert!(!text("0x14d0").contains(note));
}

/// A floating-point argument loaded from read-only data prints as its
/// value with its address, as a lane read does (`tests/fixtures/float_calls`,
/// PE: the ELF build keeps its constants below the lowest address taken
/// for one).
#[test]
fn read_only_float_arguments_print_as_literals() {
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/float_calls/calls.dll"),
    )
    .unwrap();
    let cold = Cold::new("onecall-float-literal-arguments", &bytes);
    let rows = sweep_export(&cold, "store", "rows.tsv", true);
    let text = |address: &str| complete_row(&rows, "calls.dll", address);
    for (address, line) in [
        // The jump hands R8 and R9 on as the function received them.
        ("0x1800010f0", "/*double*/ 0.25 /* 0x180002010 */, ?)"),
        (
            "0x180001130",
            "sub_180001110(/*double*/ xmm0, /*double*/ 3.0 /* 0x180002018 */)",
        ),
    ] {
        let found = text(address);
        assert!(found.contains(line), "{address}: {found}");
    }
}

/// `tests/fixtures/loops` (see its README): rotated loops whose guard
/// proves the first test print as `while`, the steps of an induction
/// variable at the latch, and loops of other shapes keep their form.
#[test]
fn rotated_loops_print_as_the_loops_they_compile_from() {
    for (file, expected, kept) in [
        (
            "loops-O2.so",
            vec![
                // sum: `n > 0` proves `n != 0` at entry; the counter is
                // stepped last on every pass.
                ("0x1450", "    for (v2 = 0; rsi != v2; v2 = v2 + 1) {"),
                // count_old: the guard is the test on the start pointer;
                // the pointer's first value moves past the sum's.
                (
                    "0x1480",
                    "    uint32_t v1 = 0;\n    for (v2 = rdi; v2 != rsi; v2 = v2 + 0x10) {",
                ),
                ("0x14e0", "    for (v1 = 0; rsi != v1; v1 = v1 + 1) {"),
                ("0x1530", "    for (v3 = 0; v3 != rsi; v3 = v3 + 1) {"),
                (
                    "0x1600",
                    "    for (v2 = 0; (int64_t)v2 < (int64_t)rsi; v2 = v2 + 2) {",
                ),
            ],
            vec![
                // find: two exits.
                ("0x14b0", "    while (v1 != rsi) {"),
                // list_sum: the step is a load.
                ("0x1510", "    while (v1 != 0) {"),
                // nested: the inner loop has two exits.
                ("0x1530", "            while (true) {"),
                // digits is a `do`/`while`: there is no guard.
                ("0x15d0", "    do {"),
            ],
        ),
        (
            "loops-O2.dll",
            vec![
                ("0x180001000", "    for (v2 = 0; rdx != v2; v2 = v2 + 1) {"),
                (
                    "0x180001030",
                    "    for (v2 = rcx; v2 != rdx; v2 = v2 + 0x10) {",
                ),
                ("0x180001090", "    for (v1 = 0; rdx != v1; v1 = v1 + 1) {"),
                ("0x1800010e0", "    for (v3 = 0; v3 != rdx; v3 = v3 + 1) {"),
                // `n > 0` signed proves `0 < n` unsigned.
                ("0x1800011b0", "    for (v2 = 0; v2 < rdx; v2 = v2 + 2) {"),
            ],
            vec![
                ("0x1800010c0", "    while (v2 != 0) {"),
                ("0x180001180", "    do {"),
            ],
        ),
        (
            "loops-O0.so",
            vec![],
            // Counters in memory stay `while` loops.
            vec![("0x1430", "    while ((int32_t)local_1c < rsi) {")],
        ),
        (
            "loops-O0.dll",
            vec![],
            vec![
                ("0x180001150", "    while (local_10 != 0) {"),
                ("0x180001290", "    do {"),
            ],
        ),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/loops")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-loops-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        for (address, line) in expected.into_iter().chain(kept) {
            let text = complete_row(&rows, file, address);
            assert!(text.contains(line), "{file} {address}: {text}");
        }
        for row in &rows {
            assert_eq!(row.1, "complete", "{file} {}: {}", row.0, row.2);
        }
    }
}

/// `tests/fixtures/float_idioms` (see its README): packed conversions of
/// a scalar, sign masks and constants from read-only data, equality
/// compares in an image without parity tests, and a truncated conversion
/// stored as 32 bits.
#[test]
fn float_idioms_print_as_the_c_they_compile_from() {
    for (file, expected) in [
        (
            "idioms.so",
            vec![
                ("0x2080", "return (float)rdi;"),
                ("0x2090", "(double)*rdi"),
                ("0x20a0", "(float)*rdi"),
                ("0x20b0", "return -xmm0;"),
                ("0x20c0", "return fabs(xmm0);"),
                ("0x20d0", "xmm0 * 0.1f /* 0x1020 */"),
                ("0x20e0", "!islessgreater(xmm0, xmm1)"),
                // The converted value is also what RAX holds at the return
                // (an inferred `void`: the text keeps it).
                (
                    "0x20f0",
                    "    uint32_t v1 = (int32_t)xmm0;\n    *(uint32_t*)rdi = v1;\n",
                ),
            ],
        ),
        (
            "idioms.dll",
            vec![
                ("0x180001000", "return (float)rcx;"),
                ("0x180001010", "(double)*rcx"),
                ("0x180001020", "(float)*rcx"),
                ("0x180001030", "return -xmm0;"),
                ("0x180001040", "return fabs(xmm0);"),
                ("0x180001050", "xmm0 * 0.1f /* 0x180002020 */"),
                ("0x180001060", "!islessgreater(xmm0, xmm1)"),
                (
                    "0x180001070",
                    "    uint32_t v1 = (int32_t)xmm0;\n    *rdx = v1;\n",
                ),
            ],
        ),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/float_idioms")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-idioms-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        for (address, line) in expected {
            let text = complete_row(&rows, file, address);
            assert!(text.contains(line), "{file} {address}: {text}");
            assert!(!text.contains("__x86_float_"), "{file} {address}: {text}");
            // An equality compare without a parity test is true for
            // unordered operands: the default text never assumes there
            // are none, whatever the rest of the image does.
            assert!(
                !text.contains("fast floating-point"),
                "{file} {address}: {text}"
            );
        }
    }
}

/// `tests/fixtures/packed_shifts` (see its README): every shift of a whole
/// register by an immediate is the intrinsic the source calls.
#[test]
fn packed_shifts_by_a_constant_are_their_intrinsics() {
    let calls = [
        ("left16", "0x1000", "0x180001010", "_mm_slli_epi16(", ", 3)"),
        (
            "left32",
            "0x1010",
            "0x180001020",
            "_mm_slli_epi32(",
            ", 31)",
        ),
        (
            "left64",
            "0x1020",
            "0x180001030",
            "_mm_slli_epi64(",
            ", 52)",
        ),
        (
            "right16",
            "0x1030",
            "0x180001040",
            "_mm_srli_epi16(",
            ", 15)",
        ),
        (
            "right32",
            "0x1040",
            "0x180001050",
            "_mm_srli_epi32(",
            ", 23)",
        ),
        (
            "right64",
            "0x1050",
            "0x180001060",
            "_mm_srli_epi64(",
            ", 32)",
        ),
        (
            "signed16",
            "0x1060",
            "0x180001070",
            "_mm_srai_epi16(",
            ", 8)",
        ),
        (
            "signed32",
            "0x1070",
            "0x180001080",
            "_mm_srai_epi32(",
            ", 31)",
        ),
        ("signs", "0x1080", "0x180001090", "_mm_srli_epi32(", ", 4)"),
    ];
    for file in ["shifts.so", "shifts.dll"] {
        let rows = fixture_rows("packed_shifts", file);
        for (name, elf, pe, call, count) in calls {
            let address = if file.ends_with(".so") { elf } else { pe };
            let text = complete_row(&rows, file, address);
            let line = text
                .lines()
                .find(|line| line.contains(call))
                .unwrap_or_else(|| panic!("{file} {name}: {text}"));
            assert!(line.contains(count), "{file} {name}: {text}");
        }
    }
}

/// `tests/fixtures/scalar_moves` (see its README). A `float` result that is
/// only stored is one where MOVSS stores it, and stays the bits where MOVD
/// does; a scalar rounded to an integer is the intrinsic; a slot of the
/// frame that holds a sum is a number in every access; a vector in `_RDATA`
/// is its value.
#[test]
fn scalars_only_moved_are_numbers_where_the_code_says_so() {
    let functions = [
        ("store_f", "0x1040", "0x180001150", "float v", true),
        ("store_d", "0x1060", "0x180001130", "double v", true),
        ("store_i", "0x1080", "0x180001170", "float", false),
        ("store_q", "0x10a0", "0x180001190", "double", false),
        (
            "round_f",
            "0x10c0",
            "0x1800010e0",
            "(uint32_t)_mm_cvtss_si32(_mm_set_ss(",
            true,
        ),
        (
            "round_fl",
            "0x10d0",
            "0x1800010f0",
            "_mm_cvtss_si64(_mm_set_ss(",
            true,
        ),
        (
            "round_d",
            "0x10e0",
            "0x1800010c0",
            "(uint32_t)_mm_cvtsd_si32(_mm_set_sd(",
            true,
        ),
        (
            "round_dl",
            "0x10f0",
            "0x1800010d0",
            "_mm_cvtsd_si64(_mm_set_sd(",
            true,
        ),
        (
            "scaled",
            "0x1190",
            "0x180001100",
            "_mm_setr_ps(0.5f, 2.0f, 4.0f, 8.0f)",
            true,
        ),
    ];
    for file in ["moves.so", "moves.dll"] {
        let rows = fixture_rows("scalar_moves", file);
        for (name, elf, pe, part, shown) in functions {
            let address = if file.ends_with(".so") { elf } else { pe };
            let text = complete_row(&rows, file, address);
            assert_eq!(text.contains(part), shown, "{file} {name}: {text}");
            assert!(!text.contains("__x86_float_"), "{file} {name}: {text}");
        }
    }
    // The local of `local`: three floats, one of them only copied and one
    // only zeroed, and an integer that has the bits of 1.0f.
    let cold = Cold::new(
        "onecall-scalar-moves-frame",
        &fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/scalar_moves/moves.dll"),
        )
        .unwrap(),
    );
    let found = cold.cold("decompile", &["0x180001030", "--readable"]);
    let text = found["pseudocode"].as_str().unwrap();
    for line in [
        "    float f_0;\n    float f_4;\n    float f_8;\n    uint32_t f_c;\n",
        ".f_8 = 0.0f;",
        ".f_c = 0x3f800000;",
    ] {
        assert!(text.contains(line), "{line}: {text}");
    }
    assert!(!text.contains("*)&frame"), "{text}");
}

/// The readable text of every function of an image of `tests/fixtures`.
fn fixture_rows(directory: &str, file: &str) -> Vec<ExportRow> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(directory)
        .join(file);
    let cold = Cold::new(
        &format!("onecall-{directory}-{file}"),
        &fs::read(path).unwrap(),
    );
    sweep_export(&cold, "store", "rows.tsv", true)
}

/// `joins.c` of `tests/fixtures/float_lanes`: a value that feeds a join of
/// lanes and is read again after it, as the argument of a call or as the
/// result, keeps a variable of its own. The register it is read from is
/// written long before the call or the return, so the text reads the value
/// later than the operation that wraps it.
#[test]
fn a_value_read_after_a_join_as_argument_or_result_keeps_its_variable() {
    for (file, functions) in [
        (
            "joins.dll",
            &[
                // o[3] = take(o[0] * o[1])
                (
                    "0x180001000",
                    "float v1 = rdx[1] * rdx[0];",
                    "rcx[0xa] = v2;",
                    "(/*float*/ v1)",
                ),
                // return 2.0f
                (
                    "0x1800010d4",
                    "float v1 = 2.0f",
                    "rcx[0xa] = v2;",
                    "return v1;",
                ),
            ][..],
        ),
        (
            "joins.so",
            &[
                (
                    "0x1080",
                    "float v1 = 2.0f",
                    "rdi[0xa] = v2;",
                    "return /*?*/ v1;",
                ),
                // return s->x
                (
                    "0x10af",
                    "float v1 = rdi[8];",
                    "rdi[0xa] = v2;",
                    "return /*?*/ v1;",
                ),
            ][..],
        ),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/float_lanes")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-float-joins-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        for (address, value, join, read) in functions {
            let text = complete_row(&rows, file, address);
            for line in [value, join, read] {
                assert!(text.contains(line), "{file} {address}: {line:?} in {text}");
            }
            assert_eq!(
                text.matches(" v1 = ").count(),
                1,
                "{file} {address}: the value is assigned once: {text}"
            );
        }
    }
}

/// `guarded.cpp` of `tests/fixtures/float_lanes`: a call in a `try` block
/// takes a dot product while registers hold what only the handler reads.
/// The body has no use for those values; both functions still print, with
/// the call in its `try` block and their results, or what the handler puts
/// in the register of the result (-1 and 0).
#[test]
fn a_protected_call_beside_values_only_its_handler_reads_is_decompiled() {
    let file = "guarded.so";
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/float_lanes")
            .join(file),
    )
    .unwrap();
    let cold = Cold::new("onecall-float-lanes-guarded", &bytes);
    let rows = sweep_export(&cold, "store", "rows.tsv", true);
    assert!(rows.iter().all(|row| row.1 != "failed"), "{rows:?}");
    for (address, result) in [
        ("0x10a0", "    return __handed_rax(0x10d4, 0);\n"),
        ("0x10f0", "    return __handed_rbx(0x1136, rdx);\n"),
    ] {
        let text = complete_row(&rows, file, address);
        let guarded = text
            .split_once("    try { // catch-all region 1\n")
            .and_then(|(_, rest)| rest.split_once("    } catch (...) {\n"))
            .unwrap_or_else(|| panic!("{address}: no try block in {text}"));
        assert!(guarded.0.contains("act("), "{address}: {text}");
        assert!(guarded.1.contains(result), "{address}: {text}");
    }
}

/// A call whose callers read the scalar it leaves in XMM0, with
/// instructions that work on the whole register too, is assigned to it. One
/// caller that stores the upper lanes keeps every caller's register read.
#[test]
fn a_scalar_a_function_returns_is_the_value_of_its_calls() {
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/float_points/results.dll"),
    )
    .unwrap();
    let cold = Cold::new("onecall-float-results", &bytes);
    let rows = sweep_export(&cold, "store", "rows.tsv", true);
    let cases: [(&str, &[&str]); 5] = [
        // negated
        ("0x180001020", &["float v1 = half(rdx)", "rcx[1] = -v1;"]),
        // negatedd
        ("0x180001050", &["double v1 = third(rdx)", "rcx[1] = -v1;"]),
        // widened
        (
            "0x180001130",
            &["float v1 = half(rdx)", "rcx[1] = (double)v1 * rcx[2];"],
        ),
        // whole
        ("0x180001110", &["v2 = __result_xmm0();"]),
        // other
        (
            "0x180001080",
            &["_mm_cvtss_f32((__m128)__result_xmm0());", "rcx[1] = -v2;"],
        ),
    ];
    for (address, lines) in cases {
        let row = rows
            .iter()
            .find(|row| row.0 == address)
            .unwrap_or_else(|| panic!("no row {address}"));
        for line in lines {
            assert!(row.2.contains(line), "{address}: {line:?} in {}", row.2);
        }
    }
}

/// A pointer every access through which moves floats is one, and its
/// elements print by index; one integer among them keeps the structure.
#[test]
fn a_pointer_to_floats_is_declared_as_one() {
    let read = |file: &str| {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/float_points")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-float-points-{file}"), &bytes);
        sweep_export(&cold, "store", "rows.tsv", true)
    };
    let check = |rows: &[ExportRow], file: &str, address: &str, lines: &[&str], absent: &[&str]| {
        let text = complete_row(rows, file, address);
        for line in lines {
            assert!(text.contains(line), "{file} {address}: {line:?} in {text}");
        }
        for line in absent {
            assert!(
                !text.contains(line),
                "{file} {address}: no {line:?} in {text}"
            );
        }
    };
    const CASTS: [&str; 3] = ["*(float*)", "*(double*)", "struct"];
    let file = "points.dll";
    let rows = read(file);
    let cases: [(&str, &[&str], &[&str]); 11] = [
        // back
        (
            "0x180001000",
            &["(float *rcx)", "rcx[-1] * rcx[0] + rcx[-2]"],
            &CASTS,
        ),
        // bits: the integer read of an element keeps its cast.
        (
            "0x180001010",
            &[
                "(float *rcx, uint32_t *rdx)",
                "*rdx = *(uint32_t*)&rcx[1] >> 0x17;",
                "rcx[0] + rcx[1]",
            ],
            &CASTS,
        ),
        // cell
        (
            "0x180001030",
            &["(float *rcx, ", "xmm2 * rcx[rdx * 3 + 1]"],
            &CASTS,
        ),
        // clear: 8 bytes at once are no element.
        (
            "0x180001040",
            &[
                "(float *rcx, float xmm1 /*~*/)",
                "*(uint64_t*)(rcx + 1 /* 4 bytes */) = 0;",
                "*rcx = xmm1 + xmm1;",
            ],
            &CASTS,
        ),
        // dot3
        (
            "0x180001060",
            &[
                "(float *rcx, float *rdx)",
                "rcx[2] * rdx[2]",
                "rcx[1] * rdx[1] + rcx[0] * rdx[0]",
            ],
            &CASTS,
        ),
        // grid
        (
            "0x180001090",
            &["float *v1 = rcx + rdx * 4;", "v1[3] = xmm2 + v1[0];"],
            &CASTS,
        ),
        // mixed: a count and a short beside the floats.
        (
            "0x1800010a0",
            &["    uint32_t field_0;\n    float field_4;", "rcx->field_8"],
            &["float *"],
        ),
        // pair: the first two floats move as one integer.
        (
            "0x1800010c0",
            &["    uint64_t field_0;\n    float field_8;"],
            &["float *"],
        ),
        // row
        (
            "0x1800010e0",
            &["float *v1 = rcx + rdx * 3;", "v1[1] - v1[2]"],
            &CASTS,
        ),
        // rowd: elements of 8 bytes.
        (
            "0x180001100",
            &[
                "(double *rcx, ",
                "double *v1 = rcx + rdx * 5;",
                "xmm2 * v1[1] + v1[-1]",
            ],
            &CASTS,
        ),
        // tag: a kind between two floats.
        (
            "0x180001210",
            &["    uint32_t field_4;\n", "rcx->field_4 = 2;"],
            &["float *"],
        ),
    ];
    for (address, lines, absent) in cases {
        check(&rows, file, address, lines, absent);
    }
    // The same functions by gcc.
    let file = "points.so";
    let rows = read(file);
    let cases: [(&str, &[&str], &[&str]); 6] = [
        (
            "0x1000",
            &["(float *rdi, float *rsi)", "rdi[2] * rsi[2]"],
            &CASTS,
        ),
        ("0x1060", &["float *v1 = rdi + rsi * 3;"], &CASTS),
        ("0x1080", &["double *v1 = rdi + rsi * 5;"], &CASTS),
        ("0x10a0", &["float *v1 = rdi + rsi * 4;"], &CASTS),
        // gcc loads the word once for both uses: the variable is an integer.
        (
            "0x10e0",
            &[
                "uint32_t v1 = rdi->field_4;",
                "__float_from_bits(v1) + rdi->field_0;",
                "= v1 >> 0x17;",
            ],
            &["*(float*)"],
        ),
        (
            "0x11d0",
            &["(float *rdi, ", "xmm0 * rdi[rsi * 3 + 1]"],
            &CASTS,
        ),
    ];
    for (address, lines, absent) in cases {
        check(&rows, file, address, lines, absent);
    }
}

/// `tests/fixtures/float_mixed` (see its README): a pointer to words of which
/// more are computed with as numbers than are read as integers or only copied
/// points to floats, and the others are read through a cast. The copied word
/// is no number: nothing in the code says so. A tie stays integers.
#[test]
fn a_pointer_to_mostly_floats_is_declared_as_one() {
    // The registers of `p`, `i` and `out`, and the addresses of the functions.
    for (file, [p, i, out], [most, tie, least, copied]) in [
        (
            "cells.dll",
            ["rcx", "rdx", "r9"],
            ["0x180001060", "0x180001080", "0x180001030", "0x180001000"],
        ),
        (
            "cells.so",
            ["rdi", "rsi", "rcx"],
            ["0x1000", "0x1020", "0x1040", "0x1070"],
        ),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/float_mixed")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-float-mixed-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        for (address, lines) in [
            (
                most,
                vec![
                    format!("(float *{p}, "),
                    format!("*{out} = *(uint32_t*)({p} + {i}) >> 3;"),
                    format!("float *v1 = {p} + "),
                    " + v1[1];".to_owned(),
                ],
            ),
            (
                copied,
                vec![
                    format!("(float *{p}, "),
                    format!("float *v1 = {p} + {i};"),
                    "field_0 = *(uint32_t*)v1 >> 3;".to_owned(),
                    "    uint32_t field_10;".to_owned(),
                    "field_10 = *(uint32_t*)(v1 + 7 ".to_owned(),
                    format!("v2[1] * {p}[1] + "),
                ],
            ),
        ] {
            let text = complete_row(&rows, file, address);
            for line in lines {
                assert!(text.contains(&line), "{file} {address}: {line:?} in {text}");
            }
            assert!(!text.contains("*(float*)"), "{file} {address}: {text}");
        }
        for address in [tie, least] {
            let text = complete_row(&rows, file, address);
            assert!(text.contains(&format!("(uint32_t *{p}, ")), "{text}");
            assert!(!text.contains("(float *"), "{text}");
        }
    }
}

/// `tests/fixtures/float_slots` (see its README): the frame bytes a number is
/// spilled to with zeros above it are its lanes where the function reads them
/// by lanes only, numbers or integers as most of its accesses are, and what
/// was stored where nothing else can write there. A slot read whole stays one
/// of 16 bytes.
#[test]
fn a_spilled_number_is_a_number_of_the_frame() {
    for (file, [p, out], [spilled, whole, counted]) in [
        (
            "slots.dll",
            ["rcx", "rdx"],
            ["0x1800012c0", "0x180001350", "0x180001090"],
        ),
        ("slots.so", ["rdi", "rsi"], ["0x1020", "0x1060", "0x10b0"]),
    ] {
        let rows = fixture_rows("float_slots", file);
        let text = complete_row(&rows, file, spilled);
        // Nothing else reaches the slot: its lanes are the number and zero.
        for line in [&format!("    float v1 = *{p};"), "return v1 * v1 + 0.0f;"] {
            assert!(text.contains(line), "{file}: {line:?} in {text}");
        }
        assert!(!text.contains("uint128_t"), "{file}: {text}");
        let text = complete_row(&rows, file, whole);
        for line in [
            &format!("*(uint128_t*)(rsp - 0x18) = (uint128_t)*{p};"),
            &format!("*(uint128_t*){out} = *(uint128_t*)(rsp - 0x18);"),
        ] {
            assert!(text.contains(line.as_str()), "{file}: {line:?} in {text}");
        }
        // Two reads as an integer and one as a number. The call between is
        // given no address of the frame, so they are of what was loaded; but
        // GCC leaves the number in XMM0 at the return, which only its load
        // tells from a result, and the slot stays.
        let text = complete_row(&rows, file, counted);
        let lines = if file == "slots.dll" {
            [
                "    uint32_t v1 = *rcx;",
                "__float_from_bits(v1) > 1.0f",
                "v1 / 3",
            ]
        } else {
            [
                "    local_18 = *rdi;",
                "*(float*)&local_18 > 1.0f",
                "local_18 / 3",
            ]
        };
        for line in lines {
            assert!(text.contains(line), "{file}: {line:?} in {text}");
        }
        assert!(!text.contains("    float "), "{file}: {text}");
    }
}

/// The same fixture: a global read as the address of numbers points to them.
/// An integer read through it, and the pointer as an integer, are converted;
/// one that is also written, or read at no whole element, stays an integer.
/// The other compiler keeps the pointer in a register over the calls.
#[test]
fn a_global_that_points_to_numbers_is_declared_so() {
    let rows = fixture_rows("float_slots", "slots.so");
    for (address, lines) in [
        (
            "0x1130",
            vec!["extern float *g_4028;", "* g_4028[5];", "* g_4028[3];"],
        ),
        (
            "0x1180",
            vec![
                "extern float *g_4020;",
                "* g_4020[5];",
                "= *(uint32_t*)(g_4020 + 2 /* 8 bytes */) >> 3;",
                "* g_4020[3];",
            ],
        ),
        (
            "0x1200",
            vec![
                "extern float *g_4028;",
                "* g_4028[3];",
                "uint64_t v1 = (uint64_t)g_4028;",
            ],
        ),
        // Two of three are integers.
        (
            "0x1270",
            vec![
                "extern uint32_t *g_4018;",
                "= g_4018[2] >> 3;",
                "*(float*)(g_4018 + 5 /* 0x14 bytes */);",
                "= g_4018[4] >> 5;",
            ],
        ),
        (
            "0x12e0",
            vec!["extern uint64_t g_4010;", "*(float*)(g_4010 + 0x14)"],
        ),
        (
            "0x1340",
            vec![
                "extern uint64_t g_4008;",
                "*(float*)(g_4008 + 6)",
                "*(float*)(g_4008 + 9)",
            ],
        ),
    ] {
        let text = complete_row(&rows, "slots.so", address);
        for line in lines {
            assert!(text.contains(line), "{address}: {line:?} in {text}");
        }
    }
}

/// `tests/fixtures/float_moves` (see its README): a pointer whose fields are
/// also copied several at a time, read by the byte or passed by address is one
/// to a structure. The fields are what most accesses are; the others print
/// through a cast of the address they read.
#[test]
fn a_structure_keeps_its_fields_beside_wider_and_narrower_accesses() {
    for (file, p, q, cases) in [
        (
            "moves.dll",
            "rcx",
            "rdx",
            ["0x1800010e0", "0x180001170", "0x180001040", "0x180001060"],
        ),
        (
            "moves.so",
            "rdi",
            "rsi",
            ["0x1000", "0x1040", "0x1080", "0x10d0"],
        ),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/float_moves")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-float-moves-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        let check = |address: &str, lines: &[String]| {
            let text = complete_row(&rows, file, address);
            for line in lines {
                assert!(text.contains(line), "{file} {address}: {line:?} in {text}");
            }
            assert!(!text.contains("*(float*)"), "{file} {address}: {text}");
        };
        let [place, two, low, measure] = cases;
        // d->at = s->to (16 bytes at 0x20); s->to.x and s->to.y are numbers.
        check(
            place,
            &[
                format!("= *(uint128_t*)&{q}->field_20;"),
                "    float field_20;\n    float field_24;\n".to_owned(),
                format!("{p}->field_30 = "),
                format!("{q}->field_24;"),
                format!("{q}->field_18 - {q}->field_30;"),
                format!("{p}->field_34 = v1;"),
            ],
        );
        // 8 bytes at 0x10 are at.x and at.y of the source, read as numbers;
        // the destination's are only written.
        check(
            two,
            &[
                format!("{p}->field_10 = *(uint64_t*)&{q}->field_10;"),
                "    float field_10;\n    float field_14;\n".to_owned(),
                format!("{p}->field_0 = {q}->field_0;"),
                format!("{p}->field_20 = "),
            ],
        );
        // The byte 0x35 is in the integer at 0x34.
        check(
            low,
            &[
                "    uint32_t field_34;\n".to_owned(),
                format!("{p}->field_0 = {p}->field_34 + 1;"),
                format!("*(uint8_t*)((uint64_t){p} + 0x35)"),
            ],
        );
        // No field is at 0x10 and 0x20: only their addresses are taken.
        check(
            measure,
            &[
                format!("length2((uint64_t){p} + 0x10)"),
                format!("length2((uint64_t){p} + 0x20)"),
                format!("{p}->field_0 + 1;"),
                format!("{p}->field_30 = "),
            ],
        );
        // A pointer that steps to the next structure is no pointer to one.
        let walk = if file == "moves.dll" {
            "0x1800011b0"
        } else {
            "0x1120"
        };
        let text = complete_row(&rows, file, walk);
        assert!(!text.contains("struct"), "{file} {walk}: {text}");
    }
}

/// `tests/fixtures/float_moves`: every access of `pick` moves four bytes, so
/// a pointer to elements of four bytes would fit, but some elements are
/// floats and some integers: they are fields, also of a pointer that is a
/// step of another by a variable.
#[test]
fn a_stepped_pointer_to_floats_and_integers_points_to_a_structure() {
    // `p` is `v1` in both. cl keeps `a` an integer pointer: its one float
    // costs as much as the cast that steps it.
    for (file, address) in [("moves.dll", "0x1800010a0"), ("moves.so", "0x1170")] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/float_moves")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-float-pick-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        let text = complete_row(&rows, file, address);
        for line in [
            "    uint32_t field_0;\n",
            "    float field_10;\n    float field_14;\n    float field_18;\n",
            "    float field_30;\n    uint32_t field_34;\n",
            // p->at.x = v * p->k; p->at.y = v + p->at.z; p->n = p->kind;
            "    v1->field_10 = ",
            " + v1->field_18;\n",
            "    v1->field_34 = v",
        ] {
            assert!(text.contains(line), "{file}: {line:?} in {text}");
        }
        assert!(!text.contains("*(float*)(v1"), "{file}: {text}");
    }
}

/// `tests/fixtures/float_moves`: a function whose result is the low lane of
/// XMM0 is declared to return the `float` or `double` and returns the
/// number, and a call is handed the number, not the bits of one. The zero
/// that fills the register is the number 0.
#[test]
fn a_float_or_double_result_is_declared_and_returned_as_the_number() {
    for (file, two, length, walk, half, twice) in [
        (
            "moves.dll",
            "0x180001170",
            "0x180001010",
            "0x1800011b0",
            "0x180001000",
            "0x180001120",
        ),
        ("moves.so", "0x1040", "0x10a0", "0x1120", "0x11b0", "0x11c0"),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/float_moves")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-float-results-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        let returned = |address: &str, header: &str| {
            let text = complete_row(&rows, file, address);
            assert!(text.contains(header), "{file} {address}: {text}");
            assert!(!text.contains("_bits("), "{file} {address}: {text}");
            text.lines()
                .filter_map(|line| line.split_once("return "))
                .map(|(_, value)| value.trim_end_matches(';').to_owned())
                .collect::<Vec<_>>()
        };
        // return s->at.y - s->k;
        let [value] = &returned(two, "\nfloat two(")[..] else {
            panic!("{file}: two");
        };
        assert!(value.contains(" - ") && !value.contains("/*"), "{value}");
        // return v->x * v->x + v->y * v->y + v->z * v->z;
        let [value] = &returned(length, "\nfloat length2(")[..] else {
            panic!("{file}: length2");
        };
        assert_eq!(value.matches(" * ").count(), 3, "{value}");
        // s = 0; no trip of the loop returns it.
        let [zero, _] = &returned(walk, "\nfloat walk(")[..] else {
            panic!("{file}: walk");
        };
        assert_eq!(zero, "0.0f");
        // return x * 0.5;
        let [value] = &returned(half, "\ndouble half(double xmm0)")[..] else {
            panic!("{file}: half");
        };
        assert!(value.starts_with("xmm0 * 0.5"), "{value}");
        // half(p[0] + p[1]), half(r * k)
        let text = complete_row(&rows, file, twice);
        let handed = text
            .lines()
            .filter(|line| line.contains("half(") && !line.starts_with("//"))
            .collect::<Vec<_>>();
        assert_eq!(handed.len(), 2, "{text}");
        for (line, operation) in handed.iter().zip([" + ", " * "]) {
            assert!(line.contains("/*double*/ "), "{text}");
            assert!(line.contains(operation), "{text}");
        }
        assert!(!text.contains("_bits("), "{file}: {text}");
    }
}

/// `tests/fixtures/float_lanes` (see its README): lanes of an XMM register
/// that are read, written or computed alone print as scalar floats; a loop
/// over an array of vectors, fields of integers and a register that is
/// handed on whole stay as the instructions have them.
#[test]
fn packed_lanes_that_are_known_print_as_scalar_floats() {
    let read = |file: &str| {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/float_lanes")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-float-lanes-{file}"), &bytes);
        sweep_export(&cold, "store", "rows.tsv", true)
    };
    let check = |rows: &[ExportRow], file: &str, address: &str, lines: &[&str], absent: &[&str]| {
        let text = complete_row(rows, file, address);
        for line in lines {
            assert!(text.contains(line), "{file} {address}: {line:?} in {text}");
        }
        for line in absent {
            assert!(
                !text.contains(line),
                "{file} {address}: no {line:?} in {text}"
            );
        }
    };
    const PACKED: [&str; 5] = ["_from_bits", "__insert", "_mm_", "128", " ^ "];
    const IMAGE: &str = "read-only image data is not modified at run time";
    let file = "lanes.dll";
    let rows = read(file);
    // out = a + b * t, by lanes.
    check(
        &rows,
        file,
        "0x180001000",
        &["xmm3 * r8[0] + rdx[0]", "xmm3 * r8[2] + rdx[2]"],
        &PACKED,
    );
    // out = { -v.x, fabsf(v.y), -v.z }: the masks are read-only data.
    check(
        &rows,
        file,
        "0x1800011b0",
        &["= -rdx[0];", "fabsf(", "-rdx[2]", IMAGE],
        &PACKED,
    );
    // out = b < a ? a : b, by lanes: MAXPS gives its second operand for a NaN.
    check(
        &rows,
        file,
        "0x180001140",
        &["float v1 = r8[0];", "rcx[0] = v1 < v4 ? v4 : v1;"],
        &PACKED,
    );
    // The lanes of a product are read, the product stays one operation
    // because the register is returned whole.
    check(
        &rows,
        file,
        "0x180001070",
        &["v1[0] + v1[1] + v1[2]"],
        &["srli", "shuffle", "_from_bits"],
    );
    // A whole array: vector code, its constant as numbers.
    check(
        &rows,
        file,
        "0x1800010c0",
        &["_mm_setr_ps(1.0f, 2.0f, 3.0f, 4.0f)", "_mm_mul_ps(", IMAGE],
        &["&g_"],
    );
    // Fields of integers under a mask: no float.
    check(&rows, file, "0x180001090", &[" & "], &["float", "fabsf"]);
    // An integer in the upper lane of the register that holds a float.
    check(
        &rows,
        file,
        "0x180001220",
        &[
            "    uint32_t field_c;\n",
            "rdx->field_c + r8",
            "rdx->field_0 + 1.0f",
        ],
        &["float field_c"],
    );
    // A callee that returns a float, and one two lanes of whose result
    // another caller reads: its result is a register.
    check(
        &rows,
        file,
        "0x180001110",
        &["    float v2 = sub_1800010f0(", "v2 + v1"],
        &["__result_xmm0", "    return"],
    );
    // One caller of the other reads its whole register: a vector for both.
    for address in ["0x180001180", "0x180001280"] {
        check(
            &rows,
            file,
            address,
            &["__result_xmm0()"],
            &["float v1 = sub_", "float v2 = sub_"],
        );
    }
    let file = "lanes.so";
    let rows = read(file);
    // gcc's code for the same sources: what a caller might read of XMM0
    // stays packed, the lanes that are stored are read from it.
    check(
        &rows,
        file,
        "0x1030",
        &["rdi[1] = v2[1];", "rdi[2] = v2[2];"],
        &["srli", "_from_bits"],
    );
}

/// `tests/fixtures/float_places` (see its README): a struct field, a global,
/// a local or a stack slot whose reads and writes are a scalar float's is
/// declared `float`, its sign change and absolute value print as such, and
/// what the code uses as an integer beside it stays one.
#[test]
fn places_that_hold_a_scalar_float_are_declared_float() {
    let read = |file: &str| {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/float_places")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-float-places-{file}"), &bytes);
        sweep_export(&cold, "store", "rows.tsv", true)
    };
    let check = |rows: &[ExportRow], file: &str, address: &str, lines: &[&str], absent: &[&str]| {
        let text = complete_row(rows, file, address);
        for line in lines {
            assert!(text.contains(line), "{file} {address}: {line:?} in {text}");
        }
        for line in absent {
            assert!(
                !text.contains(line),
                "{file} {address}: no {line:?} in {text}"
            );
        }
        // No float is converted from its bits as a number.
        assert!(!text.contains("(float)*(uint32_t"), "{file}: {text}");
    };
    const HELPERS: [&str; 5] = ["_from_bits", "__insert", "_mm_", "uint128_t", "*(float*)"];
    // MSVC: the addresses after `thrust` do not move with `/fp:fast`.
    for (file, thrust, turn) in [
        ("places.dll", "0x180001170", "1.5f"),
        ("fast.dll", "0x180001160", "6.0f"),
    ] {
        let rows = read(file);
        // b->speed = b->scale * b->mass + b->drag;
        check(
            &rows,
            file,
            thrust,
            &[
                "(float *rcx) {\n",
                "    rcx[4] = rcx[1] * rcx[0] + rcx[2];\n",
            ],
            &HELPERS,
        );
        // b->scale = -b->mass; b->span = fabs(b->span);
        check(
            &rows,
            file,
            "0x180001080",
            &[
                "    double field_18;\n",
                "fabs(rcx->field_18)",
                "    rcx->field_0 = -rcx->field_4;\n",
            ],
            &[
                "_from_bits",
                "uint128_t",
                " ^ ",
                " & ",
                "(double)",
                "(float)",
            ],
        );
        // b->id is copied and nothing else: no float.
        check(
            &rows,
            file,
            "0x180001030",
            &["    uint32_t field_c;\n", "    float field_4;\n"],
            &["float field_c"],
        );
        // The product is of the float's bits, which the code moves through
        // the slot.
        check(
            &rows,
            file,
            "0x1800010c0",
            &[
                "    float v1 = rcx[1] + 1.0f",
                "return __float_bits(v1) * 0x9e3779b1;\n",
            ],
            &["home_8", "(uint32_t)v1"],
        );
        // Both change places, and one is added to.
        check(
            &rows,
            file,
            "0x180001100",
            &[
                " steps(float xmm0 /*~*/, float xmm1 /*~*/, ",
                turn,
                "v1 - v3;\n",
            ],
            &HELPERS,
        );
        check(
            &rows,
            file,
            if file == "fast.dll" {
                "0x180001190"
            } else {
                "0x1800011a0"
            },
            &[
                "        float v7 = v2;\n        float v8 = v1;\n        v1 = v7;\n        v2 = v8;\n",
            ],
            &["_from_bits", "__insert", "uint128_t"],
        );
        // The sign mask is loaded as a lane is.
        check(
            &rows,
            file,
            if file == "fast.dll" {
                "0x180001210"
            } else {
                "0x180001220"
            },
            &["-rcx[1]"],
            &["uint128_t", " ^ "],
        );
        // MINSS picks the second operand where either is a NaN.
        check(
            &rows,
            file,
            "0x1800010b0",
            &["v1 = *rcx;", "v2 = *rdx;", "return v1 < v2 ? v1 : v2;\n"],
            &["!("],
        );
        // The upper lanes are returned: the whole register.
        check(
            &rows,
            file,
            "0x1800010f0",
            &[
                "/*xmm0*/ uint128_t scale_low(",
                "__insert32_into128_at0(v1, ",
            ],
            &["float v1"],
        );
        // Writable: named, not its first value.
        check(
            &rows,
            file,
            "0x180001050",
            &[
                "    extern float g_180003000;\n",
                "    rcx[4] = g_180003000 * rcx[1];\n",
                "    g_180003000 = g_180003000 + 0.5f ",
            ],
            &["1.25f"],
        );
        check(
            &rows,
            file,
            "0x180001000",
            &[
                "    float v1 = xmm1 * rcx[0];\n",
                "    rcx[4] = v1 + rcx[2];\n",
            ],
            &HELPERS,
        );
    }
    for (file, lower) in [
        ("places.so", ["v1 = *rdi;", "v2 = *rsi;"]),
        // `-ffast-math` lets gcc exchange the operands: the text keeps the
        // instruction's order.
        ("fast.so", ["v1 = *rsi;", "v2 = *rdi;"]),
    ] {
        let rows = read(file);
        // Both lanes are stored at once: the register is not its low one.
        check(
            &rows,
            file,
            "0x11e0",
            &["    *(uint64_t*)(rdi + v1) = v", "_mm_cvtss_f32((__m128)v"],
            &["__float_bits", "float v1", "float v2"],
        );
        check(
            &rows,
            file,
            "0x1020",
            &["rdi[0] * rdi[1] + rdi[2];\n", "    rdi[4] = v1;\n"],
            &HELPERS,
        );
        check(
            &rows,
            file,
            "0x1040",
            &["    rdi->field_0 = -rdi->field_4;\n", "fabs(rdi->field_18)"],
            &["_from_bits", "uint128_t", " ^ ", " & "],
        );
        check(
            &rows,
            file,
            "0x1070",
            &["    uint32_t field_c;\n"],
            &["float field_c"],
        );
        check(
            &rows,
            file,
            "0x1090",
            &["return __float_bits(v1) * 0x9e3779b1;\n"],
            &["(uint32_t)v1"],
        );
        check(
            &rows,
            file,
            "0x1150",
            &[lower[0], lower[1], "return v1 < v2 ? v1 : v2;\n"],
            &["!("],
        );
        check(
            &rows,
            file,
            "0x1170",
            &["    float v1 = ", "gain /* 0x4000 */;\n", " = v1 + 0.5f "],
            &["1.25f"],
        );
        check(
            &rows,
            file,
            "0x11a0",
            &[
                "    float v1 = xmm0 * rdi[0];\n",
                "    rdi[4] = v1 + rdi[2];\n",
            ],
            &HELPERS,
        );
    }
}

/// `tests/fixtures/rodata_consts` (see its README): a constant read-only
/// image data holds prints as its value where it is read, also one a
/// register keeps across stores, with the assumption that says so; data
/// the loader writes (an import address table slot, a slot a base
/// relocation covers), writable data and data the function itself stores
/// to never do.
#[test]
fn read_only_constants_fold_where_nothing_writes_them() {
    let file = "consts.dll";
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/rodata_consts")
            .join(file),
    )
    .unwrap();
    let cold = Cold::new("onecall-rodata-consts", &bytes);
    let rows = sweep_export(&cold, "store", "rows.tsv", true);
    const ASSUMED: &str = "read-only image data is not modified at run time";
    for (address, literal) in [
        ("0x1800010a0", "1.25f /* 0x180002034 */"),
        ("0x180001000", "0.375 /* 0x180002038 */"),
    ] {
        let text = complete_row(&rows, file, address);
        assert!(text.contains(literal), "{address}: {text}");
        assert!(text.contains(ASSUMED), "{address}: {text}");
        assert!(!text.contains("__float_from_bits"), "{address}: {text}");
        assert!(!text.contains("__double_from_bits"), "{address}: {text}");
    }
    for (address, slot) in [
        ("0x180001060", "0x180002000"),
        ("0x1800010e0", "0x180002028"),
        ("0x180001030", "0x180003000"),
        ("0x180001080", "0x180002030"),
    ] {
        let text = complete_row(&rows, file, address);
        assert!(
            !text.contains(&format!("/* {slot} */")),
            "{address}: {text}"
        );
        assert!(!text.contains(ASSUMED), "{address}: {text}");
    }
}

/// `tests/fixtures/switch_shapes` (see its README): jump table dispatches
/// whose bounds check has an instruction before its branch, a `jae`
/// branch, a shifted or unoptimised index, a reloaded memory selector or a
/// shrink-wrapped prologue print as switches; a flag write or a write of
/// the compared register before the branch leaves the jump unresolved; and
/// the indirect jump of a devirtualised call in tail position is a tail call;
/// a table indexed with a join whose compared low half is all of it is a
/// switch.
#[test]
fn guarded_dispatches_in_compiler_shapes_print_as_switches() {
    for (
        file,
        [
            gap,
            shift,
            unaligned,
            o0,
            below,
            memory,
            wrapped,
            flags,
            overwrite,
            devirt,
        ],
    ) in [
        (
            "sw.so",
            [
                "0x1380", "0x13c0", "0x1400", "0x1440", "0x1490", "0x14d0", "0x1510", "0x1570",
                "0x15b0", "0x15f0",
            ],
        ),
        (
            "sw.dll",
            [
                "0x180001000",
                "0x180001050",
                "0x1800010a0",
                "0x1800010f0",
                "0x180001160",
                "0x1800011b0",
                "0x180001200",
                "0x180001270",
                "0x1800012c0",
                "0x180001310",
            ],
        ),
    ] {
        let bytes_of = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/switch_shapes")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-switch-shapes-{file}"), &bytes_of);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        for address in [gap, shift, unaligned, o0, below, memory, wrapped] {
            let text = complete_row(&rows, file, address);
            assert!(text.contains("switch ("), "{file} {address}: {text}");
            assert!(!text.contains("__jump"), "{file} {address}: {text}");
        }
        // Every value the guard admits is a case, shifted or not: 0x1f and
        // 0x1c are the last ones, 0x1d is not one.
        let text = complete_row(&rows, file, shift);
        assert!(text.contains("0x1f"), "{file} {shift}: {text}");
        let text = complete_row(&rows, file, unaligned);
        assert!(
            text.contains("0x1c") && !text.contains("0x1d"),
            "{file}: {text}"
        );
        // Arguments 3 to 7, which the code takes to the rows 0 to 4.
        let text = complete_row(&rows, file, o0);
        assert!(
            (3..=7).all(|value| text.contains(&format!("case {value}:")))
                && text.matches("case ").count() == 5,
            "{file} {o0}: {text}"
        );
        let text = complete_row(&rows, file, below);
        assert!(
            text.contains("case 4:") && !text.contains("case 5:"),
            "{file} {below}: {text}"
        );
        for address in [flags, overwrite] {
            let row = rows.iter().find(|row| row.0 == address).unwrap();
            assert!(!row.2.contains("switch ("), "{file} {address}: {}", row.2);
            assert!(row.2.contains("__jump"), "{file} {address}: {}", row.2);
        }
        // Under Microsoft x64 the function never uses the RDX it hands on
        // as an integer, so XMM1 may hold the second argument instead: a
        // call through a pointer cannot tell, and the row is partial.
        let row = rows.iter().find(|row| row.0 == devirt).unwrap();
        assert_eq!(
            row.1,
            if file == "sw.dll" {
                "partial"
            } else {
                "complete"
            },
            "{file} {devirt}: {}",
            row.2
        );
        let text = row.2.clone();
        assert!(text.contains("/* tail call */"), "{file} {devirt}: {text}");
        assert!(!text.contains("__jump"), "{file} {devirt}: {text}");
        // The whole register the table is indexed with is the compared low
        // half: every bit above it is zero on both paths.
        let joined = if file == "sw.so" {
            "0x1620"
        } else {
            "0x180001340"
        };
        let text = complete_row(&rows, file, joined);
        assert!(text.contains("switch ("), "{file} {joined}: {text}");
        assert!(!text.contains("__jump"), "{file} {joined}: {text}");
        assert!(
            text.contains("case 4:") && !text.contains("case 5:"),
            "{file} {joined}: {text}"
        );
    }
}

/// `tests/fixtures/names` (see its README): with annotations shown, a
/// variable passed to a prototyped library call takes the declared
/// parameter name, the only result of a well-known call its usual name,
/// and the counter of a counted loop `i`; `--no-names` keeps the stored
/// identifiers.
#[test]
fn variables_take_names_from_their_evidence() {
    for (file, named, stored) in [
        (
            "names.so",
            vec![
                (
                    "0x15b0",
                    "ssize_t load(const char *filename, void *buf, size_t count) {",
                ),
                ("0x15b0", "ssize_t v2 = read(v1, buf, count);"),
                ("0x1600", "    size_t len = strlen(src);"),
                ("0x1600", "    void *dest = malloc(len + 1);"),
                ("0x1640", "    for (i = 0; rsi != i; i = i + 1) {"),
                ("0x1660", "    uint64_t i, j;"),
                ("0x1660", "    for (i = 0; i != rsi; i = i + 1) {"),
                ("0x1660", "for (j = 0; rdx != j; j = j + 1) {"),
            ],
            vec![
                (
                    "0x15b0",
                    "ssize_t load(const char *rdi, void *rsi, size_t rdx) {",
                ),
                ("0x1640", "    for (v2 = 0; rsi != v2; v2 = v2 + 1) {"),
            ],
        ),
        (
            "names.dll",
            vec![
                (
                    "0x180001000",
                    "uint64_t load(LPCSTR lpFileName, LPVOID lpBuffer, DWORD nNumberOfBytesToRead) {",
                ),
                (
                    "0x180001000",
                    "    HANDLE hFile = CreateFileA(lpFileName, 0x80000000, 0, 0, 3, 0, 0);",
                ),
                ("0x180001000", "    CloseHandle(hFile);"),
                ("0x1800010e0", "    for (i = 0; rdx != i; i = i + 1) {"),
            ],
            vec![(
                "0x180001000",
                "    HANDLE v1 = CreateFileA(rcx, 0x80000000, 0, 0, 3, 0, 0);",
            )],
        ),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/names")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-names-{file}"), &bytes);
        let rows = sweep_export_with(&cold, "store", "named.tsv", &["--no-classes"]);
        for (address, line) in &named {
            let text = complete_row(&rows, file, address);
            assert!(text.contains(line), "{file} {address}: {text}");
        }
        let plain = sweep_export_with(&cold, "store", "plain.tsv", &["--no-classes", "--no-names"]);
        for (address, line) in &stored {
            let text = complete_row(&plain, file, address);
            assert!(text.contains(line), "{file} {address}: {text}");
        }
        // Names change identifiers only: every other row is the same.
        assert_eq!(rows.len(), plain.len());
        for (named, plain) in rows.iter().zip(&plain) {
            assert_eq!(named.0, plain.0);
            assert_eq!(
                named.2.lines().count(),
                plain.2.lines().count(),
                "{file} {}",
                named.0
            );
        }
        // The decompile answer lists each name with its source.
        let address = if file == "names.so" {
            "0x1600"
        } else {
            "0x180001000"
        };
        let answer = ok(
            &cold.store("store"),
            &["decompile", cold.path.as_str(), address, "--no-classes"],
        );
        let rows = answer["names"]["inferred"].as_array().unwrap();
        assert!(
            rows.iter()
                .any(|row| row["source"] == "result" && row["was"] == "v1"),
            "{answer}"
        );
        let answer = ok(
            &cold.store("store"),
            &["decompile", cold.path.as_str(), address, "--no-names"],
        );
        assert!(answer.get("names").is_none(), "{answer}");
    }
}

/// `tests/fixtures/division` (see its README): DIV and IDIV after
/// `xor edx, edx`, `cdq` or `cqo` print as `/` and `%`; multiply-and-shift
/// sequences for constant divisors print as the division they are proved
/// to be; a one-operand MUL read for its high half prints as
/// `__multiply_high_64`; a dividend whose high half is an argument keeps
/// the effect.
#[test]
fn divisions_print_as_c_operators() {
    let needles = [
        "__x86_divide_bits64(",
        "rdi % rsi",
        "(uint32_t)(rdi / rsi)",
        "(uint32_t)(rdi % rsi)",
        "rdi % rsi",
        "(int64_t)rdi / (int64_t)rsi",
        "/ 0x3c)",
        "% 0xa)",
        "/ 7)",
        "/ 2)",
        "/ 8)",
        "/ 0x3e8",
        "% 0x3b9aca07",
        "/ 0x15180)",
        "% 7)",
        "/ 0x64)",
        "__multiply_high_64(",
        "__multiply_high_64(rdi, 0x18) != 0 ? 0xffffffffffffffff : rdi * 0x18",
    ];
    for (file, addresses, first, second) in [
        (
            "div.so",
            [
                0x1590_u64, 0x15a0, 0x15b0, 0x15c0, 0x15d0, 0x1600, 0x1620, 0x1640, 0x1660, 0x1680,
                0x16a0, 0x16c0, 0x16f0, 0x1720, 0x1750, 0x1780, 0x17a0, 0x17b0,
            ],
            "rdi",
            "rsi",
        ),
        (
            "div.dll",
            [
                0x1_8000_1000,
                0x1_8000_1010,
                0x1_8000_1030,
                0x1_8000_1040,
                0x1_8000_1060,
                0x1_8000_1090,
                0x1_8000_10c0,
                0x1_8000_10e0,
                0x1_8000_1100,
                0x1_8000_1120,
                0x1_8000_1140,
                0x1_8000_1160,
                0x1_8000_1190,
                0x1_8000_11c0,
                0x1_8000_11f0,
                0x1_8000_1220,
                0x1_8000_1240,
                0x1_8000_1250,
            ],
            "rcx",
            "rdx",
        ),
    ] {
        let bytes_of = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/division")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-division-{file}"), &bytes_of);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        for (index, (address, needle)) in addresses.iter().zip(needles).enumerate() {
            let address = format!("{address:#x}");
            let text = complete_row(&rows, file, &address);
            // The PE arguments are rcx and rdx.
            let needle = needle.replace("rdi", first).replace("rsi", second);
            assert!(text.contains(&needle), "{file} {address}: {needle}: {text}");
            // Two `int`s: declared so, which needs no conversion.
            let signed = format!("(int32_t {first}, int32_t {second}");
            assert_eq!(text.contains(&signed), matches!(index, 2 | 3), "{text}");
            if index > 0 {
                assert!(!text.contains("__x86_"), "{file} {address}: {text}");
            }
        }
    }
}

/// `tests/fixtures/integer_idioms` (see its README): each function is one
/// line of integer C, and prints as that line's operation with its
/// constants, from GCC and from MSVC. The last three look like a
/// remainder, a division and a multiple but are none.
#[test]
fn integer_idioms_print_as_the_source_operation() {
    // (function, ELF, PE, what the text has, what it has not); `A` and `B`
    // stand for the argument registers, `int32_t:` for a parameter that is
    // declared signed and needs no conversion.
    let cases = [
        ("rem3", 0x1000_u64, 0x1080_u64, "int32_t:A % 3)", "*"),
        ("urem3", 0x1020, 0x1160, "(A % 3)", "*"),
        ("urem12", 0x1040, 0x1140, "(A % 0xc)", "*"),
        ("rem2", 0x1060, 0x1060, "int32_t:A % 2)", "if ("),
        ("rem4", 0x1070, 0x10a0, "int32_t:A % 4)", "if ("),
        ("rem8_64", 0x1090, 0x10c0, "(int64_t)A % 8)", ">>"),
        ("half", 0x10b0, 0x1010, "int32_t:A / 2)", ">>"),
        (
            "quarter_next",
            0x10c0,
            0x1050,
            "(int32_t)(A + 1) / 4)",
            ">>",
        ),
        ("times12", 0x10d0, 0x1110, "A * 0xc;", "<<"),
        ("times13", 0x10e0, 0x1120, "A * 0xd;", "+"),
        ("times100", 0x10f0, 0x1100, "A * 0x64;", "+"),
        ("count_at", 0x1100, 0x1000, "(A + B * 0xc + 8)", "* 3"),
        (
            "key_at",
            0x1110,
            0x1030,
            "(A + (uint64_t)(int32_t)B * 0xc)",
            "0x80000000",
        ),
        (
            "shift_right",
            0x1120,
            0x10f0,
            "(int32_t)A >> (B & 0x1f)",
            "__",
        ),
        ("shift_left", 0x1130, 0x10e0, "A << (B & 0x1f)", "__"),
        ("low_bits", 0x1140, 0x1040, "A & 0x80000003", "%"),
        ("half_down", 0x1150, 0x1020, "int32_t:A >> 1", "/ "),
        ("two_values", 0x1160, 0x1130, "A + B * 4", "* 5"),
    ];
    for (file, base, a, b) in [
        ("ints.so", None, "rdi", "rsi"),
        ("ints.dll", Some(0x1_8000_0000_u64), "rcx", "rdx"),
    ] {
        let bytes_of = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/integer_idioms")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-integer-idioms-{file}"), &bytes_of);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        for (name, elf, pe, has, has_not) in cases {
            let address = format!("{:#x}", base.map_or(elf, |base| base + pe));
            let text = complete_row(&rows, file, &address);
            let has = has.replace('A', a).replace('B', b);
            // The `return` and what precedes it; the head names types.
            let (head, body) = text.split_once('{').unwrap_or(("", &text));
            let has = match has.strip_prefix("int32_t:") {
                Some(has) => {
                    let parameter = format!("(int32_t {a}");
                    assert!(head.contains(&parameter), "{file} {name}: {text}");
                    assert!(!body.contains(&format!("(int32_t){a}")), "{text}");
                    has.to_owned()
                }
                None => has,
            };
            assert!(body.contains(&has), "{file} {name}: {has}: {text}");
            assert!(!body.contains(has_not), "{file} {name}: {has_not}: {text}");
        }
    }
}

/// The pseudocode `zword decompile` answers `args` with.
fn decompiled(store: &Path, args: &[&str]) -> String {
    let args: Vec<&str> = std::iter::once("decompile")
        .chain(args.iter().copied())
        .collect();
    ok(store, &args)["pseudocode"].as_str().unwrap().to_owned()
}

/// `wide_times12` of the same files widens a 32-bit value and multiplies
/// it by 12 in 64 bits; on one path the value is 0x80000000. In C the
/// product of two 32-bit constants is 32 bits wide (0 here), so the text
/// widens one or prints the product, 0x600000000.
#[test]
fn a_64_bit_product_of_a_32_bit_constant_is_not_printed_in_32_bits() {
    for (file, address, by_two) in [
        ("ints.so", "0x1170", "uint32_t*)rdi"),
        ("ints.dll", "0x180001180", "(uint64_t)*rcx"),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/integer_idioms")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-wide-product-{file}"), &bytes);
        let store = cold.store("store");
        let text = decompiled(&store, &[&cold.path, address]);
        assert!(text.contains(by_two), "{file}: {text}");
        assert!(
            text.contains("(uint64_t)0x80000000 * 0xc") || text.contains("0x600000000"),
            "{file}: {text}"
        );
    }
}

/// `tests/fixtures/leftover_results` (see its README; the return types are
/// the source's): the readable view guesses `void`, marked, where RAX holds
/// only what other work left at every return, and only there. A result set
/// for the return or left by the last call keeps the register's type. A
/// function that writes AL alone returns a byte. The stored text claims
/// none of it.
#[test]
fn a_return_register_left_over_from_other_work_is_guessed_void() {
    let bytes = include_bytes!("fixtures/leftover_results/results.dll");
    let cold = Cold::new("onecall-leftover-results", bytes);
    let store = cold.store("store");
    let head = |text: &str, name: &str| {
        text.lines()
            .find(|line| line.contains(&format!(" {name}(")) && line.ends_with('{'))
            .unwrap_or_else(|| panic!("{name}: {text}"))
            .to_owned()
    };
    for (name, readable) in [
        ("v_call_then_store", "void /*~*/ "),
        ("r_last_call", "/*?*/ uint64_t "),
        ("r_next_limit", "/*?*/ uint64_t "),
        // A `struct item *` in the source: each return gives a pointer or 0.
        ("r_find", "void * /*~*/ "),
        ("b_check", "uint8_t /*~*/ "),
    ] {
        let text = decompiled(&store, &[&cold.path, name, "--readable"]);
        assert!(head(&text, name).starts_with(readable), "{name}: {text}");
        let stored = decompiled(&store, &[&cold.path, name]);
        assert!(!stored.contains("/*~"), "{name}: {stored}");
        assert!(
            head(&stored, name)
                .trim_start_matches("/*?*/ ")
                .starts_with("uint64_t "),
            "{name}: {stored}"
        );
    }
    // A signature that names no parameter still says what is returned, one
    // the header does not follow too.
    let found = ok(&store, &["decompile", &cold.path, "r_find"]);
    for signature in ["uint64_t r_find(void *, int)", "double r_find(void *, int)"] {
        ok(
            &store,
            &[
                "types-apply",
                found["binary_id"].as_str().unwrap(),
                "--address",
                found["address"].as_str().unwrap(),
                "--signature",
                signature,
            ],
        );
        let text = decompiled(&store, &[&cold.path, "r_find", "--readable"]);
        assert!(
            !head(&text, "r_find").contains("/*~*/"),
            "{signature}: {text}"
        );
    }
    // The call stays, and the byte is returned as the source writes it.
    let text = decompiled(&store, &[&cold.path, "v_call_then_store", "--readable"]);
    assert!(text.contains("sub_180001030("), "{text}");
    assert!(!text.contains("return /*?*/"), "{text}");
    let text = decompiled(&store, &[&cold.path, "b_check", "--readable"]);
    assert_eq!(text.matches("return 1;").count(), 2, "{text}");
}

/// `n = p->limit; if (p->limit == 77) n = p->next;` with one load: the
/// test and the join read one variable, and the load is made once.
#[test]
fn a_load_a_test_and_a_join_read_is_one_variable() {
    let bytes = include_bytes!("fixtures/leftover_results/results.dll");
    let cold = Cold::new("onecall-joined-load", bytes);
    let text = decompiled(&cold.store("store"), &[&cold.path, "r_limit_or_next"]);
    assert!(
        text.contains(
            "    uint64_t v1 = rcx->field_4;\n    if ((uint32_t)v1 == 0x4d) v1 = rcx->field_8;\n"
        ),
        "{text}"
    );
    assert!(text.contains("rcx->field_8 = v1 * 3;"), "{text}");
    assert_eq!(text.matches("rcx->field_4").count(), 1, "{text}");
}

/// `for (i = 0; i < count; i++)` over a call, with the 32-bit counter in a
/// 64-bit register: one variable counts, with no copy of it per round.
#[test]
fn a_32_bit_loop_counter_is_one_variable() {
    let bytes = include_bytes!("fixtures/leftover_results/results.dll");
    let cold = Cold::new("onecall-loop-counter", bytes);
    let text = decompiled(&cold.store("store"), &[&cold.path, "v_each", "--readable"]);
    let copies = text
        .lines()
        .filter_map(|line| line.trim().strip_suffix(';')?.split_once(" = "))
        .filter(|(_, value)| {
            value.strip_prefix('v').is_some_and(|digits| {
                !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
            })
        })
        .count();
    assert_eq!(copies, 0, "{text}");
    assert!(text.contains("i++"), "{text}");
}

/// `tests/fixtures/inline_mem` (see its README): `rep stos` and `rep
/// movs` with the direction flag clear print as the `memset` / `memcpy`
/// they have the effect of; a fill whose bytes differ and a backward copy
/// keep the instruction's form.
#[test]
fn inline_string_instructions_print_as_memset_and_memcpy() {
    for (file, [zero, bytes, ones, mixed, words, backward, end, tail], p0, p1, p2) in [
        (
            "mem.so",
            [
                "0x1310", "0x1330", "0x1340", "0x1360", "0x1370", "0x1380", "0x1390", "0x13b0",
            ],
            "rdi",
            "rsi",
            "rdx",
        ),
        (
            "mem.dll",
            [
                "0x180001000",
                "0x180001020",
                "0x180001040",
                "0x180001060",
                "0x180001080",
                "0x1800010a0",
                "0x1800010c0",
                "0x1800010e0",
            ],
            "rcx",
            "rdx",
            "r8",
        ),
    ] {
        let bytes_of = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/inline_mem")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-inline-mem-{file}"), &bytes_of);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        for (address, line) in [
            (
                zero,
                format!("memset({p0} + 0x128, 0, 0x100); /* inline: rep stosq */"),
            ),
            // The fill byte's register is also what RAX holds at the
            // return (an inferred `void`: the text keeps it).
            (
                bytes,
                format!("memset({p0}, (uint8_t)v1, {p2}); /* inline: rep stosb */"),
            ),
            (
                ones,
                format!("memset({p0}, 1, 0x20); /* inline: rep stosq */"),
            ),
            (
                words,
                format!("memcpy({p0}, {p1}, {p2} * 8); /* inline: rep movsq */"),
            ),
        ] {
            let text = complete_row(&rows, file, address);
            assert!(text.contains(&line), "{file} {address}: {text}");
            assert!(!text.contains("__x86_string"), "{file} {address}: {text}");
        }
        for address in [mixed, backward] {
            let text = complete_row(&rows, file, address);
            assert!(text.contains("__x86_string"), "{file} {address}: {text}");
            assert!(!text.contains("inline:"), "{file} {address}: {text}");
        }
        // RDI and RCX after the stores are read: the start plus the bytes
        // written, and 0.
        let text = complete_row(&rows, file, end);
        assert!(
            text.contains(&format!("memset({p0}, 0, 0x20); /* inline: rep stosq */\n"))
                && text.contains(&format!(" {p0} + 0x20;")),
            "{file} {end}: {text}"
        );
        assert!(!text.contains("__x86_string"), "{file} {end}: {text}");
        // RDI read inside the address of a later store.
        let text = complete_row(&rows, file, tail);
        assert!(
            text.contains(&format!("memset({p0}, 0, 0x20); /* inline: rep stosq */\n"))
                && text.contains(&format!("*(uint32_t*)({p0} + 0x20) = 0;")),
            "{file} {tail}: {text}"
        );
        assert!(!text.contains("__x86_string"), "{file} {tail}: {text}");
    }
}

/// `tests/fixtures/chars` (see its README): bytes read through a pointer
/// a prototype types `const char *` are compared with character literals;
/// an integer of no known meaning keeps its hexadecimal constants.
#[test]
fn bytes_of_strings_compare_with_character_literals() {
    for (file, [commas, classify, untyped]) in [
        ("parse.so", ["0x1470", "0x1520", "0x1580"]),
        ("parse.dll", ["0x180001000", "0x1800010b0", "0x180001110"]),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/chars")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-chars-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        let text = complete_row(&rows, file, commas);
        assert!(text.contains(" == ','"), "{file}: {text}");
        assert!(!text.contains("0x2c"), "{file}: {text}");
        let text = complete_row(&rows, file, classify);
        for literal in ["'\\\\'", "'\\''", "' '", "'('"] {
            assert!(text.contains(literal), "{file} {literal}: {text}");
        }
        let text = complete_row(&rows, file, untyped);
        assert!(
            text.contains("0x41") && text.contains("0x5c") && !text.contains('\''),
            "{file}: {text}"
        );
    }
}

/// `tests/fixtures/wide_stores` (see its README): a 128-bit store of two
/// 64-bit values joined in an XMM register prints as the two stores, so
/// each half prints as what it is; a zero, a vector result, a 32-bit value
/// and a 16-byte copy stay one store. A 16-byte load read a half at a time
/// is the loads of the halves.
#[test]
fn wide_stores_of_two_halves_print_as_two_stores() {
    for (file, [named, pair, global, vector, narrow, copy, swap], p1, p2, names) in [
        (
            "wide.so",
            [
                "0x1360", "0x1390", "0x13b0", "0x13d0", "0x13f0", "0x1400", "0x1420",
            ],
            "rsi",
            "rdx",
            false,
        ),
        (
            "wide.dll",
            [
                "0x180001000",
                "0x180001040",
                "0x180001060",
                "0x180001090",
                "0x1800010b0",
                "0x1800010d0",
                "0x180001110",
            ],
            "rdx",
            "r8",
            true,
        ),
    ] {
        let bytes_of = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/wide_stores")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-wide-stores-{file}"), &bytes_of);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        // Two pointers computed from the instruction pointer: split, and
        // the zero after them stays one store.
        let text = complete_row(&rows, file, named);
        assert!(!text.contains("__u128"), "{file} {named}: {text}");
        assert!(
            text.contains("*(uint128_t*)") && text.contains(") = 0;"),
            "{file} {named}: {text}"
        );
        if names {
            assert!(
                text.contains("\"rex\"") && text.contains("sub_180001130;"),
                "{file} {named}: {text}"
            );
        }
        // Two registers joined. On System V XMM0 still holds the join at
        // the return, which it may return: the return shows it, the
        // register whole, as both halves are what the code put there.
        let text = complete_row(&rows, file, pair);
        assert!(
            !text.lines().any(|line| line.contains("uint128_t")
                && !line.contains("return ")
                && !line.contains("/*xmm0*/ uint128_t sub_")),
            "{file} {pair}: {text}"
        );
        assert!(
            text.contains(&format!(" = {p1};")) && text.contains(&format!(" = {p2};")),
            "{file} {pair}: {text}"
        );
        // A loaded value and an address joined.
        let text = complete_row(&rows, file, global);
        assert!(!text.contains("uint128_t"), "{file} {global}: {text}");
        // A vector result, a 32-bit value and a copy stay whole.
        let text = complete_row(&rows, file, vector);
        assert!(text.contains("_mm_add_epi32"), "{file} {vector}: {text}");
        let text = complete_row(&rows, file, narrow);
        assert!(text.contains("*(uint128_t*)"), "{file} {narrow}: {text}");
        // On System V XMM0 still holds the copied value at the return, a
        // double the function may return: the text keeps it.
        let text = complete_row(&rows, file, copy);
        assert!(
            text.contains("*(uint128_t*)rcx = *(uint128_t*)")
                || text
                    .contains("    uint128_t v1 = *(uint128_t*)rsi;\n    *(uint128_t*)rdi = v1;\n"),
            "{file} {copy}: {text}"
        );
        // A 16-byte load read one half at a time: the loads of the halves.
        let text = complete_row(&rows, file, swap);
        assert!(!text.contains("*(uint128_t*)"), "{file} {swap}: {text}");
        assert!(
            text.contains(&format!("{p1}->field_8")) && text.contains(&format!("{p1}->field_0")),
            "{file} {swap}: {text}"
        );
    }
}

/// `tests/fixtures/tails` (see its README): the code where the arms of
/// an `if`/`else` meet prints once after it, also when an arm holds a
/// branch of its own, and a tail two tests reach prints once after the
/// `if` of both tests.
#[test]
fn a_tail_where_both_arms_meet_prints_once() {
    for (file, [finish, both, diamond, checked]) in [
        ("tails.so", ["sub_1530", "0x1550", "0x15a0", "0x15e0"]),
        (
            "tails.dll",
            ["sub_180001030", "0x180001040", "0x180001090", "0x1800010d0"],
        ),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/tails")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-tails-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        for address in [both, diamond] {
            let text = complete_row(&rows, file, address);
            assert_eq!(
                text.matches(&format!("{finish}(")).count(),
                1,
                "{file} {address}: {text}"
            );
            assert!(!text.contains("goto"), "{file} {address}: {text}");
            assert!(text.contains("} else {"), "{file} {address}: {text}");
        }
        let text = complete_row(&rows, file, checked);
        let code: String = text
            .lines()
            .filter(|line| !line.starts_with("//"))
            .collect();
        assert_eq!(
            code.matches("return ").count(),
            1,
            "{file} {checked}: {text}"
        );
        assert!(text.contains(" || "), "{file} {checked}: {text}");
        assert!(!text.contains("goto"), "{file} {checked}: {text}");
    }
}

/// `tests/fixtures/cond_tails` (see its README): a conditional jump to the
/// start of another function, taken with nothing on the stack, is a tail
/// call when its condition holds. The function shows the call and not the
/// other function's code, when a symbol, an export or an exception-directory
/// row of its own proves that a function starts there.
#[test]
fn a_conditional_jump_to_another_function_is_a_tail_call() {
    for (file, [pick, pick_leaf, pick_hidden]) in [
        ("ctails.so", ["0x1570", "0x1590", "0x15a0"]),
        ("ctails.dll", ["0x1800010c0", "0x1800010d0", "0x1800010e0"]),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/cond_tails")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-cond-tails-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        // `if (a > 10) return scale(a, b); return a + b;` and
        // `if (a < 0) return twice(a, b); return b - a;`
        for (address, callee, other) in [(pick, "scale", "+"), (pick_leaf, "twice", "-")] {
            let text = complete_row(&rows, file, address);
            assert!(
                text.contains(&format!("return {callee}(")),
                "{file} {address}: {text}"
            );
            assert!(text.contains("/* tail call */"), "{file} {address}: {text}");
            // Both arms are there, and nothing of the callee's own code.
            assert!(text.contains("if ("), "{file} {address}: {text}");
            assert!(
                text.lines()
                    .any(|line| line.contains("return ") && line.contains(&format!(" {other} "))),
                "{file} {address}: {text}"
            );
            assert!(!text.contains("while"), "{file} {address}: {text}");
            assert!(!text.contains("g_"), "{file} {address}: {text}");
            assert!(!text.contains("* 2"), "{file} {address}: {text}");
        }
        // `hidden` has no symbol and no export (and in the PE image no row):
        // nothing proves a function starts there, so its code is shown as
        // this function's, as before.
        let text = complete_row(&rows, file, pick_hidden);
        assert!(!text.contains("tail call"), "{file} {pick_hidden}: {text}");
        assert!(text.contains("* 3"), "{file} {pick_hidden}: {text}");
    }
}

/// `tests/fixtures/cond_tails` (see its README): conditional jumps that
/// leave a function's range without leaving the function stay part of it:
/// a GCC-style cold part entered before anything was pushed (its unwind row
/// looks like a function's; its symbol, when there is one, names a part), a
/// row chained to the function's own, a jump made with the frame allocated,
/// code without a row of its own, and a start the function also falls into.
#[test]
fn conditional_jumps_into_parts_of_the_same_function_stay_inside() {
    let fixture = |file: &str| {
        fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/cond_tails")
                .join(file),
        )
        .unwrap()
    };
    for file in ["parts.so", "parts_sym.so"] {
        let cold = Cold::new(&format!("onecall-cond-parts-{file}"), &fixture(file));
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        // lookup: `ja lookup.cold`, a part that is only `ud2`.
        let text = complete_row(&rows, file, "0x139c");
        assert!(!text.contains("tail call"), "{file}: {text}");
        assert!(text.contains("__trap()"), "{file}: {text}");
        // fetch: `je fetch.cold`, a part that jumps back into fetch.
        let text = complete_row(&rows, file, "0x13a7");
        assert!(!text.contains("tail call"), "{file}: {text}");
        assert!(text.contains("0xffffffffffffffff"), "{file}: {text}");
        // wrap: `jne lookup`, an exported function: a tail call.
        let text = complete_row(&rows, file, "0x13b0");
        assert!(text.contains("return lookup("), "{file}: {text}");
        assert!(text.contains("/* tail call */"), "{file}: {text}");
        assert!(!text.contains("__trap()"), "{file}: {text}");
    }
    let file = "parts.exe";
    let cold = Cold::new("onecall-cond-parts-pe", &fixture(file));
    let rows = sweep_export(&cold, "store", "rows.tsv", true);
    // near_part, framed, shared, falls: the code jumped to is shown inline.
    for (address, shown) in [
        ("0x140001030", "rcx + 2"),
        ("0x140001040", "rcx + 7"),
        ("0x140001060", "rcx + 1"),
        ("0x140001080", "rcx + 7"),
    ] {
        let text = complete_row(&rows, file, address);
        assert!(!text.contains("tail call"), "{address}: {text}");
        assert!(text.contains(shown), "{address}: {text}");
    }
    // leaves: `jne target` with nothing allocated, and target has a row of
    // its own.
    let text = complete_row(&rows, file, "0x140001070");
    assert!(text.contains("return sub_140001089("), "{text}");
    assert!(text.contains("/* tail call */"), "{text}");
    assert!(!text.contains("rcx + 7"), "{text}");
}

/// `tests/fixtures/cond_tails/part_reads.dll` (see the README): a part
/// with an unchained row of its own that reads a register the function
/// computed is entered by a tail call, shown with the convention's
/// arguments only and marked as possibly taking more (`(?)`).
#[test]
fn a_part_proven_by_its_own_row_is_called_with_the_conventions_arguments() {
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cond_tails/part_reads.dll"),
    )
    .unwrap();
    let cold = Cold::new("onecall-cond-part-reads", &bytes);
    let rows = sweep_export(&cold, "store", "rows.tsv", true);
    let text = complete_row(&rows, "part_reads.dll", "0x180001010");
    assert!(
        text.contains("return sub_180001030(?); /* tail call */"),
        "{text}"
    );
    let text = complete_row(&rows, "part_reads.dll", "0x180001030");
    assert!(text.contains("rax"), "{text}");
}

/// `tests/fixtures/float_handon` (see its README): a Microsoft x64
/// position the function hands on as it received it, both its integer and
/// its XMM register untouched, to a callee whose reads are not known, is
/// shown as `?`: nothing says which register the callee reads. The
/// function stays partial with its reason. A position the function set is
/// shown as before.
#[test]
fn a_handed_on_position_that_may_pass_either_register_is_shown_as_unknown() {
    let file = "handon.dll";
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/float_handon")
            .join(file),
    )
    .unwrap();
    let cold = Cold::new("onecall-float-handon", &bytes);
    let rows = sweep_export(&cold, "store", "rows.tsv", true);
    let row = |address: &str| {
        rows.iter()
            .find(|row| row.0 == address)
            .unwrap_or_else(|| panic!("{file}: no {address}"))
            .clone()
    };
    let pass = row("0x180001000");
    assert_eq!(pass.1, "partial", "{}", pass.2);
    assert!(
        pass.2.contains("(*g_180004008)(?, /*float*/ g_180004000)"),
        "{}",
        pass.2
    );
    assert!(!pass.2.contains("(rcx, "), "{}", pass.2);
    let set = row("0x180001020");
    assert!(
        set.2.contains("(*g_180004008)(5, /*float*/ g_180004000)"),
        "{}",
        set.2
    );
    // A value the function wrote keeps its expression, though an earlier
    // call took the same value, or another path hands on the entry value;
    // so does a virtual call's `this`.
    for (address, shown) in [
        ("0x180001050", "(*g_180004008)(5)"),
        ("0x180001070", "(*g_180004008)(v1)"),
        ("0x180001090", "(**(uint64_t*)(*rdx + 0x90))(rdx"),
    ] {
        let row = row(address);
        assert!(row.2.contains(shown), "{address}: {}", row.2);
        assert!(!row.2.contains("(?"), "{address}: {}", row.2);
    }
    // The text that shows `?` says what it may stand for.
    let store = cold.store("decompile");
    let answer = ok(&store, &["decompile", cold.path.as_str(), "0x180001000"]);
    let text = answer["pseudocode"].as_str().unwrap();
    assert!(
        text.contains("a call shown with `(?)` may take arguments this function received"),
        "{text}"
    );
    // fh_pass reads neither RCX nor XMM0 itself: nothing tells which one
    // the callee reads, and the readable view keeps `?` too.
    let answer = ok(
        &store,
        &["decompile", cold.path.as_str(), "0x180001000", "--readable"],
    );
    let text = answer["pseudocode"].as_str().unwrap();
    assert!(
        text.contains("(*g_180004008)(?, /*float*/ g_180004000)"),
        "{text}"
    );
    assert!(!text.contains("integer register of a position"), "{text}");
}

/// `tests/fixtures/tail_args` (see its README): a tail call passes what an
/// ordinary call passes. The floating-point parameter the function hands on
/// is the callee's argument; the stack arguments are what memory holds in
/// the callee's stack argument slots at the jump (the function's own stack
/// parameters, or what it stored there); in a function that returns
/// floating point, the callee's result is XMM0, not RAX; a function whose
/// every exit is a tail call to a callee that may return a double returns
/// what the callees return (`auto`). Where a position before the stack
/// arguments holds nothing known, the call is `(?)`; where a Microsoft x64
/// function whose returns show nothing may return its callee's float, or
/// any function returns its floating-point parameter unchanged, the
/// function is partial. A stack slot a wider store wrote holds the part of
/// it that lies there. The same holds where every jump goes through the
/// image's PLT (`targs_plt.so`).
#[test]
fn tail_calls_pass_floating_point_and_stack_arguments_and_return_xmm0() {
    for (file, addresses, regs, last) in [
        (
            "targs.so",
            [
                "0x18d0", "0x18e0", "0x18f0", "0x1910", "0x1920", "0x1930", "0x1940", "0x1950",
                "0x1970", "0x1980", "0x19a0",
            ],
            ["rdi", "rsi", "rdx", "rcx", "r8", "r9"].join(", "),
            "stack_8",
        ),
        (
            "targs_plt.so",
            [
                "0x1960", "0x1970", "0x1980", "0x19a0", "0x19b0", "0x19c0", "0x19d0", "0x19e0",
                "0x1a00", "0x1a10", "0x1a30",
            ],
            ["rdi", "rsi", "rdx", "rcx", "r8", "r9"].join(", "),
            "stack_8",
        ),
        (
            "targs.dll",
            [
                "0x1800010c0",
                "0x1800010d0",
                "0x1800010e0",
                "0x180001100",
                "0x180001110",
                "0x180001120",
                "0x180001130",
                "0x180001140",
                "0x180001160",
                "0x180001170",
                "0x180001190",
            ],
            ["rcx", "rdx", "r8", "r9", "stack_28", "stack_30"].join(", "),
            "stack_38",
        ),
    ] {
        let [
            fpass,
            fcond,
            fz,
            fzr,
            fsel,
            s7pass,
            s7last,
            s7touch,
            ibasic,
            s7frame,
            passd,
        ] = addresses;
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/tail_args")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-tail-args-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        let elf = file.ends_with(".so");
        // The callee says what it reads of XMM0, but not one called through
        // the PLT, which another library may replace.
        let [double, float] = if file == "targs_plt.so" {
            ["/*xmm0*/"; 2]
        } else {
            ["/*double*/", "/*float*/"]
        };
        // `return td(a, x);`: the double is handed on in XMM0.
        let text = complete_row(&rows, file, fpass);
        assert!(text.contains("auto fpass("), "{file}: {text}");
        let call = if elf {
            format!("return td(rdi, {double} xmm0)")
        } else {
            format!("return td({double} xmm0, rdx)")
        };
        assert!(text.contains(&call), "{file}: {text}");
        // The other arm returns a double: so does the tail call, in XMM0.
        let text = complete_row(&rows, file, fcond);
        assert!(text.contains("double fcond("), "{file}: {text}");
        let call = if elf {
            format!(
                "td(rdi, {double} xmm0); return _mm_cvtsd_f64((__m128d)__result_xmm0()); /* tail call */"
            )
        } else {
            format!(
                "td({double} xmm0, rdx) /* arguments inferred */; return _mm_cvtsd_f64((__m128d)__result_xmm0()); /* tail call */"
            )
        };
        assert!(text.contains(&call), "{file}: {text}");
        assert!(!text.contains("return td("), "{file}: {text}");
        let text = complete_row(&rows, file, fz);
        let pointer = if elf { "rdi" } else { "rcx" };
        assert!(
            text.contains(&format!(
                "tf({pointer}); return /*xmm0*/ __result_xmm0(); /* tail call */"
            )),
            "{file}: {text}"
        );
        // The zero fzr returns is compared first, which the text takes for
        // a temporary: under Microsoft x64 its returns show nothing, but
        // the tail call hands on tf's float, so the function is not
        // complete. System V shows the zero and the float as maybe results.
        let row = rows.iter().find(|row| row.0 == fzr).unwrap();
        if elf {
            assert_eq!(row.1, "complete", "{file}: {}", row.2);
            assert!(
                row.2
                    .contains("tf(rdi); return /*?*/ /*xmm0*/ __result_xmm0(); /* tail call */"),
                "{file}: {}",
                row.2
            );
        } else {
            assert_eq!(row.1, "partial", "{file}: {}", row.2);
            let answer = cold.cold("decompile", &[fzr, "--quiet"]);
            settled(&answer);
            let text = answer["pseudocode"].as_str().unwrap();
            assert!(
                text.contains(
                    "// partial: floating-point return value is not rendered (at 0x180001107)"
                ),
                "{file}: {text}"
            );
        }
        // Both exits hand on a float callee's result: not `void`, and each
        // call shows the float.
        let text = complete_row(&rows, file, fsel);
        assert!(text.contains("auto fsel("), "{file}: {text}");
        assert!(!text.contains("void fsel("), "{file}: {text}");
        for callee in ["tfa", "tfb"] {
            assert!(
                text.lines()
                    .any(|line| line.contains(&format!("return {callee}("))
                        && line.contains(&format!("{float} xmm0"))),
                "{file}: {text}"
            );
        }
        // The stack arguments the function received are handed on, also
        // by a jump made after a frame is released.
        for address in [s7pass, s7frame] {
            let text = complete_row(&rows, file, address);
            assert!(
                text.contains(&format!("return t7({regs}, {last}); /* tail call */")),
                "{file} {address}: {text}"
            );
        }
        // A slot the function stored into holds what it stored.
        let text = complete_row(&rows, file, s7last);
        assert!(text.contains(" = 9;"), "{file}: {text}");
        let stored = if elf {
            "*(uint64_t*)(rsp + 8)"
        } else {
            "*(uint64_t*)(rsp + 0x38)"
        };
        assert!(
            text.contains(&format!("return t7({regs}, {stored}); /* tail call */")),
            "{file}: {text}"
        );
        // After a call through a pointer the argument registers are not
        // known: the call lists none of its arguments, `(?)`, whose clause
        // says it may take what the function received; the stack slots are
        // not read for it.
        let text = complete_row(&rows, file, s7touch);
        assert!(
            text.contains("return t7(?); /* tail call */"),
            "{file}: {text}"
        );
        assert!(
            text.contains("a call shown with `(?)` may take arguments this function received"),
            "{file}: {text}"
        );
        assert!(!text.contains("stack_"), "{file}: {text}");
        // Integers only: as before.
        let text = complete_row(&rows, file, ibasic);
        let call = if elf {
            "return tg(rdi, rsi); /* tail call */"
        } else {
            "return tg(rcx, rdx); /* tail call */"
        };
        assert!(text.contains(call), "{file}: {text}");
        // `return a;` on one path, `return td(a, m);` on the other: XMM0
        // at the `ret` is the parameter, a double the text cannot claim
        // `void` away. The tail call hands on the integer td reads too.
        let row = rows.iter().find(|row| row.0 == passd).unwrap();
        assert_eq!(row.1, "partial", "{file}: {}", row.2);
        let answer = cold.cold("decompile", &[passd, "--quiet"]);
        settled(&answer);
        let text = answer["pseudocode"].as_str().unwrap();
        // The jump follows a three-byte compare; through the PLT the value
        // leaves at the entry's own jump (td@plt).
        let at = if file == "targs_plt.so" {
            "0x1a60".to_owned()
        } else {
            format!(
                "0x{:x}",
                u64::from_str_radix(passd.trim_start_matches("0x"), 16).unwrap() + 3
            )
        };
        let call = if elf {
            format!("td(rdi, {double} xmm0); return; /* tail call */")
        } else {
            format!("td({double} xmm0, rdx); return; /* tail call */")
        };
        assert!(
            text.contains(&format!(
                "// partial: floating-point return value is not rendered (at {at})"
            )),
            "{file}: {text}"
        );
        assert!(text.contains(&call), "{file}: {text}");
        if elf {
            continue;
        }
        // One 128-bit store writes stack arguments 5 and 6; one that starts
        // at the home slot of r9 writes only argument 5, with its upper half.
        let text = complete_row(&rows, file, "0x1800011a0");
        assert!(
            text.contains(
                "return t7(rcx, rdx, r8, r9, *(uint64_t*)(rsp + 0x28), *(uint64_t*)(rsp + 0x30), stack_38); /* tail call */"
            ),
            "{file}: {text}"
        );
        let text = complete_row(&rows, file, "0x1800011c0");
        assert!(
            text.contains("*(uint64_t*)(rsp + 0x28) = rdx;"),
            "{file}: {text}"
        );
        assert!(
            text.contains(
                "return t7(rcx, rdx, r8, r9, *(uint64_t*)(rsp + 0x28), stack_30, stack_38); /* tail call */"
            ),
            "{file}: {text}"
        );
    }
}

/// `tests/fixtures/noreturn_chain` (see its README): a call to a routine
/// that reaches the process exit only several calls deeper ends its path,
/// so the text stops after it instead of running on into the next function
/// or into the code another branch jumps to. A call with no proof ends
/// where a function the image declares starts right after it.
#[test]
fn calls_that_never_return_through_deep_chains_end_their_paths() {
    for (file, [xallocate, escape, configure, check_twice]) in [
        ("chain_gcc.so", ["0x1340", "0x13a0", "0x13d0", "0x1410"]),
        (
            "chain.dll",
            ["0x180001150", "0x1800011c0", "0x180001200", "0x180001250"],
        ),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/noreturn_chain")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-noreturn-chain-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        let ends = |text: &str| text.matches("__no_fallthrough();").count();
        let text = complete_row(&rows, file, xallocate);
        assert_eq!(ends(&text), 1, "{file} {xallocate}: {text}");
        // A proven call is not marked as assumed.
        assert!(!text.contains("/* assumed:"), "{file} {xallocate}: {text}");
        assert!(!text.contains("report("), "{file} {xallocate}: {text}");
        let row = rows.iter().find(|row| row.0 == escape).unwrap();
        let text = row.2.clone();
        assert!(!text.contains("report("), "{file} {escape}: {text}");
        // The PE call is followed by an `int3`, which a call that returns
        // may also be followed by: that path ends in the trap.
        if file == "chain_gcc.so" {
            assert_eq!(ends(&text), 1, "{file} {escape}: {text}");
            // No evidence about the callee: only the layout ends the path,
            // a heuristic. The text says it assumes so, and the function is
            // not complete.
            assert!(
                text.contains(
                    "__no_fallthrough(); /* assumed: only the layout shows the call does not return */"
                ),
                "{file} {escape}: {text}"
            );
            assert!(
                text.contains(
                    "1 call that a declared function starts after (in the caller or down the callee's calls) does not return"
                ),
                "{file} {escape}: {text}"
            );
            assert_eq!(row.1, "partial", "{file} {escape}: {text}");
        } else {
            assert!(text.contains("__trap();"), "{file} {escape}: {text}");
            assert_eq!(row.1, "complete", "{file} {escape}: {text}");
        }
        // The report of the failed first probe is reached only from its own
        // test.
        let text = complete_row(&rows, file, configure);
        assert_eq!(ends(&text), 1, "{file} {configure}: {text}");
        let failed = text
            .find("report(")
            .unwrap_or_else(|| panic!("{file} {configure}: {text}"));
        let end = text.find("__no_fallthrough").unwrap();
        assert!(failed < end, "{file} {configure}: {text}");
        assert!(text[..failed].contains("< 0"), "{file} {configure}: {text}");
        let text = complete_row(&rows, file, check_twice);
        assert_eq!(ends(&text), 2, "{file} {check_twice}: {text}");
        assert!(!text.contains("configure("), "{file} {check_twice}: {text}");
    }
}

/// `chain.so` and `throw.so` there have the same code, but their `exit` and
/// `__cxa_throw` have no symbol version: another object may define them, so
/// no chain is proven, and only the layout ends a path.
#[test]
fn imports_without_a_version_prove_no_end() {
    for (file, addresses) in [
        ("chain.so", ["0x1b70", "0x1c10", "0x1c50"]),
        ("throw.so", ["0x16c0", "0x1700", "0x1740"]),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/noreturn_chain")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-noreturn-unversioned-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        for address in addresses {
            let row = rows.iter().find(|row| row.0 == address).unwrap();
            assert!(
                !row.2.contains("__no_fallthrough(); /* inferred"),
                "{file} {address}: {}",
                row.2
            );
            if row.2.contains("__no_fallthrough()") {
                assert_eq!(row.1, "partial", "{file} {address}: {}", row.2);
            }
        }
    }
}

/// `tests/fixtures/noreturn_chain/throw_gcc.so` (see the README): a call to a
/// routine of the image that only throws ends its path, so the landing pad
/// is not shown as code of the function's body.
#[test]
fn calls_to_routines_that_only_throw_end_their_paths() {
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/noreturn_chain/throw_gcc.so"),
    )
    .unwrap();
    let cold = Cold::new("onecall-noreturn-throw", &bytes);
    let rows = sweep_export(&cold, "store", "rows.tsv", true);
    for address in ["0x1320", "0x1380", "0x13e0"] {
        let text = &rows.iter().find(|row| row.0 == address).unwrap().2;
        let body = &text[..text.find("// landing pad").unwrap_or(text.len())];
        assert_eq!(
            body.matches("__no_fallthrough();").count(),
            1,
            "{address}: {text}"
        );
        // The destructor runs once on the path that returns.
        assert_eq!(
            body.lines().filter(|line| line.contains("Guard")).count(),
            1,
            "{address}: {text}"
        );
        assert!(!body.contains("_Unwind_Resume"), "{address}: {text}");
    }
}

/// `tests/fixtures/inline_cmp` (see its README): `repz cmpsb` of a
/// constant length whose flags are read only as the sign of the result
/// prints as `memcmp`, as does `repz cmpsq` read only for equality; one
/// whose count is read, or wider elements read as an order, keep the
/// instruction's form. A `rep stosq` whose count register is read after
/// it prints as `memset` and the count as 0, whatever the count was.
#[test]
fn repz_cmpsb_prints_as_memcmp_and_rep_stos_leaves_a_zero_count() {
    for (file, [order, same, left, zero, same_words, order_words]) in [
        (
            "cmp.so",
            ["0x1320", "0x1340", "0x1360", "0x1370", "0x1380", "0x1390"],
        ),
        (
            "cmp.dll",
            [
                "0x180001000",
                "0x180001030",
                "0x180001060",
                "0x180001080",
                "0x1800010a0",
                "0x1800010c0",
            ],
        ),
    ] {
        let bytes_of = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/inline_cmp")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-inline-cmp-{file}"), &bytes_of);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        for (address, length) in [(order, "0xb"), (same, "5")] {
            let text = complete_row(&rows, file, address);
            assert!(
                text.contains(&format!(", {length}); /* inline: repz cmpsb */")),
                "{file} {address}: {text}"
            );
            assert!(text.contains("int "), "{file} {address}: {text}");
            assert!(!text.contains("__x86_"), "{file} {address}: {text}");
        }
        let text = complete_row(&rows, file, same);
        assert!(text.contains(" == 0"), "{file} {same}: {text}");
        let text = complete_row(&rows, file, order);
        assert!(
            text.contains(" > 0") && text.contains(" < 0"),
            "{file} {order}: {text}"
        );
        let text = complete_row(&rows, file, left);
        assert!(text.contains("__x86_string"), "{file} {left}: {text}");
        assert!(!text.contains("memcmp"), "{file} {left}: {text}");
        let text = complete_row(&rows, file, zero);
        assert!(
            text.contains(" * 8); /* inline: rep stosq */") && !text.contains("__x86_string"),
            "{file} {zero}: {text}"
        );
        // Wider elements: equality only.
        let text = complete_row(&rows, file, same_words);
        assert!(
            text.contains(", 0x18); /* inline: repz cmpsq */") && text.contains(" == 0"),
            "{file} {same_words}: {text}"
        );
        let text = complete_row(&rows, file, order_words);
        assert!(
            text.contains("__x86_string"),
            "{file} {order_words}: {text}"
        );
        assert!(!text.contains("memcmp"), "{file} {order_words}: {text}");
    }
}

/// `tests/fixtures/sse_packed` (see its README): packed SSE arithmetic,
/// compare masks, approximations and vectorised loops print as the
/// intrinsics they compile from, with no opaque instruction left.
#[test]
fn sse_packed_operations_print_as_their_intrinsics() {
    for (file, expected) in [
        (
            "vec.so",
            vec![
                ("0x1950", "return /*xmm0*/ _mm_add_ps(xmm0, xmm1);"),
                ("0x1950", "/*xmm0*/ __m128 add4(__m128 xmm0, __m128 xmm1) {"),
                (
                    "0x1970",
                    "/*xmm0*/ __m128d mul2(__m128d xmm0, __m128d xmm1) {",
                ),
                ("0x1970", "return /*xmm0*/ _mm_mul_pd(xmm0, xmm1);"),
                (
                    "0x1980",
                    "return /*xmm0*/ _mm_min_ps(_mm_max_ps(xmm0, xmm1), xmm2);",
                ),
                (
                    "0x1990",
                    "return /*xmm0*/ _mm_sqrt_ps(_mm_div_ps(xmm0, xmm1));",
                ),
                ("0x19a0", "return /*xmm0*/ _mm_rsqrt_ps(xmm0);"),
                ("0x19b0", "return /*xmm0*/ _mm_rcp_ps(xmm0);"),
                ("0x19c0", "return _mm_cvtss_f32(_mm_rsqrt_ss(xmm0));"),
                ("0x19e0", "return /*xmm0*/ _mm_cmpunord_pd(xmm0, xmm1);"),
                ("0x19f0", "return /*xmm0*/ _mm_cmpnlt_ss(xmm0, xmm1);"),
                ("0x1a00", "return /*xmm0*/ _mm_hadd_ps(xmm0, xmm1);"),
                ("0x1a10", "return /*xmm0*/ _mm_addsub_pd(xmm0, xmm1);"),
                ("0x1a40", "*(__m128_u*)v5 = _mm_mul_ps(*(__m128_u*)v5, v3);"),
                ("0x1ac0", "_mm_add_pd(*(__m128d_u*)v5, _mm_mul_pd("),
                ("0x1b70", "return /*xmm0*/ _mm_cvtepi32_ps(xmm0);"),
                ("0x1b70", "/*xmm0*/ __m128 from_ints(__m128i xmm0) {"),
                ("0x1b80", "return /*xmm0*/ _mm_cvttps_epi32(xmm0);"),
                ("0x1b80", "/*xmm0*/ __m128i to_ints(__m128 xmm0) {"),
            ],
        ),
        (
            "vec.dll",
            vec![
                (
                    "0x180001000",
                    "return /*xmm0*/ _mm_add_ps(*(__m128*)rcx, *(__m128*)rdx);",
                ),
                (
                    "0x180001090",
                    "return /*xmm0*/ _mm_cmpunord_pd(*(__m128d*)rdx, *(__m128d*)rcx);",
                ),
                (
                    "0x1800010a0",
                    "return /*xmm0*/ _mm_cmpnlt_ss(v1, _mm_set_ss(*rdx));",
                ),
                (
                    "0x1800010d0",
                    "*(__m128_u*)rcx = _mm_add_ps(*(__m128_u*)r8, *(__m128_u*)rdx);",
                ),
                ("0x180001170", "_mm_add_pd(*(__m128d_u*)v5, _mm_mul_pd("),
            ],
        ),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/sse_packed")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-sse-packed-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        for (_, _, text, _) in &rows {
            assert!(!text.contains("__opaque"), "{file}: {text}");
            assert!(!text.contains("__x86_float_"), "{file}: {text}");
        }
        for (address, line) in expected {
            let text = complete_row(&rows, file, address);
            assert!(text.contains(line), "{file} {address}: {text}");
        }
    }
}

/// `tests/fixtures/mxcsr_set` (see its README): a conversion after the
/// function loads MXCSR itself does not run under the default rounding
/// control, so the text neither assumes that MXCSR nor prints the
/// conversion as a C cast made under it. A function that leaves MXCSR alone
/// keeps both.
#[test]
fn a_function_that_loads_mxcsr_does_not_assume_its_default() {
    for (file, set, plain) in [
        ("csr.so", "0x1370", "0x13a0"),
        ("csr.dll", "0x180001000", "0x180001040"),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/mxcsr_set")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-mxcsr-set-{file}"), &bytes);
        let text = |address: &str| {
            let answer = cold.cold("decompile", &[address]);
            settled(&answer);
            answer["pseudocode"].as_str().unwrap().to_owned()
        };
        let set = text(set);
        assert!(!set.contains("default MXCSR"), "{file}: {set}");
        assert!(!set.contains("(float)xmm0"), "{file}: {set}");
        let plain = text(plain);
        assert!(plain.contains("default MXCSR"), "{file}: {plain}");
        assert!(plain.contains("(float)xmm0"), "{file}: {plain}");
    }
}

/// `tests/fixtures/sse4_round` (see its README): ROUNDSS and ROUNDSD print
/// as the C rounding function their immediate selects, and PMOVSX and
/// PMOVZX as their extension intrinsics, reading only the bytes a memory
/// form loads.
#[test]
fn sse4_rounding_and_extensions_print_as_their_functions() {
    for (file, expected) in [
        (
            "round.so",
            vec![
                ("0x16d0", "return floorf(xmm0);"),
                ("0x16e0", "return ceil(xmm0);"),
                ("0x16f0", "return truncf(xmm0);"),
                ("0x1700", "return rint(xmm0);"),
                ("0x1710", "return nearbyint(xmm0);"),
                ("0x1720", "return roundevenf(xmm0);"),
                ("0x1730", "floor(xmm0 + xmm1) * "),
                ("0x1750", "return /*xmm0*/ _mm_cvtepi8_epi16(xmm0);"),
                ("0x1760", "return /*xmm0*/ _mm_cvtepu16_epi32(xmm0);"),
                ("0x1770", "return /*xmm0*/ _mm_cvtepi32_epi64(xmm0);"),
                (
                    "0x1780",
                    "return /*xmm0*/ _mm_cvtepu8_epi32(_mm_cvtsi32_si128(*(uint32_t*)rdi));",
                ),
            ],
        ),
        (
            "round.dll",
            vec![
                ("0x180001000", "return floorf(xmm0);"),
                ("0x180001060", "floor(xmm0 + xmm1) * 0.5"),
                (
                    "0x180001080",
                    "return /*xmm0*/ _mm_cvtepi8_epi16(_mm_cvtsi64_si128(*rcx));",
                ),
                (
                    "0x1800010b0",
                    "return /*xmm0*/ _mm_cvtepu8_epi32(_mm_cvtsi32_si128(*rcx));",
                ),
            ],
        ),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/sse4_round")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-sse4-round-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        for (_, _, text, _) in &rows {
            assert!(!text.contains("__opaque"), "{file}: {text}");
            assert!(!text.contains("__x86_float_"), "{file}: {text}");
        }
        for (address, line) in expected {
            let text = complete_row(&rows, file, address);
            assert!(text.contains(line), "{file} {address}: {text}");
        }
    }
}

/// `tests/fixtures/sse4_blend` (see its README): DPPS, BLENDVPS and BLENDVPD
/// print as the intrinsics the source calls, with the operands of the source:
/// the lanes kept, the lanes taken and the mask of a blend, the immediate of
/// a dot product. An ELF function whose only SSE instructions besides moves
/// are these is lifted too.
#[test]
fn sse4_dot_products_and_blends_print_as_their_intrinsics() {
    // The registers of the parameters: out, a, b, m.
    for (file, [out, a, b, m], [single, pd]) in [
        (
            "blend.so",
            ["rdi", "rsi", "rdx", "rcx"],
            ["__m128_u", "__m128d_u"],
        ),
        (
            "blend.dll",
            ["rcx", "rdx", "r8", "r9"],
            ["__m128_u", "__m128d_u"],
        ),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/sse4_blend")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-sse4-blend-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        for (_, _, text, _) in &rows {
            assert!(!text.contains("__opaque"), "{file}: {text}");
        }
        // The text of a function with each variable that names a load
        // replaced by the load.
        let text = |name: &str| {
            let (_, status, text, _) = rows
                .iter()
                .find(|(_, _, text, _)| text.contains(&format!(" {name}(")))
                .unwrap_or_else(|| panic!("{file}: no {name}"));
            assert_eq!(status, "complete", "{file}: {text}");
            let mut text = text.clone();
            while let Some((line, name, load)) = text.lines().find_map(|line| {
                let (left, load) = line.trim().strip_suffix(';')?.split_once(" = *(")?;
                let name = left
                    .strip_prefix("__m128d ")
                    .or(left.strip_prefix("__m128 "))?;
                Some((line.to_owned(), name.to_owned(), format!("*({load}")))
            }) {
                text = text.replace(&format!("{line}\n"), "").replace(&name, &load);
            }
            text
        };
        let load = |register: &str| format!("*({single}*){register}");
        let double = |register: &str| format!("*({pd}*){register}");
        // The first two parameters of `dot3`, which has no result pointer.
        let (first, second) = (load(out), load(a));
        let (x, y, z) = (load(a), load(b), load(m));
        for (name, expected) in [
            ("dot3", format!("_mm_dp_ps({first}, {second}, 0x71)")),
            ("dot_spread", format!("_mm_dp_ps({x}, {y}, 0x7f)")),
            ("pick", format!("_mm_blendv_ps({x}, {y}, {z})")),
            (
                "pick_double",
                format!("_mm_blendv_pd({}, {}, {})", double(a), double(b), double(m)),
            ),
            ("no_negative", format!("_mm_blendv_ps({x}, {y}, {x})")),
            (
                "both",
                format!("_mm_mul_ps(_mm_blendv_ps({x}, {y}, {z}), {x})"),
            ),
        ] {
            let text = text(name);
            assert!(
                text.contains(&expected),
                "{file} {name}: {expected}\n{text}"
            );
        }
        // gcc exchanges the operands here: the products are the same.
        let mixed = text("dot_mixed");
        assert!(
            [(&x, &y), (&y, &x)].iter().any(|(left, right)| {
                mixed.contains(&format!(
                    "_mm_sub_ps(_mm_dp_ps({left}, {right}, 0x9a), {x})"
                ))
            }),
            "{file}: {mixed}"
        );
        // The mask is a comparison, in a variable of its own or not.
        let smaller = text("smaller");
        let mask = format!("_mm_cmplt_ps({y}, {x})");
        assert!(smaller.contains(&mask), "{file}: {smaller}");
        assert!(
            smaller.contains(&format!("_mm_blendv_ps({x}, _mm_add_ps({y}, {y}), ")),
            "{file}: {smaller}"
        );
    }
}

/// `tests/fixtures/sse_vectors` (see its README): 128-bit values print
/// with the vector type of the operations that define or read them, the
/// bitwise operations of typed vectors as their intrinsics, and a value
/// that changes type through a cast intrinsic.
#[test]
fn sse_vectors_print_with_their_vector_types() {
    for (file, expected) in [
        (
            "vectors.so",
            vec![
                (
                    "0x26f0",
                    "/*xmm0*/ __m128 masked_add(__m128 xmm0, __m128 xmm1, __m128 xmm2) {",
                ),
                (
                    "0x26f0",
                    "return /*xmm0*/ _mm_add_ps(xmm0, _mm_and_ps(xmm1, xmm2));",
                ),
                (
                    "0x2700",
                    "return /*xmm0*/ _mm_and_ps(_mm_cmpnlt_ps(xmm0, xmm1), *(__m128*)",
                ),
                (
                    "0x2730",
                    "return /*xmm0*/ _mm_add_ps(_mm_or_ps(_mm_andnot_ps(xmm0, xmm2), _mm_and_ps(xmm1, xmm0)), xmm1);",
                ),
                (
                    "0x2750",
                    "/*xmm0*/ __m128d magnitude_sum(__m128d xmm0, __m128d xmm1) {",
                ),
                (
                    "0x2750",
                    "return /*xmm0*/ _mm_add_pd(_mm_and_pd(xmm0, *(__m128d*)",
                ),
                ("0x2770", "__m128i v1 = _mm_cvttps_epi32(xmm0);"),
                (
                    "0x2770",
                    "return /*xmm0*/ _mm_mul_ps(_mm_castsi128_ps(v1), xmm1);",
                ),
                (
                    "0x2780",
                    "return /*xmm0*/ _mm_mul_ps(_mm_set_ss(xmm0), xmm1);",
                ),
                (
                    "0x27a0",
                    "return (uint32_t)_mm_cvtsi128_si32(_mm_castps_si128(_mm_add_ps(xmm0, xmm1)));",
                ),
                // Only bitwise operations: the vector type is not known.
                (
                    "0x26d0",
                    "/*xmm0*/ uint128_t flip_signs(uint128_t xmm0, uint128_t xmm1) {",
                ),
            ],
        ),
        (
            "vectors.dll",
            vec![
                ("0x180001050", "return /*xmm0*/ _mm_and_ps(_mm_cmpnlt_ps("),
                ("0x180001080", "__m128 v2 = *(__m128*)rcx;"),
                (
                    "0x180001080",
                    "_mm_or_ps(_mm_andnot_ps(v2, *(__m128*)r8), _mm_and_ps(v1, v2))",
                ),
                (
                    "0x1800010c0",
                    "__m128i v1 = _mm_cvttps_epi32(*(__m128*)(rcx));",
                ),
                (
                    "0x1800010c0",
                    "return /*xmm0*/ _mm_mul_ps(_mm_castsi128_ps(v1), *(__m128*)rdx);",
                ),
            ],
        ),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/sse_vectors")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-sse-vectors-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        for (address, line) in expected {
            let text = complete_row(&rows, file, address);
            assert!(text.contains(line), "{file} {address}: {line}\n{text}");
        }
    }
}

/// `tests/fixtures/gathered_lanes` (see its README): a vector put together
/// lane by lane prints as the intrinsic of the source, its numbers in the
/// order of the source, whatever moves compile it. What moves no whole lanes
/// stays an expression of 128 bits, and a scalar operation on the low lane
/// no shuffle.
#[test]
fn gathered_lanes_print_as_the_vector_they_make() {
    for (file, p) in [("lanes.dll", "rcx"), ("lanes.so", "rdi")] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/gathered_lanes")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-gathered-lanes-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        let text = |name: &str| {
            let row = rows
                .iter()
                .find(|row| row.2.contains(&format!(" {name}(")))
                .unwrap_or_else(|| panic!("{file}: no {name}"));
            assert_eq!(row.1, "complete", "{file} {name}: {}", row.2);
            row.2.clone()
        };
        let expect = |name: &str, holds: &[&str]| {
            let text = text(name);
            for line in holds {
                assert!(text.contains(line), "{file} {name}: no `{line}` in\n{text}");
            }
            assert!(!text.contains("__insert"), "{file} {name}:\n{text}");
            assert!(!text.contains("uint128_t"), "{file} {name}:\n{text}");
        };
        expect(
            "four",
            &[&format!(
                "_mm_mul_ps(_mm_setr_ps({p}[3], {p}[0], {p}[2], {p}[5]), "
            )],
        );
        expect(
            "three",
            &[&format!(
                "_mm_mul_ps(_mm_setr_ps({p}[3], {p}[0], {p}[2], 0.0f), "
            )],
        );
        expect(
            "minus_zero",
            // The address of the constant stands behind it.
            &[
                &format!("_mm_add_ps(_mm_setr_ps({p}[3], -0.0f"),
                &format!(", {p}[2], {p}[4]), "),
            ],
        );
        // Lanes 0 of `a` and `b`, then lanes 1.
        expect(
            "woven",
            &["_mm_unpacklo_ps(_mm_castsi128_ps(_mm_cvtsi64_si128(v"],
        );
        // `_mm_shuffle_ps(_mm_unpacklo_ps(v, w), u, _MM_SHUFFLE(3, 1, 1, 0))`.
        expect(
            "three_sources",
            &[
                " = _mm_unpacklo_ps(",
                ", _mm_set_ss(*",
                ", _MM_SHUFFLE(3, 1, 1, 0))",
            ],
        );
        expect("low_first", &["_mm_mul_ps(_mm_move_ss(", ", _mm_set_ss(*"]);
        // Lanes 2, 2, 2, 3 of the product.
        expect(
            "scaled",
            &["float v3 = v1[2];", "_mm_setr_ps(v3, v3, v3, v1[3])"],
        );
        for (name, shuffle) in [("one_step", "_mm_move"), ("off_lanes", "_mm_shuffle")] {
            let text = text(name);
            assert!(!text.contains(shuffle), "{file} {name}:\n{text}");
        }
        let off_lanes = text("off_lanes");
        assert!(off_lanes.contains(" << 0x30) | "), "{file}: {off_lanes}");
        // The high half first, as the intrinsic takes them.
        let (halves, joined) = match file {
            "lanes.dll" => (
                "_mm_set_epi64x(rdx, rcx[1])",
                "_mm_set_epi64x(rdx[1], rcx[1])",
            ),
            _ => (
                "_mm_set_epi64x(rsi, *(uint64_t*)(rdi + 8))",
                "_mm_set_epi64x(*(uint64_t*)(rsi + 8), *(uint64_t*)(rdi + 8))",
            ),
        };
        expect("halves", &[halves]);
        expect("joined", &[joined]);
        if file == "lanes.dll" {
            // g++ builds these two in memory and from two whole loads. The
            // integers `p[3], p[0], p[2], p[5]`, in the two halves MSVC
            // makes of them.
            expect(
                "ints",
                &[
                    "v1 = _mm_castsi128_ps(_mm_setr_epi32(0, 0, rcx->field_8, rcx->field_14));",
                    "_mm_setr_ps(rcx->field_c, rcx->field_0, v1[2], v1[3])",
                ],
            );
            expect("doubles", &["_mm_mul_pd(_mm_set_pd("]);
        }
    }
}

/// The variables `text` declares and reads and gives no value: none, in a text
/// that computes what its code does.
fn never_assigned(text: &str) -> Vec<&str> {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let value = |name: &&str| {
        name.strip_prefix('v')
            .is_some_and(|number| number.parse::<u32>().is_ok())
    };
    let mut names: Vec<&str> = text.split(|c| !word(c)).filter(value).collect();
    names.sort_unstable();
    names.dedup();
    names.retain(|name| {
        !text.match_indices(name).any(|(at, _)| {
            let (before, after) = (&text[..at], &text[at + name.len()..]);
            !before.ends_with(word)
                && !after.starts_with(word)
                && (after.starts_with(" = ") || before.ends_with('&'))
        })
    });
    names
}

/// `gathered_lanes/named.cpp` and `lanes.cpp`: a vector whose lanes are named
/// one by one has its variable written, or its numbers named.
#[test]
fn a_vector_named_lane_by_lane_is_given_a_value() {
    assert_eq!(
        never_assigned("    __m128 v1;\n    float v2 = v1[2];\n    return v2 + v12;"),
        ["v1", "v12"]
    );
    for file in ["named.dll", "named.so", "lanes.dll", "lanes.so"] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/gathered_lanes")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-named-lanes-{file}"), &bytes);
        for (store, view) in [("store", "--quiet"), ("readable", "--readable")] {
            let flags = ["--no-classes", "--no-annotations", view];
            let rows = sweep_export_with(&cold, store, &format!("{store}.tsv"), &flags);
            for row in &rows {
                let unset = never_assigned(&row.2);
                assert!(unset.is_empty(), "{file}: {unset:?} in\n{}", row.2);
            }
            if !file.starts_with("named") {
                continue;
            }
            // The operand of the addition: `p->n[3]` and `k` in the lanes 2
            // and 3 of what the other two join.
            for name in ["signs", "sign_bits"] {
                let row = rows
                    .iter()
                    .find(|row| row.2.contains(&format!(" {name}(")))
                    .unwrap_or_else(|| panic!("{file}: no {name}"));
                assert_eq!(row.1, "complete", "{file} {name}: {}", row.2);
                assert!(row.2.contains("_mm_movemask_"), "{file}:\n{}", row.2);
                assert!(!row.2.contains("uint128_t"), "{file}:\n{}", row.2);
            }
        }
    }
}

/// `tests/fixtures/simd_scalar` (see its README): an integer read from a
/// vector prints through `_mm_cvtsi128_si32`/`_si64`, a byte mask through
/// `_mm_movemask_epi8`, a Microsoft x64 XMM parameter is declared, a
/// shuffle returned in XMM0 is the vector whole, ST0 a call left is no x87 return, and a status word
/// compare returned in AL is a `uint8_t`.
#[test]
fn simd_scalars_print_as_the_c_they_compile_from() {
    for (file, expected) in [
        (
            "simd.so",
            vec![
                (
                    "0x18a0",
                    "return (uint32_t)_mm_cvtsi128_si32(_mm_add_epi32(xmm0, xmm1)) & 3;",
                ),
                ("0x18c0", "return (uint64_t)_mm_cvtsi128_si64(v1) & 3;"),
                (
                    "0x1950",
                    "return (uint64_t)(uint32_t)_mm_movemask_epi8(_mm_cmpeq_epi8(xmm0, xmm1));",
                ),
                ("0x1990", "/*xmm0*/ __m128 sub_1990(__m128 xmm0) {"),
                // `_mm_cvtss_f32` of lane 1 broadcast: the broadcast puts
                // the lane above the low one too, so the register is shown
                // whole, the float being its low lane.
                ("0x19a0", "/*?*/ /*xmm0*/ __m128 sub_19a0("),
                ("0x19f0", "return 0;"),
                ("0x1a20", "return 0;"),
                ("0x1a50", "uint8_t rem_above("),
                ("0x1a50", "return (uint8_t)(*rdi > xmm2);"),
            ],
        ),
        (
            "simd.dll",
            vec![
                ("0x180001020", "return (uint64_t)_mm_cvtsi128_si64(v1) & 3;"),
                ("0x180001060", "uint64_t truncate_sse(double xmm0) {"),
                ("0x180001070", "uint64_t truncate_vex(double xmm0) {"),
                ("0x180001090", "double widen_vex(float xmm0 /*~*/) {"),
                (
                    "0x1800010b0",
                    "_mm_movemask_epi8(_mm_cmpeq_epi8(*(__m128i*)rcx, *(__m128i*)rdx))",
                ),
                (
                    "0x180001130",
                    "/*xmm0*/ __m128 sub_180001130(uint64_t rcx) {",
                ),
                ("0x180001140", "/*xmm0*/ __m128 sub_180001140("),
                ("0x180001210", "uint8_t rem_above("),
            ],
        ),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/simd_scalar")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-simd-scalar-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        for (address, line) in expected {
            let text = complete_row(&rows, file, address);
            assert!(text.contains(line), "{file} {address}: {line}\n{text}");
            assert!(!text.contains("x87 return"), "{file} {address}\n{text}");
            assert!(!text.contains("unknown_"), "{file} {address}\n{text}");
        }
    }
}

/// `tests/fixtures/sse_vectors`: a Microsoft x64 function returning a packed
/// conversion in XMM0 returns the low lane, marked as uncertain, unless a
/// caller reads more of the register, and then the whole vector.
#[test]
fn win64_packed_conversion_returns_follow_their_callers() {
    for (file, expected) in [(
        "vectors.dll",
        vec![
            (
                "0x1800013a0",
                "/*?*/ float convert_for_lane(uint64_t rcx) {",
            ),
            (
                "0x1800013a0",
                "return /*?*/ _mm_cvtss_f32(_mm_cvtepi32_ps(*(__m128i*)(rcx)));",
            ),
            (
                "0x1800013b0",
                "/*xmm0*/ __m128 convert_for_vector(uint64_t rcx) {",
            ),
            (
                "0x1800013b0",
                "return /*xmm0*/ _mm_cvtepi32_ps(*(__m128i*)(rcx));",
            ),
        ],
    )] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/sse_vectors")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(
            &format!("onecall-win64_packed_conversion_returns_follow_their_callers-{file}"),
            &bytes,
        );
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        for (address, line) in expected {
            let text = complete_row(&rows, file, address);
            assert!(text.contains(line), "{file} {address}: {line}\n{text}");
        }
    }
}

/// `tests/fixtures/sse_vectors`: values that move whole 32-bit lanes of
/// vectors print as the shuffle intrinsics, a value read for its low lane
/// alone as that lane.
#[test]
fn sse_shuffles_print_as_their_intrinsics() {
    for (file, expected) in [
        (
            "vectors.so",
            vec![
                // A shuffle puts lanes above the low one that were not
                // there: whatever a caller reads, the register returned is
                // a vector's, shown whole (each source returns `__m128` or
                // `__m128i`).
                (
                    "0x27b0",
                    "return /*?*/ /*xmm0*/ _mm_shuffle_ps(xmm0, xmm1, _MM_SHUFFLE(1, 0, 3, 2));",
                ),
                ("0x27c0", "/*xmm0*/ __m128 interleave_low("),
                ("0x27c0", "_mm_unpacklo_ps(xmm0, xmm1)"),
                ("0x27d0", "/*xmm0*/ __m128 interleave_high("),
                ("0x27d0", "_mm_unpackhi_ps(xmm0, xmm1)"),
                ("0x27f0", "/*xmm0*/ __m128 low_to_high("),
                // A broadcast copies the low lane up: placed there too.
                ("0x2800", " splat("),
                ("0x2800", "return /*?*/ /*xmm0*/ "),
                ("0x2810", " rotate_lanes("),
                ("0x2810", "return /*?*/ /*xmm0*/ "),
                (
                    "0x2820",
                    "__m128 v1 = _mm_movehl_ps(_mm_setzero_ps(), xmm0);",
                ),
                (
                    "0x2820",
                    "__m128 v2 = _mm_add_ps(xmm0, _mm_movelh_ps(v1, v1));",
                ),
                // A float added over lanes a packed addition made: the
                // code of a `__m128` result, shown whole.
                (
                    "0x2820",
                    "return /*xmm0*/ __insert32_into128_at0((uint128_t)v2, __float_bits(v2[0] + v2[1]));",
                ),
            ],
        ),
        (
            "vectors.dll",
            vec![(
                "0x180001170",
                "return /*xmm0*/ __insert32_into128_at0((uint128_t)v2, __float_bits(v2[0] + (rcx[2] + rcx[0])));",
            )],
        ),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/sse_vectors")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(
            &format!("onecall-sse_shuffles_print_as_their_intrinsics-{file}"),
            &bytes,
        );
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        for (address, line) in expected {
            let text = complete_row(&rows, file, address);
            assert!(text.contains(line), "{file} {address}: {line}\n{text}");
        }
    }
}

/// `tests/fixtures/sse_vectors`: the SSE2 packed integer instructions of IR
/// schema 62 print as their intrinsics on `__m128i` values.
#[test]
fn sse2_integer_operations_print_as_their_intrinsics() {
    for (file, expected) in [
        (
            "vectors.so",
            vec![
                (
                    "0x2840",
                    "/*xmm0*/ __m128i greater32(__m128i xmm0, __m128i xmm1) {",
                ),
                ("0x2840", "return /*xmm0*/ _mm_cmpgt_epi32(xmm0, xmm1);"),
                ("0x2850", "return /*xmm0*/ _mm_cmpgt_epi16(xmm0, xmm1);"),
                ("0x2860", "return /*xmm0*/ _mm_cmpgt_epi8(xmm0, xmm1);"),
                ("0x2870", "return /*xmm0*/ _mm_cmpeq_epi32(xmm0, xmm1);"),
                ("0x28a0", "return /*xmm0*/ _mm_packus_epi16(xmm0, xmm1);"),
                ("0x28c0", "return /*xmm0*/ _mm_packs_epi32(xmm0, xmm1);"),
                ("0x28d0", "return /*xmm0*/ _mm_adds_epu8(xmm0, xmm1);"),
                ("0x2900", "return /*xmm0*/ _mm_subs_epu16(xmm0, xmm1);"),
                ("0x2910", "return /*xmm0*/ _mm_adds_epi16(xmm0, xmm1);"),
                ("0x2930", "return /*xmm0*/ _mm_min_epi16(xmm0, xmm1);"),
                ("0x2960", "return /*xmm0*/ _mm_max_epu8(xmm0, xmm1);"),
                ("0x2970", "return /*xmm0*/ _mm_avg_epu8(xmm0, xmm1);"),
                ("0x2990", "return /*xmm0*/ _mm_mulhi_epi16(xmm0, xmm1);"),
                ("0x29a0", "return /*xmm0*/ _mm_mulhi_epu16(xmm0, xmm1);"),
                ("0x29b0", "return /*xmm0*/ _mm_mul_epu32(xmm0, xmm1);"),
                ("0x29c0", "return /*xmm0*/ _mm_madd_epi16(xmm0, xmm1);"),
                ("0x29d0", "return /*xmm0*/ _mm_sad_epu8(xmm0, xmm1);"),
                ("0x29e0", "return /*xmm0*/ _mm_add_epi8(xmm0, xmm1);"),
                ("0x2a00", "return /*xmm0*/ _mm_mullo_epi16(xmm0, xmm1);"),
                (
                    "0x2a20",
                    "return (uint64_t)(uint32_t)_mm_movemask_epi8(_mm_cmpeq_epi8(xmm0, xmm1));",
                ),
            ],
        ),
        (
            "vectors.dll",
            vec![
                (
                    "0x180001190",
                    "/*xmm0*/ __m128i greater32(uint64_t rcx, uint64_t rdx) {",
                ),
                (
                    "0x180001190",
                    "return /*xmm0*/ _mm_cmpgt_epi32(*(__m128i*)rcx, *(__m128i*)rdx);",
                ),
                (
                    "0x1800011f0",
                    "return /*xmm0*/ _mm_packus_epi16(*(__m128i*)rcx, *(__m128i*)rdx);",
                ),
                (
                    "0x180001300",
                    "return /*xmm0*/ _mm_mul_epu32(*(__m128i*)rdx, *(__m128i*)rcx);",
                ),
            ],
        ),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/sse_vectors")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(
            &format!("onecall-sse2_integer_operations_print_as_their_intrinsics-{file}"),
            &bytes,
        );
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        for (address, line) in expected {
            let text = complete_row(&rows, file, address);
            assert!(text.contains(line), "{file} {address}: {line}\n{text}");
        }
    }
}

/// `tests/fixtures/avx` (see its README): VEX.128 three-operand forms read
/// their first source, and FMA3 fused multiply-adds print as `fma`, `fmaf`
/// and `_mm_fmadd_pd`-style intrinsics with their operands in product
/// order.
#[test]
fn avx_and_fma_forms_print_as_c() {
    for (file, expected) in [
        (
            "vec.so",
            vec![
                ("0x19b0", "fma(xmm1, xmm0, xmm2)"),
                ("0x19c0", "fmaf(xmm1, xmm0, xmm2)"),
                ("0x19d0", "fma(xmm1, xmm0, -xmm2)"),
                ("0x19f0", "fma(-xmm1, xmm0, -xmm2)"),
                ("0x1a40", "(xmm0 - xmm2) / (xmm1 - xmm2)"),
                ("0x1a60", "xmm1 + (float)xmm0"),
                (
                    "0x1a70",
                    "double widen_sum(int32_t rdi, float xmm0 /*~*/) {",
                ),
                ("0x1ae0", "return /*xmm0*/ _mm_fmadd_pd(xmm1, xmm0, xmm2);"),
                ("0x1af0", "return /*xmm0*/ _mm_fnmsub_ps(xmm1, xmm0, xmm2);"),
                ("0x1b00", "return /*xmm0*/ _mm_add_epi32(xmm1, xmm0);"),
            ],
        ),
        (
            "vec.dll",
            vec![
                (
                    "0x180001050",
                    "fma(fma(xmm0, fma(xmm0, 2.0 /* 0x180002000 */, 3.0 /* 0x180002008 */), 4.0 /* 0x180002010 */), xmm0, 5.0 /* 0x180002018 */)",
                ),
                (
                    "0x180001130",
                    "_mm_fmadd_pd(*(__m128d*)rcx, *(__m128d*)rdx, *(__m128d_u*)r8)",
                ),
                ("0x180001190", "fma(rcx[0], rdx[0], rcx[1] * rdx[1])"),
            ],
        ),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/avx")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(
            &format!("onecall-avx_and_fma_forms_print_as_c-{file}"),
            &bytes,
        );
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        for (address, line) in expected {
            let text = complete_row(&rows, file, address);
            assert!(text.contains(line), "{file} {address}: {line}\n{text}");
        }
    }
}

/// `tests/fixtures/x87` (see its README): the partial remainder loops of
/// `fmodf`, `fmod`, `fmodl` and `remainderf` print as those functions, and
/// `long double` values as C's.
#[test]
fn x87_code_prints_as_c() {
    for (file, expected) in [
        (
            "x87.so",
            vec![
                ("0x1650", "*rdx = fmodf(*(float*)rdi, *(float*)rsi);"),
                ("0x1670", "*rdx = fmod(*(double*)rdi, *(double*)rsi);"),
                ("0x1690", "long double v3 = fmodl(v2, v1);"),
                ("0x16b0", "*rdx = fmodf(*(float*)rdi, 1.0f);"),
                ("0x16d0", "*rdx = remainderf(*(float*)rdi, *(float*)rsi);"),
                ("0x16f0", "*(long double*)rsi = (long double)*(float*)rdi;"),
                (
                    "0x16f0",
                    "// assumes: NaN payloads unspecified; default x87 control word; x87 stack neither overflows nor underflows",
                ),
                ("0x1700", "*rsi = (double)*(long double*)rdi;"),
                ("0x1710", "*(long double*)rsi = -*(long double*)rdi;"),
                ("0x1720", "*(long double*)rsi = fabsl(*(long double*)rdi);"),
                (
                    "0x1730",
                    "return (uint64_t)(*(long double*)rdi > *(long double*)rsi);",
                ),
            ],
        ),
        (
            "x87.dll",
            vec![
                ("0x180001000", "*r8 = fmodf(*rcx, *rdx);"),
                ("0x1800010c0", "*(long double*)rdx = -*(long double*)rcx;"),
                (
                    "0x1800010e0",
                    "return (uint64_t)(*(long double*)rcx > *(long double*)rdx);",
                ),
                ("0x180001100", "*(long double*)rcx = *(long double*)rdx;"),
            ],
        ),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/x87")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-x87_code_prints_as_c-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        for (address, line) in expected {
            let text = complete_row(&rows, file, address);
            assert!(text.contains(line), "{file} {address}: {line}\n{text}");
            assert!(!text.contains("__x86"), "{file} {address}\n{text}");
        }
        // A `long double` result the text cannot show leaves the function
        // partial.
        if file == "x87.so" {
            let row = rows.iter().find(|row| row.0 == "0x1750").unwrap();
            assert_eq!(row.1, "partial", "{row:?}");
        }
    }
}

#[test]
fn decompile_prints_every_comment_unless_asked_for_the_quiet_view() {
    let bytes =
        fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pe_chained/split.exe"))
            .unwrap();
    let cold = Cold::new("onecall-quiet", &bytes);
    let quiet = cold.cold("decompile", &["0x140001030", "--quiet"]);
    settled(&quiet);
    let verbose = cold.cold("decompile", &["0x140001030"]);
    settled(&verbose);
    // `--verbose` is accepted and changes nothing.
    let again = cold.cold("decompile", &["0x140001030", "--verbose"]);
    assert_eq!(again["pseudocode"], verbose["pseudocode"]);
    // The view changes the text only.
    assert_eq!(quiet["decompilation"], verbose["decompilation"]);
    let quiet = quiet["pseudocode"].as_str().unwrap();
    let verbose = verbose["pseudocode"].as_str().unwrap();
    assert!(verbose.contains(" /* arguments inferred */"), "{verbose}");
    assert!(verbose.starts_with("// assumes: "), "{verbose}");
    let expected: String = verbose
        .lines()
        .filter(|line| !line.starts_with("// assumes: "))
        .map(|line| line.replace(" /* arguments inferred */", "") + "\n")
        .collect();
    assert_eq!(quiet, expected);
}

/// One row of a `sweep-export` TSV: address, status, decoded text and
/// details.
type ExportRow = (String, String, String, Value);

/// Export `cold`'s input from the store `store` to the new file `name`,
/// without the read-time layers.
fn sweep_export(cold: &Cold, store: &str, name: &str, verbose: bool) -> Vec<ExportRow> {
    let mut flags = vec!["--no-classes", "--no-annotations"];
    if !verbose {
        flags.push("--quiet");
    }
    sweep_export_with(cold, store, name, &flags)
}

/// [`sweep_export`] with the command-line flags `flags`.
fn sweep_export_with(cold: &Cold, store: &str, name: &str, flags: &[&str]) -> Vec<ExportRow> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let output = cold.store(name);
    let mut args = vec![
        "sweep-export",
        cold.path.as_str(),
        "--output",
        output.to_str().unwrap(),
        "--workers",
        "1",
    ];
    args.extend_from_slice(flags);
    let reply = ok(&cold.store(store), &args);
    assert_eq!(reply["exported"], reply["candidate_count"], "{reply}");
    fs::read_to_string(&output)
        .unwrap()
        .lines()
        .map(|row| {
            let fields: Vec<&str> = row.split('\t').collect();
            assert_eq!(fields.len(), 4, "{row}");
            let text = String::from_utf8(STANDARD.decode(fields[2]).unwrap()).unwrap();
            let details = serde_json::from_str(fields[3]).unwrap();
            (fields[0].to_owned(), fields[1].to_owned(), text, details)
        })
        .collect()
}

/// The quiet export of `bytes` holds the quiet view of the stored text,
/// whether its rows were written while sweeping or read back from the
/// store; everything else in a row is the same. Returns how many rows'
/// texts differ.
fn check_quiet_sweep_export(name: &str, bytes: &[u8]) -> usize {
    let cold = Cold::new(name, bytes);
    // A new store each: rows written as the sweep publishes them.
    let quiet = sweep_export(&cold, "store-quiet", "quiet.tsv", false);
    let verbose = sweep_export(&cold, "store-verbose", "verbose.tsv", true);
    // The same stores again: rows read back from the store.
    assert_eq!(
        sweep_export(&cold, "store-verbose", "reread.tsv", false),
        quiet
    );
    assert_eq!(
        sweep_export(&cold, "store-quiet", "stored.tsv", true),
        verbose
    );
    assert_eq!(quiet.len(), verbose.len());
    let mut differ = 0;
    for (quiet, verbose) in quiet.iter().zip(&verbose) {
        assert_eq!(
            (&quiet.0, &quiet.1, &quiet.3),
            (&verbose.0, &verbose.1, &verbose.3)
        );
        let (shown, stored) = (&quiet.2, &verbose.2);
        assert!(!shown.contains(" /* arguments inferred */"), "{shown}");
        if shown.starts_with("// partial: ") {
            assert_eq!(verbose.3["status"], "partial", "{shown}");
        }
        // Without the header and the partial line, the quiet text is the
        // stored text less the comment after each inferred argument list
        // and the address after each string literal.
        let body = |text: &str, cut: bool| -> Vec<String> {
            text.lines()
                .filter(|line| {
                    !line.starts_with("// assumes: ") && !line.starts_with("// partial: ")
                })
                .map(|line| {
                    if cut {
                        without_string_addresses(&line.replace(" /* arguments inferred */", ""))
                    } else {
                        line.to_owned()
                    }
                })
                .collect()
        };
        assert_eq!(body(shown, false), body(stored, true), "{stored}");
        differ += usize::from(shown != stored);
    }
    differ
}

/// `line` without the ` /* 0x<hex> */` after each closing quote.
fn without_string_addresses(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(at) = rest.find("\" /* 0x") {
        out.push_str(&rest[..=at]);
        rest = &rest[at + 1..];
        let digits = &rest[" /* 0x".len()..];
        let hex = digits.find(|c: char| !c.is_ascii_hexdigit()).unwrap_or(0);
        if hex > 0 && digits[hex..].starts_with(" */") {
            rest = &digits[hex + " */".len()..];
        }
    }
    out.push_str(rest);
    out
}

#[test]
fn sweep_export_rows_hold_the_quiet_view_unless_asked_for_the_stored_text() {
    let fixture = |path: &str| fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap();
    let pe = check_quiet_sweep_export(
        "sweep-export-quiet-pe",
        &fixture("tests/fixtures/pe_chained/split.exe"),
    );
    assert!(pe > 0);
    // A small arm64 Mach-O: a new store takes the compact bootstrap route.
    check_quiet_sweep_export(
        "sweep-export-quiet-macho",
        &fixture("tests/fixtures/macho_catch/lld-arm64-catch"),
    );
}

/// A sweep row and a one-call `decompile --text` of the same function in
/// the store the sweep filled print the same text: the PE i386 row is
/// selected as the one-call answer is, and a sweep's call arguments print
/// as the strings they point at (the recording of its callee answers
/// hands those questions on). A cold one-call answer, in a store of its
/// own, prints the PE i386 rows the same too, and names a slot function
/// from the class model as the sweep does (the class layer of a cold
/// answer lacks only what the sweep learns from the callers: the classes
/// they pass).
#[test]
fn sweep_rows_and_one_call_texts_agree() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    for (file, expect) in [
        (
            "route_i386/strings.dll",
            Some((
                "0x10001060",
                "sub_10001000(\"hello %d\\012\" /* 0x10002012 */, ",
            )),
        ),
        (
            "this_classes/shapes.dll",
            Some(("0x1800011e0", "Dog::slot_")),
        ),
        ("this_classes/shapes.so", Some(("0x1c80", "Dog::slot_"))),
    ] {
        let cold = Cold::new(
            &format!("sweep-one-call-{}", file.replace('/', "-")),
            &fs::read(root.join(file)).unwrap(),
        );
        let rows = sweep_export_with(&cold, "store", "rows.tsv", &[]);
        assert!(!rows.is_empty(), "{file}");
        for (address, _, text, _) in &rows {
            let output = Command::new(env!("CARGO_BIN_EXE_zword"))
                .args(["decompile", "--text", "--store"])
                .arg(cold.store("store"))
                .args([cold.path.as_str(), address.as_str()])
                .output()
                .unwrap();
            assert!(output.status.success(), "{file} {address}");
            let one_call = String::from_utf8(output.stdout).unwrap();
            assert_eq!(
                one_call.trim_end(),
                text.trim_end(),
                "{file} {address}: one-call text, then the sweep row"
            );
        }
        // A cold one-call answer, in a store of its own.
        let cold_text = |address: &str| {
            let output = Command::new(env!("CARGO_BIN_EXE_zword"))
                .args(["decompile", "--text", "--store"])
                .arg(cold.store(&format!("cold-{address}")))
                .args([cold.path.as_str(), address])
                .output()
                .unwrap();
            assert!(output.status.success(), "{file} {address}");
            String::from_utf8(output.stdout).unwrap()
        };
        if file.starts_with("route_i386/") {
            for (address, _, text, _) in &rows {
                assert_eq!(
                    cold_text(address).trim_end(),
                    text.trim_end(),
                    "{file} {address}: cold one-call text, then the sweep row"
                );
            }
        }
        if let Some((address, shown)) = expect {
            let (_, _, text, _) = rows.iter().find(|row| row.0 == address).unwrap();
            assert!(text.contains(shown), "{file} {address}: {text}");
            let text = cold_text(address);
            assert!(text.contains(shown), "{file} {address} cold: {text}");
        }
    }
}

/// The class layer lays out a class from the methods of a finished sweep.
/// Without one it reads the function shown alone, so that a text does not
/// depend on which methods were decompiled before it; and an export is the
/// same from a store that holds none of the functions and one that holds
/// them all.
#[test]
fn class_texts_do_not_depend_on_what_was_decompiled_before() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    for file in ["classes/hier-msvc-O0.exe", "this_classes/shapes.so"] {
        let cold = Cold::new(
            &format!("class-order-{}", file.replace('/', "-")),
            &fs::read(root.join(file)).unwrap(),
        );
        let exported = sweep_export_with(&cold, "swept", "swept.tsv", &[]);
        let text = |store: &str, address: &str, flags: &[&str]| {
            let output = Command::new(env!("CARGO_BIN_EXE_zword"))
                .args(["decompile", "--text", "--store"])
                .arg(cold.store(store))
                .args([cold.path.as_str(), address])
                .args(flags)
                .output()
                .unwrap();
            assert!(output.status.success(), "{file} {address}");
            String::from_utf8(output.stdout).unwrap()
        };
        // Which stored graph and text a row was made from: a sweep reuses
        // the ones a decompile of the function left, under their own ids.
        let but_ids = |mut rows: Vec<ExportRow>| {
            for row in &mut rows {
                let about = row.3.as_object_mut().unwrap();
                assert!(about.remove("graph_artifact_id").is_some());
                assert!(about.remove("decompilation_artifact_id").is_some());
            }
            rows
        };
        // The functions whose text names a class.
        let methods: Vec<&str> = exported
            .iter()
            .filter(|row| row.2.contains("Class_") || row.2.contains("// this: "))
            .map(|row| row.0.as_str())
            .take(8)
            .collect();
        assert!(methods.len() >= 2, "{file}: {}", methods.len());
        for flags in [&[][..], &["--readable"][..]] {
            let kind = if flags.is_empty() {
                "plain"
            } else {
                "readable"
            };
            let alone: Vec<String> = methods
                .iter()
                .map(|address| text(&format!("{kind}-{address}"), address, flags))
                .collect();
            let filled = format!("{kind}-filled");
            for row in &exported {
                text(&filled, &row.0, flags);
            }
            for (address, alone) in methods.iter().zip(&alone) {
                assert_eq!(&text(&filled, address, flags), alone, "{file} {address}");
            }
            if flags.is_empty() {
                let refilled = sweep_export_with(&cold, &filled, "filled.tsv", &[]);
                assert_eq!(but_ids(refilled), but_ids(exported.clone()), "{file}");
            }
        }
    }
}

#[test]
fn sweep_export_rows_show_what_decompile_shows() {
    let bytes =
        fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/classes/hier-gcc-O2"))
            .unwrap();
    let cold = Cold::new("sweep-export-classes", &bytes);
    // The sweep's rows hold no call-site evidence: the class layer finds
    // the virtual calls from the function's own resolution.
    let shown = sweep_export_with(&cold, "store", "shown.tsv", &[]);
    let verbose = sweep_export_with(&cold, "store", "verbose.tsv", &["--verbose"]);
    let shown_quiet = sweep_export_with(&cold, "store", "shown-quiet.tsv", &["--quiet"]);
    let stored = sweep_export(&cold, "store", "stored.tsv", true);
    let quiet = sweep_export(&cold, "store", "quiet.tsv", false);
    let text = |rows: &[ExportRow], address: &str| -> String {
        let row = rows.iter().find(|row| row.0 == address).unwrap();
        row.2.clone()
    };
    // `--verbose` is the default text.
    assert_eq!(shown, verbose);
    let use_shape = text(&shown_quiet, "0x31c0");
    assert!(
        use_shape.contains("uint32_t use_shape(Shape const* rdi) {\n")
            && use_shape.contains(
                "uint32_t v1 = (**(uint64_t*)(*(uint64_t*)rdi + 0x10))(?);  // virtual: \
                 Shape::slot_2, overridden in"
            ),
        "{use_shape}"
    );
    let raw = text(&stored, "0x31c0");
    assert!(
        raw.contains("uint32_t v1 = (**(uint64_t*)(*rdi + 0x10))(?);"),
        "{raw}"
    );
    // Display only: every row pins the same stored artifact and counts its
    // stored lines.
    // The shown row of a partial function starts with its `// partial:`
    // line, which the stored text and the quiet views already have or the
    // status gives.
    let mut changed = 0;
    for (((shown, shown_quiet), stored), quiet) in
        shown.iter().zip(&shown_quiet).zip(&stored).zip(&quiet)
    {
        assert_eq!(
            (&shown.0, &shown.1, &shown.3),
            (&stored.0, &stored.1, &stored.3)
        );
        assert_eq!((&shown_quiet.0, &shown_quiet.3), (&quiet.0, &quiet.3));
        let text = match shown.2.split_once('\n') {
            Some((line, text)) if line.starts_with("// partial: ") => {
                assert_eq!(shown.1, "partial", "{}", shown.0);
                assert!(quiet.2.starts_with(&format!("{line}\n")), "{}", shown.0);
                text
            }
            _ => shown.2.as_str(),
        };
        changed += usize::from(text != stored.2);
        assert_eq!(text != stored.2, shown_quiet.2 != quiet.2, "{}", shown.0);
    }
    assert!(changed > 10, "{changed}");
    // A row is the text `decompile` prints for the function in that store,
    // with every comment or quiet.
    let store = cold.store("store");
    for address in ["0x31c0", "0x31f0", "0x3210", "0x3640", "0x36f0"] {
        for (rows, flags) in [
            (&shown, &[][..]),
            (&verbose, &["--verbose"][..]),
            (&shown_quiet, &["--quiet"][..]),
        ] {
            let mut args = vec!["decompile", cold.binary_id.as_str(), address];
            args.extend_from_slice(flags);
            let answer = ok(&store, &args);
            assert_eq!(
                answer["pseudocode"]
                    .as_str()
                    .unwrap()
                    .trim_end_matches('\n'),
                text(rows, address),
                "{address} {flags:?}"
            );
        }
    }
}

#[test]
fn win64_stack_arguments_the_callee_loads_are_not_marked() {
    let bytes =
        fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/win64_args/args.exe"))
            .unwrap();
    let cold = Cold::new("onecall-win64-args", &bytes);
    let text = |address: &str| {
        let answer = cold.cold("decompile", &[address]);
        settled(&answer);
        answer["pseudocode"].as_str().unwrap().to_owned()
    };
    // call6: add6 loads both of its stack parameters, each an `int` it
    // reads the low 32 bits of, which is all call6 writes.
    let call6 = text("0x140001040");
    assert!(
        call6.contains("sub_140001000(rcx, 1, 2, 3, /*low 32*/ 4, /*low 32*/ 5)"),
        "{call6}"
    );
    // wrap6 hands on its own fifth and sixth parameters, the sixth plus 1.
    let wrap6 = text("0x140001080");
    assert!(!wrap6.contains("/*?*/"), "{wrap6}");
    // keep_d sets only RCX: pick5 loads its fifth parameter, so it takes
    // all four register positions; those it does not read are marked.
    let keep_d = text("0x1400010b0");
    assert!(
        keep_d.contains("sub_140001030(rcx + 1, /*?*/ rdx, /*?*/ r8, /*?*/ r9, /*low 32*/ 9)"),
        "{keep_d}"
    );
    // A call through a pointer has no callee to ask: by the convention it
    // reads no more of a 32-bit stack argument than the 32 bits written.
    // RCX still holds what the function received and XMM0 is untouched:
    // the callee may take either first.
    let through = text("0x1400010e0");
    assert!(
        !through.contains("stack argument of a call is not rendered"),
        "{through}"
    );
    assert!(
        through.contains("(?, 1, 2, 3, /*?*/ /*low 32*/ 4)"),
        "{through}"
    );
}

#[test]
fn six_tasks_answer_in_one_call_from_a_cold_store_on_macho() {
    let cold = Cold::new(
        "onecall-macho",
        &onecall_fixtures::macho(fixtures::macho64()),
    );

    let found = cold.cold("find-function", &["_local_helper"]);
    settled(&found);
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(found["matches"][0]["address"], "0x100000308");
    assert_eq!(
        cold.cold("find-function", &["_main"])["matches"][0]["address"],
        "0x100000300"
    );
    // Mach-O import slots are not read, and the result says so.
    assert!(
        found["index"]["not_read"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| note.as_str().unwrap().contains("Mach-O import slots"))
    );

    // `__text` ends at 0x100000310, which bounds the last function.
    let inside = cold.cold("function-at", &["0x10000030a"]);
    assert_eq!(inside["match"], "body");
    assert_eq!(inside["function"]["name"], "_local_helper");
    assert_eq!(inside["function"]["end"], "0x100000310");
    assert_eq!(inside["function"]["extent"], "next_start");
    let main = cold.cold("function-at", &["0x100000305"]);
    assert_eq!(main["function"]["name"], "_main");
    assert_eq!(main["function"]["end"], "0x100000308");

    let decompiled = cold.cold("decompile", &["_main"]);
    assert_eq!(decompiled["address"], "0x100000300");
    // call, ret.
    assert_eq!(decompiled["graph"]["instruction_count"], 2);
    assert!(!decompiled["pseudocode"].as_str().unwrap().is_empty());

    let xrefs = cold.cold("xrefs", &["_local_helper"]);
    settled(&xrefs);
    assert_eq!(xrefs["by_kind"], json!({"call": 1}), "{xrefs}");
    assert_eq!(xrefs["references"][0]["source"], "0x100000300");

    let callers = cold.cold("callers", &["_local_helper"]);
    assert_eq!(callers["total"], 1);
    assert_eq!(callers["callers"][0]["name"], "_main");
    assert_eq!(callers["callers"][0]["call_sites"], json!(["0x100000300"]));
    let callees = cold.cold("callees", &["_main"]);
    assert_eq!(callees["total"], 1);
    assert_eq!(callees["callees"][0]["name"], "_local_helper");

    let string = cold.cold("find-string", &["Hello Mach-O"]);
    settled(&string);
    assert_eq!(string["total"], 1);
    assert_eq!(string["strings"][0]["address"], "0x100000320");
    assert_eq!(
        string["strings"][0]["functions"],
        json!([{
            "address": "0x100000308", "name": "_local_helper", "end": "0x100000310",
            "extent": "next_start", "confidence": "inferred",
            "evidence": ["symbol", "direct_call"], "sites": ["0x100000308"],
        }])
    );

    // A universal file needs a slice first, and every task says so.
    let fat = Cold::new("onecall-fat", &fixtures::fat_macho());
    let store = fat.store("store");
    for args in [
        vec!["find-function", fat.path.as_str(), "_main"],
        vec!["xrefs", fat.path.as_str(), "0x100000300"],
        vec!["find-string", fat.path.as_str(), "Hello"],
        vec!["decompile", fat.path.as_str(), "0x100000300"],
    ] {
        let result = ok(&store, &args);
        assert_eq!(result["status"], "unsupported", "{result}");
        assert!(
            result["message"]
                .as_str()
                .unwrap()
                .contains("select_macho_slice")
        );
    }
}

#[test]
fn a_later_call_reuses_the_import_and_accepts_the_binary_id() {
    let cold = Cold::new("onecall-reuse", &onecall_fixtures::elf(fixtures::elf64()));
    let store = cold.store("store");
    let first = ok(&store, &["find-function", &cold.path, "main"]);
    assert_eq!(first["input"]["imported"], true);
    let second = ok(&store, &["xrefs", &cold.path, "helper"]);
    assert_eq!(second["input"]["imported"], false);
    #[cfg(not(windows))]
    assert_eq!(second["input"]["path_check"], "sampled");
    #[cfg(windows)]
    assert_eq!(second["input"]["path_check"], "full_digest");
    assert_eq!(second["binary_id"], cold.binary_id.as_str());
    assert_eq!(second["total"], 1);
    // The ID alone answers too, and carries no input record.
    let by_id = ok(&store, &["callers", &cold.binary_id, "helper"]);
    assert_eq!(by_id["total"], 1);
    assert!(by_id.get("input").is_none());
    // The older navigation commands accept the path as well.
    let listed = ok(&store, &["strings", &cold.path, "--query", "Hello, zword!"]);
    assert_eq!(listed["strings"][0]["address"], 0x600200);
    let symbols = ok(&store, &["symbols", &cold.path, "--query", "main"]);
    assert_eq!(symbols["symbols"][0]["name"], "main");

    // Rewriting the file with other bytes of the same size is a new binary.
    let mut changed = onecall_fixtures::elf(fixtures::elf64());
    changed[0x200] = b'J';
    std::fs::write(&cold.path, &changed).unwrap();
    let third = ok(&store, &["find-string", &cold.path, "Jello, zword!"]);
    assert_eq!(
        third["binary_id"],
        format!("{:x}", Sha256::digest(&changed))
    );
    assert_eq!(third["total"], 1);
    assert_eq!(third["strings"][0]["functions"][0]["name"], "main");
}

/// `--budget-ms` bounds the class layer of `decompile` too: the reference
/// index it needs is built within the call's budget, and while it is not
/// finished the layer is left out and the answer says so.
#[test]
fn the_class_layer_builds_its_reference_index_within_the_budget() {
    // `mov rbx, rdi`, 600 calls to one-byte functions, `mov rax, rbx; ret`:
    // a function with a parameter (which the class layer looks up) in an
    // image whose reference scan takes three batches of 256 functions.
    let count = 600usize;
    let first_target = 3 + 5 * count + 4;
    let mut code = vec![0x48, 0x89, 0xfb];
    for index in 0..count {
        let next = 3 + 5 * (index + 1);
        code.push(0xe8);
        code.extend_from_slice(&((first_target + index - next) as u32).to_le_bytes());
    }
    code.extend_from_slice(&[0x48, 0x89, 0xd8, 0xc3]);
    code.extend(std::iter::repeat_n(0xc3, count));
    let cold = Cold::new("onecall-class-budget", &fixtures::elf64_code(&code));
    let unbounded = cold.cold("decompile", &["0x1000"]);
    settled(&unbounded);
    assert!(unbounded.get("classes").is_none(), "{unbounded}");

    let store = cold.store("store");
    let args = [
        "decompile",
        cold.path.as_str(),
        "0x1000",
        "--budget-ms",
        "0",
    ];
    let mut rounds = 0;
    let mut left_out = 0;
    let finished = loop {
        rounds += 1;
        assert!(rounds < 12, "preparation must finish");
        let result = ok(&store, &args);
        if result["status"] == "preparing" {
            continue;
        }
        if result["classes"]["status"] == "preparing" {
            left_out += 1;
            assert!(
                result["classes"]["note"]
                    .as_str()
                    .unwrap()
                    .contains("not built within the time budget"),
                "{result}"
            );
            assert_eq!(result["pseudocode"], unbounded["pseudocode"]);
            continue;
        }
        break result;
    };
    // The first call builds the function index; the next two each scan
    // one batch, and the third finishes the scan.
    assert_eq!(left_out, 2, "{finished}");
    assert!(finished.get("classes").is_none(), "{finished}");
    assert_eq!(finished["pseudocode"], unbounded["pseudocode"]);
}

/// `--text` prints the pseudocode alone: while the class layer is left out
/// for the budget, the text says so on its own line, so a text without the
/// layer is not mistaken for one the layer has nothing to add to.
#[test]
fn the_text_says_when_the_class_layer_is_left_out_for_the_budget() {
    let count = 600usize;
    let first_target = 3 + 5 * count + 4;
    let mut code = vec![0x48, 0x89, 0xfb];
    for index in 0..count {
        let next = 3 + 5 * (index + 1);
        code.push(0xe8);
        code.extend_from_slice(&((first_target + index - next) as u32).to_le_bytes());
    }
    code.extend_from_slice(&[0x48, 0x89, 0xd8, 0xc3]);
    code.extend(std::iter::repeat_n(0xc3, count));
    let cold = Cold::new("onecall-class-budget-text", &fixtures::elf64_code(&code));
    let store = cold.store("store");
    let notice = "// classes: left out (the reference index was not built within the time budget";
    let mut rounds = 0;
    let mut texts = Vec::new();
    let finished = loop {
        rounds += 1;
        assert!(rounds < 12, "preparation must finish");
        let output = Command::new(env!("CARGO_BIN_EXE_zword"))
            .args([
                "decompile",
                cold.path.as_str(),
                "0x1000",
                "--budget-ms",
                "0",
                "--text",
                "--store",
            ])
            .arg(&store)
            .output()
            .unwrap();
        assert!(output.status.success());
        let text = String::from_utf8(output.stdout).unwrap();
        if text.trim_start().starts_with('{') {
            continue;
        }
        if !text.contains(notice) {
            break text;
        }
        texts.push(text);
    };
    assert_eq!(texts.len(), 2, "{texts:?}");
    for text in &texts {
        assert!(text.starts_with(notice), "{text}");
        // Tables are read with the same index.
        let (text, tables) = text.split_once("\n// static tables not read: ").unwrap();
        assert_eq!(tables.lines().count(), 1, "{tables}");
        assert_eq!(text.split_once('\n').unwrap().1, finished, "{text}");
    }
}

#[test]
fn a_spent_budget_returns_preparing_and_repeating_the_call_completes() {
    // 600 calls to 600 one-byte functions. The reference scan decodes 256
    // functions per batch and a call with no budget stops after one batch.
    let count = 600;
    let cold = Cold::new(
        "onecall-budget",
        &fixtures::elf64_code(&onecall_fixtures::many_calls(count)),
    );
    let store = cold.store("store");
    // Call `i` targets 0x1000 + 5 * count + 1 + i. Take the last one.
    let target = format!("0x{:x}", 0x1000 + 5 * count + 1 + (count - 1));
    let args = [
        "callers",
        cold.path.as_str(),
        target.as_str(),
        "--budget-ms",
        "0",
    ];
    let mut stages = Vec::new();
    let mut progress = Vec::new();
    let finished = loop {
        let result = ok(&store, &args);
        if result["status"] != "preparing" {
            break result;
        }
        assert!(stages.len() < 12, "preparation must finish: {stages:?}");
        assert_eq!(result["retryable"], true);
        assert_eq!(result["binary_id"], cold.binary_id.as_str());
        // The call to repeat is this command line.
        let command = result["retry"]["command"].as_array().unwrap();
        assert!(command.iter().any(|argument| argument == "callers"));
        assert!(command.iter().any(|argument| argument == target.as_str()));
        assert!(
            result["message"]
                .as_str()
                .unwrap()
                .contains("not an empty result")
        );
        assert_eq!(result["preparing"]["budget_ms"], 0);
        // What is known so far is returned, not an empty list.
        assert_eq!(
            result["known"]["subject"]["function"]["address"],
            target.as_str()
        );
        assert!(result.get("callers").is_none());
        stages.push(result["preparing"]["stage"].as_str().unwrap().to_owned());
        progress.push(result["preparing"]["progress"].as_f64().unwrap());
    };
    // One call builds the function index, then 601 functions take three
    // batches, of which the last finishes the scan.
    assert_eq!(
        stages,
        ["reference_scan", "reference_scan", "reference_scan"],
        "{progress:?}"
    );
    assert!(
        progress.windows(2).all(|pair| pair[0] < pair[1]),
        "{progress:?}"
    );
    assert!(
        progress
            .iter()
            .all(|fraction| (0.0..1.0).contains(fraction))
    );
    settled(&finished);
    assert_eq!(finished["total"], 1, "{finished}");
    // The caller is the entry function. Its last call is at 0x1000 + 5 * 599.
    assert_eq!(finished["callers"][0]["address"], "0x1000");
    assert_eq!(
        finished["callers"][0]["call_sites"],
        json!([format!("0x{:x}", 0x1000 + 5 * (count - 1))])
    );
    // The entry calls all 600 functions.
    let callees = ok(&store, &["callees", &cold.path, "0x1000", "--limit", "1"]);
    assert_eq!(callees["total"], count);
    assert_eq!(callees["next_offset"], 1);

    // `prepare --wait` ignores the budget and reports the same indexes.
    let other = cold.store("store-prepare");
    let ready = ok(
        &other,
        &["prepare", &cold.path, "--budget-ms", "0", "--wait"],
    );
    assert_eq!(ready["status"], "ready");
    assert_eq!(
        ready["reference_index"]["index_id"],
        finished["reference_index"]["index_id"]
    );
    assert_eq!(ready["function_index"]["functions"], count + 1);
}

#[test]
fn sweep_run_all_stops_at_a_time_budget_and_resumes_to_completion() {
    let count = 200;
    let cold = Cold::new(
        "onecall-sweep",
        &fixtures::elf64_code(&onecall_fixtures::many_calls(count)),
    );
    let store = cold.store("store");
    let id = ok(&store, &["import", &cold.path])["binary_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let prepared = ok(&store, &["sweep-prepare", &id, "--max-scan-bytes", "0"]);
    let sweep_id = prepared["sweep_id"].as_str().unwrap().to_owned();
    // The entry and its 200 call targets.
    assert_eq!(prepared["candidate_count"], count + 1);

    // A zero budget claims nothing more once it has passed.
    let stopped = ok(
        &store,
        &[
            "sweep-run",
            &id,
            &sweep_id,
            "--all",
            "--workers",
            "1",
            "--time-budget",
            "0",
        ],
    );
    assert_eq!(stopped["stop_reason"], "time_budget", "{stopped}");
    assert_eq!(stopped["workers"], 1);
    let pending = stopped["progress"]["pending"].as_u64().unwrap();
    assert!(pending > 0, "{stopped}");
    assert_eq!(
        stopped["published"].as_u64().unwrap() + pending,
        (count + 1) as u64
    );

    // Running again resumes and finishes every candidate.
    let finished = ok(
        &store,
        &["sweep-run", &id, &sweep_id, "--all", "--workers", "2"],
    );
    assert_eq!(finished["stop_reason"], "finished", "{finished}");
    assert_eq!(finished["workers"], 2);
    assert_eq!(finished["published"], pending);
    let progress = &finished["progress"];
    assert_eq!(progress["pending"], 0);
    let done: u64 = ["complete", "partial", "unsupported", "failed"]
        .iter()
        .map(|key| progress[key].as_u64().unwrap())
        .sum();
    assert_eq!(done, (count + 1) as u64);
    // A third run has nothing left to do.
    let again = ok(&store, &["sweep-run", &id, &sweep_id, "--all"]);
    assert_eq!(again["stop_reason"], "finished");
    assert_eq!(again["published"], 0);
    // The slice form still works on the same sweep.
    let slice = ok(&store, &["sweep-run", &id, &sweep_id]);
    assert_eq!(slice["pending"], 0);

    // Bounds and flag combinations are rejected before any work.
    let (success, value) = zword(
        &store,
        &["sweep-run", &id, &sweep_id, "--all", "--workers", "0"],
    );
    assert!(!success, "{value}");
    assert!(value["message"].as_str().unwrap().contains("workers"));
    let (success, _) = zword(
        &store,
        &["sweep-run", &id, &sweep_id, "--all", "--workers", "65"],
    );
    assert!(!success);
    let (success, _) = zword(
        &store,
        &[
            "sweep-run",
            &id,
            &sweep_id,
            "--all",
            "--candidate-deadline-ms",
            "0",
        ],
    );
    assert!(!success);
    let (success, _) = zword(
        &store,
        &["sweep-run", &id, &sweep_id, "--all", "--time-budget", "-1"],
    );
    assert!(!success);
    // The run options need --all.
    let (success, _) = zword(&store, &["sweep-run", &id, &sweep_id, "--workers", "2"]);
    assert!(!success);
}

#[test]
fn hostile_paths_queries_and_inputs_fail_explicitly_and_stay_bounded() {
    let cold = Cold::new("onecall-hostile", &onecall_fixtures::elf(fixtures::elf64()));
    let store = cold.store("store");
    let failed = |args: &[&str]| {
        let (success, value) = zword(&store, args);
        assert!(!success, "{args:?} must fail: {value}");
        assert_eq!(value["status"], "error", "{value}");
        value["message"].as_str().unwrap().to_owned()
    };

    // Paths: missing, a directory, far too long, and an ID-like miss.
    let missing = failed(&["find-function", "no-such-file.bin", "main"]);
    assert!(
        missing.contains("neither a 64-digit binary ID nor a readable file"),
        "{missing}"
    );
    let directory = cold.scratch.0.to_str().unwrap().to_owned();
    assert!(failed(&["find-function", &directory, "main"]).contains("regular file"));
    let long = "a".repeat(5000);
    assert!(failed(&["find-function", &long, "main"]).contains("4096"));
    let unknown_id = "0".repeat(64);
    failed(&["find-function", &unknown_id, "main"]);
    // Nothing was created for inputs that were refused.
    assert!(!store.join("objects").exists());

    // An input above the configured bound is refused before it is copied.
    let oversize = failed(&[
        "find-function",
        &cold.path,
        "main",
        "--max-input-bytes",
        "64",
    ]);
    assert!(oversize.contains("above configured limit"), "{oversize}");
    assert!(!store.join("objects").exists());

    // Queries and page bounds.
    let long_name = "n".repeat(513);
    assert!(failed(&["find-function", &cold.path, &long_name]).contains("512"));
    assert!(failed(&["find-string", &cold.path, &long_name]).contains("512"));
    assert!(failed(&["xrefs", &cold.path, &long_name]).contains("512"));
    assert!(failed(&["find-function", &cold.path, "main", "--limit", "0"]).contains("limit"));
    assert!(failed(&["find-function", &cold.path, "main", "--limit", "257"]).contains("limit"));
    assert!(failed(&["xrefs", &cold.path, "helper", "--offset", "9"]).contains("offset"));
    assert!(failed(&["find-string", &cold.path, "Hello", "--limit", "33"]).contains("limit"));
    assert!(
        failed(&[
            "find-string",
            &cold.path,
            "Hello",
            "--max-references",
            "129"
        ])
        .contains("max_references")
    );
    assert!(failed(&["decompile", &cold.path, "main", "--max-bytes", "0"]).contains("max_bytes"));
    assert!(
        failed(&["decompile", &cold.path, "main", "--max-bytes", "1048577"]).contains("max_bytes")
    );
    assert!(failed(&["decompile", &cold.path, "main", "--offset", "100000"]).contains("offset"));
    assert!(failed(&["decompile", &cold.path, "0x"]).contains("hexadecimal"));
    assert!(
        failed(&["decompile", &cold.path, "main", "--text", "--evidence"])
            .contains("cannot be combined")
    );

    // Names that do not resolve are explicit states, not errors or empty lists.
    let unknown = ok(&store, &["decompile", &cold.path, "no_such_function"]);
    assert_eq!(unknown["status"], "not_found");
    assert!(unknown["message"].is_string());
    // `_ZN3foo3barE` is a weak data object at 0x600200, not code.
    let data = ok(&store, &["decompile", &cold.path, "_ZN3foo3barE"]);
    assert_eq!(data["status"], "not_found", "{data}");
    assert_eq!(
        data["target"],
        json!({"address": "0x600200", "kind": "data"})
    );
    assert!(data["message"].as_str().unwrap().contains("xrefs"));
    // An address outside every executable mapping cannot be decompiled.
    assert!(failed(&["decompile", &cold.path, "0x10"]).contains("0x10"));

    // Bytes that are not a native image: an explicit unsupported state.
    let junk = fixtures::write(&cold.scratch.0, &[0x5a; 4096]);
    for command in [
        "find-function",
        "xrefs",
        "callers",
        "find-string",
        "decompile",
    ] {
        let result = ok(&store, &[command, junk.to_str().unwrap(), "0x1000"]);
        assert_eq!(result["status"], "unsupported", "{command}: {result}");
    }

    // Damaged images: every outcome is one JSON document with a status, and
    // no call hangs or crashes.
    let base = onecall_fixtures::elf(fixtures::elf64());
    let mutations = fixtures::mutations(&base, 64);
    for (index, bytes) in mutations
        .iter()
        .enumerate()
        .step_by(mutations.len() / 24 + 1)
    {
        let path = fixtures::write(&cold.scratch.0, bytes);
        let path = path.to_str().unwrap();
        for args in [
            vec!["find-function", path, "main"],
            vec!["callers", path, "0x400110"],
            vec!["find-string", path, "Hello"],
            vec!["decompile", path, "0x400100"],
        ] {
            let (_, value) = zword(&store, &args);
            assert!(
                value["status"].is_string(),
                "mutation {index} {args:?} printed no status: {value}"
            );
        }
    }
}

/// SHA-256 of every file under `root`, keyed by its path relative to `root`.
fn tree_digests(root: &Path) -> std::collections::BTreeMap<String, String> {
    fn walk(root: &Path, directory: &Path, out: &mut std::collections::BTreeMap<String, String>) {
        for entry in std::fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let relative = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(
                    relative,
                    format!("{:x}", Sha256::digest(std::fs::read(&path).unwrap())),
                );
            }
        }
    }
    let mut out = std::collections::BTreeMap::new();
    walk(root, root, &mut out);
    out
}

#[test]
fn one_call_tools_leave_saved_artifacts_and_their_ids_byte_identical() {
    let cold = Cold::new("onecall-compat", &onecall_fixtures::elf(fixtures::elf64()));
    let store = cold.store("store");
    let id = ok(&store, &["import", &cold.path])["binary_id"]
        .as_str()
        .unwrap()
        .to_owned();
    // A finished sweep under the build's sweep, graph, IR, and semantic
    // profiles, and one targeted decompilation, exist before any one-call
    // tool runs.
    let prepared = ok(&store, &["sweep-prepare", &id, "--max-scan-bytes", "0"]);
    let sweep_id = prepared["sweep_id"].as_str().unwrap().to_owned();
    let swept = ok(
        &store,
        &["sweep-run", &id, &sweep_id, "--all", "--workers", "1"],
    );
    assert_eq!(swept["stop_reason"], "finished");
    let rows_before = ok(&store, &["sweep-page", &id, &sweep_id, "--limit", "128"]);
    let targeted = ok(&store, &["decompile-at", &id, "0x400100"]);
    let before = tree_digests(&store);
    assert!(before.len() > 4, "the sweep saved artifacts: {before:?}");

    // Every one-call tool, by path and by ID.
    for args in [
        vec!["prepare", cold.path.as_str(), "--wait"],
        vec!["find-function", cold.path.as_str(), "main"],
        vec!["function-at", &id, "0x400109"],
        vec!["xrefs", &id, "helper"],
        vec!["callers", &id, "helper"],
        vec!["callees", &id, "main"],
        vec!["find-string", &id, "Hello, zword!"],
    ] {
        let result = ok(&store, &args);
        assert!(result["status"].is_string(), "{result}");
    }
    let whole = ok(&store, &["decompile", &id, "main"]);
    // The one-call decompilation is the artifact the older command made:
    // the same graph and decompilation IDs, reused and not rebuilt.
    assert_eq!(
        whole["decompilation"]["artifact_id"],
        targeted["decompilation"]["artifact_id"]
    );
    assert_eq!(
        whole["graph"]["artifact_id"],
        targeted["graph"]["artifact_id"]
    );
    assert_eq!(whole["decompilation"]["cached"], true);
    assert_eq!(whole["graph"]["cached"], true);

    // Nothing that existed was changed or removed.
    let after = tree_digests(&store);
    for (path, digest) in &before {
        assert_eq!(
            after.get(path),
            Some(digest),
            "{path} changed or disappeared"
        );
    }
    // What was added is only the navigation indexes, the path record and
    // the class model kept with them (`classes/v1/`, a cache of the image
    // and these indexes).
    let added: Vec<&String> = after
        .keys()
        .filter(|path| !before.contains_key(*path))
        .collect();
    assert!(!added.is_empty());
    for path in &added {
        let name = path.rsplit('/').next().unwrap();
        assert!(
            name == "function-index-v6.zwi"
                || name == "quick-references-v4.zwi"
                || (name.starts_with("strings-") && name.ends_with(".bin"))
                || path.starts_with("path-cache/")
                || (path.contains("/classes/v1/") && !path.contains("/classes/v1/tmp/"))
                // Written by the first open more than two seconds after the
                // import (`snapshot_verify::RACY_WINDOW`): on a busy host.
                || name == "input.bin.verify",
            "unexpected new file {path}"
        );
    }
    // The catalog lists the new indexes under the IDs the tools reported.
    let ready = ok(&store, &["prepare", &id]);
    assert_eq!(ready["status"], "ready");
    let catalog = ok(&store, &["catalog", "--binary-id", &id]);
    let listed = catalog["binaries"][0]["indexes"].as_array().unwrap();
    let index_of = |kind: &str| {
        listed
            .iter()
            .find(|index| index["kind"] == kind)
            .unwrap_or_else(|| panic!("{kind} is not listed in {catalog}"))
    };
    assert_eq!(
        index_of("functions")["index_id"],
        ready["function_index"]["index_id"]
    );
    assert_eq!(
        index_of("quick_references")["index_id"],
        ready["reference_index"]["index_id"]
    );
    assert_eq!(index_of("strings")["index_id"], ready["string_index_id"]);
    // The sweep resumes under the same ID with the same rows and pins.
    let again = ok(&store, &["sweep-prepare", &id, "--max-scan-bytes", "0"]);
    assert_eq!(again["sweep_id"], sweep_id.as_str());
    assert_eq!(again["pending"], 0);
    assert_eq!(
        ok(&store, &["sweep-page", &id, &sweep_id, "--limit", "128"]),
        rows_before
    );
    // A second store gives the same content-addressed index files.
    let other = cold.store("store-again");
    ok(&other, &["prepare", &cold.path, "--wait"]);
    let repeated = tree_digests(&other);
    for name in ["function-index-v6.zwi", "quick-references-v4.zwi"] {
        let find = |tree: &std::collections::BTreeMap<String, String>| {
            tree.iter()
                .find(|(path, _)| path.ends_with(name))
                .map(|(_, digest)| digest.clone())
                .unwrap_or_else(|| panic!("{name} is missing"))
        };
        assert_eq!(find(&after), find(&repeated), "{name} is not deterministic");
    }
}

/// A newline-delimited JSON-RPC session with a `zword-mcp` child over stdio.
struct Server {
    child: std::process::Child,
    reader: BufReader<std::process::ChildStdout>,
    next: u64,
}

impl Server {
    fn start(store: &Path, import_root: &Path, extra: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_zword-mcp"))
            .args(
                std::env::var("ZWORD_TEST_MCP_ARGS")
                    .unwrap_or_default()
                    .split_whitespace(),
            )
            .arg("--store")
            .arg(store)
            .arg("--import-root")
            .arg(import_root)
            .args(extra)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("starting zword-mcp");
        let reader = BufReader::new(child.stdout.take().unwrap());
        let mut server = Self {
            child,
            reader,
            next: 0,
        };
        server.request(
            "initialize",
            json!({
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": {"name": "onecall-test", "version": "1"},
            }),
        );
        server.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        server
    }

    fn send(&mut self, message: &Value) {
        let stdin = self.child.stdin.as_mut().unwrap();
        writeln!(stdin, "{message}").unwrap();
        stdin.flush().unwrap();
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let mut line = String::new();
            assert!(
                self.reader.read_line(&mut line).unwrap() > 0,
                "server closed stdout"
            );
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if message["id"] == id {
                assert!(message.get("error").is_none(), "{message}");
                return message["result"].clone();
            }
        }
    }

    fn call(&mut self, tool: &str, arguments: Value) -> Value {
        self.request("tools/call", json!({"name": tool, "arguments": arguments}))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn the_mcp_server_sends_each_result_once_and_lists_the_one_call_tools() {
    let scratch = fixtures::Scratch::new("onecall-wire");
    let import_root = scratch.0.join("inputs");
    std::fs::create_dir_all(&import_root).unwrap();
    std::fs::write(
        import_root.join("fixture.elf"),
        onecall_fixtures::elf(fixtures::elf64()),
    )
    .unwrap();

    let mut server = Server::start(&scratch.0.join("store"), &import_root, &[]);
    let tools = server.request("tools/list", json!({}));
    let names: Vec<&str> = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    for tool in [
        "find_function",
        "function_at",
        "decompile",
        "xrefs",
        "callers",
        "callees",
        "find_string",
        "prepare_binary",
        "start_sweep",
        "sweep_job_status",
        "cancel_sweep",
    ] {
        assert!(names.contains(&tool), "{tool} is not listed in {names:?}");
    }

    let result = server.call("callers", json!({"path": "fixture.elf", "name": "helper"}));
    assert_eq!(result["isError"], false, "{result}");
    assert!(
        result.get("structuredContent").is_none(),
        "the payload must be sent once: {result}"
    );
    let content = result["content"].as_array().unwrap();
    assert_eq!(content.len(), 1);
    let payload: Value = serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(payload["total"], 1);
    assert_eq!(payload["callers"][0]["name"], "main");
    assert_eq!(payload["callers"][0]["call_sites"], json!(["0x400107"]));

    assert_eq!(payload["detail"], "brief");
    assert!(payload["binary_id"].is_string() && payload.get("input").is_none());

    // The stored text, paged by stored lines.
    let decompiled = text_payload(&server.call(
        "decompile",
        json!({"path": "fixture.elf", "name": "main", "verbose": true}),
    ));
    assert_eq!(
        decompiled["function"],
        json!({"name": "main", "named_by": ["symbol"]}),
        "{decompiled}"
    );
    assert_eq!(decompiled["complete_text"], true);
    assert!(decompiled.get("next_call").is_none(), "{decompiled}");
    let cut = text_payload(&server.call(
        "decompile",
        json!({"path": "fixture.elf", "name": "main", "max_bytes": 1, "verbose": true}),
    ));
    assert_eq!(cut["complete_text"], false, "{cut}");
    assert_eq!(
        cut["next_call"],
        json!({"tool": "decompile", "arguments": {
            "binary_id": payload["binary_id"], "address": "0x400100", "offset": 1,
            "max_reply_bytes": 16384, "max_bytes": 1, "detail": "brief",
            "with_evidence": false, "assume_entry": false, "verbose": true}}),
        "{cut}"
    );
    let mut page = cut;
    let mut continued = String::new();
    loop {
        continued.push_str(page["pseudocode"].as_str().unwrap());
        let Some(next) = page["next_offset"].as_u64() else {
            assert!(page.get("next_call").is_none(), "{page}");
            break;
        };
        let arguments = &page["next_call"]["arguments"];
        assert_eq!(arguments["offset"], next, "{page}");
        assert_eq!(arguments["max_bytes"], 1, "{page}");
        // Paging counts stored lines: the first page's `// partial:` line
        // is not one.
        let stored = continued
            .lines()
            .filter(|line| !line.starts_with("// partial:"))
            .count();
        assert_eq!(next as usize, stored, "{page}");
        page = text_payload(&server.call("decompile", arguments.clone()));
    }
    assert_eq!(continued, decompiled["pseudocode"]);
    // `verbose` is the default text.
    let plain =
        text_payload(&server.call("decompile", json!({"path": "fixture.elf", "name": "main"})));
    assert_eq!(plain["pseudocode"], decompiled["pseudocode"]);
    // The readable view, quiet, pages by the same stored lines: its pages,
    // one stored line each, make up its whole text.
    let quiet = text_payload(&server.call(
        "decompile",
        json!({"path": "fixture.elf", "name": "main", "readable": true}),
    ));
    let mut page = text_payload(&server.call(
        "decompile",
        json!({"path": "fixture.elf", "name": "main", "max_bytes": 1, "readable": true}),
    ));
    let mut continued = String::new();
    loop {
        continued.push_str(page["pseudocode"].as_str().unwrap());
        let Some(next) = page["next_offset"].as_u64() else {
            break;
        };
        let arguments = &page["next_call"]["arguments"];
        assert_eq!(arguments["offset"], next, "{page}");
        assert_eq!(arguments["readable"], true, "{page}");
        page = text_payload(&server.call("decompile", arguments.clone()));
    }
    assert_eq!(continued, quiet["pseudocode"]);
    assert_ne!(quiet["pseudocode"], decompiled["pseudocode"]);
    let found = text_payload(&server.call(
        "find_function",
        json!({"path": "fixture.elf", "name": "main"}),
    ));
    assert_eq!(
        found["matches"][0]["named_by"],
        json!(["symbol"]),
        "{found}"
    );

    let refused = server.call(
        "metadata",
        json!({"path": "fixture.elf", "kind": "classes", "detail": "full"}),
    );
    assert_eq!(refused["isError"], true, "{refused}");
    assert!(
        refused["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("does not accept the argument"),
        "{refused}"
    );
    let full = text_payload(&server.call(
        "callers",
        json!({"path": "fixture.elf", "name": "helper", "detail": "full"}),
    ));
    assert!(full["input"].is_object() && full["reference_index"].is_object());
    assert_eq!(full["callers"][0]["call_site_count"], 1);
    assert_eq!(
        full["callers"][0]["call_sites"],
        payload["callers"][0]["call_sites"]
    );
    let refused = server.call(
        "callers",
        json!({"path": "fixture.elf", "name": "helper", "detail": "verbose"}),
    );
    assert_eq!(refused["isError"], true, "{refused}");

    let again = server.call(
        "callers",
        json!({"binary_id": payload["binary_id"], "name": "helper"}),
    );
    let repeated: Value =
        serde_json::from_str(again["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(repeated["callers"], payload["callers"]);

    let bad = server.call("callers", json!({"name": "helper"}));
    assert_eq!(bad["isError"], true);
    assert!(bad.get("structuredContent").is_none());
    assert!(
        bad["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("binary_id or path")
    );
    drop(server);

    let mut both = Server::start(
        &scratch.0.join("store"),
        &import_root,
        &["--structured-content"],
    );
    let result = both.call("callers", json!({"path": "fixture.elf", "name": "helper"}));
    let text: Value = serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(result["structuredContent"], text);
    assert_eq!(text["callers"][0]["name"], "main");
}

#[test]
fn apple_firmware_accepts_a_call_that_leaves_out_every_optional_field() {
    // The optional `limit` once reached the firmware arguments as JSON
    // null, which their usize field with a default refused, so every
    // operation failed unless the client passed a limit.
    let scratch = fixtures::Scratch::new("onecall-firmware");
    let import_root = scratch.0.join("inputs");
    std::fs::create_dir_all(&import_root).unwrap();
    std::fs::write(
        import_root.join("fixture.elf"),
        onecall_fixtures::elf(fixtures::elf64()),
    )
    .unwrap();
    let mut server = Server::start(&scratch.0.join("store"), &import_root, &[]);
    let imported =
        text_payload(&server.call("callers", json!({"path": "fixture.elf", "name": "helper"})));
    let binary_id = imported["binary_id"].clone();
    for operation in ["inspect", "select"] {
        let result = server.call(
            "apple_firmware",
            json!({"operation": operation, "binary_id": binary_id}),
        );
        let text = result["content"][0]["text"].as_str().unwrap_or_default();
        assert!(
            !text.contains("invalid type: null"),
            "{operation}: the omitted limit reached the arguments as null: {result}"
        );
        let with_limit = server.call(
            "apple_firmware",
            json!({"operation": operation, "binary_id": binary_id, "limit": 50}),
        );
        assert_eq!(
            result["isError"], with_limit["isError"],
            "{operation}: leaving out the limit changes the outcome: {result} / {with_limit}"
        );
        assert_eq!(
            result["content"], with_limit["content"],
            "{operation}: the default limit is 50"
        );
    }
}

/// The text of a tool result's single JSON block.
fn text_payload(result: &Value) -> Value {
    assert_eq!(result["isError"], false, "{result}");
    serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
}

#[test]
fn read_decompilation_has_bounded_default_and_wide_opt_in() {
    let scratch = fixtures::Scratch::new("onecall-long-page");
    let import_root = scratch.0.join("inputs");
    std::fs::create_dir_all(&import_root).unwrap();

    std::fs::write(
        import_root.join("calls.elf"),
        fixtures::elf64_code(&onecall_fixtures::many_calls(300)),
    )
    .unwrap();
    let mut server = Server::start(&scratch.0.join("store"), &import_root, &[]);
    let whole = text_payload(&server.call(
        "decompile",
        json!({"path": "calls.elf", "address": "0x1000", "budget_ms": 600000, "detail": "full"}),
    ));
    let binary_id = whole["binary_id"].clone();
    let pin = whole["decompilation"]["artifact_id"].clone();
    let count = whole["decompilation"]["line_count"].as_u64().unwrap() as usize;
    assert!(count > 300, "{count} lines");

    let mut paged = Vec::new();
    let mut offset = Value::from(0);
    while !offset.is_null() {
        let page = text_payload(&server.call(
            "read_decompilation",
            json!({"binary_id": binary_id, "address": "0x1000", "artifact_id": pin,
                   "offset": offset, "limit": 128, "tokens": true}),
        ));
        let lines = page["lines"].as_array().unwrap();
        assert!(!lines.is_empty() && lines.len() <= 128);
        assert!(serde_json::to_vec(&page).unwrap().len() <= 16384);
        assert_eq!(page["offset"], paged.len());
        paged.extend(page["lines"].as_array().unwrap().iter().cloned());
        offset = page["next_offset"].clone();
        assert!(offset.is_null() || offset == paged.len());
    }
    assert_eq!(paged.len(), count);

    assert!(paged.iter().any(|line| line.get("tokens").is_some()));

    let request =
        json!({"binary_id": binary_id, "address": "0x1000", "artifact_id": pin, "limit": 1024});
    let first = text_payload(&server.call("read_decompilation", request.clone()));
    let next = first["next_offset"].as_u64().unwrap() as usize;
    assert_eq!(next, first["lines"].as_array().unwrap().len());
    assert!(next > 0 && next < count);
    assert!(serde_json::to_vec(&first).unwrap().len() <= 16384);

    let wide = 524288;
    let one = text_payload(&server.call(
        "read_decompilation",
        json!({"binary_id": binary_id, "address": "0x1000", "artifact_id": pin,
               "limit": 1024, "max_reply_bytes": wide}),
    ));
    assert_eq!(one["next_offset"], Value::Null);
    let lines = one["lines"].as_array().unwrap();
    assert_eq!(lines.len(), count);
    assert_eq!(first["lines"].as_array().unwrap(), &lines[..next]);
    for (line, reference) in lines.iter().zip(&paged) {
        assert!(line.get("tokens").is_none(), "{line}");
        assert_eq!(line["text"], reference["text"]);
        assert_eq!(line["source"], reference["source"]);
    }
    let with_tokens = text_payload(&server.call(
        "read_decompilation",
        json!({"binary_id": binary_id, "address": "0x1000", "artifact_id": pin,
               "limit": 1024, "tokens": true, "max_reply_bytes": wide}),
    ));
    assert_eq!(with_tokens["lines"].as_array().unwrap(), &paged);

    let window = text_payload(&server.call(
        "read_decompilation",
        json!({"binary_id": binary_id, "address": "0x1000", "artifact_id": pin,
               "offset": 120, "limit": 150, "tokens": true, "max_reply_bytes": wide}),
    ));
    assert_eq!(window["lines"].as_array().unwrap(), &paged[120..270]);
    assert_eq!(window["next_offset"], 270);

    let refused = server.call(
        "read_decompilation",
        json!({"binary_id": binary_id, "address": "0x1000", "artifact_id": pin, "limit": 1025}),
    );
    assert_eq!(refused["isError"], true, "{refused}");

    let tools = server.request("tools/list", json!({}));
    let schema = |name: &str| {
        tools["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == name)
            .unwrap_or_else(|| panic!("{name} is listed"))["inputSchema"]["properties"]
            .clone()
    };
    let lines = schema("read_decompilation");
    assert_eq!(lines["limit"]["maximum"], 1024, "{lines}");
    assert_eq!(lines["max_reply_bytes"]["minimum"], 1024, "{lines}");
    assert_eq!(lines["max_reply_bytes"]["maximum"], 1572864, "{lines}");
    assert!(lines.get("tokens").is_some(), "{lines}");
    let diagnostics = schema("read_decompilation_diagnostics");
    assert_eq!(diagnostics["limit"]["maximum"], 128, "{diagnostics}");
    assert!(diagnostics.get("tokens").is_none(), "{diagnostics}");
    let too_many = server.call(
        "read_decompilation_diagnostics",
        json!({"binary_id": binary_id, "address": "0x1000", "artifact_id": pin, "limit": 129}),
    );
    assert_eq!(too_many["isError"], true, "{too_many}");
}

/// A streamable HTTP MCP session with a `zword-mcp --listen` child. Each
/// request is one HTTP/1.1 exchange on its own connection.
struct HttpSession {
    address: std::net::SocketAddr,
    session: Option<String>,
    next: u64,
}

/// The bearer token the HTTP test server is started with.
const HTTP_TOKEN: &str = "zword-test-token-0123456789abcdef0123456789abcdef";

/// One HTTP/1.1 response: status, lower-case headers, and the body.
fn http_post(
    address: std::net::SocketAddr,
    headers: &[(&str, &str)],
    body: &str,
) -> (u16, Vec<(String, String)>, String) {
    let authorization = format!("Bearer {HTTP_TOKEN}");
    let mut with_token = vec![("Authorization", authorization.as_str())];
    with_token.extend_from_slice(headers);
    http_post_raw(address, &with_token, body)
}

/// [`http_post`] with exactly the given headers (no token).
fn http_post_raw(
    address: std::net::SocketAddr,
    headers: &[(&str, &str)],
    body: &str,
) -> (u16, Vec<(String, String)>, String) {
    use std::io::Read;
    let mut stream = std::net::TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(120)))
        .unwrap();
    let mut request = format!(
        "POST /mcp HTTP/1.1\r\nHost: {address}\r\nContent-Type: application/json\r\n\
         Accept: application/json, text/event-stream\r\nConnection: close\r\n\
         Content-Length: {}\r\n",
        body.len()
    );
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("\r\n");
    request.push_str(body);
    stream.write_all(request.as_bytes()).unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("an HTTP response head");
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let mut lines = head.split("\r\n");
    let status: u16 = lines
        .next()
        .and_then(|line| line.split(' ').nth(1))
        .and_then(|code| code.parse().ok())
        .expect("an HTTP status line");
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
        .collect();
    let mut body = raw[split + 4..].to_vec();
    let chunked = headers
        .iter()
        .any(|(name, value)| name == "transfer-encoding" && value.contains("chunked"));
    if chunked {
        // RFC 9112, 7.1: hexadecimal size, CRLF, data, CRLF; size 0 ends.
        let mut decoded = Vec::new();
        let mut at = 0;
        loop {
            let line_end = at + body[at..].windows(2).position(|w| w == b"\r\n").unwrap();
            let size_text = String::from_utf8_lossy(&body[at..line_end]).into_owned();
            let size =
                usize::from_str_radix(size_text.split(';').next().unwrap().trim(), 16).unwrap();
            if size == 0 {
                break;
            }
            decoded.extend_from_slice(&body[line_end + 2..line_end + 2 + size]);
            at = line_end + 2 + size + 2;
        }
        body = decoded;
    }
    (status, headers, String::from_utf8(body).unwrap())
}

impl HttpSession {
    fn start(address: std::net::SocketAddr) -> Self {
        let mut session = Self {
            address,
            session: None,
            next: 0,
        };
        session.request(
            "initialize",
            json!({
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": {"name": "concurrency-test", "version": "1"},
            }),
        );
        let (status, _, _) = session.post(&json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }));
        assert!((200..300).contains(&status), "initialized: {status}");
        session
    }

    fn post(&mut self, message: &Value) -> (u16, Vec<(String, String)>, String) {
        let mut headers = vec![("MCP-Protocol-Version", "2025-03-26")];
        if let Some(session) = &self.session {
            headers.push(("Mcp-Session-Id", session.as_str()));
        }
        http_post(self.address, &headers, &message.to_string())
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        let (status, headers, body) = self.post(&json!({
            "jsonrpc": "2.0", "id": id, "method": method, "params": params,
        }));
        assert_eq!(status, 200, "{method}: {body}");
        if let Some((_, session)) = headers.iter().find(|(name, _)| name == "mcp-session-id") {
            self.session = Some(session.clone());
        }
        // A JSON response, or one server-sent event holding it.
        let json_text = body
            .lines()
            .find_map(|line| line.strip_prefix("data:"))
            .map_or(body.as_str(), str::trim);
        let message: Value = serde_json::from_str(json_text).unwrap();
        assert_eq!(message["id"], id, "{message}");
        assert!(message.get("error").is_none(), "{message}");
        message["result"].clone()
    }

    fn call(&mut self, tool: &str, arguments: Value) -> Value {
        self.request("tools/call", json!({"name": tool, "arguments": arguments}))
    }
}

/// The JSON a tool result carries, and its length in bytes.
fn payload(result: &Value) -> (Value, usize) {
    assert_eq!(result["isError"], false, "{result}");
    let text = result["content"][0]["text"].as_str().unwrap();
    (serde_json::from_str(text).unwrap(), text.len())
}

/// Several MCP clients, over stdio and over HTTP, read through the one-call
/// tools while a background sweep job of the HTTP server analyzes a large
/// image in the same store. Every answer must be the documented one and
/// bounded in size, and the sweep must still finish with every candidate.
#[test]
fn stdio_and_http_clients_read_correctly_while_a_background_sweep_runs() {
    const CALLEES: usize = 1500;
    const ROUNDS: usize = 12;
    const MAX_ANSWER_BYTES: usize = 64 * 1024;
    let scratch = fixtures::Scratch::new("onecall-concurrent");
    let import_root = scratch.0.join("inputs");
    std::fs::create_dir_all(&import_root).unwrap();
    std::fs::write(
        import_root.join("fixture.elf"),
        onecall_fixtures::elf(fixtures::elf64()),
    )
    .unwrap();
    // Call `i` is at 0x1000 + 5i and targets 0x1000 + 5n + 1 + i.
    std::fs::write(
        import_root.join("big.elf"),
        fixtures::elf64_code(&onecall_fixtures::many_calls(CALLEES)),
    )
    .unwrap();
    let store = scratch.0.join("store");

    // The HTTP server reports its port on stderr.
    let mut http = Command::new(env!("CARGO_BIN_EXE_zword-mcp"))
        .args(
            std::env::var("ZWORD_TEST_MCP_ARGS")
                .unwrap_or_default()
                .split_whitespace(),
        )
        .args(["--listen", "127.0.0.1:0", "--jobs", "4", "--store"])
        .arg(&store)
        .arg("--import-root")
        .arg(&import_root)
        .env("ZWORD_MCP_HTTP_TOKEN", HTTP_TOKEN)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("starting zword-mcp --listen");
    struct Kill(std::process::Child);
    impl Drop for Kill {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut stderr = BufReader::new(http.stderr.take().unwrap());
    let http = Kill(http);
    let address: std::net::SocketAddr = loop {
        let mut line = String::new();
        assert!(stderr.read_line(&mut line).unwrap() > 0, "no listen line");
        if let Some(rest) = line.trim().strip_prefix("Listening at http://") {
            break rest.trim_end_matches("/mcp").parse().unwrap();
        }
    };
    // Keep draining stderr so the server never blocks on a full pipe.
    std::thread::spawn(move || {
        let mut sink = String::new();
        while stderr.read_line(&mut sink).is_ok_and(|read| read > 0) {
            sink.clear();
        }
    });

    // The HTTP transport answers nothing without the bearer token, with a
    // wrong one, or to a request a web page sent.
    let initialize = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#;
    assert_eq!(http_post_raw(address, &[], initialize).0, 401);
    assert_eq!(
        http_post_raw(
            address,
            &[(
                "Authorization",
                "Bearer zword-test-token-wrong-0123456789abcdef0123"
            )],
            initialize
        )
        .0,
        401
    );
    assert_eq!(
        http_post(
            address,
            &[("Origin", "https://attacker.example")],
            initialize
        )
        .0,
        403
    );

    let mut control = HttpSession::start(address);
    let (started, _) = payload(&control.call(
        "start_sweep",
        json!({"path": "big.elf", "workers": 1, "max_scan_bytes": 0}),
    ));
    assert_eq!(started["status"], "running", "{started}");
    let (big_id, sweep_id) = (started["binary_id"].clone(), started["sweep_id"].clone());

    // Expected answers, from the bytes of the two fixtures.
    let check = |tool: &str, answer: &Value, round: usize| match tool {
        "callers" => {
            assert_eq!(answer["total"], 1, "{answer}");
            assert_eq!(answer["callers"][0]["name"], "main", "{answer}");
            assert_eq!(answer["callers"][0]["call_sites"], json!(["0x400107"]));
        }
        "big_callers" => {
            let index = (round * 97) % CALLEES;
            let site = format!("{:#x}", 0x1000 + 5 * index);
            assert_eq!(answer["total"], 1, "{answer}");
            assert_eq!(answer["callers"][0]["address"], "0x1000", "{answer}");
            assert_eq!(answer["callers"][0]["call_sites"], json!([site]));
        }
        "find_function" => {
            let found = answer["matches"].as_array().unwrap();
            assert!(found.iter().any(|f| f["address"] == "0x400100"), "{answer}");
        }
        _ => unreachable!(),
    };
    let calls = |round: usize| {
        let index = (round * 97) % CALLEES;
        let target = format!("{:#x}", 0x1000 + 5 * CALLEES + 1 + index);
        vec![
            (
                "callers",
                "callers",
                json!({"path": "fixture.elf", "name": "helper"}),
            ),
            (
                "find_function",
                "find_function",
                json!({"path": "fixture.elf", "name": "main"}),
            ),
            (
                "big_callers",
                "callers",
                json!({"path": "big.elf", "address": target, "budget_ms": 600000}),
            ),
        ]
    };

    let mut clients: Vec<std::thread::JoinHandle<usize>> = Vec::new();
    for _ in 0..2 {
        clients.push(std::thread::spawn(move || {
            let mut session = HttpSession::start(address);
            let mut largest = 0;
            for round in 0..ROUNDS {
                for (kind, tool, arguments) in calls(round) {
                    let (answer, size) = payload(&session.call(tool, arguments));
                    check(kind, &answer, round);
                    largest = largest.max(size);
                }
            }
            largest
        }));
    }
    for client in 0..2 {
        let (store, import_root) = (store.clone(), import_root.clone());
        clients.push(std::thread::spawn(move || {
            let mut server = Server::start(&store, &import_root, &[]);
            let mut largest = 0;
            for round in 0..ROUNDS {
                for (kind, tool, arguments) in calls(round + client) {
                    let result = server.call(tool, arguments);
                    let (answer, size) = payload(&result);
                    check(kind, &answer, round + client);
                    largest = largest.max(size);
                }
            }
            largest
        }));
    }
    for client in clients {
        let largest = client.join().expect("a client thread failed");
        assert!(largest <= MAX_ANSWER_BYTES, "an answer had {largest} bytes");
    }

    // The sweep finishes with a row for every candidate.
    let mut status = Value::Null;
    for _ in 0..20 {
        status = payload(&control.call(
            "sweep_job_status",
            json!({"binary_id": big_id, "sweep_id": sweep_id, "wait_ms": 30000}),
        ))
        .0;
        if status["status"] == "finished" {
            break;
        }
    }
    assert_eq!(status["status"], "finished", "{status}");
    assert_eq!(status["stop_reason"], "finished", "{status}");
    let report = &status["report"]["progress"];
    assert_eq!(report["pending"], 0, "{status}");
    assert_eq!(report["candidate_count"], CALLEES + 1, "{status}");
    drop(http);
}

/// A data symbol from the CLI: `find-function` puts it in `matches` with
/// kind data and decompilable false, its pointee read through the chained
/// rebase, and `function-at` inside it names it. `_msg` at 0x8008 is the
/// rebase to "hi" at 0x4b8 that tests/fixtures/macho_fixups/README.md lists.
#[test]
fn find_function_marks_a_data_symbol_as_not_code() {
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/macho_fixups/lld-arm64-chained.dylib"),
    )
    .unwrap();
    let cold = Cold::new("onecall-data-symbol", &bytes);
    let (_, brief) = zword_as(
        &cold.store("store-brief"),
        &["find-function", &cold.path, "_msg"],
        false,
    );
    assert!(brief.get("functions").is_none(), "{brief}");
    let row = &brief["matches"][0];
    assert_eq!(row["kind"], "data", "{brief}");
    assert_eq!(row["address"], "0x8008");
    assert_eq!(row["decompilable"], false);
    assert_eq!(row["pointee"]["to"]["text"], "hi", "{brief}");
    let next = brief["next"].as_str().unwrap();
    assert!(
        next.contains("kind data") && next.contains("not code"),
        "{next}"
    );

    // decompile refuses the address, as the row says it would.
    let (_, refused) = zword_as(
        &cold.store("store-brief"),
        &["decompile", &cold.path, "0x8008"],
        false,
    );
    assert_ne!(refused["status"], "complete", "{refused}");

    let inside = cold.cold("function-at", &["0x800c"]);
    assert_eq!(inside["data_symbol"]["name"], "_msg", "{inside}");
    assert_eq!(inside["data_symbol"]["kind"], "data");
}

/// `tests/fixtures/class_layouts` (see its README): accesses at different
/// offsets over the same bytes make no field of a type, and a body the
/// model places in a class only as the shared base of the classes whose
/// tables hold it adds its fields to those classes, not to the base.
#[test]
fn class_layouts_leave_out_fields_the_accesses_do_not_agree_on() {
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/class_layouts/layouts.so"),
    )
    .unwrap();
    let cold = Cold::new("onecall-class-layouts", &bytes);
    sweep_export_with(&cold, "store", "rows.tsv", &[]);
    let header = fs::read_to_string(cold.store("rows.tsv.classes.h")).unwrap();
    let block = |class: &str| {
        let start = header
            .find(&format!("struct Class_{class} {{\n"))
            .unwrap_or_else(|| panic!("no {class} in {header}"));
        let end = start + header[start..].find("\n};").unwrap();
        header[start..end].to_owned()
    };
    // Timer: 8 bytes at 0x8 and a float at 0xc.
    let timer = block("Timer");
    assert!(
        timer.contains(
            "    uint8_t bytes_8[8];  // accessed at different offsets (8 at 0x8, 4 at 0xc), so \
             no one field"
        ),
        "{timer}"
    );
    assert!(
        !timer.contains("field_8") && !timer.contains("field_c"),
        "{timer}"
    );
    // Tally: an 8-byte field and a 4-byte one after it.
    let tally = block("Tally");
    assert!(tally.contains("    uint64_t field_8;\n"), "{tally}");
    assert!(tally.contains("    uint32_t field_10"), "{tally}");
    // Pair: an 8-byte move over two fields each also read alone.
    let pair = block("Pair");
    assert!(
        pair.contains("    uint32_t field_8;  // also accessed as uint64_t\n"),
        "{pair}"
    );
    assert!(pair.contains("    uint32_t field_c;"), "{pair}");
    // Base: only its own `get` reads it (`b`); the folded bodies of Left
    // and Right run on their objects and add `a`, `x` and `y` to them.
    let base = block("Base");
    assert!(base.contains("    uint32_t field_c;"), "{base}");
    for field in ["field_8", "field_10", "field_14"] {
        assert!(!base.contains(field), "{field}: {base}");
    }
    // (A class no function's `this` is typed as has no structure in the
    // header.)
    for class in ["Left", "Right"] {
        if class == "Left" && !header.contains("struct Class_Left {") {
            continue;
        }
        let derived = block(class);
        for field in ["field_8", "field_c", "field_10", "field_14"] {
            assert!(
                derived.contains(&format!("    uint32_t {field};")),
                "{class} {field}: {derived}"
            );
        }
    }
}

/// A class whose layout the loaded types give gets no inferred structure,
/// and a class derived from one lays out no field in that base's bytes.
#[test]
fn loaded_types_take_precedence_over_inferred_class_layouts() {
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/class_fields/fields-tables.so"),
    )
    .unwrap();
    let cold = Cold::new("onecall-class-known-layouts", &bytes);
    let store = cold.store("store");
    let (area, box_count) = ("0x2040", "0x20c0");
    // Without types: inferred structures.
    let before = ok(&store, &["decompile", &cold.path, area]);
    let text = before["pseudocode"].as_str().unwrap_or_default();
    assert!(text.contains("struct Class_Circle {"), "{before}");
    let id = before["binary_id"].as_str().unwrap().to_owned();
    for declared in [
        "struct Shape { void *vtable; int size; unsigned char flags; };",
        "struct Circle { void *vtable; int size; unsigned char flags; float radius; double weight; };",
    ] {
        let defined = ok(&store, &["types-define", &id, "--c", declared]);
        assert_eq!(defined["status"], "applied", "{defined}");
    }
    let after = ok(&store, &["decompile", &cold.path, area]);
    let text = after["pseudocode"].as_str().unwrap_or_default();
    assert!(!text.contains("struct Class_Circle"), "{text}");
    assert!(
        text.contains(
            "// Circle: the loaded type Circle gives its layout (declared); no structure is inferred"
        ),
        "{text}"
    );
    assert!(!text.contains("this->field_"), "{text}");
    assert_eq!(
        after["classes"]["fields"]["known_layouts"][0]["class"], "Circle",
        "{after}"
    );
    // Box derives from Shape: its own fields stay, none in Shape's bytes.
    let shown = ok(&store, &["decompile", &cold.path, box_count]);
    let text = shown["pseudocode"].as_str().unwrap_or_default();
    assert!(text.contains("struct Class_Box {"), "{text}");
    assert!(text.contains("Shape at 0x0, its layout loaded"), "{text}");
    assert!(text.contains("this->field_30"), "{text}");
    assert!(!text.contains("this->field_8"), "{text}");
    // Without annotations the types are not shown: the inferred structure
    // is.
    let plain = ok(&store, &["decompile", &cold.path, area, "--no-annotations"]);
    let text = plain["pseudocode"].as_str().unwrap_or_default();
    assert!(text.contains("struct Class_Circle {"), "{text}");
    // The header beside an export says the same.
    sweep_export_with(&cold, "store", "rows.tsv", &[]);
    let header = fs::read_to_string(cold.store("rows.tsv.classes.h")).unwrap();
    assert!(
        header.contains(
            "// Circle: the loaded type Circle gives its layout (declared); no structure is inferred"
        ),
        "{header}"
    );
    assert!(!header.contains("struct Class_Circle {"), "{header}");
    assert!(header.contains("struct Class_Box {"), "{header}");
}

/// `tests/fixtures/class_names` (see its README): a class whose RTTI name
/// spells its template arguments otherwise than the debug information
/// (`64u` and `64`, `long` and `long int`) gets the loaded layout of that
/// type, imported types-only. Two instances the debug information names
/// alike (`Pick<64>`, kept as `Pick<64>` and `Pick<64>#2`) each give their
/// own class its layout, as their member functions' linkage names spell
/// them.
#[test]
fn loaded_types_match_classes_by_canonical_names() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/class_names");
    let bytes = fs::read(dir.join("names.so")).unwrap();
    let cold = Cold::new("onecall-class-names", &bytes);
    let store = cold.store("store");
    let debug = dir.join("names.debug");
    ok(&store, &["import", cold.path.as_str()]);
    let loaded = ok(
        &store,
        &[
            "types-load",
            &cold.binary_id,
            debug.to_str().unwrap(),
            "--types-only",
        ],
    );
    // Partial: the second `Pick<64>` is kept as `Pick<64>#2`.
    assert_eq!(loaded["status"], "partial", "{loaded}");
    assert!(
        loaded.to_string().contains("kept as Pick<64>#2"),
        "{loaded}"
    );
    sweep_export_with(&cold, "store", "rows.tsv", &[]);
    let header = fs::read_to_string(cold.store("rows.tsv.classes.h")).unwrap();
    let fits = |class: &str, loaded: &str| {
        ["debug_info", "debug_info_forced"].iter().any(|source| {
            header.contains(&format!(
                "// {class}: the loaded type {loaded} gives its layout ({source}); no structure \
                 is inferred"
            ))
        })
    };
    for (class, loaded) in [
        ("Ring<unsigned int, 64u>", "Ring<unsigned int, 64>"),
        ("Ring<long, 8u>", "Ring<long int, 8>"),
        ("Box<int, 4>", "Box<int, 4>"),
        ("Pick<64u>", "Pick<64>"),
        ("Pick<64>", "Pick<64>#2"),
        ("Wide", "Wide"),
        ("Kid", "Kid"),
        ("Over", "Over"),
    ] {
        assert!(fits(class, loaded), "{class}: {header}");
    }
    assert!(!fits("Pick<64>", "Pick<64>"), "{header}");
    assert!(!fits("Pick<64u>", "Pick<64>#2"), "{header}");
    for class in ["Ring", "Box", "Pick", "Wide", "Kid", "Over"] {
        assert!(
            !header.contains(&format!("struct Class_{class}")),
            "{class}: {header}"
        );
    }
}

/// A loaded type of a class's name that the class's accesses contradict (a
/// declared `Wide` smaller than the bytes its methods read, an `Over` with
/// a `double` where 2 bytes are read in its middle) gives neither the class
/// nor a derived class its layout: the inferred structures stay, and the
/// text says which access does not fit.
#[test]
fn loaded_types_the_accesses_contradict_give_no_layout() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/class_names");
    let bytes = fs::read(dir.join("names.so")).unwrap();
    let cold = Cold::new("onecall-class-misfits", &bytes);
    let store = cold.store("store");
    ok(&store, &["import", cold.path.as_str()]);
    for declared in [
        "struct Wide { void *vtable; long a; };",
        "struct Over { void *vtable; double v; long tail; };",
    ] {
        let defined = ok(&store, &["types-define", &cold.binary_id, "--c", declared]);
        assert_eq!(defined["status"], "applied", "{defined}");
    }
    let rows = sweep_export_with(&cold, "store", "rows.tsv", &[]);
    let header = fs::read_to_string(cold.store("rows.tsv.classes.h")).unwrap();
    for line in [
        "// Wide: the loaded type Wide (declared) does not fit: 8 bytes at 0x10 reach past its \
         0x10 bytes; its structure is inferred",
        "// Over: the loaded type Over (declared) does not fit: 2 bytes at 0xa start inside its \
         member at 0x8; its structure is inferred",
        "Wide at 0x0 (the loaded type Wide (declared) does not fit: 8 bytes at 0x10 reach past \
         its 0x10 bytes; its structure is inferred)",
    ] {
        assert!(header.contains(line), "{line}: {header}");
    }
    assert!(!header.contains("gives its layout"), "{header}");
    for class in ["Wide", "Over", "Kid"] {
        assert!(
            header.contains(&format!("struct Class_{class} {{")),
            "{class}: {header}"
        );
    }
    let texts: String = rows.iter().map(|row| row.2.as_str()).collect();
    assert!(
        texts.contains("the loaded type Wide (declared) does not fit"),
        "{texts}"
    );
    assert!(!texts.contains("gives its layout"), "{texts}");
}

/// `tests/fixtures/class_kinds` (see its README): the debug information
/// names `U<1l>` "U<1>", and the binary's `U<1>` (int) has none of its
/// own. The loaded "U<1>" is the class `U<1l>`'s layout, as the linkage
/// names of its member functions spell it, and not the class `U<1>`'s. A
/// loaded type that a float access, or an access before the object's
/// start, contradicts gives no layout either, and `--no-types` lays out no
/// class by a loaded type.
#[test]
fn loaded_types_need_the_spelling_a_literal_drops_and_the_kinds_accessed() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/class_kinds");
    let bytes = fs::read(dir.join("kinds.so")).unwrap();
    let cold = Cold::new("onecall-class-kinds", &bytes);
    let store = cold.store("store");
    let debug = dir.join("kinds.debug");
    ok(&store, &["import", cold.path.as_str()]);
    let loaded = ok(
        &store,
        &["types-load", &cold.binary_id, debug.to_str().unwrap()],
    );
    assert_eq!(loaded["status"], "applied", "{loaded}");
    sweep_export_with(&cold, "store", "rows.tsv", &[]);
    let header = fs::read_to_string(cold.store("rows.tsv.classes.h")).unwrap();
    for line in [
        "// U<1l>: the loaded type U<1> gives its layout (debug_info); no structure is inferred",
        "// Fl: the loaded type Fl gives its layout (debug_info); no structure is inferred",
        "// U<1>: the loaded type U<1> (debug_info) is U<1l>, as its member functions' linkage \
         names spell it; its structure is inferred",
        "// Back: the loaded type Back (debug_info) does not fit: 8 bytes at -0x8 lie before its \
         start; its structure is inferred",
    ] {
        assert!(header.contains(line), "{line}: {header}");
    }
    for (class, inferred) in [
        ("U_1", true),
        ("Back", true),
        ("U_1l", false),
        ("Fl", false),
    ] {
        assert_eq!(
            header.contains(&format!("struct Class_{class} {{")),
            inferred,
            "{class}: {header}"
        );
    }

    // Without the saved types every class is inferred, and no line says a
    // loaded type gives a layout.
    let rows = sweep_export_with(&cold, "store", "plain.tsv", &["--no-types"]);
    let header = fs::read_to_string(cold.store("plain.tsv.classes.h")).unwrap();
    assert!(!header.contains("the loaded type"), "{header}");
    for class in ["U_1", "U_1l", "Fl", "Back"] {
        assert!(
            header.contains(&format!("struct Class_{class} {{")),
            "{class}: {header}"
        );
    }
    let texts: String = rows.iter().map(|row| row.2.as_str()).collect();
    assert!(!texts.contains("the loaded type"), "{texts}");

    // A declared `int` where a float is read does not fit.
    let declared = cold.store("declared");
    ok(&declared, &["import", cold.path.as_str()]);
    let defined = ok(
        &declared,
        &[
            "types-define",
            &cold.binary_id,
            "--c",
            "struct Fl { void *vtable; int f; int g; };",
        ],
    );
    assert_eq!(defined["status"], "applied", "{defined}");
    sweep_export_with(&cold, "declared", "declared.tsv", &[]);
    let header = fs::read_to_string(cold.store("declared.tsv.classes.h")).unwrap();
    let line = "// Fl: the loaded type Fl (declared) does not fit: 4 bytes at 0x8 are a float, but \
                its member at 0x8 is an integer or pointer; its structure is inferred";
    assert!(header.contains(line), "{header}");
    assert!(header.contains("struct Class_Fl {"), "{header}");
}

/// `tests/fixtures/class_anon` (see its README): two classes of one name
/// in an anonymous namespace, one described by the debug information.
/// The loaded type is the layout of the class whose member functions'
/// code it describes; the other class's structure is inferred, with a
/// line saying why.
#[test]
fn a_loaded_type_of_a_name_two_classes_have_is_tied_by_its_code() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/class_anon");
    let bytes = fs::read(dir.join("anon.so")).unwrap();
    let cold = Cold::new("onecall-class-anon", &bytes);
    let store = cold.store("store");
    let debug = dir.join("anon.debug");
    ok(&store, &["import", cold.path.as_str()]);
    let loaded = ok(
        &store,
        &["types-load", &cold.binary_id, debug.to_str().unwrap()],
    );
    assert_eq!(loaded["status"], "applied", "{loaded}");
    sweep_export_with(&cold, "store", "rows.tsv", &[]);
    let header = fs::read_to_string(cold.store("rows.tsv.classes.h")).unwrap();
    let gives = "// (anonymous namespace)::An: the loaded type (anonymous namespace)::An gives its \
                 layout (debug_info); no structure is inferred";
    let untied = "// (anonymous namespace)::An: 2 classes of the image have its name, and the \
                  addresses of the member functions of the loaded type (anonymous namespace)::An \
                  do not tie it to this one; its structure is inferred";
    assert_eq!(header.matches(gives).count(), 1, "{header}");
    assert_eq!(header.matches(untied).count(), 1, "{header}");
    // The inferred one is the class of `int lo, hi`.
    let start = header
        .find("struct Class_anonymous_namespace_An_1 {\n")
        .unwrap_or_else(|| panic!("{header}"));
    let block = &header[start..start + header[start..].find("\n};").unwrap()];
    for field in [
        "uint32_t field_8;",
        "uint32_t field_c;",
        "uint64_t field_10;",
    ] {
        assert!(block.contains(field), "{field}: {block}");
    }
}

/// `tests/fixtures/class_anon` (see its README), `fold.so`: two classes
/// of one name in an anonymous namespace, one described by the debug
/// information, whose member functions share code through identical-code
/// folding. A loaded type whose code is also the other class's is tied to
/// neither: both structures are inferred.
#[test]
fn a_loaded_type_whose_code_is_folded_with_a_namesake_is_tied_to_neither() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/class_anon");
    let bytes = fs::read(dir.join("fold.so")).unwrap();
    let cold = Cold::new("onecall-class-fold", &bytes);
    let store = cold.store("store");
    let debug = dir.join("fold.debug");
    ok(&store, &["import", cold.path.as_str()]);
    let loaded = ok(
        &store,
        &["types-load", &cold.binary_id, debug.to_str().unwrap()],
    );
    assert_eq!(loaded["status"], "applied", "{loaded}");
    sweep_export_with(&cold, "store", "rows.tsv", &[]);
    let header = fs::read_to_string(cold.store("rows.tsv.classes.h")).unwrap();
    let shared = "// (anonymous namespace)::An: 2 classes of the image have its name, and the code \
                  of a member function of the loaded type (anonymous namespace)::An is also \
                  another class's (one of that name, or a body the linker folded), so its \
                  addresses do not tie it to this one; its structure is inferred";
    assert_eq!(header.matches(shared).count(), 2, "{header}");
    assert!(!header.contains("gives its layout"), "{header}");
    // The class of `int lo, hi` keeps its inferred fields.
    assert!(
        header.split("\n};").any(|block| {
            block.contains("uint32_t field_8;") && block.contains("uint32_t field_c;")
        }),
        "{header}"
    );
}

/// `tests/fixtures/class_anon` (see its README), `anon_pqr.dll`: three
/// classes of one anonymous-namespace name, two described by the PDB. The
/// PDB's addresses of each type's member functions tie it to its own
/// class; the third class, which the PDB does not describe, keeps its
/// inferred structure.
#[test]
fn a_pdb_type_of_an_anonymous_class_is_tied_by_its_member_addresses() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/class_anon");
    let bytes = fs::read(dir.join("anon_pqr.dll")).unwrap();
    let cold = Cold::new("onecall-class-anon-pdb", &bytes);
    let store = cold.store("store");
    let pdb = dir.join("anon_pqr.pdb");
    ok(&store, &["import", cold.path.as_str()]);
    let loaded = ok(
        &store,
        &["types-load", &cold.binary_id, pdb.to_str().unwrap()],
    );
    assert_ne!(loaded["status"], "failed", "{loaded}");
    sweep_export_with(&cold, "store", "rows.tsv", &[]);
    let header = fs::read_to_string(cold.store("rows.tsv.classes.h")).unwrap();
    let layout = |name: &str| {
        format!(
            "// `anonymous namespace'::Cell: the loaded type {name} gives its layout \
             (debug_info); no structure is inferred"
        )
    };
    assert_eq!(
        header
            .matches(&layout("`anonymous-namespace'::Cell"))
            .count(),
        1,
        "{header}"
    );
    assert_eq!(
        header
            .matches(&layout("`anonymous-namespace'::Cell#2"))
            .count(),
        1,
        "{header}"
    );
    let untied = "// `anonymous namespace'::Cell: 3 classes of the image have its name, and the \
                  addresses of the member functions of the loaded type";
    assert_eq!(header.matches(untied).count(), 1, "{header}");
    // The class of `short s` keeps its inferred fields.
    assert!(
        header
            .split("\n};")
            .any(|block| block.contains("uint16_t field_8;") && block.contains("field_10;")),
        "{header}"
    );
}

/// `tests/fixtures/class_anon` (see its README), `anon_pqr.dll`: a method
/// of a class the PDB's type lays out still gets its inferred `this`, but
/// the classes header defines no structure for that class, so the comment
/// names the class and the loaded type rather than a structure. Every
/// structure a `this` comment names is one the header defines.
#[test]
fn every_this_comment_names_a_structure_the_classes_header_defines() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/class_anon");
    let bytes = fs::read(dir.join("anon_pqr.dll")).unwrap();
    let cold = Cold::new("onecall-class-anon-pdb-this", &bytes);
    let store = cold.store("store");
    let pdb = dir.join("anon_pqr.pdb");
    ok(&store, &["import", cold.path.as_str()]);
    let loaded = ok(
        &store,
        &["types-load", &cold.binary_id, pdb.to_str().unwrap()],
    );
    assert_ne!(loaded["status"], "failed", "{loaded}");
    let rows = sweep_export_with(&cold, "store", "rows.tsv", &[]);
    let header = fs::read_to_string(cold.store("rows.tsv.classes.h")).unwrap();
    let mut laid_out = 0;
    for (_, _, text, _) in &rows {
        for line in text.lines().map(str::trim_start) {
            let Some(rest) = line.strip_prefix("// this: ") else {
                continue;
            };
            let name = rest.split(' ').next().unwrap();
            if name.starts_with("Class_") {
                assert!(
                    header.contains(&format!("struct {name} {{\n")),
                    "{line}: {header}"
                );
            }
            if line.contains("; the loaded type `anonymous-namespace'::Cell") {
                assert!(
                    line.starts_with("// this: `anonymous namespace'::Cell inferred ("),
                    "{line}"
                );
                laid_out += 1;
            }
        }
    }
    assert!(laid_out > 0, "{rows:?}");
}

/// `tests/fixtures/class_anon` (see its README), `anon_fold.dll`: two
/// anonymous-namespace Cells whose `take` the linker folded into one body,
/// and two Nodes, one's non-virtual `peek` folded with the other's virtual
/// `pick`. Each folded address is given by both loaded types of the name,
/// so neither type ties to any class, though only one class's table holds
/// it.
#[test]
fn a_pdb_type_of_an_anonymous_class_whose_code_another_type_shares_is_not_tied() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/class_anon");
    let bytes = fs::read(dir.join("anon_fold.dll")).unwrap();
    let cold = Cold::new("onecall-class-anon-pdb-fold", &bytes);
    let store = cold.store("store");
    let pdb = dir.join("anon_fold.pdb");
    ok(&store, &["import", cold.path.as_str()]);
    let loaded = ok(
        &store,
        &["types-load", &cold.binary_id, pdb.to_str().unwrap()],
    );
    assert_ne!(loaded["status"], "failed", "{loaded}");
    sweep_export_with(&cold, "store", "rows.tsv", &[]);
    let header = fs::read_to_string(cold.store("rows.tsv.classes.h")).unwrap();
    for name in ["Cell", "Node"] {
        let tied = format!("// `anonymous namespace'::{name}: the loaded type");
        assert!(!header.contains(&tied), "{name}: {header}");
        let shared = format!(
            "// `anonymous namespace'::{name}: 2 classes of the image have its name, and the \
             code of a member function of the loaded type"
        );
        assert_eq!(header.matches(&shared).count(), 2, "{name}: {header}");
    }
}

/// `tests/fixtures/class_anon` (see its README), `two_gcc.so` and
/// `two_clang.so`: two anonymous-namespace Cells, both described by the
/// image's own debug information, whose members the symbols name alike but
/// whose code is their own. Each class ties to its own loaded type.
#[test]
fn two_anonymous_classes_a_symbol_names_alike_each_tie_to_their_own_type() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/class_anon");
    for image in ["two_gcc.so", "two_clang.so"] {
        let bytes = fs::read(dir.join(image)).unwrap();
        let cold = Cold::new(&format!("onecall-class-anon-two-{image}"), &bytes);
        let store = cold.store("store");
        ok(&store, &["import", cold.path.as_str()]);
        let loaded = ok(&store, &["types-load", &cold.binary_id, cold.path.as_str()]);
        assert_ne!(loaded["status"], "failed", "{image}: {loaded}");
        sweep_export_with(&cold, "store", "rows.tsv", &[]);
        let header = fs::read_to_string(cold.store("rows.tsv.classes.h")).unwrap();
        for name in ["Cell", "Cell#2"] {
            let layout = format!(
                "// (anonymous namespace)::Cell: the loaded type (anonymous namespace)::{name} \
                 gives its layout (debug_info); no structure is inferred"
            );
            assert_eq!(
                header.matches(&layout).count(),
                1,
                "{image} {name}: {header}"
            );
        }
        assert!(
            !header.contains("is also another class's"),
            "{image}: {header}"
        );
    }
}

/// `tests/fixtures/class_this` (see its README), `shared.so`: a folded
/// body placed in a shared base whose methods lay out no field of it. The
/// header only declares that structure, so the `this` comment names the
/// class, not the structure.
#[test]
fn a_this_comment_names_no_structure_the_header_only_declares() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/class_this");
    let bytes = fs::read(dir.join("shared.so")).unwrap();
    let cold = Cold::new("onecall-class-this-shared", &bytes);
    let rows = sweep_export_with(&cold, "store", "rows.tsv", &[]);
    let header = fs::read_to_string(cold.store("rows.tsv.classes.h")).unwrap();
    let mut bare = 0;
    for (_, _, text, _) in &rows {
        for line in text.lines().map(str::trim_start) {
            let Some(rest) = line.strip_prefix("// this: ") else {
                continue;
            };
            let name = rest.split(' ').next().unwrap();
            if name.starts_with("Class_") {
                assert!(
                    header.contains(&format!("struct {name} {{\n")),
                    "{line}: {header}"
                );
            }
            if line.starts_with("// this: Root inferred (") {
                assert!(
                    line.ends_with("; no structure is laid out for it)"),
                    "{line}"
                );
                bare += 1;
            }
        }
    }
    assert!(bare > 0, "{rows:?}");
}

/// `tests/fixtures/class_fold` (see its README), `cross.so`: a body the
/// linker folded from the methods of two classes that share no base. Each
/// table that holds it calls it on an object of its own class, so its
/// accesses are each holder's, at that table's offset.
#[test]
fn a_body_folded_across_unrelated_classes_lays_out_each_holder() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/class_fold");
    let bytes = fs::read(dir.join("cross.so")).unwrap();
    let cold = Cold::new("onecall-class-fold-cross", &bytes);
    sweep_export_with(&cold, "store", "rows.tsv", &[]);
    let header = fs::read_to_string(cold.store("rows.tsv.classes.h")).unwrap();
    let block = |name: &str| {
        let start = header
            .find(&format!("struct {name} {{\n"))
            .unwrap_or_else(|| panic!("{name}: {header}"));
        header[start..start + header[start..].find("\n};").unwrap()].to_owned()
    };
    assert!(
        block("Class_Plain").contains("uint64_t field_8;"),
        "{header}"
    );
    assert!(
        block("Class_Both").contains("uint64_t field_18;"),
        "{header}"
    );
}

/// `tests/fixtures/class_fold` (see its README), `held.so`: classes whose
/// only code is a folded body their tables hold, placed in a shared base,
/// are laid out from it in the classes header.
#[test]
fn a_class_laid_out_only_by_a_held_body_is_in_the_header() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/class_fold");
    let bytes = fs::read(dir.join("held.so")).unwrap();
    let cold = Cold::new("onecall-class-fold-held", &bytes);
    sweep_export_with(&cold, "store", "rows.tsv", &[]);
    let header = fs::read_to_string(cold.store("rows.tsv.classes.h")).unwrap();
    for name in ["Class_One", "Class_Two"] {
        let start = header
            .find(&format!("struct {name} {{\n"))
            .unwrap_or_else(|| panic!("{name}: {header}"));
        let block = &header[start..start + header[start..].find("\n};").unwrap()];
        assert!(block.contains("uint64_t field_8;"), "{block}");
    }
}

/// `tests/fixtures/class_fold` (see its README), `tagged.so`: the debug
/// information names a class with an ABI tag without the tag. The loaded
/// type whose member functions' linkage names spell the tag is the tagged
/// class's; the other `Mark` stays the untagged class's.
#[test]
fn a_class_with_an_abi_tag_takes_the_loaded_type_its_linkage_names_spell() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/class_fold");
    let bytes = fs::read(dir.join("tagged.so")).unwrap();
    let cold = Cold::new("onecall-class-fold-tagged", &bytes);
    let store = cold.store("store");
    ok(&store, &["import", cold.path.as_str()]);
    let loaded = ok(&store, &["types-load", &cold.binary_id, cold.path.as_str()]);
    assert_ne!(loaded["status"], "failed", "{loaded}");
    sweep_export_with(&cold, "store", "rows.tsv", &[]);
    let header = fs::read_to_string(cold.store("rows.tsv.classes.h")).unwrap();
    let tie = |class: &str| {
        header
            .lines()
            .find_map(|line| {
                line.strip_prefix(&format!("// {class}: the loaded type "))?
                    .strip_suffix(" gives its layout (debug_info); no structure is inferred")
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| panic!("{class}: {header}"))
    };
    let tagged = tie("Mark[abi:tg]");
    let plain = tie("Mark");
    assert!(tagged.starts_with("Mark"), "{tagged}");
    assert!(plain.starts_with("Mark"), "{plain}");
    assert_ne!(tagged, plain, "{header}");
}

/// `tests/fixtures/class_fold` (see its README), `common.so`: three
/// anonymous-namespace Cells whose destructors the linker folded into one
/// body every Cell's table holds. That body is each class's alike, so it
/// keeps no loaded type from tying: the third Cell, whose `get` is its own,
/// ties to its own type, and the two whose `get` folded tie to none.
#[test]
fn a_body_every_namesake_holds_does_not_keep_a_loaded_type_from_tying() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/class_fold");
    let bytes = fs::read(dir.join("common.so")).unwrap();
    let cold = Cold::new("onecall-class-fold-common", &bytes);
    let store = cold.store("store");
    ok(&store, &["import", cold.path.as_str()]);
    let loaded = ok(&store, &["types-load", &cold.binary_id, cold.path.as_str()]);
    assert_ne!(loaded["status"], "failed", "{loaded}");
    sweep_export_with(&cold, "store", "rows.tsv", &[]);
    let header = fs::read_to_string(cold.store("rows.tsv.classes.h")).unwrap();
    let tied = "// (anonymous namespace)::Cell: the loaded type (anonymous namespace)::Cell#3 \
                gives its layout (debug_info); no structure is inferred";
    assert_eq!(header.matches(tied).count(), 1, "{header}");
    assert_eq!(header.matches("gives its layout").count(), 1, "{header}");
    let refused = "// (anonymous namespace)::Cell: 3 classes of the image have its name, and \
                   the code of a member function of the loaded type";
    assert_eq!(header.matches(refused).count(), 2, "{header}");
}

/// `tests/fixtures/class_speculate` (see its README): code a compiler
/// inlined from one override behind a test of a vtable slot adds fields
/// only to a class whose own or base's function that override is.
#[test]
fn code_inlined_behind_a_vtable_slot_test_lays_out_only_its_own_class() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/class_speculate");
    let bytes = fs::read(dir.join("speculate.so")).unwrap();
    let cold = Cold::new("onecall-class-speculate", &bytes);
    sweep_export_with(&cold, "store", "rows.tsv", &[]);
    let header = fs::read_to_string(cold.store("rows.tsv.classes.h")).unwrap();
    let block = |name: &str| {
        let start = header
            .find(&format!("struct {name} {{\n"))
            .unwrap_or_else(|| panic!("{name}: {header}"));
        header[start..start + header[start..].find("\n};").unwrap()].to_owned()
    };
    // Derived's override, inlined into Base::run, is not Base's.
    let base = block("Class_Base");
    assert!(base.contains("uint64_t field_8;"), "{base}");
    assert!(!base.contains("field_10"), "{base}");
    // Derived's own get reads it.
    assert!(
        block("Class_Derived").contains("uint64_t field_10;"),
        "{header}"
    );
    // Own's own get, inlined into Own::run, is Own's.
    let own = block("Class_Own");
    assert!(own.contains("uint64_t field_8;"), "{own}");
    assert!(own.contains("uint64_t field_10;"), "{own}");
}

/// `tests/fixtures/class_speculate` (see its README): the same guards with
/// the tested address read from the GOT, the table read as a typed
/// pointer, and one guard inside another.
#[test]
fn code_behind_a_got_or_typed_or_nested_slot_test_lays_out_only_its_own_class() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/class_speculate");
    for file in ["guard_got.so", "guard_clang.so"] {
        let bytes = fs::read(dir.join(file)).unwrap();
        let cold = Cold::new("onecall-class-guard", &bytes);
        sweep_export_with(&cold, "store", "rows.tsv", &[]);
        let header = fs::read_to_string(cold.store("rows.tsv.classes.h")).unwrap();
        let fields = |name: &str| -> Vec<String> {
            let start = header
                .find(&format!("struct {name} {{\n"))
                .unwrap_or_else(|| panic!("{file} {name}: {header}"));
            header[start..start + header[start..].find("\n};").unwrap()]
                .lines()
                .filter(|line| line.contains("field_"))
                .map(|line| line.trim().to_owned())
                .collect()
        };
        // Derived's and Inner's overrides, inlined into Base::run and
        // Outer::run, are not Base's or Outer's: each keeps only its own
        // field at 0x8.
        assert_eq!(fields("Class_Base"), ["uint64_t field_8;"], "{file}");
        assert_eq!(fields("Class_Outer"), ["uint64_t field_8;"], "{file}");
        // The classes whose overrides they are read them, and Own's own
        // get, inlined into Own::run, is Own's.
        assert_eq!(
            fields("Class_Inner"),
            [
                "uint64_t field_8;",
                "uint64_t field_10;",
                "uint64_t field_18;"
            ],
            "{file}"
        );
        assert_eq!(
            fields("Class_Own"),
            ["uint64_t field_8;", "uint64_t field_10;"],
            "{file}"
        );
    }
}

/// `tests/fixtures/class_speculate` (see its README), `hook.so`: a slot
/// compared with a writable pointer outside the GOT is no test of the
/// object's class, so the code under it keeps its accesses.
#[test]
fn a_slot_compared_with_a_pointer_variable_is_no_vtable_slot_test() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/class_speculate");
    let bytes = fs::read(dir.join("hook.so")).unwrap();
    let cold = Cold::new("onecall-class-hook", &bytes);
    sweep_export_with(&cold, "store", "rows.tsv", &[]);
    let header = fs::read_to_string(cold.store("rows.tsv.classes.h")).unwrap();
    let start = header
        .find("struct Class_Hooked {\n")
        .unwrap_or_else(|| panic!("{header}"));
    let block = &header[start..start + header[start..].find("\n};").unwrap()];
    assert!(block.contains("uint64_t field_8;"), "{block}");
    assert!(block.contains("uint64_t field_20;"), "{block}");
}

/// `tests/fixtures/class_fields` (see its README): one structure per
/// class, from the fields all of its methods (and its bases' and derived
/// classes') use through `this`, on ELF and on PE.
#[test]
fn fields_through_this_share_one_structure_per_class() {
    for (
        file,
        [
            area,
            grow,
            count,
            box_count,
            label,
            sum,
            second,
            crate_area,
            weigh,
        ],
    ) in [(
        "fields-tables.so",
        [
            "0x2040", "0x2060", "0x2080", "0x20c0", "0x20d0", "0x20e0", "0x2100", "0x2140",
            "0x2170",
        ],
    )] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/class_fields")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-fields-{file}"), &bytes);
        let rows = sweep_export_with(&cold, "store", "rows.tsv", &[]);
        let text = |address: &str| {
            let (_, status, text, _) = rows
                .iter()
                .find(|row| row.0 == address)
                .unwrap_or_else(|| panic!("{file}: no row {address}"));
            assert_eq!(status, "complete", "{file} {address}: {text}");
            text.clone()
        };
        // Circle: radius is a float in one method's text and in another's.
        let shown = text(area);
        assert!(
            shown.starts_with(
                "// Class_Circle: Circle (inferred from the accesses through `this` of 3 functions"
            ),
            "{file}: {shown}"
        );
        assert!(shown.contains("struct Class_Circle {\n    uint8_t pad_0[8];\n    uint32_t field_8;\n    uint8_t pad_c[4];\n    float field_10;\n};"), "{file}: {shown}");
        assert!(shown.contains("(struct Class_Circle *this /* this: Circle (proven: only vtables of Circle and of classes derived from it hold the function, and no other code, data or symbol refers to it) */)"), "{file}: {shown}");
        assert!(
            shown.contains("float v1 = this->field_10;\n") && shown.contains("v1 * v1"),
            "{file}: {shown}"
        );
        assert!(shown.contains("+ this->field_8;"), "{file}: {shown}");
        // Its per-function structure is no longer used, so not shown.
        assert!(!shown.contains("struct s_"), "{file}: {shown}");
        let shown = text(grow);
        assert!(
            shown.contains("(struct Class_Circle *this /* this: Circle"),
            "{file}: {shown}"
        );
        assert!(
            shown.contains("this->field_8 = this->field_8 + 1;"),
            "{file}: {shown}"
        );
        assert!(shown.contains(" + this->field_10"), "{file}: {shown}");
        let shown = text(count);
        assert!(
            shown.contains("    uint8_t field_c;\n};"),
            "{file}: {shown}"
        );
        assert!(
            shown.contains("this->field_c + this->field_8"),
            "{file}: {shown}"
        );
        // Box: two bases; fields from all its methods, the second base's
        // included (at its offset).
        let shown = text(box_count);
        assert!(
            shown.contains("; bases: Shape at 0x0, Labelled at 0x10)"),
            "{file}: {shown}"
        );
        assert!(
            shown.contains("this->field_8 + this->field_30"),
            "{file}: {shown}"
        );
        assert!(
            text(label).contains("this->field_28 + this->field_18"),
            "{file}"
        );
        let shown = text(sum);
        assert!(
            shown.contains("    uint64_t field_38;\n};"),
            "{file}: {shown}"
        );
        assert!(shown.contains(" *)this->field_38;"), "{file}: {shown}");
        // A method of the second base's table: `this` is not the Box.
        let shown = text(second);
        assert!(shown.contains("/* this: Box + 0x10 "), "{file}: {shown}");
        assert!(!shown.contains("Class_"), "{file}: {shown}");
        // Crate embeds Box.
        let shown = text(crate_area);
        assert!(
            shown.contains("; bases: Shape at 0x0, Box at 0x0, Labelled at 0x10)"),
            "{file}: {shown}"
        );
        assert!(
            shown.contains("this->field_2c * this->field_28 * this->field_40"),
            "{file}: {shown}"
        );
        // A virtual base's place is not fixed: not laid out.
        let shown = text(weigh);
        assert!(
            shown.contains("; virtual bases not laid out: Tagged)"),
            "{file}: {shown}"
        );
        assert!(shown.contains("this->field_8 + 1"), "{file}: {shown}");
        // Every row declares the fields of a class the same way.
        let mut declared: std::collections::BTreeMap<(String, String), String> = Default::default();
        for (address, _, text, _) in &rows {
            let mut class = None;
            for line in text.lines() {
                if let Some(name) = line
                    .strip_prefix("struct Class_")
                    .and_then(|rest| rest.strip_suffix(" {"))
                {
                    class = Some(name.to_owned());
                } else if line == "};" {
                    class = None;
                } else if let Some(class) = &class
                    && let Some(field) = line
                        .trim()
                        .strip_suffix(';')
                        .and_then(|line| line.rsplit(' ').next())
                    && !field.starts_with("pad_")
                {
                    let known = declared
                        .entry((class.clone(), field.to_owned()))
                        .or_insert_with(|| line.to_owned());
                    assert_eq!(known, line, "{file} {address}");
                }
            }
        }
        assert!(declared.len() >= 10, "{file}: {declared:?}");
        // decompile shows the same, the definition first.
        let (_, answer) = zword_as(&cold.store("store"), &["decompile", &cold.path, area], true);
        let pseudocode = answer["pseudocode"].as_str().unwrap_or_default();
        assert!(
            pseudocode.starts_with("// Class_Circle: Circle"),
            "{file}: {answer}"
        );
        assert!(
            !pseudocode.contains("struct s_") && !pseudocode.contains('\u{0}'),
            "{file}: {pseudocode}"
        );
        assert_eq!(
            answer["classes"]["fields"]["struct"], "Class_Circle",
            "{file}: {answer}"
        );
        // --class-definition: the whole structure of the class.
        let (_, answer) = zword_as(
            &cold.store("store"),
            &["decompile", &cold.path, area, "--class-definition"],
            true,
        );
        let pseudocode = answer["pseudocode"].as_str().unwrap_or_default();
        assert!(
            pseudocode.starts_with("// Class_Circle: Circle")
                && pseudocode.contains("; all ")
                && pseudocode.contains("    uint8_t field_c;\n"),
            "{file}: {pseudocode}"
        );
        // The header beside the export: every class whole, bases first.
        let header = fs::read_to_string(cold.store("rows.tsv.classes.h")).unwrap();
        assert!(header.contains("#include <stdint.h>\n"), "{file}: {header}");
        let at = |text: &str| {
            header
                .find(text)
                .unwrap_or_else(|| panic!("{file}: no {text} in {header}"))
        };
        assert!(at("// Class_Shape: ") < at("// Class_Circle: "), "{file}");
        assert!(at("// Class_Box: ") < at("// Class_Crate: "), "{file}");
        assert!(at("// Class_Labelled: ") < at("// Class_Box: "), "{file}");
        assert!(
            ["void *vftable;", "uint64_t vftable;"]
                .iter()
                .any(|member| header.contains(&format!(
                    "struct Class_Circle {{\n    {member}  // vtable pointer (proven: the RTTI of \
                     Circle places one at 0x0)\n"
                ))),
            "{file}: {header}"
        );
        assert!(header.contains("    float field_10;\n"), "{file}: {header}");
        assert!(
            header.contains(
                "; all 10 fields known; bases: Shape at 0x0, Box at 0x0, Labelled at \
                 0x10)\nstruct Class_Crate {\n"
            ),
            "{file}: {header}"
        );
        assert!(
            header.contains("struct Class_Circle;\n"),
            "{file}: {header}"
        );
        assert_eq!(header.matches("struct Class_Circle {").count(), 1, "{file}");
        // Without the header.
        sweep_export_with(&cold, "store", "plain.tsv", &["--no-class-header"]);
        assert!(!cold.store("plain.tsv.classes.h").exists(), "{file}");
        // Without the class layer, none of it.
        let bare = sweep_export(&cold, "store", "bare.tsv", false);
        assert!(bare.iter().all(|row| !row.2.contains("Class_")), "{file}");
        assert!(!cold.store("bare.tsv.classes.h").exists(), "{file}");
    }
}

/// `tests/fixtures/this_classes` (see its README): the class of `this` of
/// the functions a vtable holds, and of the parameters of functions no
/// vtable holds, from what every caller passes in them, on ELF and on PE.
#[test]
fn parameter_classes_come_from_vtables_and_callers() {
    for (file, [groom, poke, relay, entry, sound, tag]) in [
        (
            "shapes-tables.so",
            ["0x1b10", "0x1b30", "0x1b60", "0x1b80", "0x1c80", "0x1cb0"],
        ),
        (
            "shapes.dll",
            [
                "0x180001070",
                "0x180001090",
                "0x1800010c0",
                "0x1800010e0",
                "0x1800011e0",
                "0x180001220",
            ],
        ),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/this_classes")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-this-{file}"), &bytes);
        let rows = sweep_export_with(&cold, "store", "rows.tsv", &[]);
        let text = |address: &str| {
            let (_, status, text, _) = rows
                .iter()
                .find(|row| row.0 == address)
                .unwrap_or_else(|| panic!("{file}: no row {address}"));
            assert_eq!(status, "complete", "{file} {address}: {text}");
            text.clone()
        };
        // Only Dog::sound calls groom, with its own object.
        let shown = text(groom);
        assert!(
            shown.contains(" /* points to Dog (inferred: its caller passes one) */, "),
            "{file}: {shown}"
        );
        // Only the static type is known: the call stays indirect.
        assert!(
            shown.contains("(**(uint64_t*)(")
                && shown.contains("// virtual: Dog::slot_3, overridden in Puppy"),
            "{file}: {shown}"
        );
        let register = if file.ends_with(".so") { "rdi" } else { "rcx" };
        // A slot Dog's base Animal has at its start: the static type may
        // be either, so the parameter is not typed.
        assert!(!shown.contains("struct Class_Dog *"), "{file}: {shown}");
        // entry makes its three objects in one room and hands on the first
        // before the others. poke makes virtual calls on it, and what runs
        // there may reach the next object: nothing shows what its later
        // callers pass. `apart.cpp` has one object per function.
        let shown = text(poke);
        assert!(!shown.contains("points to"), "{file}: {shown}");
        assert!(!shown.contains("// virtual"), "{file}: {shown}");
        // No indirect call: its parameter is not looked up.
        assert!(!text(relay).contains("/* points to"), "{file}");
        // The Dog entry made, called after calls that got it.
        let shown = text(entry);
        assert!(
            shown.contains(" + 0x20))(") && !shown.contains("// virtual"),
            "{file}: {shown}"
        );
        // Methods: `this` from the vtable that holds them, at the base's
        // offset for the table of the second base.
        // Only vtables enter them: proven, where the vtable symbols give
        // the tables' extent. On PE nothing does: what follows a table
        // may be other data, and the class is evidence only.
        let proves = file.ends_with(".so");
        let shown = text(sound);
        assert!(
            if proves {
                shown.contains(
                    "struct Class_Dog *this /* this: Dog (proven: only vtables of Dog and of \
                     classes derived from it hold the function, and no other code, data or \
                     symbol refers to it) */, ",
                )
            } else {
                shown.contains(
                    "// this: Class_Dog inferred (Dog: Dog's vtable holds the function; a word \
                     holding it lies past what is known of its table's extent and may be other \
                     data)\n",
                ) && !shown.contains("(proven")
            },
            "{file}: {shown}"
        );
        let shown = text(tag);
        assert!(
            if proves {
                shown.contains(
                    " /* this: Dog + 0x10 (proven: only vtables of Dog and of classes derived \
                     from it hold the function for the subobject at 0x10, and no other code, \
                     data or symbol refers to it) */) {",
                )
            } else {
                !shown.contains("(proven")
            },
            "{file}: {shown}"
        );
        // The readable view types the other parameter with its class.
        let readable = sweep_export_with(&cold, "store", "readable.tsv", &["--readable"]);
        let (address, class, note) = (groom, "Dog", "its caller passes one");
        let (_, _, shown, details) = readable
            .iter()
            .find(|row| row.0 == address)
            .unwrap_or_else(|| panic!("{file}: no row {address}"));
        assert!(
            shown.contains(&format!(
                "(struct Class_{class} *{register} /*~*/ /* points to {class} (inferred: {note}) */"
            )),
            "{file}: {shown}"
        );
        // The static type's slot function of its virtual call is a guess
        // too.
        assert!(
            shown.contains(
                "// guesses: 2 marked /*~*/ (parameter class 1, virtual call target 1)\n"
            ) && shown.contains("Dog::slot_3/*~*/("),
            "{file}: {shown}"
        );
        assert_eq!(details["readable"]["candidates"]["parameter_class"], 1);
        assert_eq!(details["readable"]["candidates"]["virtual_target"], 1);
        // A method the default view types is no guess; the parameter its
        // callers give is.
        let (_, _, shown, _) = readable.iter().find(|row| row.0 == sound).unwrap();
        let declaration = shown.lines().find(|line| line.ends_with(") {")).unwrap();
        assert_eq!(declaration.contains("/*~"), !proves, "{file}: {shown}");
        // Without the class layer, none of it.
        let bare = sweep_export(&cold, "store", "bare.tsv", false);
        assert!(
            bare.iter().all(|row| !row.2.contains("inferred: ")),
            "{file}"
        );
    }
}

/// `this_classes/apart.cpp`: one function passes a Dog, one a Cat, and relay
/// hands on a Puppy: an Animal, whose slots its classes override. Animal has
/// no base, so a call of its slots is made through an Animal. The callers in
/// the image prove nothing: the default view notes the class only.
#[test]
fn a_parameter_class_comes_from_callers_with_one_object_each() {
    for (file, poke, register, second) in [
        ("apart-gcc.so", "0x1000", "rdi", " + 8))(rdi)"),
        ("apart-msvc.dll", "0x180001010", "rcx", "field_8)(rcx)"),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/this_classes")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-apart-{file}"), &bytes);
        let rows = sweep_export_with(&cold, "store", "rows.tsv", &[]);
        let (_, status, shown, _) = rows.iter().find(|row| row.0 == poke).unwrap();
        assert_eq!(status, "complete", "{file}: {shown}");
        assert!(
            shown.contains(&format!(
                "*{register} /* points to Animal (inferred: all 3 callers pass one"
            )),
            "{file}: {shown}"
        );
        assert!(!shown.contains("Class_Animal"), "{file}: {shown}");
        // Animal's table is not in the image: no object of it is made. Its
        // `sound` (slot 0): Dog and Cat each define one; Puppy inherits
        // Dog's. Its `weight` (slot 1): Dog and Puppy override it, and Cat
        // inherits Animal's, which is not an overrider.
        // Both images are stripped: no symbol says whose member an entry
        // is, and without Animal's table nothing shows which of Dog's and
        // Cat's entries are Animal's own. Each is listed as an entry the
        // call may run, never as an overrider; Puppy's `weight` differs
        // from Dog's, the table it inherits, and is listed too.
        assert!(
            shown.contains(
                "(?);  // virtual: Animal::slot_0, entries of Dog, Cat (whether each overrides \
                 Animal's is not known)\n"
            ),
            "{file}: {shown}"
        );
        assert!(
            shown.contains(second)
                && shown.contains(
                    "// virtual: Animal::slot_1, entries of Dog, Cat, Puppy (whether each \
                     overrides Animal's is not known)\n"
                ),
            "{file}: {shown}"
        );
        assert!(!shown.contains("overridden in"), "{file}: {shown}");
        // In the readable view the parameter its callers give is a guess.
        let readable = sweep_export_with(&cold, "store", "readable.tsv", &["--readable"]);
        let (_, _, shown, _) = readable.iter().find(|row| row.0 == poke).unwrap();
        assert!(
            shown.contains(&format!(
                "(struct Class_Animal *{register} /*~*/ /* points to Animal (inferred: all 3 \
                 callers pass one"
            )),
            "{file}: {shown}"
        );
        let bare = sweep_export(&cold, "store", "bare.tsv", false);
        assert!(
            bare.iter().all(|row| !row.2.contains("inferred: ")),
            "{file}"
        );
    }
}

/// `tests/fixtures/member_symbols` (see its README): a symbol that names a
/// member of a class does not prove a `this` (a static member mangles
/// like a non-static one), so the default text does not type the first
/// parameter with the class; `--readable` does, marked. A thunk's `this`
/// points to the base subobject the vtable that holds it places; `entry`
/// also calls it directly, so that is evidence, not proof.
#[test]
fn a_member_symbol_alone_does_not_type_this() {
    for (file, from_handle, thunk, base) in [
        ("members.so", "0x1be0", "0x1c50", "0x18"),
        ("members.dll", "0x180001070", "0x1800010c0", "0x10"),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/member_symbols")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-member-symbols-{file}"), &bytes);
        let text = |rows: &[ExportRow], address: &str| {
            let (_, status, text, _) = rows
                .iter()
                .find(|row| row.0 == address)
                .unwrap_or_else(|| panic!("{file}: no row {address}"));
            assert_eq!(status, "complete", "{file} {address}: {text}");
            text.clone()
        };
        let rows = sweep_export_with(&cold, "store", "rows.tsv", &[]);
        let shown = text(&rows, from_handle);
        assert!(!shown.contains("Class_Widget"), "{file}: {shown}");
        assert!(!shown.contains("this"), "{file}: {shown}");
        let shown = text(&rows, thunk);
        assert!(!shown.contains("Class_Both *this"), "{file}: {shown}");
        assert!(
            shown.contains(&format!(
                "// this: Class_Both inferred (Both + {base}: Both's vtable for its base at {base} \
                 holds the function; other code, data or a symbol refers to it too)\n"
            )),
            "{file}: {shown}"
        );
        assert!(!shown.contains("/* this:"), "{file}: {shown}");
        let rows = sweep_export_with(&cold, "store-readable", "readable.tsv", &["--readable"]);
        let shown = text(&rows, from_handle);
        assert!(
            shown.contains("Widget::from_handle(struct Class_Widget *this /*~*/)"),
            "{file}: {shown}"
        );
        assert!(shown.contains("(member symbol 1)"), "{file}: {shown}");
    }
}

/// `tests/fixtures/caller_budget` (see its README): the class of a
/// parameter from its callers is the same whether this process read the
/// callers' summaries already (an export that ran the sweep) or not (an
/// export of the stored sweep once its records are gone).
#[test]
fn a_parameter_class_from_callers_does_not_depend_on_what_ran_before() {
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/caller_budget/budget.so"),
    )
    .unwrap();
    let cold = Cold::new("onecall-caller-budget", &bytes);
    let warm = sweep_export_with(&cold, "store", "warm.tsv", &[]);
    let binary = cold.binary_id.clone();
    let calls = cold
        .store("store")
        .join("objects")
        .join(&binary[..2])
        .join(&binary)
        .join("classes/v1/calls");
    assert!(calls.is_dir(), "{}", calls.display());
    fs::remove_dir_all(&calls).unwrap();
    let again = sweep_export_with(&cold, "store", "again.tsv", &[]);
    assert_eq!(warm, again);
    let (_, _, poke, _) = warm.iter().find(|row| row.0 == "0x2750").unwrap();
    assert!(
        poke.contains("/* points to Dog (inferred: all 20 callers pass one) */"),
        "{poke}"
    );
}

/// A parameter class from callers that a decompilation read before the
/// callers' graphs were stored is not kept once they are.
#[test]
fn a_parameter_class_record_follows_the_callers_graphs() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/this_classes/shapes.so");
    let cold = Cold::new("onecall-caller-graphs", &fs::read(&path).unwrap());
    let store = cold.store("store");
    let groom = || {
        let answer = ok(&store, &["decompile", cold.path.as_str(), "0x1b10"]);
        answer["pseudocode"].as_str().unwrap().to_owned()
    };
    // Only `groom` is stored: its caller has no graph to read.
    let before = groom();
    assert!(!before.contains("points to Dog"), "{before}");
    sweep_export_with(&cold, "store", "rows.tsv", &[]);
    let after = groom();
    assert!(
        after.contains(" /* points to Dog (inferred: its caller passes one) */, "),
        "{after}"
    );
}

/// `tests/fixtures/exported_callers`: an exported function's callers
/// include other modules, also when the dynamic symbol table lies in the
/// executable segment, so its one caller in the image neither gives its
/// parameter a class nor makes its result unused.
#[test]
fn an_exported_function_has_callers_outside_the_image() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/exported_callers/exported.so");
    let cold = Cold::new("onecall-exported-callers", &fs::read(&path).unwrap());
    let rows = sweep_export_with(&cold, "store", "rows.tsv", &[]);
    let poke = &rows.iter().find(|row| row.0 == "0x400").expect("poke").2;
    assert!(!poke.contains("points to Dog"), "{poke}");
    assert!(!poke.contains("void poke("), "{poke}");
    assert!(poke.contains(" poke("), "{poke}");
}

/// `tests/fixtures/cold_owner`: a cold part attributed to a function only
/// by bytes of a jump inside one of its instructions is not that
/// function's, and the function shows none of the part's landing pads.
#[test]
fn a_jump_inside_an_instruction_does_not_own_a_cold_part() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cold_owner/owner.so");
    let cold = Cold::new("onecall-cold-owner", &fs::read(&path).unwrap());
    let rows = sweep_export(&cold, "store", "rows.tsv", true);
    let decoy = &rows.iter().find(|row| row.0 == "0x138c").expect("decoy").2;
    assert!(decoy.contains("decoy()"), "{decoy}");
    assert!(!decoy.contains("landing_pad_"), "{decoy}");
}

/// The text of `address` in `rows` (a sweep's rows), with the file named
/// on failure.
fn row_text(rows: &[ExportRow], file: &str, address: &str) -> String {
    rows.iter()
        .find(|row| row.0 == address)
        .unwrap_or_else(|| panic!("{file}: no row {address}"))
        .2
        .clone()
}

fn r3fix(file: &str) -> Vec<u8> {
    fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/r3fix")
            .join(file),
    )
    .unwrap()
}

/// A pointer into a frame array that a loop walks down may reach every
/// slot below where it starts: `wd` and `wdk` (clang -O1) return a[0] at
/// rsp - 0x28, which the loop writes when n is large enough, so the load
/// stays memory. `wu` walks the same pointer up from &a[3]: nothing below
/// it is reached, and a[0] is a variable of its own.
#[test]
fn a_pointer_walked_down_a_frame_array_leaves_the_slots_below_it_memory() {
    let cold = Cold::new("r3fix-frame-walk", &r3fix("frame_walk.so"));
    let rows = sweep_export(&cold, "store", "rows.tsv", true);
    for address in ["0x1100", "0x1140"] {
        let text = row_text(&rows, "frame_walk.so", address);
        assert!(!text.contains("local_28"), "{address}: {text}");
        assert!(text.contains("rsp - 0x28"), "{address}: {text}");
    }
    let up = row_text(&rows, "frame_walk.so", "0x1180");
    assert!(up.contains("return /*?*/ local_28;"), "{up}");
}

/// `h` returns; `g` calls it and then reaches `__builtin_unreachable()`, so
/// only the layout (`c` starts right after the call) says the call ends
/// g's path. `c` calls `g`, whose proof rests on that same layout, and
/// `c2` calls `c`, which returns on another path. Each of the three ends a
/// path on a heuristic: the text says it assumes so and the function is
/// partial. `d` makes no call and stays complete.
#[test]
fn a_call_only_the_layout_ends_leaves_its_function_partial_down_a_chain() {
    let cold = Cold::new("r3fix-layout-chain", &r3fix("layout_chain.so"));
    let rows = sweep_export(&cold, "store", "rows.tsv", true);
    for address in ["0x1110", "0x1120", "0x1130"] {
        let row = rows.iter().find(|row| row.0 == address).unwrap();
        assert!(
            row.2
                .contains("/* assumed: only the layout shows the call does not return */"),
            "{address}: {}",
            row.2
        );
        assert!(
            !row.2.contains("/* inferred after call */"),
            "{address}: {}",
            row.2
        );
        assert_eq!(row.1, "partial", "{address}: {}", row.2);
    }
    let row = rows.iter().find(|row| row.0 == "0x1150").unwrap();
    assert_eq!(row.1, "complete", "{}", row.2);
}

/// A landing pad that goes on in another routine of its function hands
/// over the registers it changed, as one that goes on in the body does.
/// eh_arms.cpp `arms` (clang++ -O2): each handler leaves r in rbx (the
/// caught int plus 1, the caught long plus 2) and goes on through the
/// shared `__cxa_end_catch` block, after which the body returns rbx * 3;
/// `cleanup_only`'s pads keep the exception object in rbx for the shared
/// cleanup that resumes unwinding with it. g++ -O2 keeps r in a frame slot
/// that its cold part reloads into eax after `__cxa_end_catch`: the body
/// reads eax, so the exit shows the load.
#[test]
fn landing_pads_hand_over_what_they_compute_to_the_routine_they_go_on_in() {
    let cold = Cold::new("r3fix-eh-arms", &r3fix("eh_arms.so"));
    let rows = sweep_export(&cold, "store", "rows.tsv", true);
    let exits = |text: &str, exit: &str| -> Vec<String> {
        text.lines()
            .filter(|line| line.contains(exit))
            .map(str::to_owned)
            .collect()
    };
    let arms = row_text(&rows, "eh_arms.so", "0x1150");
    // The two catch handlers go on in one routine (the others, where the
    // selector matches no handler, hand over nothing).
    let shared: Vec<String> = exits(&arms, "__continue_in(landing_pad_shared_")
        .into_iter()
        .filter(|line| !line.trim_start().starts_with("if ("))
        .collect();
    assert_eq!(shared.len(), 2, "{arms}");
    assert!(shared.iter().all(|line| line.contains(" rbx = ")), "{arms}");
    assert!(
        shared.iter().any(|line| line.ends_with(" + 1)"))
            && shared.iter().any(|line| line.ends_with(" + 2)")),
        "{arms}"
    );
    let cleanup = row_text(&rows, "eh_arms.so", "0x11b0");
    let shared = exits(&cleanup, "__continue_in(landing_pad_shared_");
    assert!(!shared.is_empty(), "{cleanup}");
    assert!(
        shared.iter().all(|line| line.contains(" rbx = ")),
        "{cleanup}"
    );

    let cold = Cold::new("r3fix-eh-arms-gcc", &r3fix("eh_arms_gcc.so"));
    let rows = sweep_export(&cold, "store", "rows.tsv", true);
    let arms = row_text(&rows, "eh_arms_gcc.so", "0x1230");
    assert!(!arms.contains("no expression"), "{arms}");
    let body = exits(&arms, "__continue_in_body(0x1247)");
    assert!(!body.is_empty(), "{arms}");
    assert!(body.iter().all(|line| line.contains("rax = ")), "{arms}");
}

/// over.cpp: Dog overrides `weight`; Cat and Puppy derive from Dog and do
/// not. A call through `Animal*` may run `Dog::weight`, through every Cat
/// and Puppy, whether or not Dog's own table is in the image (clang++
/// emits none, g++ does); Cat and Puppy override nothing. Robot overrides
/// `Named::name` through its secondary base, which the class layer does
/// not follow: the note on a call through `Named*` says so.
#[test]
fn overriders_are_listed_through_classes_without_tables_and_say_what_is_not_followed() {
    for (file, weight, name) in [
        ("over.so", "0x2190", "0x21a0"),
        ("over_gcc.so", "0x2240", "0x2260"),
    ] {
        let cold = Cold::new(&format!("r3fix-{file}"), &r3fix(file));
        let rows = sweep_export_with(&cold, "store", "rows.tsv", &[]);
        let text = row_text(&rows, file, weight);
        let line = text
            .lines()
            .find(|line| line.contains("// virtual"))
            .unwrap_or_else(|| panic!("{file}: {text}"));
        assert!(line.contains("overridden in Dog"), "{file}: {text}");
        assert!(
            !line.contains("Cat") && !line.contains("Puppy"),
            "{file}: {text}"
        );
        let text = row_text(&rows, file, name);
        assert!(
            text.contains("classes deriving through other bases may override it (not followed)"),
            "{file}: {text}"
        );
    }
}

/// Every text view of a partial function says why it is partial, first:
/// the default `decompile --text` and a default sweep row as the quiet
/// view does. A complete function has no such line.
#[test]
fn the_default_text_of_a_partial_function_starts_with_its_reason() {
    let cold = Cold::new("r3fix-partial-line", &r3fix("layout_chain.so"));
    let text = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_zword"))
            .args(["decompile", "--text", "--store"])
            .arg(cold.store("store"))
            .arg(cold.path.as_str())
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let default = text(&["0x1110"]);
    let quiet = text(&["0x1110", "--quiet"]);
    let first = quiet.lines().next().unwrap();
    assert!(first.starts_with("// partial: "), "{quiet}");
    assert_eq!(default.lines().next(), Some(first), "{default}");
    assert!(!text(&["0x1150"]).contains("// partial:"));
    let rows = sweep_export_with(&cold, "export", "rows.tsv", &[]);
    let row = row_text(&rows, "layout_chain.so", "0x1110");
    assert_eq!(row.lines().next(), Some(first), "{row}");
}

/// A decompile by path finds a PE's matching PDB beside it and reports it,
/// and loads it only when asked (`--pdb`): an answer never changes what a
/// later sweep row of the image prints, so the same sweep export gives the
/// same rows before and after a decompile, and changes only after `--pdb`.
#[test]
fn a_decompile_loads_the_pdb_beside_its_input_only_when_asked() {
    let pdb = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/types/pdb");
    let cold = Cold::new(
        "onecall-pdb-on-request",
        &fs::read(pdb.join("t64.exe")).unwrap(),
    );
    fs::copy(
        pdb.join("t64.pdb"),
        Path::new(&cold.path).with_file_name("t64.pdb"),
    )
    .unwrap();
    let before = sweep_export_with(&cold, "store", "before.tsv", &[]);
    let store = cold.store("store");
    // `helper` (named by the PDB only).
    let found = ok(&store, &["decompile", &cold.path, "0x1400011c0"]);
    assert_eq!(found["pdb"]["state"], "matched", "{found}");
    assert!(
        !found["pseudocode"]
            .as_str()
            .unwrap()
            .contains("struct Node"),
        "{found}"
    );
    assert_eq!(sweep_export_with(&cold, "store", "after.tsv", &[]), before);
    let loaded = ok(&store, &["decompile", &cold.path, "0x1400011c0", "--pdb"]);
    assert_eq!(loaded["pdb"]["state"], "loaded", "{loaded}");
    assert!(
        loaded["pseudocode"]
            .as_str()
            .unwrap()
            .contains("int __cdecl helper(int x, struct Node *n)"),
        "{loaded}"
    );
    assert_ne!(sweep_export_with(&cold, "store", "loaded.tsv", &[]), before);
}

/// The registers an exit hands over are one parallel assignment: printed
/// so that reading them in order gives the same, a register assigned only
/// after every entry that reads what it held. What a call left in rax is
/// not listed when the callee returns nothing (`__cxa_end_catch`, an
/// imported destructor), and no such call's result is assigned.
/// eh_result.cpp `callres` (clang++ -O2): each pad keeps the exception
/// object in rbx and goes on with f's result in rax; the shared block
/// moves that result into rbx before `__cxa_end_catch`, and the body
/// returns rbx * 3.
#[test]
fn handover_lists_read_in_order_and_leave_out_void_results() {
    fn check(file: &str, text: &str) {
        for line in text.lines().filter(|line| line.contains("__continue_in")) {
            let Some((_, list)) = line.split_once(" // ") else {
                continue;
            };
            let list = list.split("; ").next().unwrap();
            let entries: Vec<(&str, &str)> = list
                .split(", ")
                .filter_map(|entry| entry.split_once(" = "))
                .collect();
            for (index, (_, value)) in entries.iter().enumerate() {
                for (root, _) in &entries[..index] {
                    let reads = value
                        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                        .any(|word| word == *root);
                    assert!(!reads, "{file}: {line}\n{text}");
                }
            }
        }
        for line in text.lines() {
            let assigned = line.split_once(" = ").map(|(_, value)| value);
            let void_call = |value: &str| {
                let callee = value.split('(').next().unwrap_or("");
                callee == "__cxa_end_catch"
                    || callee.contains("Guard")
                        && (callee.contains('~') || callee.contains("GuardD"))
            };
            assert!(!assigned.is_some_and(void_call), "{file}: {line}\n{text}");
        }
    }
    let cold = Cold::new("r3fix-eh-result", &r3fix("eh_result.so"));
    let rows = sweep_export(&cold, "store", "rows.tsv", true);
    let callres = row_text(&rows, "eh_result.so", "0x1150");
    check("eh_result.so", &callres);
    let pads: Vec<&str> = callres
        .lines()
        .filter(|line| line.contains("__continue_in(landing_pad_shared_11a0)"))
        .collect();
    assert_eq!(pads.len(), 2, "{callres}");
    assert!(
        pads.iter()
            .all(|line| line.contains("// rbx = rax, rax = ")),
        "{callres}"
    );
    let body: Vec<&str> = callres
        .lines()
        .filter(|line| line.contains("__continue_in_body(0x1169)"))
        .collect();
    assert!(!body.is_empty(), "{callres}");
    assert!(
        body.iter()
            .all(|line| line.contains(" rbx = ") && !line.contains("rax = ")),
        "{callres}"
    );
    let cold = Cold::new("r3fix-eh-arms-order", &r3fix("eh_arms.so"));
    let rows = sweep_export(&cold, "store", "rows.tsv", true);
    for address in ["0x1150", "0x11b0"] {
        check("eh_arms.so", &row_text(&rows, "eh_arms.so", address));
    }
}

/// many.cpp: twenty classes override `Base::f`, more than the class layer
/// lists for one call. The note says how many it lists at least, not an
/// exact count, and the answer marks the list incomplete.
#[test]
fn a_cut_overrider_list_says_at_least_how_many_more() {
    let cold = Cold::new("r3fix-many-overriders", &r3fix("many.so"));
    let store = cold.store("store");
    let answer = ok(&store, &["decompile", &cold.path, "0x3300"]);
    let text = answer["pseudocode"].as_str().unwrap();
    let line = text
        .lines()
        .find(|line| line.contains("// virtual"))
        .unwrap_or_else(|| panic!("{text}"));
    assert!(line.contains("overridden in D"), "{text}");
    assert!(line.contains(" and at least 13 more"), "{text}");
    let json = answer.to_string();
    assert!(json.contains("\"overriders_more\":true"), "{answer}");
    assert!(json.contains("\"overriders_incomplete\":true"), "{answer}");
}

/// budget.cpp: the class layer of a function whose signature its own
/// mangled name gives is still left out while the reference index is
/// being built, and the text says so on every such answer.
#[test]
fn the_text_says_the_class_layer_is_left_out_also_for_a_mangled_function() {
    let cold = Cold::new("r3fix-budget-mangled", &r3fix("budget.so"));
    let store = cold.store("store");
    let notice = "// classes: left out (the reference index was not built within the time budget";
    let mut left_out = 0;
    let finished = loop {
        assert!(left_out < 12, "preparation must finish");
        let output = Command::new(env!("CARGO_BIN_EXE_zword"))
            .args([
                "decompile",
                cold.path.as_str(),
                "_Z11call_weightP6Animal",
                "--budget-ms",
                "0",
                "--text",
                "--store",
            ])
            .arg(&store)
            .output()
            .unwrap();
        assert!(output.status.success());
        let text = String::from_utf8(output.stdout).unwrap();
        if text.trim_start().starts_with('{') {
            continue;
        }
        if text.contains("// virtual") {
            assert!(!text.contains(notice), "{text}");
            break text;
        }
        assert!(text.starts_with(notice), "{text}");
        left_out += 1;
    };
    assert!(left_out > 0, "{finished}");
}

/// `--evidence` answers keep one row per stored line; a partial function's
/// `// partial:` line, which every text view starts with, is `partial_line`.
#[test]
fn evidence_answers_carry_the_partial_line() {
    let cold = Cold::new("r3fix-evidence-partial", &r3fix("layout_chain.so"));
    let store = cold.store("store");
    let answer = ok(&store, &["decompile", &cold.path, "0x1110", "--evidence"]);
    let text = ok(&store, &["decompile", &cold.path, "0x1110"]);
    let first = text["pseudocode"].as_str().unwrap().lines().next().unwrap();
    assert!(first.starts_with("// partial: "), "{text}");
    assert_eq!(answer["partial_line"], first, "{answer}");
    assert!(answer["lines"].is_array(), "{answer}");
    let complete = ok(&store, &["decompile", &cold.path, "0x1150", "--evidence"]);
    assert!(complete.get("partial_line").is_none(), "{complete}");
}

/// pdb_rec.c (zig cc -O1, PDB beside the DLL): `back` reads
/// `(r - 1)->b + r[-2].a`, 12 and 32 bytes before `r`, which the text
/// indexes as `uint32_t` elements. With the PDB's `struct Rec *r` (16
/// bytes) the indexes are cast back to that element, parenthesised, so C
/// does not step by the structure; byte arithmetic in `fill` is cast to
/// the integer the text computes with.
#[test]
fn a_pdb_typed_pointer_is_indexed_by_the_element_the_text_steps_by() {
    let cold = Cold::new("r3fix-pdb-rec", &r3fix("pdb_rec.dll"));
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/r3fix/pdb_rec.pdb"),
        Path::new(&cold.path).with_file_name("pdb_rec.pdb"),
    )
    .unwrap();
    let store = cold.store("store");
    let text = |name: &str| {
        let answer = ok(&store, &["decompile", &cold.path, name, "--pdb"]);
        answer["pseudocode"].as_str().unwrap().to_owned()
    };
    let back = text("back");
    assert!(back.contains("back(struct Rec *r)"), "{back}");
    assert!(
        back.contains("return ((uint32_t *)r)[-8] + ((uint32_t *)r)[-3];"),
        "{back}"
    );
    let fill = text("fill");
    assert!(fill.contains("(uint64_t)r + "), "{fill}");
    assert!(!fill.contains("(r + "), "{fill}");
}

/// `tests/fixtures/difftest/masked.c`: a switch on `x & (2^k - 1)` that
/// clang dispatches through a table with no range check prints as a switch
/// on the masked value with a case for each value the mask leaves (here
/// the same text on ELF and PE); a mask that leaves values the table does
/// not cover keeps its guard.
#[test]
fn mask_bounded_dispatches_print_as_switches() {
    for (file, x) in [("masked.O2.elf", "rdi"), ("masked.O2.dll", "rcx")] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/difftest")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-masked-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        let text = |name: &str| {
            let row = rows
                .iter()
                .find(|row| row.2.contains(&format!(" {name}(")))
                .unwrap_or_else(|| panic!("{file}: no {name}"));
            assert_eq!(row.1, "complete", "{file} {name}: {}", row.2);
            assert!(!row.2.contains("__jump"), "{file} {name}: {}", row.2);
            row.2.clone()
        };
        let pick8 = text("ms_pick8");
        assert!(
            pick8.contains(&format!("switch ({x} & 7) {{")),
            "{file}: {pick8}"
        );
        assert!(
            pick8.contains("case 7:") && !pick8.contains("default:"),
            "{file}: {pick8}"
        );
        let pick4 = text("ms_pick4");
        assert!(
            pick4.contains(&format!("switch ({x} & 3) {{")),
            "{file}: {pick4}"
        );
        let shifted = text("ms_pick16_shifted");
        assert!(
            shifted.contains(&format!("switch (((uint32_t){x} >> 4) & 0xf) {{"))
                && shifted.contains("case 0xf:"),
            "{file}: {shifted}"
        );
        let looped = text("ms_loop");
        assert_eq!(looped.matches("switch (").count(), 2, "{file}: {looped}");
        let sparse = text("ms_sparse_mask");
        assert!(sparse.contains("default:"), "{file}: {sparse}");
    }
}

/// `tests/fixtures/difftest/atomics.c`: each x86 locked read-modify-write
/// and memory exchange prints as the builtin of the image's compiler on
/// the destination's address (GNU C on ELF, the Microsoft intrinsics on
/// PE, the address cast to the intrinsic's pointer type), its old value
/// assigned where the text reads it, and what the text computes from the
/// old value after the operation.
#[test]
fn locked_instructions_print_as_atomic_builtins() {
    for (file, pe) in [("atomics.O2.elf", false), ("atomics.O2.dll", true)] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/difftest")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-atomics-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        let text = |name: &str| {
            let row = rows
                .iter()
                .find(|row| row.2.contains(&format!(" {name}(")))
                .unwrap_or_else(|| panic!("{file}: no {name}"));
            assert_eq!(row.1, "complete", "{file} {name}: {}", row.2);
            row.2.clone()
        };
        for (name, gnu, microsoft) in [
            (
                "at_add",
                "= __atomic_fetch_add(&",
                "= _InterlockedExchangeAdd((long volatile *)&",
            ),
            (
                "at_inc",
                "    __atomic_fetch_add(&",
                "    _InterlockedExchangeAdd((long volatile *)&",
            ),
            (
                "at_sub64",
                "= __atomic_fetch_add(&",
                "= _InterlockedExchangeAdd64((long long volatile *)&",
            ),
            (
                "at_or",
                "    __atomic_fetch_or(&",
                "    _InterlockedOr((long volatile *)&",
            ),
            (
                "at_and16",
                "    __atomic_fetch_and(&",
                "    _InterlockedAnd16((short volatile *)&",
            ),
            (
                "at_xchg",
                "= __atomic_exchange_n(&",
                "= _InterlockedExchange64((long long volatile *)&",
            ),
            (
                "at_store",
                "    __atomic_store_n(&",
                "    _InterlockedExchange8((char volatile *)&",
            ),
            (
                "at_cas",
                "= __sync_val_compare_and_swap(&",
                "= _InterlockedCompareExchange((long volatile *)&",
            ),
            (
                "at_cas_loop",
                "= __sync_val_compare_and_swap(&",
                "= _InterlockedCompareExchange((long volatile *)&",
            ),
            (
                "at_fence",
                "    __atomic_thread_fence(__ATOMIC_SEQ_CST);",
                "    __faststorefence();",
            ),
        ] {
            let text = text(name);
            let expected = if pe { microsoft } else { gnu };
            assert!(text.contains(expected), "{file} {name}: {text}");
            // The GNU builtins are generic: an ELF text casts nothing.
            assert!(pe || !text.contains("volatile *"), "{file} {name}: {text}");
        }
        // The comparison of the old value with the expected one follows
        // the operation that gives the old value.
        let cas = text("at_cas");
        let operation = cas
            .find(if pe {
                "_InterlockedCompareExchange("
            } else {
                "__sync_val_compare_and_swap("
            })
            .unwrap();
        assert!(
            cas.find(" == ").is_some_and(|compare| compare > operation),
            "{file}: {cas}"
        );
    }
}

/// `tests/fixtures/difftest/fences.c`: an MFENCE, LFENCE or SFENCE prints
/// as the builtin of the image's compiler (the sequentially consistent
/// thread fence for MFENCE on ELF, the SSE intrinsics otherwise), between
/// the memory accesses it orders.
#[test]
fn explicit_fences_print_as_builtins() {
    for (file, pe) in [
        ("fences.O2.elf", false),
        ("fences.gO2.elf", false),
        ("fences.O2.dll", true),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/difftest")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-fences-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        let text = |name: &str| {
            let row = rows
                .iter()
                .find(|row| row.2.contains(&format!(" {name}(")))
                .unwrap_or_else(|| panic!("{file}: no {name}"));
            assert_eq!(row.1, "complete", "{file} {name}: {}", row.2);
            row.2.clone()
        };
        let mfence = if pe {
            "    _mm_mfence();"
        } else {
            "    __atomic_thread_fence(__ATOMIC_SEQ_CST);"
        };
        // Each fence lies after the access before it in the source and
        // before the one after it.
        for (name, fence, before, after) in [
            ("f_mfence", mfence, "field_0 = ", "field_8"),
            ("f_lfence", "    _mm_lfence();", "field_0", "field_8"),
            (
                "f_sfence",
                "    _mm_sfence();",
                "field_0 = ",
                "field_10 = 1",
            ),
        ] {
            let text = text(name);
            let at = text
                .find(fence)
                .unwrap_or_else(|| panic!("{file} {name}: {text}"));
            assert_eq!(text.matches(fence).count(), 1, "{file} {name}: {text}");
            assert!(
                text.find(before).is_some_and(|access| access < at),
                "{file} {name}: {text}"
            );
            assert!(
                text.rfind(after).is_some_and(|access| access > at),
                "{file} {name}: {text}"
            );
        }
        // The thread fence prints as the builtin of the instruction the
        // compiler chose. A locked OR of zero at the stack pointer writes
        // back what the slot holds: the return address (GCC's fence at
        // entry) still returns, and a saved RBP (clang's after its push)
        // is still a hidden save. A fence in a loop is kept.
        let seq_cst = text("f_seq_cst");
        assert!(
            seq_cst.contains(mfence) || pe && seq_cst.contains("    __faststorefence();"),
            "{file}: {seq_cst}"
        );
        assert!(!seq_cst.contains("rsp"), "{file}: {seq_cst}");
        let poll = text("f_poll");
        assert!(poll.contains("_mm_lfence();"), "{file}: {poll}");
    }
}

/// `tests/fixtures/difftest/atomicuse.c`: where an atomic operation's
/// new value or the flags of its result feed later code, the operation's
/// result (the old value) is assigned and those readers compute from it:
/// no builtin stands as a bare statement with the destination read again
/// after it.
#[test]
fn an_atomic_operations_later_readers_take_its_result() {
    for file in ["atomicuse.O2.elf", "atomicuse.gO2.elf", "atomicuse.O2.dll"] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/difftest")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-atomicuse-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        for name in [
            "x_new", "f_add8z", "f_addovf", "f_decneg", "f_subneg", "f_xorneg",
        ] {
            let row = rows
                .iter()
                .find(|row| row.2.contains(&format!(" {name}(")))
                .unwrap_or_else(|| panic!("{file}: no {name}"));
            for line in row.2.lines() {
                let builtin = [
                    "__atomic_fetch_",
                    "_InterlockedExchangeAdd",
                    "_InterlockedXor",
                ]
                .iter()
                .find_map(|name| line.find(name));
                if let Some(at) = builtin {
                    assert!(
                        line[..at].contains(" = "),
                        "{file} {name}: the result is dropped: {}",
                        row.2
                    );
                }
            }
        }
    }
}

/// `tests/fixtures/passthrough` (see its README): a call of a function
/// with no known prototype, past whose shown arguments an integer argument
/// register still holds what the caller received, says the call may take
/// it: the text cannot show whether the callee reads it.
#[test]
fn a_call_that_may_take_a_received_integer_argument_says_so() {
    let bytes =
        fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/passthrough/ifn.so"))
            .unwrap();
    let cold = Cold::new("onecall-passthrough-ifn", &bytes);
    let rows = sweep_export(&cold, "store", "rows.tsv", true);
    for name in ["p_ifn", "p_ifn_cmp"] {
        let row = rows
            .iter()
            .find(|row| row.2.contains(&format!(" {name}(")))
            .unwrap_or_else(|| panic!("no {name}"));
        // XMM0 is untouched too: one line says both.
        assert!(
            row.2.contains(
                "a call of a function with no known prototype may also take arguments this function received"
            ),
            "{name}: {}",
            row.2
        );
    }
}

/// `tests/fixtures/passthrough` stub and tramp.so (see the README): a call through
/// code of the image that jumps on through a pointer (an IPLT entry of an
/// indirect function, a trampoline, directly or through the PLT) takes what its destination takes,
/// which is not known: past the arguments shown, an argument register
/// still holding what the caller received may be one, and the text says
/// so.
#[test]
fn a_call_through_a_stub_that_jumps_on_says_what_it_may_take() {
    for (file, names) in [
        ("stub", &["p_iplt", "p_tramp"][..]),
        ("tramp.so", &["p_plt_tramp"][..]),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/passthrough")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-passthrough-{file}"), &bytes);
        let rows = sweep_export(&cold, "store", "rows.tsv", true);
        for name in names {
            let row = rows
                .iter()
                .find(|row| row.2.contains(&format!(" {name}(")))
                .unwrap_or_else(|| panic!("{file}: no {name}"));
            assert!(
                row.2.contains(
                    "a call of a function with no known prototype may also take arguments this function received"
                ),
                "{file} {name}: {}",
                row.2
            );
        }
    }
}

/// `tests/fixtures/stack_probe` (see its README): a frame of a page or
/// more allocated through the Microsoft x64 stack probe is a fixed frame,
/// the probe and the stack-cookie check are named from their code, and the
/// check is left out as any cookie check is; through a routine that only
/// resembles the probe, RAX after the call is the callee's, and the frame's
/// bottom is not known.
#[test]
fn the_msvc_stack_probe_makes_a_fixed_frame() {
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/stack_probe/probe.dll"),
    )
    .unwrap();
    let cold = Cold::new("onecall-stack-probe", &bytes);
    let rows = sweep_export(&cold, "store", "rows.tsv", true);
    let big = complete_row(&rows, "probe.dll", "0x180001000");
    assert!(big.contains("    __chkstk();\n"), "{big}");
    assert!(big.contains("sub_180001150(rsp - 0x2018, rcx)"), "{big}");
    assert!(
        big.contains("the stack cookie is intact: 1 check and its store not shown"),
        "{big}"
    );
    let near = complete_row(&rows, "probe.dll", "0x18000104c");
    assert!(near.contains("sub_1800010d0(rax=0x2030)"), "{near}");
    assert!(!near.contains("__chkstk"), "{near}");
    let probe = complete_row(&rows, "probe.dll", "0x180001080");
    assert!(probe.contains("// name: __chkstk (inferred)\n"), "{probe}");
    let near_probe = complete_row(&rows, "probe.dll", "0x1800010d0");
    assert!(!near_probe.contains("// name:"), "{near_probe}");
    let check = complete_row(&rows, "probe.dll", "0x180001130");
    assert!(
        check.contains("// name: __security_check_cookie (inferred)\n"),
        "{check}"
    );
    // The same body comparing another global than the load
    // configuration's cookie is not named.
    let other = complete_row(&rows, "probe.dll", "0x180001240");
    assert!(!other.contains("// name:"), "{other}");
    let readable = sweep_export_with(
        &cold,
        "store-readable",
        "readable.tsv",
        &["--no-annotations", "--readable"],
    );
    let big = complete_row(&readable, "probe.dll", "0x180001000");
    assert!(
        big.contains("    uint8_t local_2018[0x2000] __attribute__((aligned(16))) /*~*/; /*~ its size is not proven */\n"),
        "{big}"
    );
    let near = complete_row(&readable, "probe.dll", "0x18000104c");
    assert!(!near.contains("struct frame_"), "{near}");
}

/// `tests/fixtures/difftest/stack.c` item 18: `mov eax, 8; call f; sub rsp,
/// rax` where `f` returns 0x40 allocates 0x40 bytes; the frame's bottom is
/// not known there, so the readable text guesses no frame structure.
#[test]
fn a_call_that_is_no_stack_probe_leaves_the_frame_bottom_unknown() {
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/difftest/stack.O1.elf"),
    )
    .unwrap();
    let cold = Cold::new("onecall-fake-probe", &bytes);
    let readable = sweep_export_with(
        &cold,
        "store-readable",
        "readable.tsv",
        &["--no-annotations", "--readable"],
    );
    // The function is written in assembly with no symbol type: it is
    // found by the allocation it makes.
    let row = readable
        .iter()
        .find(|row| row.2.contains("(rsp - 0x18 - sc_ret64(?))"))
        .expect("sc_fake_probe");
    assert!(!row.2.contains("struct frame_"), "{}", row.2);
    assert!(row.2.contains("sc_below(v1 + 2"), "{}", row.2);
}

/// `tests/fixtures/mingw_probe`: the MinGW and compiler-rt stack probe,
/// `___chkstk_ms`, recognised by its body, hands back every register, so
/// `sub rsp, rax` after it lowers the stack by the frame size the
/// variadic `say` put in RAX: a fixed frame, not one less the call's
/// result.
#[test]
fn the_mingw_stack_probe_makes_a_fixed_frame() {
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mingw_probe/probe.dll"),
    )
    .unwrap();
    let cold = Cold::new("onecall-mingw-probe", &bytes);
    let rows = sweep_export(&cold, "store", "rows.tsv", true);
    let say = rows
        .iter()
        .find(|row| row.2.contains(" say("))
        .expect("say");
    assert!(say.2.contains("___chkstk_ms("), "{}", say.2);
    assert!(!say.2.contains("- ___chkstk_ms("), "{}", say.2);
    assert!(!say.2.contains("sub_1800010d8("), "{}", say.2);
    // The buffer handed on is at a fixed place in the frame.
    assert!(say.2.contains("vformat(rsp - 0x2018, 0x2000"), "{}", say.2);
}

/// A guarded dispatch that stores a register in its dispatch block (the
/// zero-extended index with a 64- or 32-bit store, or the table base)
/// still reads as a switch: a store writes no register.
#[test]
fn a_store_in_the_dispatch_block_keeps_the_switch() {
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/switch_spill/spill.so"),
    )
    .unwrap();
    let cold = Cold::new("onecall-switch-spill", &bytes);
    let rows = sweep_export(&cold, "store", "rows.tsv", true);
    for name in ["spill_index", "spill_base", "spill_index32"] {
        let row = rows
            .iter()
            .find(|row| row.2.contains(&format!(" {name}(")))
            .unwrap_or_else(|| panic!("no {name}"));
        assert_eq!(row.1, "complete", "{name}: {}", row.2);
        assert!(!row.2.contains("__jump"), "{name}: {}", row.2);
        assert!(row.2.contains("switch ("), "{name}: {}", row.2);
        assert!(
            row.2.contains("case 6:") && !row.2.contains("case 7:"),
            "{name}: {}",
            row.2
        );
    }
}

/// `tests/fixtures/vptr_fields` (see its README): the vtable pointers a
/// class's tables place, at its start and at a non-virtual base, are
/// proven fields of its structure where the image proves the tables (an
/// MSVC complete object locator, an ELF `_ZTV` symbol), or proven given
/// an annotated `_ZTV` size; one in a virtual base (placed elsewhere in a
/// derived class) is not laid out, and without RTTI, or in a stripped ELF
/// image without sizes, nothing is proven.
#[test]
fn rtti_proves_vtable_pointer_fields() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/vptr_fields");
    let field = |offset: u64| {
        if offset == 0 {
            "vftable".to_owned()
        } else {
            format!("vftable_{offset:x}")
        }
    };
    let header_of = |file: &str, import: Option<&str>| {
        let bytes = fs::read(dir.join(file)).unwrap();
        let cold = Cold::new(
            &format!("onecall-vptr-fields-{file}-{}", import.is_some()),
            &bytes,
        );
        if let Some(list) = import {
            let list = dir.join(list);
            let imported = ok(
                &cold.store("store"),
                &[
                    "interop-import",
                    cold.path.as_str(),
                    list.to_str().unwrap(),
                    "--format",
                    "nm",
                ],
            );
            assert_eq!(imported["status"], "applied", "{imported}");
        }
        sweep_export_with(&cold, "store", "rows.tsv", &[]);
        fs::read_to_string(cold.store("rows.tsv.classes.h")).unwrap()
    };
    let block = |file: &str, header: &str, class: &str| {
        let start = header
            .find(&format!("struct Class_{class} {{\n"))
            .unwrap_or_else(|| panic!("{file}: no {class} in {header}"));
        let end = start + header[start..].find("\n};").unwrap();
        header[start..end].to_owned()
    };
    for (file, import) in [
        ("vptrs-symbols.so", None),
        ("vptrs.dll", None),
        ("vptrs.so", Some("vptrs-vtables.nm")),
    ] {
        let header = header_of(file, import);
        let given = if import.is_some() {
            " given annotation import:symbols:"
        } else {
            ":"
        };
        let proven = |class: &str, offset: u64| {
            format!("{};  // vtable pointer (proven{given}", field(offset))
                + &if import.is_some() {
                    String::new()
                } else {
                    format!(" the RTTI of {class} places one at {offset:#x})\n")
                }
        };
        let c = block(file, &header, "C");
        assert!(c.contains(&proven("C", 0)), "{file}: {c}");
        assert!(c.contains(&proven("C", 0x10)), "{file}: {c}");
        if import.is_some() {
            assert!(
                c.contains("the RTTI of C places one at 0x10)\n"),
                "{file}: {c}"
            );
        }
        // W (ELF) or X, derived from W (PE): V is a virtual base, whose
        // vtable pointer is at no fixed offset.
        let derived = if file.ends_with(".so") { "W" } else { "X" };
        let w = block(file, &header, derived);
        assert_eq!(w.matches("(proven").count(), 1, "{file}: {w}");
        assert!(w.contains(&proven(derived, 0)), "{file}: {w}");
        if file.ends_with(".so") {
            assert!(
                header.contains("virtual bases not laid out: V)"),
                "{file}: {header}"
            );
        }
    }
    // The same store exported without annotations: nothing rests on the
    // imported sizes, in the rows or in the header beside them.
    {
        let bytes = fs::read(dir.join("vptrs.so")).unwrap();
        let cold = Cold::new("onecall-vptr-fields-no-annotations", &bytes);
        let list = dir.join("vptrs-vtables.nm");
        let imported = ok(
            &cold.store("store"),
            &[
                "interop-import",
                cold.path.as_str(),
                list.to_str().unwrap(),
                "--format",
                "nm",
            ],
        );
        assert_eq!(imported["status"], "applied", "{imported}");
        sweep_export_with(&cold, "store", "rows.tsv", &[]);
        let header = fs::read_to_string(cold.store("rows.tsv.classes.h")).unwrap();
        assert!(
            header.contains("(proven given annotation import:symbols:"),
            "{header}"
        );
        let rows = sweep_export_with(&cold, "store", "plain.tsv", &["--no-annotations"]);
        let header = fs::read_to_string(cold.store("plain.tsv.classes.h")).unwrap();
        assert!(header.contains("struct Class_C {"), "{header}");
        assert!(!header.contains("(proven"), "{header}");
        assert!(!header.contains("import:symbols"), "{header}");
        assert!(
            rows.iter().all(|row| !row.2.contains("(proven")),
            "{rows:?}"
        );
    }
    // Stripped, without the sizes: the tables' headers may be other data.
    let header = header_of("vptrs.so", None);
    assert!(header.contains("struct Class_C {"), "{header}");
    assert!(!header.contains("(proven"), "{header}");
    // Data shaped like table headers (a `type_info` list naming a class
    // with no vtable after a zero word, and a header of R for its plain
    // base at 0x10 after R's table) proves no vtable pointer, though the
    // tables in the `_ZTV` symbols do.
    let header = {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/vtable_groups/fakebase-tilist-symbols.so"),
        )
        .unwrap();
        let cold = Cold::new("onecall-vptr-fields-tilist", &bytes);
        sweep_export_with(&cold, "store", "rows.tsv", &[]);
        fs::read_to_string(cold.store("rows.tsv.classes.h")).unwrap()
    };
    let r = block("fakebase-tilist-symbols.so", &header, "R");
    assert!(
        r.contains("void *vftable;  // vtable pointer (proven: the RTTI of R places one at 0x0)\n"),
        "{r}"
    );
    assert!(r.contains("void *vftable_10;\n"), "{r}");
    let p = block("fakebase-tilist-symbols.so", &header, "P");
    assert!(!p.contains("(proven"), "{p}");
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/vptr_fields/vptrs-nortti.so"),
    )
    .unwrap();
    let cold = Cold::new("onecall-vptr-fields-nortti", &bytes);
    let rows = sweep_export_with(&cold, "store", "rows.tsv", &[]);
    assert!(rows.iter().all(|row| !row.2.contains("(proven: the RTTI")));
    if let Ok(header) = fs::read_to_string(cold.store("rows.tsv.classes.h")) {
        assert!(!header.contains("(proven"), "{header}");
    }
}

/// `tests/fixtures/partial_write/part.dll` (see its README): `i_dec16`
/// writes AX and reads only AX again, so the caller's RAX reaches nothing
/// it computes. Before, the merge `(rax & 0xffffffffffff0000) | v1` was
/// printed and the text read a register the function never received. A
/// register whose bits are read, `x_16`'s second argument, stays.
#[test]
fn a_register_only_partly_written_and_read_in_that_part_is_not_read_whole() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/partial_write/part.dll");
    let cold = Cold::new("onecall-partial-write", &fs::read(path).unwrap());
    let text = |function: &str| {
        let answer = cold.cold("decompile", &[function, "--no-pdb"]);
        settled(&answer);
        answer["pseudocode"].as_str().unwrap().to_owned()
    };
    let dec = text("i_dec16");
    assert!(!dec.contains("rax"), "{dec}");
    assert!(
        dec.contains("_InterlockedExchangeAdd16((short volatile *)&*rcx, 0xffff)"),
        "{dec}"
    );
    let exchange = text("x_16");
    assert!(
        exchange.contains("uint64_t x_16(uint16_t *rcx, uint16_t rdx) {"),
        "{exchange}"
    );
    assert!(
        exchange.contains("_InterlockedExchange16((short volatile *)&rcx[2], rdx)"),
        "{exchange}"
    );
}

/// `tests/fixtures/undeclared` (see its README): a part of another
/// function is entered with the direction flag the code before it left,
/// not under the convention. `backward` sets the flag and jumps to its
/// chained piece, whose `rep stosb` fills backward: the piece prints the
/// string intrinsic with the flag as an operand, not a forward `memset`.
/// `forward`'s piece clears the flag first, so its fill is a `memset`.
#[test]
fn a_string_instruction_in_a_part_runs_in_the_direction_the_code_before_it_left() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/undeclared");
    let cold = Cold::new(
        "onecall-undeclared-direction",
        &fs::read(dir.join("frag.dll")).unwrap(),
    );
    let rows = sweep_export_with(&cold, "store", "rows.tsv", &[]);
    let text_of = |start: &str| {
        rows.iter()
            .map(|(_, _, text, _)| text.as_str())
            .find(|text| text.starts_with(start))
            .unwrap_or_else(|| panic!("{start}: {rows:?}"))
            .to_owned()
    };
    let backward = text_of("// part of backward: chained unwind record");
    assert!(!backward.contains("memset("), "{backward}");
    assert!(backward.contains("df=df"), "{backward}");
    assert!(!backward.contains("df is clear at entry"), "{backward}");
    let forward = text_of("// part of forward: chained unwind record");
    assert!(forward.contains("memset("), "{forward}");
    assert!(!forward.contains("df="), "{forward}");
}

/// `tests/fixtures/undeclared` (see its README): every register a text
/// reads as it was entered with is declared. A part of another function (a
/// PE chained-unwind piece, an ELF cold part) says, as a landing pad's
/// routine does, that the registers it reads before writing hold what the
/// code before it left. A routine that reads a register no parameter
/// carries says so in its `// assumes:` line. One that reads only its
/// parameters, and a landing pad's routine, which its note describes, get
/// no such clause.
#[test]
fn every_register_a_text_reads_as_it_was_entered_with_is_declared() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/undeclared");
    let declared = "// inferred: registers it reads before writing hold what the code before \
                    it left, shown by their names; frame slots are read through the registers \
                    that address the frame\n";
    let clause = "read as the caller left";
    let text_of = |rows: &[ExportRow], start: &str| {
        rows.iter()
            .map(|(_, _, text, _)| text.as_str())
            .find(|text| text.starts_with(start) || text.contains(&format!("\n{start}")))
            .unwrap_or_else(|| panic!("{start}: {rows:?}"))
            .to_owned()
    };

    let cold = Cold::new(
        "onecall-undeclared-frag",
        &fs::read(dir.join("frag.dll")).unwrap(),
    );
    let rows = sweep_export_with(&cold, "store", "rows.tsv", &[]);
    let piece = text_of(&rows, "// part of parent: chained unwind record");
    assert!(
        piece.starts_with(&format!(
            "// part of parent: chained unwind record (observed)\n{declared}"
        )),
        "{piece}"
    );
    assert!(piece.contains("*(uint32_t*)(rbx + 8) = 7;"), "{piece}");
    assert!(!piece.contains(clause), "{piece}");
    let capture = text_of(&rows, "void capture(");
    assert!(
        capture.contains(
            "\n// assumes: rbx, rbp read as the caller left them; no parameter carries them\n\
             void capture("
        ),
        "{capture}"
    );
    let plain = text_of(&rows, "/*?*/ uint64_t plain(");
    assert!(!plain.contains(clause), "{plain}");
    let parent = text_of(&rows, "/*?*/ uint64_t parent(");
    assert!(!parent.contains(clause), "{parent}");
    // The flags are read as the caller left them too.
    let named = |name: &str| {
        rows.iter()
            .map(|(_, _, text, _)| text.as_str())
            .find(|text| text.contains(&format!(" {name}(")))
            .unwrap_or_else(|| panic!("{name}: {rows:?}"))
            .to_owned()
    };
    let flagged = named("flagged");
    assert!(
        flagged.contains(
            "// assumes: flags read as the caller left them; no parameter carries them\n"
        ),
        "{flagged}"
    );
    assert!(flagged.contains("(flags)"), "{flagged}");
    let compared = named("compared");
    assert!(!compared.contains(clause), "{compared}");

    let cold = Cold::new(
        "onecall-undeclared-cold",
        &fs::read(dir.join("cold.so")).unwrap(),
    );
    let rows = sweep_export_with(&cold, "store", "rows.tsv", &[]);
    let part = text_of(&rows, "// part of run_steps: cold part");
    assert!(
        part.starts_with(&format!(
            "// part of run_steps: cold part entered from its landing pads (observed)\n{declared}"
        )),
        "{part}"
    );
    assert!(
        part.contains("*(uint32_t*)rbp = *(uint32_t*)rbp - 1;"),
        "{part}"
    );
    assert!(!part.contains(clause), "{part}");
    let owner = text_of(&rows, "/*?*/ uint64_t run_steps(");
    let pad = &owner[owner.find("// landing pad ").expect(&owner)..];
    assert!(pad.contains("_Unwind_Resume(rax)"), "{owner}");
    assert!(!owner.contains(clause), "{owner}");
}

#[test]
fn a_partial_write_over_a_register_the_convention_passes_nothing_in_keeps_no_entry_bits() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/entry_merge");
    let read_as_0 = |name: &str, them: &str| {
        format!(
            "// assumes: {name} read as 0 where code writes only part of {them}: the \
             convention passes nothing in {them}\n"
        )
    };
    let text_of = |rows: &[ExportRow], name: &str| {
        rows.iter()
            .map(|(_, _, text, _)| text.as_str())
            .find(|text| text.contains(&format!(" {name}(")))
            .unwrap_or_else(|| panic!("{name}: {rows:?}"))
            .to_owned()
    };

    let cold = Cold::new(
        "onecall-entry-merge-pe",
        &fs::read(dir.join("merge.dll")).unwrap(),
    );
    let rows = sweep_export_with(&cold, "store", "rows.tsv", &[]);
    // RAX and R11 carry nothing into a function: the bits a partial write
    // keeps of them are read as 0, and the text says so once.
    for (name, register, body) in [
        ("is_five", "rax", "return rcx == 5;"),
        ("one", "rax", "return 1;"),
        ("pick", "rax", "return /*?*/ 2;"),
        ("low_byte", "r11", "*rdx = rcx;"),
    ] {
        let text = text_of(&rows, name);
        assert!(text.contains(&read_as_0(register, "it")), "{text}");
        assert!(text.contains(body), "{text}");
        assert!(!text.contains("0xffffffffffffff00"), "{text}");
    }
    // A parameter, a callee-saved register and a whole read keep what the
    // caller left.
    for (name, body) in [
        ("arg_merge", "*rdx = (rcx & 0xffffffffffffff00) | 1;"),
        ("saved_merge", "*rdx = (rbx & 0xffffffffffffff00) | 1;"),
        ("whole", "*rcx = rax;"),
    ] {
        let text = text_of(&rows, name);
        assert!(text.contains(body), "{text}");
        assert!(!text.contains("read as 0"), "{text}");
    }

    let cold = Cold::new(
        "onecall-entry-merge-sysv",
        &fs::read(dir.join("sysv.so")).unwrap(),
    );
    let rows = sweep_export_with(&cold, "store", "rows.tsv", &[]);
    let ready = text_of(&rows, "ready");
    assert!(ready.contains(&read_as_0("rax", "it")), "{ready}");
    assert!(ready.contains("return 1;"), "{ready}");
    // A variadic function's AL is what its caller passes; AL set for a
    // variadic call is what the call reads.
    let gather = text_of(&rows, "gather");
    assert!(gather.contains("(uint8_t)rax != 0"), "{gather}");
    assert!(
        gather.contains("(rax & 0xffffffffffffff00) | 1"),
        "{gather}"
    );
    assert!(!gather.contains("read as 0"), "{gather}");
    let report = text_of(&rows, "report");
    assert!(!report.contains("read as 0"), "{report}");
}

/// `tests/fixtures/entry_merge/sysv.so` (see its README): a mask of the
/// entry RAX or R11 that nothing combines with a written field is a read
/// of the entry value, not a partial write: the text keeps the read (a
/// System V variadic function's AL count, an index) and states no clause,
/// as do two masks of it combined and a merge a call reads. Before,
/// `mask_only` returned 0 and `mask_index` returned `rdi`.
#[test]
fn an_entry_value_read_through_a_mask_alone_keeps_its_read() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/entry_merge");
    let cold = Cold::new(
        "onecall-entry-merge-mask",
        &fs::read(dir.join("sysv.so")).unwrap(),
    );
    let rows = sweep_export_with(&cold, "store", "rows.tsv", &[]);
    let text_of = |name: &str| {
        rows.iter()
            .map(|(_, _, text, _)| text.as_str())
            .find(|text| text.contains(&format!(" {name}(")))
            .unwrap_or_else(|| panic!("{name}: {rows:?}"))
            .to_owned()
    };
    // Every shape is checked before any assertion fails, so a failure
    // names all the texts that read the entry value as 0.
    let mut wrong_texts = Vec::new();
    for (name, register, wrong) in [
        ("mask_only", "rax", "return 0;"),
        ("mask_index", "rax", "return rdi;"),
        ("mask_r11", "r11", "return *(uint64_t*)rdi;"),
        // Two masks of the entry value combined: nothing is written.
        ("two_masks", "rax", "= 0;"),
        // A merge made by a mask and an or that a call or a tail call
        // reads: at a System V call AL may be what the callee reads.
        ("passed_merge", "", "read as 0"),
        ("tail_merge", "", "read as 0"),
    ] {
        let text = text_of(name);
        let body = &text[text.find(&format!(" {name}(")).unwrap()..];
        if text.contains("read as 0") || text.contains(wrong) || !body.contains(register) {
            wrong_texts.push(text);
        }
    }
    assert!(wrong_texts.is_empty(), "{}", wrong_texts.join("\n\n"));
}

#[test]
fn a_register_zeroed_by_xor_on_many_paths_is_zero_on_each() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/zero_idiom");
    let cold = Cold::new(
        "onecall-zero-idiom",
        &fs::read(dir.join("zero.dll")).unwrap(),
    );
    let rows = sweep_export_with(&cold, "store", "rows.tsv", &[]);
    let fill = rows
        .iter()
        .map(|(_, _, text, _)| text.as_str())
        .find(|text| text.contains(" fill("))
        .unwrap_or_else(|| panic!("{rows:?}"));
    // Six paths, none before another, each zero R10D with
    // `xor r10d, r10d`: every one stores 0.
    for field in [
        "field_4", "field_8", "field_c", "field_10", "field_14", "field_18",
    ] {
        assert!(fill.contains(&format!("rdx->{field} = 0;")), "{fill}");
    }
    assert!(!fill.contains("r10"), "{fill}");
    // AL ^ AH reads two parts of one register, which are not equal.
    assert!(fill.contains("r9 >> 8"), "{fill}");
    assert!(!fill.contains("rdx->field_40 = 0;"), "{fill}");
}

#[test]
fn the_direction_flag_a_function_is_entered_with_is_clear_as_the_convention_requires() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/undeclared");
    let clear = "df is clear at entry, as the convention requires";
    let cold = Cold::new(
        "onecall-undeclared-direction",
        &fs::read(dir.join("frag.dll")).unwrap(),
    );
    let rows = sweep_export_with(&cold, "store", "rows.tsv", &[]);
    let text_of = |name: &str| {
        rows.iter()
            .map(|(_, _, text, _)| text.as_str())
            .find(|text| text.contains(&format!(" {name}(")))
            .unwrap_or_else(|| panic!("{name}: {rows:?}"))
            .to_owned()
    };
    // `rep stosb` with nothing setting the direction flag runs in the
    // direction the convention enters the function with: forward.
    let entered = text_of("zero_fill");
    assert!(
        entered.contains(&format!("// assumes: {clear}")),
        "{entered}"
    );
    assert!(entered.contains("memset(rcx, 0, rdx);"), "{entered}");
    assert!(!entered.contains("df="), "{entered}");
    assert!(!entered.contains("read as the caller left"), "{entered}");
    // After `cld` the flag is clear whatever it was: nothing is assumed.
    let cleared = text_of("zero_fill_cld");
    assert!(cleared.contains("memset(rcx, 0, rdx);"), "{cleared}");
    assert!(!cleared.contains(clear), "{cleared}");
    assert!(!cleared.contains("df"), "{cleared}");
}

#[test]
fn the_stack_pointer_a_text_shows_is_declared_as_the_one_it_was_entered_with() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/undeclared");
    let stack = "rsp is the stack pointer this code is entered with";
    let cold = Cold::new(
        "onecall-undeclared-stack",
        &fs::read(dir.join("frag.dll")).unwrap(),
    );
    let rows = sweep_export_with(&cold, "store", "rows.tsv", &[]);
    let text_of = |start: &str| {
        rows.iter()
            .map(|(_, _, text, _)| text.as_str())
            .find(|text| text.contains(start))
            .unwrap_or_else(|| panic!("{start}: {rows:?}"))
            .to_owned()
    };
    // `frame` stores an address in its caller's frame, which the text
    // names by the stack pointer it was entered with.
    let frame = text_of(" frame(");
    assert!(frame.contains("rsp + 8"), "{frame}");
    assert!(frame.contains(&format!("// assumes: {stack}\n")), "{frame}");
    assert!(!frame.contains("read as the caller left"), "{frame}");
    // A text that does not show the stack pointer says nothing of it.
    for name in [" plain(", " capture(", " parent("] {
        let text = text_of(name);
        assert!(!text.contains(stack), "{text}");
    }
}

/// `tests/fixtures/handon` (see its README): a register a call hands on
/// untouched to a function of the image that reads it is that call's
/// argument, directly or through a wrapper that jumps on to such a
/// function; through a wrapper that jumps on to a destination whose reads
/// are not known (an import, a pointer, a retpoline) the call says it may
/// take arguments the caller received.
#[test]
fn a_register_handed_on_to_a_known_function_is_its_argument() {
    let rows_of = |file: &str| {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/handon")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-handon-{file}"), &bytes);
        sweep_export(&cold, "store", "rows.tsv", true)
    };
    let text = |rows: &[ExportRow], file: &str, name: &str| {
        let row = rows
            .iter()
            .find(|row| {
                // The row whose header names the function, not a caller's.
                row.2.lines().any(|line| {
                    !line.starts_with(' ')
                        && line.contains(&format!(" {name}("))
                        && line.ends_with('{')
                })
            })
            .unwrap_or_else(|| panic!("{file}: no {name}"));
        assert_eq!(row.1, "complete", "{file} {name}: {}", row.2);
        row.2.clone()
    };
    let says_may_take = |text: &str| {
        text.contains("a call of a function with no known prototype may also take")
            && text.contains("arguments this function received")
    };
    let rows = rows_of("direct");
    let direct = text(&rows, "direct", "c_direct");
    assert!(direct.contains("F5(rdi + 1, rsi)"), "{direct}");
    assert!(
        direct.contains("c_direct(uint64_t rdi, uint64_t rsi)"),
        "{direct}"
    );
    let set = text(&rows, "direct", "c_set");
    assert!(set.contains("F5(rdi + 1, rdi)"), "{set}");
    for file in ["wrap.so", "wrap_noplt.so", "wrap_retp.so"] {
        let rows = rows_of(file);
        let direct = text(&rows, file, "c_direct");
        assert!(direct.contains("F4(rdi + 1, rsi)"), "{file}: {direct}");
        let set = text(&rows, file, "c_set");
        assert!(set.contains("F4(rdi + 1, rdi)"), "{file}: {set}");
        assert!(!says_may_take(&set), "{file}: {set}");
        let jump = text(&rows, file, "c_loc");
        assert!(jump.contains("g_loc(rdi + 1, rsi)"), "{file}: {jump}");
        for name in ["c_ext", "c_f3", "c_up"] {
            let text = text(&rows, file, name);
            assert!(says_may_take(&text), "{file} {name}: {text}");
        }
    }
    let rows = rows_of("pe.dll");
    let direct = text(&rows, "pe.dll", "c_direct");
    assert!(direct.contains("(rcx + 1, rdx)"), "{direct}");
    let jump = text(&rows, "pe.dll", "c_loc");
    assert!(jump.contains("(rcx + 1, rdx)"), "{jump}");
    let up = text(&rows, "pe.dll", "c_up");
    assert!(says_may_take(&up), "{up}");
}

/// `tests/fixtures/msvariadic` (see its README): a Microsoft x64 variadic
/// function spills the registers past its fixed parameters to the home
/// space for `va_start`; the spills are no reads, so a caller passes only
/// the arguments it sets, not the registers it received.
#[test]
fn a_microsoft_variadic_callee_takes_only_the_arguments_its_caller_sets() {
    let bytes =
        fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/msvariadic/va.dll"))
            .unwrap();
    let cold = Cold::new("onecall-msvariadic", &bytes);
    let rows = sweep_export(&cold, "store", "rows.tsv", true);
    let text = |name: &str| {
        let row = rows
            .iter()
            .find(|row| {
                row.2.lines().any(|line| {
                    !line.starts_with(' ')
                        && line.contains(&format!(" {name}("))
                        && line.ends_with('{')
                })
            })
            .unwrap_or_else(|| panic!("no {name}"));
        assert_eq!(row.1, "complete", "{name}: {}", row.2);
        row.2.clone()
    };
    for (name, header, call) in [
        (
            "c_one",
            "c_one(uint64_t rcx) {",
            "v_sum(1, rcx /* r8, r9? */)",
        ),
        (
            "c_two",
            "c_two(uint64_t rcx, uint64_t rdx) {",
            "v_sum(2, rcx, rdx /* r9? */)",
        ),
        (
            "c_buf",
            "c_buf(uint64_t rcx, uint64_t rdx) {",
            "v_buf(rcx, 1, rdx /* r9? */)",
        ),
        (
            "c_fixed",
            "c_fixed(uint64_t rcx) {",
            "fixed_addr(rcx, 2, 3, 4)",
        ),
    ] {
        let text = text(name);
        assert!(text.contains(header), "{text}");
        assert!(text.contains(call), "{text}");
        assert_eq!(text.contains('?'), call.contains('?'), "{text}");
    }
    // A caller passing stack arguments too: every register and stack
    // slot it set is an argument, none is dropped, and no `?` stands for
    // one it did not set. (The stack ones carry the `/*?*/` and `/*low
    // 32*/` markers of a call without a prototype.)
    let five = text("c_five");
    let call = five
        .lines()
        .find(|line| line.contains("v_sum("))
        .unwrap()
        .replace("/*?*/ ", "")
        .replace("/*low 32*/ ", "");
    assert!(
        call.contains("v_sum(5, rcx, 2, 3, 4, 5) /* arguments inferred */"),
        "{five}"
    );
    assert!(!call.contains('?'), "{five}");
    // The callees: the spills for va_start are not printed, the header
    // declares only the named parameters, and the assumes line says why.
    for (name, spilled) in [("v_sum", "rdx, r8, r9"), ("v_buf", "r8, r9")] {
        let text = text(name);
        let header = text
            .lines()
            .find(|line| line.contains(&format!(" {name}(")) && line.ends_with('{'))
            .unwrap();
        assert!(!header.contains("r8") && !header.contains("r9"), "{text}");
        assert!(
            text.contains(&format!(
                "spills of {spilled} to the home space for va_start not shown"
            )),
            "{text}"
        );
        assert!(
            text.contains(
                "the function is variadic (inferred from its stepping of the va_start pointer"
            ),
            "{text}"
        );
        assert!(!text.contains("= r9;"), "{text}");
    }
    assert!(!text("fixed_addr").contains("variadic"));
}

/// `tests/fixtures/handon` review probes (see its README): a push whose
/// slot's address goes to a callee is no save, so the pushed register is
/// read; a callee's reads with a gap, or that skip RDI, still give the
/// caller every position up to the last register read, a skipped one
/// marked `/*?*/`. The calls go through PLT entries bound to the image's
/// own functions.
#[test]
fn registers_handed_on_past_a_gap_or_through_a_pushed_slot_are_arguments() {
    let rows_of = |file: &str| {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/handon")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-handon-review-{file}"), &bytes);
        sweep_export(&cold, "store", "rows.tsv", true)
    };
    let text = |rows: &[ExportRow], name: &str| {
        let row = rows
            .iter()
            .find(|row| {
                row.2.lines().any(|line| {
                    !line.starts_with(' ')
                        && line.contains(&format!(" {name}("))
                        && line.ends_with('{')
                })
            })
            .unwrap_or_else(|| panic!("no {name}"));
        assert_eq!(row.1, "complete", "{name}: {}", row.2);
        row.2.clone()
    };
    let probes = rows_of("probes.so");
    for (name, call) in [
        ("c_e2", "e2(rdi + 1, rsi)"),
        ("c_k_13", "k_13(rdi + 1, /*?*/ rsi, rdx)"),
        ("c_k_2", "k_2(rdi + 1, rsi)"),
        ("c_e4", "e4(rdi + 1, rsi, rdx)"),
        ("c_e5", "e5(rdi + 1, /*?*/ rsi, rdx)"),
        ("c_e7", "e7(rdi + 1, rsi, rdx)"),
        ("c_e8", "e8(rdi + 1, rsi, rdx)"),
        ("c_e9", "e9(rdi + 1, rsi, rdx)"),
        ("c_e10", "e10(rdi + 1, rsi)"),
        ("c_e11", "e11(rdi + 1, rsi)"),
        ("c_e12", "e12(rdi + 1, rsi, rdx)"),
        ("c_e13", "e13(rdi + 1, rsi, rdx)"),
        ("c_e14", "e14((uint64_t)rdi + 1, rsi, rdx)"),
        ("c_e15", "e15(rdi + 1, rsi)"),
        ("c_e16", "e16(rdi + 1, rsi)"),
        ("c_e17", "e17(rdi + 1, rsi)"),
        ("c_e18", "e18(rdi + 1, rsi)"),
    ] {
        let text = text(&probes, name);
        assert!(text.contains(call), "{text}");
    }
    // `e6` is written by hand: it hands on the address behind its return
    // address, as a compiled function does with a structure passed by value.
    let row = probes.iter().find(|row| row.2.contains(" c_e6(")).unwrap();
    assert_eq!(row.1, "partial", "{}", row.2);
    assert!(row.2.contains("e6(rdi + 1, rsi, ?"), "{}", row.2);
    let gap = rows_of("gap.so");
    let text = text(&gap, "c2");
    assert!(text.contains("hG(rdi + 1, /*?*/ rsi, rdx)"), "{text}");
}

/// `tests/fixtures/msvariadic` review probes (see its README): a fixed
/// function handing home slot addresses to a callee (`&b` spilled as
/// MSVC /Od spills, `&c` and `&d`, `&b`, `&c` and `&d`) is not taken for
/// variadic: its callers take the registers they received. One address
/// handed on with the spills above it used by nothing else (mv_printf,
/// mv_c) is what compilers emit for va_start: those callers pass exactly
/// the registers they set, with no `?`.
#[test]
fn a_fixed_function_handing_on_a_spilled_parameter_s_address_is_not_variadic() {
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/msvariadic/probes.dll"),
    )
    .unwrap();
    let cold = Cold::new("onecall-msvariadic-probes", &bytes);
    let rows = sweep_export(&cold, "store", "rows.tsv", true);
    let text = |name: &str| {
        rows.iter()
            .find(|row| {
                row.2.lines().any(|line| {
                    !line.starts_with(' ')
                        && line.contains(&format!(" {name}("))
                        && line.ends_with('{')
                })
            })
            .unwrap_or_else(|| panic!("no {name}"))
            .2
            .clone()
    };
    for (name, call) in [
        ("c_ref", "mv_ref(1, rdx, r8, r9)"),
        ("c_ref3", "mv_ref3(1, rdx, r8, r9)"),
        ("c_over", "mv_over(1, rdx, r8, r9)"),
        ("c_two_p", "mv_two(1, 2, r8, r9)"),
        ("c_b_p", "mv_b(1, rdx, r8, r9)"),
        // Variadic: the va pointer goes straight to a callee and the
        // spills above it are used by nothing else, which compilers emit
        // only for va_start. The callers pass what they set.
        ("c_printf", "mv_printf(1 /* rdx, r8, r9? */)"),
        ("c_c_p", "mv_c(1, 2 /* r8, r9? */)"),
        ("c_c", "mv_c(1, 2, 3, 4)"),
        ("c_two", "mv_two(1, 2, 3, 4)"),
        // R9 reaches g_r9, which reads it: no dead spill, not variadic.
        ("c_pass_p", "mv_pass(1, 2, r8, r9)"),
    ] {
        let text = text(name);
        assert!(text.contains(call), "{text}");
    }
    // Nor do the fixed functions' own texts say they are variadic or
    // leave out the stores of their named parameters.
    for name in ["mv_two", "mv_b", "mv_ref3"] {
        let text = text(name);
        assert!(!text.contains("variadic"), "{text}");
        assert!(!text.contains("for va_start"), "{text}");
    }
    // mv_c and mv_printf hand their pointer straight on: the clause names
    // the dead spills as its basis.
    for name in ["mv_c", "mv_printf"] {
        let text = text(name);
        assert!(
            text.contains(
                "the function is variadic (inferred from spills of the argument registers after its named ones that nothing else uses, which compilers emit only for va_start)"
            ),
            "{text}"
        );
        assert!(
            text.contains("to the home space for va_start not shown"),
            "{text}"
        );
        let header = text
            .lines()
            .find(|line| line.contains(&format!(" {name}(")) && line.ends_with('{'))
            .unwrap();
        assert!(!header.contains("r8") && !header.contains("r9"), "{text}");
    }
    // mv_pass hands R9 to g_r9, which reads it: its spill is used, so the
    // function is fixed, declares R9 and shows the R8 spill g_r9 reads
    // through its pointer.
    let text = text("mv_pass");
    assert!(!text.contains("variadic"), "{text}");
    assert!(!text.contains("for va_start"), "{text}");
    let header = text
        .lines()
        .find(|line| line.contains(" mv_pass(") && line.ends_with('{'))
        .unwrap();
    assert!(header.contains("r9"), "{text}");
    assert!(text.contains("= r8;"), "{text}");
}

/// `tests/fixtures/saves`: a save the function overwrites before its
/// restore is no save (the overwrite prints, and RBP is listed as left
/// changed), a save read back unchanged stays hidden, a preserved register
/// left changed is listed after the return, and the return address
/// changed through `pop qword ptr [rsp]` or `[rdx - 16]` with RDX = RSP +
/// 16 leaves the return unresolved (the function partial).
#[test]
fn an_overwritten_save_and_a_changed_preserved_register_are_shown() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/saves/saves.so");
    let cold = Cold::new("onecall-saves", &fs::read(&path).unwrap());
    let rows = sweep_export(&cold, "store", "rows.tsv", true);
    let row = |name: &str| {
        rows.iter()
            .find(|row| row.2.contains(&format!(" {name}(")))
            .unwrap_or_else(|| panic!("saves.so: no {name}"))
    };
    // over_save, over_save_fence
    for address in ["over_save", "over_save_fence"] {
        let row = row(address);
        assert_eq!(row.1, "complete", "{address}: {}", row.2);
        assert!(
            !row.2.contains("saves of rbp not shown"),
            "{address}: {}",
            row.2
        );
        assert!(row.2.contains(" = rdi;"), "{address}: {}", row.2);
        assert!(row.2.contains("; // rbp = "), "{address}: {}", row.2);
    }
    // kept_save
    let kept = row("kept_save");
    assert_eq!(kept.1, "complete", "{}", kept.2);
    assert!(kept.2.contains("saves of rbx not shown"), "{}", kept.2);
    assert!(!kept.2.contains("// rbx"), "{}", kept.2);
    // clobber_rbp
    let clobber = row("clobber_rbp");
    assert_eq!(clobber.1, "complete", "{}", clobber.2);
    assert!(clobber.2.contains("; // rbp = rdi"), "{}", clobber.2);
    // pop_over_return, lea_add, lea_store
    for address in ["pop_over_return", "lea_add", "lea_store"] {
        let row = row(address);
        assert_eq!(row.1, "partial", "{address}: {}", row.2);
    }
    // lea_fence
    let fence = row("lea_fence");
    assert_eq!(fence.1, "complete", "{}", fence.2);
    // self_jump: the pushes after the jump back to the entry write the
    // entry values back; no register is listed as left changed.
    let again = row("self_jump");
    assert_eq!(again.1, "complete", "{}", again.2);
    assert!(!again.2.contains("// rbx"), "{}", again.2);
    assert!(!again.2.contains("rbp = "), "{}", again.2);
    // over_jump, over_jump_some: the store over the saved RBP is pushed
    // again at the entry; RBP alone is left changed.
    for name in ["over_jump", "over_jump_some"] {
        let row = row(name);
        assert!(row.2.contains("; // rbp = "), "{name}: {}", row.2);
        assert!(!row.2.contains("rbx = "), "{name}: {}", row.2);
        assert!(!row.2.contains("r12 = "), "{name}: {}", row.2);
    }
}

/// `tests/fixtures/difftest/fltcall.c` on PE: a float a call returned in
/// XMM0, moved to another register and on into an XMM argument register,
/// is the later call's argument, also at a tail jump through a register;
/// a result read as XMM0's low lane says so; a float result that a call
/// left and the function adjusted is returned on every path.
#[test]
fn call_float_results_pass_on_as_arguments_and_returns() {
    let file = "fltcall.O2.dll";
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/difftest")
            .join(file),
    )
    .unwrap();
    let cold = Cold::new("onecall-fltcall", &bytes);
    let rows = sweep_export(&cold, "store", "rows.tsv", true);
    let text = |name: &str| {
        let row = rows
            .iter()
            .find(|row| row.2.contains(&format!(" {name}(")))
            .unwrap_or_else(|| panic!("{file}: no {name}"));
        (row.1.clone(), row.2.clone())
    };
    for name in ["fm_kept", "fm_kept_rdx", "fc_two"] {
        let (status, text) = text(name);
        assert_eq!(status, "complete", "{name}: {text}");
        assert!(text.contains("/*xmm1*/ v"), "{name}: {text}");
        assert!(text.contains("= __result_xmm0();"), "{name}: {text}");
        assert!(!text.contains("unknown_xmm0"), "{name}: {text}");
    }
    let (_, two) = text("fc_two");
    assert!(two.contains("/*xmm2*/ v"), "{two}");
    let (_, double) = text("fm_vscale");
    assert!(
        double.contains("XMM0's result read as its low double; its upper lane is not shown"),
        "{double}"
    );
    let (_, single) = text("fm_vscalef");
    assert!(
        single.contains("XMM0's result read as its low float; its upper lanes are not shown"),
        "{single}"
    );
    let (status, wrap) = text("fm_wrap");
    assert_eq!(status, "complete", "{wrap}");
    assert!(wrap.contains("+ 360.0f"), "{wrap}");
    assert!(wrap.contains("+ -360.0f"), "{wrap}");
    assert!(!wrap.contains("return /*?*/ rax"), "{wrap}");
    let (_, minc) = text("fm_minc");
    assert!(minc.contains("float fm_minc("), "{minc}");
}

/// `tests/fixtures/difftest/fltret.c` on System V: a call's float result
/// that the function adjusts on some paths and hands on unchanged on
/// others is the function's float result on every path; a call's float
/// result left in XMM0 unread is no result.
#[test]
fn a_call_float_result_handed_on_is_returned_where_the_code_shows_a_float() {
    let file = "fltret.O2.elf";
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/difftest")
            .join(file),
    )
    .unwrap();
    let cold = Cold::new("onecall-fltret", &bytes);
    let rows = sweep_export(&cold, "store", "rows.tsv", true);
    let text = |name: &str| {
        let row = rows
            .iter()
            .find(|row| row.2.contains(&format!(" {name}(")))
            .unwrap_or_else(|| panic!("{file}: no {name}"));
        (row.1.clone(), row.2.clone())
    };
    let (status, wrap) = text("fr_wrap");
    assert_eq!(status, "complete", "{wrap}");
    assert!(wrap.contains("float fr_wrap("), "{wrap}");
    assert!(wrap.contains("+ 360.0f"), "{wrap}");
    assert!(wrap.contains("+ -360.0f"), "{wrap}");
    let (status, left) = text("fr_left");
    assert_eq!(status, "complete", "{left}");
    assert!(!returns_a_number(&left), "{left}");
    assert!(!left.contains("/*float*/"), "{left}");
    assert!(left.contains("return rdi * 3 + 5;"), "{left}");
}

/// `tests/fixtures/byte_merge` (see its README): a byte written over what
/// a register held, of which nothing reads more than that byte (also
/// through a join with a wide value), is that byte; one returned or
/// stored whole keeps the register's other bits. From gcc, clang and cl.
/// The readable view shows a `bool` argument written as a byte alone as
/// that byte, saying the upper bits stay.
#[test]
fn a_byte_written_over_a_register_and_read_only_as_that_byte_is_that_byte() {
    const MERGE: &str = "& 0xffffffffffffff0";
    let texts = |file: &str| {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/byte_merge")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-byte-merge-{file}"), &bytes);
        let store = cold.store("store");
        move |address: &str, readable: bool| {
            // The whole fixture lives as long as the closure: its
            // directory goes when it is dropped.
            let cold = &cold;
            let mut args = vec!["decompile", cold.path.as_str(), address];
            if readable {
                args.push("--readable");
            }
            ok(&store, &args)["pseudocode"].as_str().unwrap().to_owned()
        }
    };
    let gcc = texts("bytes_gcc.so");
    let clang = texts("bytes_clang.so");
    let cl = texts("bytes_cl.dll");
    // gcc bt_join: `mov al, 1` over a product on one path, the product on
    // the other, only the low byte read after the join.
    let join = gcc("0x1120", false);
    assert!(!join.contains(MERGE), "{join}");
    assert!(
        join.contains("(uint64_t)((uint8_t)1 != 1) * 2 + 5"),
        "{join}"
    );
    // clang bt_scan and bt_across: a flag written over a call's result.
    for address in ["0x16b0", "0x1760"] {
        let text = clang(address, false);
        assert!(!text.contains(MERGE), "{address}: {text}");
    }
    // cl bt_across: a flag in SIL over RSI's entry value.
    let across = cl("0x180001000", false);
    assert!(!across.contains(MERGE), "{across}");
    // Returned or stored whole: the other bits stay.
    for (text, address) in [
        (gcc("0x10e0", false), "gcc bt_keep"),
        (gcc("0x1100", false), "gcc bt_store"),
        (clang("0x1640", false), "clang bt_keep"),
        (clang("0x1660", false), "clang bt_store"),
        (clang("0x1590", false), "clang bt_once"),
        (cl("0x1800010e0", false), "cl bt_keep"),
        (cl("0x180001220", false), "cl bt_store"),
    ] {
        assert!(text.contains(MERGE), "{address}: {text}");
    }
    // cl bt_pass: `setg dl` for a bool argument through a pointer with no
    // prototype.
    let pass = cl("0x1800011b0", true);
    assert!(
        pass.contains("/*~ low byte; upper bits of rdx kept */"),
        "{pass}"
    );
    assert!(cl("0x1800011b0", false).contains("(rdx & 0xffffffffffffff00) | "));
}

/// A float or double return over XMM0 lanes packed code made is the
/// register whole; over lanes scalar code left (a narrowed double, a call's
/// result), the scalar with the assumption that says the lanes above it are
/// not shown. No text shows the low lane alone without saying so.
#[test]
fn a_scalar_returned_over_lanes_packed_code_made_is_the_whole_register() {
    const CLAUSE: &str = "XMM0's result read as its low float; its upper lanes are not shown";
    let texts = |file: &str| {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/xmm_upper")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-xmm-upper-{file}"), &bytes);
        let store = cold.store("store");
        move |address: &str| {
            let cold = &cold;
            ok(&store, &["decompile", cold.path.as_str(), address])["pseudocode"]
                .as_str()
                .unwrap()
                .to_owned()
        }
    };
    let gcc = texts("upper_gcc.so");
    let clang = texts("upper_clang.so");
    let cl = texts("upper_cl.dll");
    // xu_merge, xu_convert, xu_merge_double, xu_lane, xu_narrow,
    // xu_after_call, xu_store.
    let all = [
        (
            "gcc",
            [
                "0x1000", "0x1040", "0x1050", "0x1070", "0x1080", "0x10a0", "0x1020",
            ]
            .map(&gcc),
        ),
        (
            "clang",
            [
                "0x14f0", "0x1530", "0x1540", "0x1560", "0x1570", "0x1590", "0x1510",
            ]
            .map(&clang),
        ),
        (
            "cl",
            [
                "0x180001050",
                "0x180001020",
                "0x180001070",
                "0x180001030",
                "0x180001090",
                "0x180001000",
                "0x1800010a0",
            ]
            .map(&cl),
        ),
    ];
    for (
        compiler,
        [
            merge,
            convert,
            merge_double,
            lane,
            narrow,
            after_call,
            store,
        ],
    ) in &all
    {
        // Packed: the register whole, the product's lanes with it.
        for text in [merge, convert, merge_double] {
            let header = text
                .lines()
                .find(|line| line.contains("(uint64_t r"))
                .unwrap();
            assert!(header.contains("/*xmm0*/"), "{compiler}: {text}");
            assert!(text.contains("_mm_mul_p"), "{compiler}: {text}");
        }
        // Stored, and under System V possibly returned: never the low lane.
        assert!(!returns_a_number(store), "{compiler}: {store}");
        assert!(!store.contains("/*float*/"), "{compiler}: {store}");
        // Scalar: the float, saying the lanes above it are not shown.
        for text in [narrow, after_call] {
            assert!(returns_a_number(text), "{compiler}: {text}");
            assert!(text.contains(CLAUSE), "{compiler}: {text}");
        }
        // Whatever a text shows of a lane alone, it says so.
        for text in [
            merge,
            convert,
            merge_double,
            lane,
            narrow,
            after_call,
            store,
        ] {
            let alone =
                returns_a_number(text) || text.contains("/*float*/") || text.contains("/*double*/");
            assert!(
                !alone || text.contains("/*?*/") || text.contains("its upper lane"),
                "{compiler}: {text}"
            );
        }
    }
}

/// Whether the function of `text` is declared to return a `float` or a
/// `double`: the low lane of XMM0.
fn returns_a_number(text: &str) -> bool {
    text.lines()
        .filter(|line| line.ends_with(") {"))
        .map(|line| line.strip_prefix("/*?*/ ").unwrap_or(line))
        .any(|line| line.starts_with("float ") || line.starts_with("double "))
}

/// A tail the layout printed twice is printed once where inverting an
/// early exit or dropping an arm's copy needs no `goto`; it stays twice
/// where the rest leaves or where the code itself repeats it.
#[test]
fn a_tail_reached_from_two_places_is_printed_once_where_no_goto_is_needed() {
    let texts = |file: &str| {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/shared_tails")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-shared-tails-{file}"), &bytes);
        let store = cold.store("store");
        move |address: &str| {
            let cold = &cold;
            ok(&store, &["decompile", cold.path.as_str(), address])["pseudocode"]
                .as_str()
                .unwrap()
                .to_owned()
        }
    };
    // Lines of the body printed more than once, braces aside.
    let repeated = |text: &str| -> usize {
        let lines: Vec<&str> = text
            .lines()
            .filter(|line| !line.starts_with("//") && line.trim().len() > 2)
            .map(str::trim)
            .collect();
        lines
            .iter()
            .filter(|line| lines.iter().filter(|other| other == line).count() > 1)
            .count()
    };
    let gcc = texts("tails_gcc.so");
    let clang = texts("tails_clang.so");
    let cl = texts("tails_cl.dll");
    // tl_invert and tl_arm: clang and cl lay the tail out once and jump to
    // it; it is printed once.
    for (compiler, text) in [
        ("clang", clang("0x17d0")),
        ("clang", clang("0x1850")),
        ("cl", cl("0x1800010e0")),
        ("cl", cl("0x180001060")),
    ] {
        assert_eq!(repeated(&text), 0, "{compiler}: {text}");
    }
    let invert = clang("0x17d0");
    assert!(invert.contains("if ((uint32_t)busy(?) == 0) {"), "{invert}");
    // gcc writes the tail twice in the code itself: both copies stay.
    for text in [gcc("0x1150"), gcc("0x11f0")] {
        assert!(repeated(&text) >= 3, "{text}");
    }
    // jn_dot: the tail the layout printed in three places, once.
    let dot = texts("join_gcc.so")("0x1000");
    assert_eq!(repeated(&dot), 0, "{dot}");
    assert!(dot.contains("} else {"), "{dot}");
    // tl_leaves: the rest returns 5 on a path of its own.
    let leaves = gcc("0x1270");
    assert!(leaves.contains("return /*?*/ 5;"), "{leaves}");
    assert!(repeated(&leaves) >= 4, "{leaves}");
    // tl_repeated: two copies in the code itself.
    let code = gcc("0x1310");
    assert!(repeated(&code) >= 2, "{code}");
}

/// A shortened text stays only where it prints a line fewer for each
/// `goto` it adds: `kp_loopgoto`'s tail kept behind a label costs a `goto`
/// and saves no line, so the copies stay.
#[test]
fn a_tail_kept_behind_a_goto_that_saves_no_line_is_copied() {
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/shared_tails/keep_gcc.so"),
    )
    .unwrap();
    let cold = Cold::new("onecall-shared-tails-keep", &bytes);
    let store = cold.store("store");
    for readable in [false, true] {
        let mut args = vec!["decompile"];
        if readable {
            args.push("--readable");
        }
        args.extend([cold.path.as_str(), "0x1040"]);
        let text = ok(&store, &args)["pseudocode"].as_str().unwrap().to_owned();
        assert!(!text.contains("goto "), "{text}");
        assert!(text.contains("rdi[0x3c] = v2;"), "{text}");
    }
}

/// A constant set or flipped in lanes known to be zero is data: all ones
/// over `_mm_set_ss(x)` (a complement), or above its low lane only. A
/// return of a loaded vector holds data above a float that another
/// return shows, so the header shows the register whole, and the clause
/// about a low lane goes with a header that shows that lane alone. A
/// select by masks keeps its scalar.
#[test]
fn complements_of_zero_lanes_and_returned_vectors_are_the_whole_register() {
    const LOW: &str = "upper lanes are not shown";
    let texts = |file: &str| {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/xmm_upper")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-xmm-nots-{file}"), &bytes);
        let store = cold.store("store");
        move |address: &str| {
            let cold = &cold;
            ok(&store, &["decompile", cold.path.as_str(), address])["pseudocode"]
                .as_str()
                .unwrap()
                .to_owned()
        }
    };
    let header = |text: &str| -> String {
        text.lines()
            .find(|line| line.contains(" xn_") && line.trim_end().ends_with('{'))
            .unwrap_or_default()
            .to_owned()
    };
    let gcc = texts("nots_gcc.so");
    let cl = texts("nots_cl.dll");
    // gcc: xn_hi, xn_mix, xn_mix2 (its ones come from `pcmpeqd`, whole
    // already). cl: xn_not, xn_notm, xn_notl, xn_andn, xn_hi, xn_not_add,
    // xn_not_sqrt, xn_not_mul, xn_noti. Then xn_clamp on each.
    for (compiler, text, vectors, scalar) in [
        (
            "gcc",
            &gcc as &dyn Fn(&str) -> String,
            &["0x1070", "0x1150", "0x1170"][..],
            "0x1130",
        ),
        (
            "cl",
            &cl,
            &[
                "0x1800010a0",
                "0x180001140",
                "0x180001130",
                "0x180001000",
                "0x180001040",
                "0x1800010c0",
                "0x180001100",
                "0x1800010e0",
                "0x180001120",
            ][..],
            "0x180001020",
        ),
    ] {
        for &address in vectors {
            let text = text(address);
            assert!(
                header(&text).contains("/*xmm0*/"),
                "{compiler} {address}: {text}"
            );
            assert!(!text.contains(LOW), "{compiler} {address}: {text}");
        }
        let text = text(scalar);
        assert!(returns_a_number(&text), "{compiler} {scalar}: {text}");
    }
}

/// `tests/fixtures/xmm_upper/signs.c`: cl negates a loaded number with the
/// sign bit of every lane, which is a `float`; the same code is a vector
/// where a caller reads the upper lane. A constant that is only moved shows
/// its value, a variable of the module does not.
#[test]
fn a_negated_load_is_a_number_and_a_moved_constant_shows_its_value() {
    let texts = |file: &str| {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/xmm_upper")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-xmm-signs-{file}"), &bytes);
        let store = cold.store("store");
        move |name: &str| {
            let cold = &cold;
            ok(&store, &["decompile", cold.path.as_str(), name])["pseudocode"]
                .as_str()
                .unwrap()
                .to_owned()
        }
    };
    let gcc = texts("signs_gcc.so");
    let cl = texts("signs_cl.dll");

    let text = cl("xs_negf");
    assert!(text.contains("float xs_negf(float *rcx) {"), "{text}");
    assert!(text.contains("return -*rcx;"), "{text}");
    assert!(text.contains("upper lanes are not shown"), "{text}");
    let text = cl("xs_vector");
    assert!(text.contains("/*xmm0*/ uint128_t"), "{text}");
    assert!(!text.contains("not shown"), "{text}");
    let text = gcc("xs_vector");
    assert!(text.contains("/*xmm0*/ __m128 xs_vector"), "{text}");

    let text = gcc("xs_moved");
    assert!(text.contains("rdi[1] = 0.3f /* 0x2040 */;"), "{text}");
    let text = gcc("xs_rows");
    assert!(
        text.contains("*(uint128_t*)rdi = (uint128_t)__float_bits(1.0f /* 0x2020 */);"),
        "{text}"
    );
    for text in [gcc("xs_variable"), cl("xs_variable")] {
        assert!(!text.contains("0.3f"), "{text}");
        assert!(!text.contains("0x3e99999a"), "{text}");
    }
}

/// `tests/fixtures/xmm_upper/callers.c`: the same negated number in five
/// functions with one caller each. Four of the callers use the lanes above
/// it, after a call that leaves XMM0 alone, moved down to the low lane, or
/// behind a function that hands the vector on: those return the vector the
/// source declares. The fifth stores the number and loads another.
#[test]
fn a_negated_load_is_a_number_only_if_every_caller_takes_it_for_one() {
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/xmm_upper/callers_cl.dll"),
    )
    .unwrap();
    let cold = Cold::new("onecall-xmm-callers", &bytes);
    let store = cold.store("store");
    let text = |address: &str| {
        ok(&store, &["decompile", cold.path.as_str(), address])["pseudocode"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    for (name, address) in [
        ("kept", "0x180001050"),
        ("lowered", "0x1800010b0"),
        ("handed", "0x180001030"),
        ("kept_double", "0x180001070"),
    ] {
        let text = text(address);
        assert!(text.contains("/*xmm0*/ uint128_t sub_"), "{name}: {text}");
        assert!(!text.contains("not shown"), "{name}: {text}");
        assert!(!text.contains("return -"), "{name}: {text}");
    }
    let text = text("0x1800010d0");
    assert!(text.contains("float sub_1800010d0("), "{text}");
    assert!(text.contains("return -rcx[3];"), "{text}");
}

/// `tests/fixtures/xmm_upper/declared.cpp`: an exported name that says
/// `__m128` shows the register, though no caller is there to read it. One that
/// says a number leaves it to the callers: those of the changed signs hand the
/// result on, to code that may read every lane.
#[test]
fn a_decorated_name_says_that_a_result_is_a_vector() {
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/xmm_upper/declared_cl.dll"),
    )
    .unwrap();
    let cold = Cold::new("onecall-xmm-declared", &bytes);
    let store = cold.store("store");
    for (address, shown) in [
        (
            "0x180001000",
            ["float converted(", "return (float)(int32_t)rcx["],
        ),
        (
            "0x180001020",
            ["uint128_t minus(", "*rcx ^ (uint128_t)_mm_set1_ps(-0.0f)"],
        ),
        (
            "0x180001040",
            [
                "uint128_t minus_double(",
                "rcx[1] ^ (uint128_t)_mm_set1_pd(-0.0)",
            ],
        ),
        (
            "0x180001010",
            [
                "__m128 converted_lanes(",
                "return /*xmm0*/ _mm_cvtepi32_ps(",
            ],
        ),
        (
            "0x180001060",
            ["uint128_t minus_lanes(", " ^ (uint128_t)_mm_set1_ps(-0.0f)"],
        ),
    ] {
        let decompiled = ok(&store, &["decompile", cold.path.as_str(), address]);
        let text = decompiled["pseudocode"].as_str().unwrap();
        for part in shown {
            assert!(text.contains(part), "{address}: {text}");
        }
    }
}

/// `tests/fixtures/xmm_upper/folded.cpp`: the linker keeps one body for equal
/// functions, and the image names it after the one that returns a number.
/// Its callers read every lane, at once or only after another call, as the
/// result's own number or behind a function that hands the vector on, so the
/// text shows the register. A name of the `__vectorcall` convention says what
/// it returns as others do.
#[test]
fn a_name_that_says_a_number_yields_to_the_callers() {
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/xmm_upper/folded_cl.dll"),
    )
    .unwrap();
    let cold = Cold::new("onecall-xmm-folded", &bytes);
    let store = cold.store("store");
    for (address, shown) in [
        (
            "0x180001050",
            ["uint128_t minus(", "*rcx ^ (uint128_t)_mm_set1_ps(-0.0f)"],
        ),
        (
            "0x180001060",
            [
                "uint128_t minus_double(",
                "rcx[3] ^ (uint128_t)_mm_set1_pd(-0.0)",
            ],
        ),
        (
            "0x180001070",
            [
                "uint128_t minus_fast(",
                "rcx[4] ^ (uint128_t)_mm_set1_ps(-0.0f)",
            ],
        ),
        (
            "0x180001030",
            [
                "uint128_t minus_held(",
                "rcx[8] ^ (uint128_t)_mm_set1_ps(-0.0f)",
            ],
        ),
        (
            "0x180001040",
            [
                "uint128_t minus_moved(",
                "rcx[9] ^ (uint128_t)_mm_set1_ps(-0.0f)",
            ],
        ),
        (
            "0x180001020",
            [
                "uint128_t minus_handed(",
                "rcx[0xa] ^ (uint128_t)_mm_set1_ps(-0.0f)",
            ],
        ),
    ] {
        let decompiled = ok(&store, &["decompile", cold.path.as_str(), address]);
        let text = decompiled["pseudocode"].as_str().unwrap();
        for part in shown {
            assert!(text.contains(part), "{address}: {text}");
        }
    }
}

/// A wide load under a returned low lane reads a vector unless its
/// address is a constant: a packed value reloaded from the stack slot it
/// was kept in across a call, and vector data loaded through a pointer,
/// leave the register whole; a float made from a call's result and
/// constants stays the float, with its clause.
#[test]
fn a_vector_reloaded_or_loaded_through_a_pointer_is_the_whole_register() {
    const CLAUSE: &str = "XMM0's result read as its low float; its upper lanes are not shown";
    let texts = |file: &str| {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/xmm_upper")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-xmm-loads-{file}"), &bytes);
        let store = cold.store("store");
        move |address: &str| {
            let cold = &cold;
            ok(&store, &["decompile", cold.path.as_str(), address])["pseudocode"]
                .as_str()
                .unwrap()
                .to_owned()
        }
    };
    let gcc = texts("loads_gcc.so");
    let clang = texts("loads_clang.so");
    let cl = texts("loads_cl.dll");
    // xl_spill, xl_loadu, xl_pool. cl keeps the product of xl_spill in a
    // preserved register rather than a stack slot.
    for (compiler, [spill, loadu, pool]) in [
        ("gcc", ["0x1000", "0x1040", "0x1060"].map(&gcc)),
        ("clang", ["0x1400", "0x1440", "0x1460"].map(&clang)),
        ("cl", ["0x180001030", "0x180001000", "0x180001010"].map(&cl)),
    ] {
        for text in [&spill, &loadu] {
            let header = text
                .lines()
                .find(|line| line.contains("(uint64_t r"))
                .unwrap();
            assert!(header.contains("/*xmm0*/"), "{compiler}: {text}");
            assert!(!text.contains(CLAUSE), "{compiler}: {text}");
        }
        assert!(returns_a_number(&pool), "{compiler}: {pool}");
        assert!(pool.contains(CLAUSE), "{compiler}: {pool}");
    }
}

/// Lanes above a returned low lane that no scalar code is proven to have
/// left are shown with the register whole: a slot a callee writes, lanes
/// put together from several floats, writable data, a table of vectors
/// indexed at run time, a vector constant, a field far from its pointer, a
/// bitwise operation of two vectors, an interleave of two, and constants,
/// call results or an argument put above the low lane. A sign mask
/// and a plain float function, whose caller hands it vector lanes above
/// its argument that no C code reads, stay the float with its clause.
#[test]
fn lanes_not_proven_scalar_show_the_whole_register() {
    const CLAUSE: &str = "XMM0's result read as its low float; its upper lanes are not shown";
    let texts = |file: &str| {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/xmm_upper")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-xmm-vectors-{file}"), &bytes);
        let store = cold.store("store");
        move |address: &str| {
            let cold = &cold;
            ok(&store, &["decompile", cold.path.as_str(), address])["pseudocode"]
                .as_str()
                .unwrap()
                .to_owned()
        }
    };
    let header = |text: &str| -> String {
        text.lines()
            .find(|line| line.contains(" xv_") && line.trim_end().ends_with('{'))
            .unwrap_or_default()
            .to_owned()
    };
    // xv_filled, xv_parts, xv_global, xv_table (cl), xv_const, xv_far,
    // xv_and, xv_unpack, xv_set_consts, xv_set_calls, xv_set_entry; then
    // xv_negate and xv_twice.
    let gcc = texts("vectors_gcc.so");
    let clang = texts("vectors_clang.so");
    let cl = texts("vectors_cl.dll");
    for (compiler, text, vectors, scalars) in [
        (
            "gcc",
            &gcc as &dyn Fn(&str) -> String,
            &[
                "0x1030", "0x1070", "0x1100", "0x1150", "0x1170", "0x1190", "0x11b0", "0x1200",
                "0x1220", "0x1280",
            ][..],
            ["0x11d0", "0x11e0"],
        ),
        (
            "clang",
            &clang,
            &[
                "0x1950", "0x1980", "0x1a00", "0x1a40", "0x1a60", "0x1a80", "0x1aa0", "0x1b00",
                "0x1b20", "0x1b70",
            ][..],
            ["0x1ac0", "0x1ad0"],
        ),
        (
            "cl",
            &cl,
            &[
                "0x180001070",
                "0x1800010e0",
                "0x1800010b0",
                "0x180001200",
                "0x180001030",
                "0x180001050",
                "0x180001000",
                "0x180001230",
                "0x1800011d0",
                "0x180001160",
                "0x1800011f0",
            ][..],
            ["0x1800010d0", "0x180001220"],
        ),
    ] {
        for &address in vectors {
            let text = text(address);
            assert!(
                header(&text).contains("/*xmm0*/"),
                "{compiler} {address}: {text}"
            );
            assert!(!text.contains(CLAUSE), "{compiler} {address}: {text}");
        }
        for address in scalars {
            let text = text(address);
            assert!(returns_a_number(&text), "{compiler} {address}: {text}");
            assert!(text.contains(CLAUSE), "{compiler} {address}: {text}");
        }
    }
    // gcc and clang read the table with an index the text leaves unknown:
    // no float is claimed.
    for text in [gcc("0x1120"), clang("0x1a20")] {
        assert!(!text.contains(CLAUSE), "{text}");
    }
}

/// `tests/fixtures/xmm_upper/masks.c` (gcc and cl): a 64-bit load under
/// a float lane holds a second float above it, and an `or` or `xor` with
/// a constant repeated in every lane that is not the sign bit puts data
/// there. Each returns the vector its source builds, so the register is
/// shown whole. A negation or an absolute value by a sign mask keeps its
/// scalar.
#[test]
fn half_loads_and_repeated_constants_under_a_float_are_the_whole_register() {
    const LOW: &str = "upper lanes are not shown";
    let texts = |file: &str| {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/xmm_upper")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-xmm-masks-{file}"), &bytes);
        let store = cold.store("store");
        move |address: &str| {
            let cold = &cold;
            ok(&store, &["decompile", cold.path.as_str(), address])["pseudocode"]
                .as_str()
                .unwrap()
                .to_owned()
        }
    };
    let header = |text: &str| -> String {
        text.lines()
            .find(|line| {
                (line.contains(" xm_") || line.contains(" xs_")) && line.trim_end().ends_with('{')
            })
            .unwrap_or_default()
            .to_owned()
    };
    let gcc = texts("masks_gcc.so");
    let cl = texts("masks_cl.dll");
    // xm_and_q, xm_q, xm_lpi (gcc builds the repeated constants with a
    // broadcast, already whole); then xs_negd and xs_fabs.
    // cl: xm_and_q, xm_lpi, xm_or1, xm_q, xm_xor2; then xs_fabs, xs_neg
    // and xs_negd.
    for (compiler, text, vectors, scalars) in [
        (
            "gcc",
            &gcc as &dyn Fn(&str) -> String,
            &["0x1050", "0x1070", "0x1090"][..],
            &["0x10d0", "0x10f0"][..],
        ),
        (
            "cl",
            &cl,
            &[
                "0x180001000",
                "0x180001020",
                "0x180001030",
                "0x180001050",
                "0x180001060",
            ][..],
            &["0x180001080", "0x180001090", "0x1800010a0"][..],
        ),
    ] {
        for &address in vectors {
            let text = text(address);
            assert!(
                header(&text).contains("/*xmm0*/"),
                "{compiler} {address}: {text}"
            );
            assert!(!text.contains(LOW), "{compiler} {address}: {text}");
        }
        for &address in scalars {
            let text = text(address);
            let header = header(&text);
            assert!(
                returns_a_number(&header) || header.contains("/*double*/ uint64_t"),
                "{compiler} {address}: {text}"
            );
        }
    }
}

/// `tests/fixtures/private_saves` (its registers are those `objdump -d`
/// shows pushed or stored at entry and restored at exit): a function that
/// keeps preserved registers beside a local array, a parameter in its home
/// slot, a `jmp_buf` or a variable argument area it steps over or indexes.
/// The stored text prints the saves, which the index may reach as far as
/// the code shows. The readable view leaves them out and names them in its
/// header, and leaves out the -2 the FH3 `FuncInfo` places in the frame.
/// It keeps what is no save: a register an `asm` put in a local array the
/// function indexes, a slot a call is handed, a home slot that holds an
/// argument, and a `volatile` local of the program's own set to -2. An
/// `alloca` below the saves (`stack_room`) is no reason to keep them; a
/// slot of a save whose address a call may be handed (`handed`) is. A
/// sweep's export prints the same view.
#[test]
fn the_readable_view_names_the_saves_and_the_exception_state_it_leaves_out() {
    const MINUS_TWO: &str = "= 0xfffffffffffffffe;";
    struct Expected {
        name: &'static str,
        saves: &'static [&'static str],
        /// Whether the readable view leaves the saves out.
        left_out: bool,
        /// Stores the readable view keeps.
        kept: &'static [&'static str],
    }
    let expected = |name, saves, left_out, kept| Expected {
        name,
        saves,
        left_out,
        kept,
    };
    let gcc = [
        expected("walk", &["r13", "r12", "rbp", "rbx"][..], true, &[][..]),
        expected("pick", &["r14", "r13", "r12", "rbp", "rbx"], true, &[]),
        expected("bytes_of", &["r13", "r12", "rbp", "rbx"], true, &["= rdi;"]),
        expected("twice", &["r14", "rbx"], true, &["= rdi;", "= rsi;"]),
        expected("dumped", &["r12", "rbp", "rbx"], true, &["= r15;"]),
        expected("handed", &["rbx"], false, &[]),
        // The array and the room below it start at the lowest address the
        // frame has before the `alloca`, which the function hands to `fill`.
        // RBP comes back through `leave`, no restore the exits show.
        expected(
            "stack_room",
            &["r15", "r14", "r13", "r12", "rbx"],
            true,
            &["= rbp;"],
        ),
    ];
    let msvc = [
        expected("walk", &["rbp", "rsi", "rdi", "rbx"][..], true, &[][..]),
        expected("pick", &["rbx", "rbp", "rsi", "rdi"], true, &[]),
        expected("bytes_of", &["rbx", "rsi"], true, &["= rcx;"]),
        expected("twice", &["rbx"], true, &["= rdx;"]),
        expected(
            "total",
            &["rbp", "rsi", "rdi", "r14", "rbx"],
            true,
            // `n` is only parked in its home slot.
            &["i < rdx; i += 1u"],
        ),
        expected("caught", &["rdi", "rbx", "rsi"], true, &["= rdx;"]),
        expected("filtered", &["rbx", "rsi", "rdi"], true, &[]),
        expected("scaled", &["rbx", "rdi", "xmm6", "xmm7"], true, &[]),
        expected("own_state", &[], true, &[MINUS_TWO]),
        expected(
            "stack_room",
            &["rbp", "rbx", "rsi", "rdi", "r14", "r15"],
            true,
            &[],
        ),
    ];
    for (file, functions) in [("private_gcc.so", &gcc[..]), ("private.dll", &msvc[..])] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/private_saves")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-private-{file}"), &bytes);
        let store = cold.store("store");
        let rows = sweep_export_with(&cold, "store", "rows.tsv", &["--readable"]);
        for function in functions {
            let name = function.name;
            let text = |flags: &[&str]| {
                let mut args = vec!["decompile", cold.path.as_str(), name];
                args.extend_from_slice(flags);
                ok(&store, &args)["pseudocode"].as_str().unwrap().to_owned()
            };
            // The body: exception continuations are routines of their own.
            let body = |text: &str| {
                let text = format!("{}\n", text.trim_end());
                let end = text.find("\n}\n").unwrap_or(text.len());
                text[..end].to_owned()
            };
            let stored = body(&text(&["--quiet"]));
            let shown = text(&["--readable", "--quiet"]);
            let readable = body(&shown);
            let header = readable
                .lines()
                .find(|line| line.starts_with("// assumes: "))
                .unwrap_or_default();
            let clause = header
                .split_once("saves of ")
                .and_then(|(_, rest)| rest.split_once(" not shown, as the unwind data"))
                .map_or("", |(saves, _)| saves);
            for register in function.saves {
                let store = format!(" = {register};");
                assert!(stored.contains(&store), "{file} {name}: {stored}");
                assert_eq!(
                    readable.contains(&store),
                    !function.left_out,
                    "{file} {name} {register}: {readable}"
                );
                assert_eq!(
                    clause.split(", ").any(|named| named == *register),
                    function.left_out,
                    "{file} {name} {register}: {readable}"
                );
                let read = header
                    .split("; ")
                    .any(|part| part.contains(register) && part.contains("as the caller left"));
                assert_eq!(read, !function.left_out, "{file} {name}: {readable}");
            }
            for kept in function.kept {
                assert_eq!(
                    readable.matches(kept).count(),
                    1,
                    "{file} {name} {kept}: {readable}"
                );
            }
            if matches!(name, "caught" | "own_state") {
                assert_eq!(
                    stored.matches(MINUS_TWO).count(),
                    1 + function
                        .kept
                        .iter()
                        .filter(|kept| **kept == MINUS_TWO)
                        .count(),
                    "{stored}"
                );
                assert!(
                    header.contains("the store of -2 at rsp - 0x")
                        && header.contains("which only __CxxFrameHandler3 reads"),
                    "{readable}"
                );
                let left = readable.matches(MINUS_TWO).count();
                assert_eq!(left, usize::from(name == "own_state"), "{readable}");
            }
            // The export of the store prints the lines of the view.
            let row = rows
                .iter()
                .find(|row| row.2.contains(&format!(" {name}(")))
                .unwrap_or_else(|| panic!("{file}: no {name}"));
            assert_eq!(body(&row.2), readable, "{file} {name}");
        }
    }
    // The structure of a local ends where the saves above it begin.
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/private_saves/private_gcc.so"),
    )
    .unwrap();
    let cold = Cold::new("onecall-private-struct", &bytes);
    let store = cold.store("store");
    let text = |flag: &str| {
        let args = ["decompile", cold.path.as_str(), "walk", flag];
        ok(&store, &args)["pseudocode"].as_str().unwrap().to_owned()
    };
    assert!(text("--quiet").contains("field_60"));
    let walk = text("--readable");
    assert!(!walk.contains("field_48"), "{walk}");
    assert!(walk.contains("    uint8_t pad_1[0x47];\n};"), "{walk}");
}

/// A store the unwind data does not name as a register's save stays in the
/// readable view, whatever the code around it looks like: the program's own
/// copy of a register, and any save of a function without unwind data.
#[test]
fn the_readable_view_keeps_stores_the_unwind_data_does_not_name() {
    let fixture = |file: &str| {
        fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/private_saves")
                .join(file),
        )
        .unwrap()
    };
    // The exception directory's size, in the optional header, set to zero.
    let mut untabled_dll = fixture("private.dll");
    let header = u32::from_le_bytes(untabled_dll[0x3c..0x40].try_into().unwrap()) as usize;
    let directory = header + 24 + 112 + 3 * 8;
    assert_ne!(untabled_dll[directory..directory + 8], [0; 8]);
    untabled_dll[directory..directory + 8].fill(0);
    let saves = ["r13", "r12", "rbp", "rbx"];
    for (label, bytes, name, kept, left_out) in [
        // `a[1] = current`, `f[0].kept = other`.
        (
            "own",
            fixture("global_register.so"),
            "entered",
            &["rbx"][..],
            &[][..],
        ),
        (
            "own",
            fixture("global_register.so"),
            "history",
            &[],
            &["r12", "rbp"],
        ),
        (
            "untabled-so",
            fixture("private_untabled.so"),
            "walk",
            &saves,
            &[],
        ),
        (
            "untabled-dll",
            untabled_dll,
            "walk",
            &["rbp", "rsi", "rdi", "rbx"],
            &[],
        ),
    ] {
        let cold = Cold::new(&format!("onecall-unnamed-{label}-{name}"), &bytes);
        let store = cold.store("store");
        let text = |flag: &str| {
            let args = ["decompile", cold.path.as_str(), name, flag];
            ok(&store, &args)["pseudocode"].as_str().unwrap().to_owned()
        };
        let (quiet, readable) = (text("--quiet"), text("--readable"));
        let clause = readable
            .split_once("saves of ")
            .and_then(|(_, rest)| rest.split_once(" not shown"))
            .map_or("", |(saves, _)| saves);
        for (register, shown) in kept
            .iter()
            .map(|register| (register, true))
            .chain(left_out.iter().map(|register| (register, false)))
        {
            let store = format!(" = {register};");
            assert!(quiet.contains(&store), "{label} {name}: {quiet}");
            assert_eq!(
                readable.contains(&store),
                shown,
                "{label} {name}: {readable}"
            );
            assert_eq!(
                clause.split(", ").any(|named| named == *register),
                !shown,
                "{label} {name}: {readable}"
            );
        }
    }
    // Two stores of RBP's entry value: the compiler's save and the program's.
    let cold = Cold::new("onecall-unnamed-both", &fixture("global_register.so"));
    let store = cold.store("store");
    let rbp = |flag: &str| {
        let args = ["decompile", cold.path.as_str(), "both", flag];
        let text = ok(&store, &args)["pseudocode"].as_str().unwrap().to_owned();
        (text.matches(" = rbp;").count(), text)
    };
    assert_eq!(rbp("--quiet").0, 2);
    let (left, readable) = rbp("--readable");
    assert_eq!(left, 1, "{readable}");
    assert!(
        readable.contains("rbp read as the caller left it"),
        "{readable}"
    );
}

/// `tests/fixtures/widths` (see its README): an operation of 64 bits whose
/// operands print in a narrower type, as a signed number or as a pointer
/// to elements gets the cast that makes C compute it as the code does.
#[test]
fn a_value_printed_in_place_of_a_variable_keeps_the_operation_of_64_bits() {
    let fixture = |name: &str| {
        let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/widths");
        fs::read(directory.join(name)).unwrap()
    };
    for (file, function, expected) in [
        // `uint32_t + unsigned` is a sum of 32 bits.
        ("widths.so", "carry", "(uint64_t)rsi->field_4 + 0xffffffff;"),
        // `long <= int` compares signed numbers.
        (
            "widths.so",
            "below",
            "((uint64_t)strtol(rdi, 0, 0xa) <= 4) + rsi;",
        ),
        // `wchar_t * + 8` steps eight elements, not two of four bytes.
        ("widths.so", "bytes", "(uint64_t)wcschr(rdi, rsi) + 8;"),
        ("widths.dll", "bytes", "(uint64_t)wcschr(Str, rdx) + 4;"),
    ] {
        let cold = Cold::new(&format!("onecall-widths-{file}-{function}"), &fixture(file));
        let store = cold.store("store");
        let output = ok(&store, &["decompile", cold.path.as_str(), function]);
        let text = output["pseudocode"].as_str().unwrap();
        assert!(text.contains(expected), "{file} {function}: {text}");
    }
}

/// An index is what the global was before the call or the store through a
/// pointer that may change it: the text reads the global no more after that.
#[test]
fn an_index_read_from_a_global_is_read_once() {
    for (file, global, writers) in [
        ("globals.dll", "g_1800030c0", ["sub_1800010d0(", "*v1 = "]),
        ("globals_gcc.so", "&at ", ["bump(", "*v1 = "]),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/stack_locals")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-globals-{file}"), &bytes);
        let store = cold.store("store");
        for name in [
            "over_a_call",
            "over_a_pointer",
            "scaled_over_calls",
            "address_over_a_call",
            "in_a_loop",
            "on_one_arm",
        ] {
            let answer = ok(
                &store,
                &[
                    "decompile",
                    cold.path.as_str(),
                    name,
                    "--readable",
                    "--quiet",
                ],
            );
            let text = answer["pseudocode"].as_str().unwrap();
            let lines: Vec<&str> = text.lines().collect();
            let written = lines
                .iter()
                .rposition(|line| writers.iter().any(|writer| line.contains(writer)))
                .unwrap_or_else(|| panic!("{file} {name}: {text}"));
            assert!(
                lines[..written].iter().any(|line| line.contains(global)),
                "{file} {name}: {text}"
            );
            assert!(
                !lines[written + 1..]
                    .iter()
                    .any(|line| line.contains(global)),
                "{file} {name}: {text}"
            );
        }
        // The variable is the index, whose values the mask says.
        for (name, element) in [
            ("over_a_call", "] = 9;"),
            ("on_one_arm", "] = 9;"),
            ("at_once", " & 3] = 9;"),
        ] {
            let answer = ok(
                &store,
                &[
                    "decompile",
                    cold.path.as_str(),
                    name,
                    "--readable",
                    "--quiet",
                ],
            );
            let text = answer["pseudocode"].as_str().unwrap();
            assert!(
                text.contains("local_18[4];") && text.contains(element),
                "{file} {name}: {text}"
            );
        }
    }
}

/// `tests/fixtures/stack_locals`, whose offsets are those `objdump -d` shows:
/// the readable view names the slots of `locals.c` as variables with room for
/// what a callee may reach, and keeps the addresses where the frame's size or
/// the number of arguments is not known. The stored text keeps every address.
#[test]
fn the_readable_view_names_stack_slots_as_variables() {
    const HOME: &str = "each 8-byte slot of the home space";
    // A name, what its readable text has, and whether it still names `rsp`.
    type Expected = (&'static str, &'static [&'static str], bool);
    let msvc: &[Expected] = &[
        // `use` may write the whole slot of the 4-byte local.
        (
            "home_local",
            &[HOME, "uint32_t home_8[2];", "use(home_8)"],
            false,
        ),
        (
            "home_parameter",
            &[
                HOME,
                // An array only the callee writes may end where it starts.
                "uint8_t pad_8[8];",
                "home.home_10 = rdx;",
                "use(&home.home_10)",
                "+ home.home_10;",
            ],
            false,
        ),
        // The end of the array is the address of the next slot.
        (
            "home_range",
            &[
                HOME,
                "home.home_10[1] = rcx ^ 5;",
                "sum(home.home_10, home.home_18)",
            ],
            false,
        ),
        (
            "home_end",
            &[HOME, "home.home_10[1] = rcx ^ 5;", "down(home.home_18)"],
            false,
        ),
        // The index carries an address below the return address to the slot.
        (
            "home_index",
            &["fill(rsp + 0x10, 8)", "*(uint8_t*)(rsp - 0x"],
            true,
        ),
        (
            "two_types",
            &["uint32_t home_8;", "*(float*)&home_8 > 2.0f"],
            false,
        ),
        // 0x28 bytes of the structure and its padding up to the frame's end.
        (
            "escaped_struct",
            &[
                "struct obj_28 local_28 ",
                "local_28.f_8 = rdx;",
                "uint8_t pad_c[0x14];",
                "use(&local_28)",
            ],
            false,
        ),
        (
            "middle",
            &[
                "uint32_t arr_28[8];",
                "use(frame.arr_28)",
                "frame.arr_28[rcx & 7]",
            ],
            false,
        ),
        (
            "variable_frame",
            &["home_8 = rbx;", "= rsp - 0x28 - ("],
            true,
        ),
        (
            "stack_argument",
            &[
                // Written ` = ` or ` += `.
                "    *(uint64_t*)(rsp + 0x38) ",
                "use(rsp + 0x38)",
                // `use` may be given the end of this one.
                "+ *(uint64_t*)(rsp + 0x30)",
            ],
            true,
        ),
        (
            "unnamed",
            &["*(uint64_t*)(rsp + 0x18) = r8;", "use(rsp + 0x10)"],
            true,
        ),
        // The object below the address is the parameter, spilled there.
        (
            "spill_end",
            &[HOME, "home.home_8 = rcx;", "down(home.home_10)"],
            false,
        ),
        (
            "spill_end_shared",
            &[
                "home.home_8 = rcx;",
                "use(&home.home_10)",
                "down(&home.home_10)",
            ],
            false,
        ),
        // It is an argument of the caller, which the text does not name.
        (
            "argument_end",
            &["*(uint64_t*)(rsp + 0x30) = rcx;", "down(rsp + 0x30)"],
            true,
        ),
        // Below the return address, but for the index.
        (
            "home_index_below",
            &["fill(rsp + 8, 8)", "rsp - 0x28 + rcx + 0x26"],
            true,
        ),
        // The arguments of the tail call, not locals nothing reads.
        (
            "tail_argument",
            &["*(uint64_t*)(rsp + 0x28) = rcx + 1;", "return five("],
            true,
        ),
        (
            "tail_through_table",
            &["*(uint64_t*)(rsp + 0x28) = rdx * 2;", "/* tail call */"],
            true,
        ),
        (
            "tail_two",
            &[
                "*(uint64_t*)(rsp + 0x40) = rcx;",
                "*(uint64_t*)(rsp + 0x38) = 1;",
                "return eight(",
            ],
            true,
        ),
    ];
    let gcc: &[Expected] = &[
        (
            "home_local",
            &["frame.obj_c.f_0 = rdi + rsi;", "use(&frame.obj_c)"],
            false,
        ),
        (
            "home_end",
            &["frame.slot_c = rdi ^ 5;", "down(&frame.obj_8)"],
            false,
        ),
        (
            "two_types",
            &["uint32_t local_4;", "*(float*)&local_4 > 2.0f"],
            false,
        ),
        (
            "middle",
            &["uint32_t arr_38[8];", "use(frame.arr_38)"],
            false,
        ),
        ("variable_frame", &["= rsp - 0x18 - v1;"], true),
        // An object of any size may lie in the arguments of this convention.
        ("stack_argument", &["use(rsp + 8)"], true),
        (
            "tail_two",
            &[
                "*(uint64_t*)(rsp + 0x10) = rdi;",
                "*(uint64_t*)(rsp + 8) = 1;",
                "return eight(",
            ],
            true,
        ),
    ];
    for (file, functions) in [("locals.dll", msvc), ("locals_gcc.so", gcc)] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/stack_locals")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-locals-{file}"), &bytes);
        let store = cold.store("store");
        for (name, parts, raw) in functions {
            let text = |flags: &[&str]| {
                let mut args = vec!["decompile", cold.path.as_str(), name];
                args.extend_from_slice(flags);
                ok(&store, &args)["pseudocode"].as_str().unwrap().to_owned()
            };
            let stored = text(&["--quiet"]);
            assert!(stored.contains("(rsp "), "{file} {name}: {stored}");
            let shown = text(&["--readable", "--quiet"]);
            for part in *parts {
                assert!(shown.contains(part), "{file} {name} {part}: {shown}");
            }
            let code = shown
                .lines()
                .filter(|line| !line.starts_with("//"))
                .map(|line| line.split("/*~ ").next().unwrap())
                .any(|line| line.contains("rsp"));
            assert_eq!(code, *raw, "{file} {name}: {shown}");
        }
    }
}

/// The slots above the stack pointer a part of a function starts with are
/// that function's frame, which it handed pointers to on before it jumped
/// there: `parts.c` has what may write each of them. They keep their
/// addresses, as do those of code nothing shows to be entered by a call.
#[test]
fn the_readable_view_names_no_slots_of_a_part_of_a_function() {
    // An address, and what its text has. Each of the first `called` is a
    // function that is called, whose slots are named.
    type Expected = (&'static str, &'static [&'static str]);
    let msvc: &[Expected] = &[
        ("0x180001000", &["stack_40 = rcx;", "+ stack_40;"]),
        ("0x1800012b0", &["stack_30 = rcx;", "return stack_30 + "]),
        // The loop: `use` was given `pair`, which each `other` may write.
        (
            "0x18000113f",
            &[
                "// part of chained: chained unwind record",
                "*(uint64_t*)(rsp + 0x20) = rdi;",
                "+ *(uint64_t*)(rsp + 0x20))",
                "down(rsp + 0x20)",
            ],
        ),
        (
            "0x180001192",
            &[
                "// part of chained: chained unwind record",
                "*(uint64_t*)(rsp + 0x20) = 1;",
                "down(rsp + 0x20)",
            ],
        ),
        // A leaf function has no unwind row, and none calls this one.
        ("0x1800012d0", &["*(uint64_t*)(rsp + 0x30) = rcx;"]),
    ];
    let gcc: &[Expected] = &[
        ("0x1120", &["stack_10 = rdi;", "+ stack_10;"]),
        // `use` was given `x`, which the first `six` may write.
        (
            "0x1050",
            &[
                "// part of cold: cold part",
                "*(uint64_t*)(rsp + 8) = 5;",
                "six(*(uint64_t*)(rsp + 8), 3, ",
            ],
        ),
        (
            "0x1094",
            &[
                "// part of cold_without_frame: cold part",
                "*(uint64_t*)(rsp + 0x18) = 5;",
            ],
        ),
        ("0x10e0", &["*(uint64_t*)(rsp + 0x10) = rdi;"]),
    ];
    // Entered by `goto *p`; the store through `ext` may write the slot.
    let labels: &[Expected] = &[
        (
            "0x1030",
            &[
                "*(uint64_t*)(rsp + 0x10) = 5;",
                "= *(uint64_t*)(rsp + 0x10) * 3;",
            ],
        ),
        (
            "0x1058",
            &[
                "*(uint64_t*)(rsp + 0x10) = 5;",
                "= *(uint64_t*)(rsp + 0x10) * 3;",
            ],
        ),
        (
            "0x1079",
            &[
                "*(uint64_t*)(rsp + 0x10) = 5;",
                "= *(uint64_t*)(rsp + 0x10) * 3;",
            ],
        ),
    ];
    for (file, called, functions) in [
        ("parts.dll", 2, msvc),
        ("parts_gcc.so", 1, gcc),
        ("labels_gcc.so", 0, labels),
    ] {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/stack_locals")
                .join(file),
        )
        .unwrap();
        let cold = Cold::new(&format!("onecall-parts-{file}"), &bytes);
        let store = cold.store("store");
        for (index, (address, parts)) in functions.iter().enumerate() {
            let shown = ok(
                &store,
                &[
                    "decompile",
                    cold.path.as_str(),
                    address,
                    "--readable",
                    "--assume-entry",
                ],
            )["pseudocode"]
                .as_str()
                .unwrap()
                .to_owned();
            for part in *parts {
                assert!(shown.contains(part), "{file} {address} {part}: {shown}");
            }
            assert_eq!(
                shown.contains("(rsp + "),
                index >= called,
                "{file} {address}: {shown}"
            );
        }
    }
}

/// The slots above the stack pointer a part of a function starts with are
/// that function's frame: the header of the part ends at the last one its own
/// text reads, not at the slot a saved register is given back from. A
/// function that is called keeps every slot up to the one it reads, as its
/// callers fill them (`pieces.c` of fixture `stack_locals`).
#[test]
fn the_header_of_a_part_ends_at_the_last_slot_its_text_reads() {
    let bytes = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/stack_locals/pieces.dll"),
    )
    .unwrap();
    let cold = Cold::new("onecall-part-headers", &bytes);
    let registers = "uint64_t rcx, uint64_t rdx, uint64_t r8, uint64_t r9";
    let up_to = |last: u32| {
        (0x28..=last)
            .step_by(8)
            .fold(registers.to_owned(), |list, slot| {
                format!("{list}, uint64_t stack_{slot:x}")
            })
    };
    for (file, view) in [("rows.tsv", &[][..]), ("readable.tsv", &["--readable"])] {
        let mut rows = sweep_export_with(&cold, "store", file, view);
        // The own text of a part that the text of `bare`, `middle` or `given`
        // prints.
        for (address, _, text, _) in rows.iter_mut().filter(|row| row.1 == "part") {
            let part = [
                "decompile",
                cold.path.as_str(),
                address,
                "--readable",
                "--assume-entry",
            ];
            let own = ok(&cold.store("store"), &part);
            own["pseudocode"].as_str().unwrap().clone_into(text);
        }
        // Whose code it is, its headers in the order of the code, and what
        // the text of each reads highest in the frame.
        for (owner, parts) in [
            (
                "bare",
                [(String::new(), "+ 0x20)"), (String::new(), "+ 0x20)")],
            ),
            // The loop reads `pair[3]`.
            (
                "middle",
                [(up_to(0x38), "+ 0x38)"), (String::new(), "+ 0x20)")],
            ),
            // Both read `f`; the loop `e` too.
            (
                "given",
                [(up_to(0x78), "+ 0x78)"), (up_to(0x78), "+ 0x78)")],
            ),
        ] {
            let texts: Vec<&str> = rows
                .iter()
                .map(|(_, _, text, _)| text.as_str())
                .filter(|text| text.starts_with(&format!("// part of {owner}: ")))
                .collect();
            assert_eq!(texts.len(), parts.len(), "{owner}: {rows:?}");
            for (text, (list, highest)) in texts.iter().zip(&parts) {
                let header = text.lines().find(|line| line.ends_with(") {")).unwrap();
                let (_, shown) = header.split_once('(').unwrap();
                assert_eq!(shown, format!("{list}) {{"), "{owner}: {text}");
                assert!(text.contains(highest), "{owner}: {text}");
            }
        }
        // `h` is the eighth argument.
        let taken = rows
            .iter()
            .map(|(_, _, text, _)| text.as_str())
            .find(|text| text.contains(" taken(uint64_t rcx"))
            .unwrap();
        assert!(
            taken.contains(&format!(" taken({}) {{", up_to(0x40))),
            "{taken}"
        );
        let gives = rows
            .iter()
            .map(|(_, _, text, _)| text.as_str())
            .find(|text| text.contains("return taken("))
            .unwrap();
        for number in 3..=7 {
            assert!(gives.contains(&format!("{number}, ")), "{gives}");
        }
    }
}

/// `says` names a string, then keeps its result in RAX over the call of a
/// function that returns nothing (`call.so` of fixture `kept_result`), and
/// its text returns what that call does: with the prototypes it is partial. The excerpt
/// around the string's use, which shows them, says so where the text of the
/// row, which does not, is cut.
#[test]
fn an_excerpt_has_the_status_of_the_text_with_its_types() {
    let scratch = fixtures::Scratch::new("onecall-excerpt-status");
    let import_root = scratch.0.join("inputs");
    std::fs::create_dir_all(&import_root).unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/kept_result/call.so");
    let path = import_root.join("call.so");
    std::fs::copy(source, &path).unwrap();
    let store = scratch.0.join("store");
    let loaded = Command::new(env!("CARGO_BIN_EXE_zword"))
        .arg("types-load")
        .arg(&path)
        .arg("--store")
        .arg(&store)
        .output()
        .unwrap();
    assert!(loaded.status.success(), "{loaded:?}");
    let mut server = Server::start(&store, &import_root, &[]);
    for (types, status) in [(true, "partial"), (false, "complete")] {
        let found = text_payload(&server.call(
            "find_string",
            json!({
                "path": "call.so", "text": "the pool is counted", "annotations": types,
                "decompile_rows": 1, "decompile_bytes": 200,
            }),
        ));
        let row = &found["decompiled"][0];
        let excerpt = &row["at_uses"];
        assert_eq!(row["complete_text"], false, "{found}");
        assert_eq!(excerpt["status"], status, "{found}");
        // The rest of the row's text is the stored one too.
        let arguments = &row["next_call"]["arguments"];
        let rest = text_payload(&server.call("decompile", arguments.clone()));
        let mut stored = arguments.clone();
        stored["offset"] = json!(0);
        let whole = text_payload(&server.call("decompile", stored));
        assert_eq!(whole["complete_text"], true, "{whole}");
        assert_eq!(
            format!(
                "{}{}",
                row["pseudocode"].as_str().unwrap(),
                rest["pseudocode"].as_str().unwrap()
            ),
            whole["pseudocode"],
            "{found}"
        );
        assert_eq!(excerpt["partial"].is_string(), types, "{found}");
    }
}

/// `tests/fixtures/part_rows/parts.dll` (see its README): over MCP a part its
/// owner prints is one line, and `assume_entry` gets its own text.
#[test]
fn the_mcp_server_names_the_owner_of_a_part_it_prints() {
    let scratch = fixtures::Scratch::new("onecall-part");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/part_rows");
    let store = scratch.0.join("store");
    fs::create_dir_all(&store).unwrap();
    let mut server = Server::start(&store, &root, &[]);
    let mut ask = |entry: bool| {
        let path = root.join("parts.dll");
        let arguments = json!({
            "path": path, "address": "0x180001188", "readable": true, "assume_entry": entry,
        });
        server.call("decompile", arguments).to_string()
    };
    let named = ask(false);
    assert!(
        named.contains("// part of walk (0x180001170), printed there"),
        "{named}"
    );
    assert!(named.contains("assume_entry: true"), "{named}");
    assert!(!named.contains("over the limit"), "{named}");
    let own = ask(true);
    assert!(own.contains("over the limit"), "{own}");
}
