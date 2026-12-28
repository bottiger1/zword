//! Saved annotations through the `zword` CLI and the `zword-mcp` server:
//! set, show at read time, list, export and import, and concurrent writers
//! in separate processes on one store.
//!
//! Addresses are the literals documented in `common/onecall_fixtures.rs`:
//! `main` at 0x400100 calls `helper` at 0x400110 from 0x400107 and
//! addresses the string at 0x600200.

use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Command, Stdio},
};

use serde_json::{Value, json};

#[path = "common/native_fixtures.rs"]
mod fixtures;
#[path = "common/onecall_fixtures.rs"]
mod onecall_fixtures;

fn zword(store: &Path, args: &[&str]) -> Value {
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
    serde_json::from_str(stdout.trim())
        .unwrap_or_else(|error| panic!("{args:?} printed invalid JSON ({error}): {stdout}"))
}

fn fixture(directory: &Path) -> std::path::PathBuf {
    std::fs::create_dir_all(directory).unwrap();
    let path = directory.join("fixture.elf");
    std::fs::write(&path, onecall_fixtures::elf(fixtures::elf64())).unwrap();
    path
}

#[test]
fn annotations_are_saved_shown_listed_exported_and_imported() {
    let scratch = fixtures::Scratch::new("annotations-cli");
    let store = scratch.0.join("store");
    let path = fixture(&scratch.0.join("inputs"));
    let path = path.to_str().unwrap();

    let before = zword(&store, &["decompile", path, "main"]);
    let id = before["binary_id"].as_str().unwrap().to_owned();
    let before = zword(&store, &["decompile", &id, "main"]);
    assert!(before.get("annotations").is_none(), "{before}");
    let callees_before = zword(&store, &["callees", &id, "main"]);

    let edits = json!([
        {"kind": "function_name", "address": "0x400110", "value": "do_work"},
        {"kind": "function_comment", "address": "0x400100", "value": "entry of the program"},
        {"kind": "address_comment", "address": "0x400107", "value": "calls the worker"},
        {"kind": "global_name", "address": "0x600200", "value": "g_greeting"},
        {"kind": "note", "key": "conclusions", "value": "a greeting printer"},
        {"kind": "tag", "key": "reviewed"},
    ]);
    let applied = zword(
        &store,
        &[
            "annotate",
            &id,
            "--edits",
            &edits.to_string(),
            "--author",
            "tester",
        ],
    );
    assert_eq!(applied["status"], "applied", "{applied}");
    assert_eq!(applied["revision"], 1);
    assert_eq!(applied["outcomes"]["created"], 6);

    // A bad batch applies nothing and names the bad edit.
    let bad = json!([
        {"kind": "function_name", "address": "0x400100", "value": "fine_name"},
        {"kind": "function_name", "address": "0x400130", "value": "sub_400130"},
    ]);
    let rejected = zword(&store, &["annotate", &id, "--edits", &bad.to_string()]);
    assert_eq!(rejected["status"], "rejected", "{rejected}");
    assert_eq!(rejected["errors"][0]["index"], 1);
    assert_eq!(rejected["revision"], 1);

    // Variable names are checked against the pseudocode.
    let variable = zword(
        &store,
        &[
            "annotate",
            &id,
            "--kind",
            "variable_name",
            "--address",
            "0x400100",
            "--variable",
            "no_such_variable",
            "--value",
            "count",
        ],
    );
    assert_eq!(variable["status"], "rejected", "{variable}");
    assert!(
        variable["errors"][0]["message"]
            .as_str()
            .unwrap()
            .contains("not a parameter or local"),
        "{variable}"
    );

    let after = zword(&store, &["decompile", &id, "main"]);
    let text = after["pseudocode"].as_str().unwrap();
    assert!(text.contains("do_work"), "{text}");
    assert!(text.contains("// calls the worker"), "{text}");
    assert_eq!(after["annotations"]["applied"], true, "{after}");
    assert_eq!(after["annotations"]["revision"], 1);
    assert_eq!(
        after["annotations"]["function"]["comment"],
        "entry of the program"
    );
    // The stored text is unchanged and available on request.
    let plain = zword(&store, &["decompile", &id, "main", "--no-annotations"]);
    assert_eq!(plain, before);
    let callees_plain = zword(&store, &["callees", &id, "main", "--no-annotations"]);
    assert_eq!(callees_plain, callees_before);

    // Rows name the annotated function beside its observed name.
    let callees = zword(&store, &["callees", &id, "main"]);
    let rows = callees["callees"].as_array().unwrap();
    let worker = rows
        .iter()
        .find(|row| row["address"] == "0x400110")
        .unwrap_or_else(|| panic!("{callees}"));
    assert_eq!(worker["annotation"]["name"], "do_work", "{worker}");
    assert_eq!(worker["name"], "helper", "{worker}");

    // find-function finds the annotated name; decompile accepts it.
    let found = zword(&store, &["find-function", &id, "do_work"]);
    assert_eq!(
        found["annotated_matches"]["rows"][0]["address"], "0x400110",
        "{found}"
    );
    let by_name = zword(&store, &["decompile", &id, "do_work"]);
    assert_eq!(by_name["address"], "0x400110", "{by_name}");
    assert_eq!(by_name["annotation_match"]["name"], "do_work", "{by_name}");

    // Listing, filters and history.
    let listed = zword(&store, &["annotations", &id]);
    assert_eq!(listed["total"], 6, "{listed}");
    assert_eq!(listed["entries"][0]["by"], "user");
    assert_eq!(listed["entries"][0]["author"], "tester");
    let names = zword(&store, &["annotations", &id, "--kind", "function_name"]);
    assert_eq!(names["total"], 1);
    let renamed = zword(
        &store,
        &[
            "annotate",
            &id,
            "--kind",
            "function_name",
            "--address",
            "0x400110",
            "--value",
            "worker",
            "--by",
            "agent",
        ],
    );
    assert_eq!(
        renamed["edits"][0]["previous"]["value"], "do_work",
        "{renamed}"
    );
    let history = zword(
        &store,
        &[
            "annotations",
            &id,
            "--history",
            "--kind",
            "function_name",
            "--address",
            "0x400110",
        ],
    );
    assert_eq!(history["status"], "complete", "{history}");
    let values: Vec<&Value> = history["history"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| &row["value"])
        .collect();
    assert_eq!(values, [&json!("worker"), &json!("do_work")]);

    // Export, then import into another store that holds the same binary.
    let document = scratch.0.join("annotations.json");
    let exported = zword(
        &store,
        &[
            "annotations-export",
            &id,
            "--out",
            document.to_str().unwrap(),
        ],
    );
    assert_eq!(exported["entry_count"], 6, "{exported}");
    let other = scratch.0.join("other");
    zword(&other, &["import", path]);
    let imported = zword(
        &other,
        &["annotations-import", &id, document.to_str().unwrap()],
    );
    assert_eq!(imported["status"], "applied", "{imported}");
    let copy = zword(&other, &["annotations-export", &id]);
    let original = zword(&store, &["annotations-export", &id]);
    assert_eq!(statements(&copy), statements(&original));
    // A replace with a smaller document removes the rest.
    let mut smaller: Value = serde_json::from_slice(&std::fs::read(&document).unwrap()).unwrap();
    smaller["entries"].as_array_mut().unwrap().truncate(2);
    std::fs::write(&document, smaller.to_string()).unwrap();
    let replaced = zword(
        &other,
        &[
            "annotations-import",
            &id,
            document.to_str().unwrap(),
            "--replace",
        ],
    );
    assert_eq!(replaced["outcomes"]["removed"], 4, "{replaced}");
    assert_eq!(zword(&other, &["annotations", &id])["total"], 2);
}

/// A newline-delimited JSON-RPC session with a `zword-mcp` child.
struct Server {
    child: std::process::Child,
    reader: BufReader<std::process::ChildStdout>,
    next: u64,
}

impl Server {
    fn start(store: &Path, import_root: &Path) -> Self {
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
                "clientInfo": {"name": "annotations-test", "version": "1"},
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

    /// The JSON answer of a tool call.
    fn call(&mut self, tool: &str, arguments: Value) -> Value {
        let result = self.request("tools/call", json!({"name": tool, "arguments": arguments}));
        assert_eq!(result["isError"], false, "{tool}: {result}");
        let text = result["content"][0]["text"].as_str().unwrap();
        serde_json::from_str(text).unwrap()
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
fn concurrent_servers_share_one_annotation_set() {
    let scratch = fixtures::Scratch::new("annotations-mcp");
    let store = scratch.0.join("store");
    let inputs = scratch.0.join("inputs");
    fixture(&inputs);
    let mut first = Server::start(&store, &inputs);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let mode = std::fs::metadata(&store).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "MCP store root is not owner-only");
    }
    let before = first.call("decompile", json!({"path": "fixture.elf", "name": "main"}));
    let id = before["binary_id"].as_str().unwrap().to_owned();
    let before = first.call("decompile", json!({"binary_id": id, "name": "main"}));

    // Two server processes write at once; no batch is lost.
    let writers: Vec<_> = (0..2)
        .map(|writer| {
            let (store, inputs, id) = (store.clone(), inputs.clone(), id.clone());
            std::thread::spawn(move || {
                let mut server = Server::start(&store, &inputs);
                for step in 0..15 {
                    let answer = server.call(
                        "annotate",
                        json!({
                            "binary_id": id,
                            "edits": [{"kind": "note", "key": format!("w{writer}-{step}"), "value": "x"}],
                        }),
                    );
                    assert_eq!(answer["status"], "applied", "{answer}");
                }
            })
        })
        .collect();
    let applied = first.call(
        "annotate",
        json!({
            "binary_id": id,
            "edits": [{"kind": "function_name", "address": "0x400110", "value": "do_work"}],
            "author": "first",
        }),
    );
    assert_eq!(applied["status"], "applied", "{applied}");
    for writer in writers {
        writer.join().unwrap();
    }
    let listed = first.call("annotations", json!({"binary_id": id, "kind": "note"}));
    assert_eq!(listed["total"], 30, "{listed}");
    assert_eq!(listed["revision"], 31);
    assert_eq!(listed["entries"][0]["by"], "agent");

    // The server that answered before shows the new name now (its cached
    // answer is keyed by the annotation revision), and not on request.
    let after = first.call("decompile", json!({"binary_id": id, "name": "main"}));
    assert!(
        after["pseudocode"].as_str().unwrap().contains("do_work"),
        "{after}"
    );
    let plain = first.call(
        "decompile",
        json!({"binary_id": id, "name": "main", "annotations": false}),
    );
    assert_eq!(plain["pseudocode"], before["pseudocode"]);
    assert!(plain.get("annotations").is_none());
    let found = first.call("find_function", json!({"binary_id": id, "name": "do_work"}));
    assert_eq!(found["annotated_matches"]["total"], 1, "{found}");
    let listed = first.call("list_functions", json!({"binary_id": id}));
    assert!(
        listed["functions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["annotation"]["name"] == "do_work"),
        "{listed}"
    );

    // Export from one server, import into a new store through another.
    let document = first.call("export_annotations", json!({"binary_id": id}));
    assert_eq!(document["entry_count"], 31, "{document}");
    let other = scratch.0.join("other");
    let mut second = Server::start(&other, &inputs);
    second.call("decompile", json!({"path": "fixture.elf", "name": "main"}));
    let imported = second.call(
        "import_annotations",
        json!({"binary_id": id, "document": document}),
    );
    assert_eq!(imported["status"], "applied", "{imported}");
    let again = second.call("export_annotations", json!({"binary_id": id}));
    assert_eq!(statements(&again), statements(&document));
}

/// The entries of an exported document without `revision`, which counts
/// the revisions of the store that exported it.
fn statements(document: &Value) -> Vec<Value> {
    document["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            let mut entry = entry.clone();
            entry.as_object_mut().unwrap().remove("revision");
            entry
        })
        .collect()
}

/// `call_move` of `tests/fixtures/stated_tables` calls through a pointer,
/// which nothing in the image resolves. The function a user states for it is
/// shown beside the call, never in place of it, and listed as stated.
#[test]
fn a_stated_call_target_is_shown_as_stated() {
    for (file, site, caller, target) in [
        ("tables.dll", "0x18000118a", "0x180001170", "0x180001200"),
        ("tables.so", "0x10e8", "0x10d0", "0x1380"),
    ] {
        let scratch = fixtures::Scratch::new(&format!("annotations-target-{file}"));
        let store = scratch.0.join("store");
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/stated_tables")
            .join(file);
        let path = path.to_str().unwrap();
        let text = |flags: &[&str]| {
            let mut arguments = vec!["decompile", path, "call_move"];
            arguments.extend(flags);
            zword(&store, &arguments)["pseudocode"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let before = text(&[]);
        let state = |address: &str, value: &str| {
            zword(
                &store,
                &[
                    "annotate",
                    path,
                    "--kind",
                    "call_target",
                    "--address",
                    address,
                    "--value",
                    value,
                ],
            )
        };
        state(site, target);
        let comment = format!("  // call target stated: codec_close at {site}");
        let expected: String = before
            .lines()
            .map(|line| {
                let called = line.trim_start().starts_with("(**(");
                format!("{line}{}\n", if called { comment.as_str() } else { "" })
            })
            .collect();
        assert!(expected.contains(&comment), "{file}: {before}");
        assert_eq!(text(&[]).trim_end(), expected.trim_end(), "{file}");
        assert!(text(&["--readable"]).contains(&comment), "{file}");
        assert_eq!(text(&["--no-annotations"]), before, "{file}");

        let callees = zword(&store, &["callees", path, "call_move"]);
        let row = &callees["stated_callees"]["calls"][0];
        assert_eq!(row["site"], site, "{file}: {callees}");
        assert_eq!(row["target"], target, "{file}: {callees}");
        assert_eq!(row["source"], "annotation", "{file}: {callees}");
        let callers = zword(&store, &["callers", path, "codec_close"]);
        let row = &callers["stated_callers"]["calls"][0];
        assert_eq!(row["function"]["address"], caller, "{file}: {callers}");
        // Another function has nothing to do with it.
        let other = zword(&store, &["callees", path, "call_area"]);
        assert!(other.get("stated_callees").is_none(), "{file}: {other}");

        // The lines a sweep stores do not say which calls they print.
        let prepared = zword(&store, &["sweep-prepare", path]);
        let sweep = prepared["sweep_id"].as_str().unwrap();
        zword(&store, &["sweep-run", path, sweep, "--all"]);
        assert!(text(&[]).contains(&comment), "{file}");

        // Where no function starts, the text says so.
        state(site, &format!("{target}1"));
        assert!(
            text(&[]).contains("(no function starts there)"),
            "{file}: {}",
            text(&[])
        );
    }
}

/// The code says what a direct call calls: a statement about one is not
/// shown in the text, and the answer says why.
#[test]
fn a_target_stated_for_a_direct_call_is_not_shown() {
    let scratch = fixtures::Scratch::new("annotations-target-direct");
    let store = scratch.0.join("store");
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/this_classes/shapes.dll");
    let path = path.to_str().unwrap();
    let before = zword(&store, &["decompile", path, "0x1800010c0"]);
    zword(
        &store,
        &[
            "annotate",
            path,
            "--kind",
            "call_target",
            "--address",
            "0x1800010cd",
            "--value",
            "0x1800011e0",
        ],
    );
    let after = zword(&store, &["decompile", path, "0x1800010c0"]);
    assert_eq!(before["pseudocode"], after["pseudocode"]);
    let row = &after["annotations"]["call_targets"]["calls"][0];
    assert_eq!(row["shown"], false, "{after}");
    assert!(
        row["reason"].as_str().unwrap().contains("direct call"),
        "{after}"
    );
}

/// A stated function is for a call the code leaves open. The image says what
/// a call of an import goes to; an address without a call has none; and code
/// that stands apart from its function is still of that function.
#[test]
fn a_stated_target_yields_to_what_the_image_says() {
    struct Case {
        file: &'static str,
        /// A call through a pointer in a part of `holder` that stands apart.
        open: &'static str,
        holder: &'static str,
        /// The start of a function, inside a call, a call of an import.
        idle: [(&'static str, &'static str); 3],
        /// `rank` through its slot in `drive`.
        slot: &'static str,
        drive: &'static str,
        import: &'static str,
        target: &'static str,
    }
    for case in [
        Case {
            file: "calls.dll",
            open: "0x1800012dc",
            holder: "spread",
            idle: [
                ("0x180001180", "no call"),
                ("0x1800012dd", "no instruction starts there"),
                ("0x18000134c", "GetTickCount"),
            ],
            slot: "0x1800011a5",
            drive: "0x180001180",
            import: "GetTickCount();",
            target: "0x180001370",
        },
        Case {
            file: "calls.so",
            open: "0x101c",
            holder: "rarely",
            idle: [
                ("0x1100", "no call"),
                ("0x101d", "no instruction starts there"),
                ("0x12cc", "time_now"),
            ],
            slot: "0x1137",
            drive: "0x1100",
            import: "time_now(?);",
            target: "0x11c0",
        },
    ] {
        let file = case.file;
        let scratch = fixtures::Scratch::new(&format!("annotations-yields-{file}"));
        let store = scratch.0.join("store");
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/stated_calls")
            .join(file);
        let path = path.to_str().unwrap();
        let text = |function: &str| {
            zword(&store, &["decompile", path, function])["pseudocode"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let state = |site: &str, target: &str| {
            let answer = zword(
                &store,
                &[
                    "annotate",
                    path,
                    "--kind",
                    "call_target",
                    "--address",
                    site,
                    "--value",
                    target,
                ],
            );
            answer["edits"][0]["warning"].clone()
        };
        let ticks = text("ticks");
        assert!(ticks.contains(case.import), "{file}: {ticks}");
        for (site, reason) in case.idle {
            let warning = state(site, case.target);
            assert!(
                warning.as_str().is_some_and(|text| text.contains(reason)),
                "{file} {site}: {warning}"
            );
        }
        assert_eq!(text("ticks"), ticks, "{file}");

        // Outside the image, inside a function, and right.
        assert!(state(case.open, "0x10").to_string().contains("outside"));
        let inside = format!("{:#x}", parse(case.target) + 1);
        assert!(
            state(case.open, &inside)
                .to_string()
                .contains("no function"),
            "{file}"
        );
        assert!(state(case.open, case.target).is_null(), "{file}");
        let comment = format!("  // call target stated: twice at {}", case.open);
        assert!(text(case.holder).contains(&comment), "{file}");

        let listed = zword(&store, &["annotations", path, "--kind", "call_target"]);
        for entry in listed["entries"].as_array().unwrap() {
            let open = entry["key"] == case.open;
            assert_eq!(entry["warning"].is_null(), open, "{file}: {listed}");
        }

        let callees = zword(&store, &["callees", path, case.holder]);
        let calls = callees["stated_callees"]["calls"].as_array().unwrap();
        assert!(
            calls
                .iter()
                .any(|row| row["site"] == case.open && row["warning"].is_null()),
            "{file}: {callees}"
        );
        let callers = zword(&store, &["callers", path, "twice"]);
        for row in callers["stated_callers"]["calls"].as_array().unwrap() {
            if row["site"] == case.open {
                assert_eq!(row["fragment_of"]["name"], case.holder, "{file}: {callers}");
                assert!(row["warning"].is_null(), "{file}: {callers}");
            } else {
                assert!(row["warning"].is_string(), "{file}: {callers}");
            }
        }

        // The class of a parameter is a guess at the function a slot runs.
        zword(
            &store,
            &[
                "types-define",
                path,
                "--c",
                "struct Shape { void *table; };",
            ],
        );
        zword(
            &store,
            &[
                "types-apply",
                path,
                "--address",
                case.drive,
                "--signature",
                "int drive(struct Shape *s, int n)",
            ],
        );
        assert!(text(case.drive).contains("Shape::slot_2"), "{file}");
        assert!(state(case.slot, case.target).is_null(), "{file}");
        let drive = text(case.drive);
        assert!(!drive.contains("Shape::slot_2"), "{file}: {drive}");
        assert!(drive.contains("Shape::slot_1"), "{file}: {drive}");
        let comment = format!("// call target stated: twice at {}", case.slot);
        assert!(drive.contains(&comment), "{file}: {drive}");
    }
}

fn parse(address: &str) -> u64 {
    u64::from_str_radix(address.trim_start_matches("0x"), 16).unwrap()
}

/// A function that adds one loaded value to 1000 places, to one more in
/// `release` 1, and ends with `last`. Each addition is a line of its text.
fn long_function(release: u32, last: &[u8]) -> Vec<u8> {
    let mut code = vec![0x8b, 0x07]; // mov eax, [rdi]
    for index in 0..1000 + release {
        code.extend([0x01, 0x87]); // add [rdi + 8 * index + 8], eax
        code.extend((8 * index + 8).to_le_bytes());
    }
    code.extend(last);
    code.push(0xc3);
    fixtures::elf64_code(&code)
}

/// The lines an answer's text gets in front are not the function's: a reply
/// cut to a byte budget has them, and its offsets count without them.
#[test]
fn a_long_text_with_lines_in_front_is_cut_as_one_without() {
    let scratch = fixtures::Scratch::new("annotations-mcp-long");
    let inputs = scratch.0.join("inputs");
    std::fs::create_dir_all(&inputs).unwrap();
    // The last one has an instruction that is not modeled: xgetbv.
    let files: [(&str, u32, &[u8]); 3] = [
        ("old.elf", 0, &[]),
        ("new.elf", 1, &[]),
        ("partial.elf", 1, &[0x0f, 0x01, 0xd0]),
    ];
    let paths = files.map(|(name, release, last)| {
        let path = inputs.join(name);
        std::fs::write(&path, long_function(release, last)).unwrap();
        path.to_str().unwrap().to_owned()
    });
    let [old, new, partial] = paths.each_ref().map(String::as_str);
    let annotate = |store: &Path, path: &str, edits: Value| {
        let applied = zword(store, &["annotate", path, "--edits", &edits.to_string()]);
        assert_eq!(applied["status"], "applied", "{applied}");
    };
    // A name saved on a text no store has here, as one of another revision.
    let other = scratch.0.join("other");
    annotate(
        &other,
        new,
        json!([{"kind": "variable_name", "address": "0x1000", "variable": "v1", "value": "sum"}]),
    );
    let shown = zword(&other, &["decompile", new, "0x1000"]);
    let artifact = shown["decompilation"]["artifact_id"].as_str().unwrap();
    let exported = zword(&other, &["annotations-export", new]).to_string();
    assert!(exported.contains(artifact), "{exported}");
    let document = scratch.0.join("saved.json");
    std::fs::write(&document, exported.replace(artifact, &"5a".repeat(32))).unwrap();
    let document = document.to_str().unwrap();

    for (name, new, named, carried) in [
        ("plain", new, false, false),
        ("named", new, true, false),
        ("carried", new, false, true),
        ("both", new, true, true),
        ("partial", partial, false, false),
    ] {
        let store = scratch.0.join(name);
        zword(&store, &["import", new]);
        if named {
            let reply = zword(&store, &["annotations-import", new, document]);
            assert_eq!(reply["status"], "applied", "{reply}");
        }
        if carried {
            // The text it names is another one in the new release.
            annotate(
                &store,
                old,
                json!([{"kind": "variable_name", "address": "0x1000", "variable": "v1",
                        "value": "total"}]),
            );
            zword(&store, &["annotations-carry", old, new]);
        }
        let text = |more: &[&str]| {
            let args = ["decompile", new, "0x1000", "--max-bytes", "1000000"];
            let shown = zword(&store, &[&args[..], more].concat());
            assert_eq!(shown["complete_text"], true, "{shown}");
            shown["pseudocode"].as_str().unwrap().to_owned()
        };
        let whole = text(&[]);
        let code = text(&["--no-annotations"]);
        assert!(code.lines().count() > 1000, "{code}");
        let is_partial = code.starts_with("// partial: ");
        assert_eq!(is_partial, new == partial, "{code}");
        let front = whole.strip_suffix(code.as_str()).unwrap();
        let mut lines = front.lines();
        let not_applied = named.then(|| lines.next().unwrap());
        assert!(not_applied.is_none_or(|line| line.starts_with("// not applied, ")));
        let review = carried.then(|| lines.next().unwrap());
        assert!(review.is_none_or(|line| line.starts_with("// review: ")));
        assert_eq!(lines.next(), None, "{front}");
        let repeated = not_applied.map_or(String::new(), |line| format!("{line}\n"));

        let mut server = Server::start(&store, &inputs);
        let file = Path::new(new).file_name().unwrap().to_str().unwrap();
        for budget in [None, Some(2600), Some(2601), Some(5000), Some(100_000)] {
            let mut read = |plain: bool| {
                let mut arguments = json!({"path": file, "address": "0x1000"});
                if plain {
                    arguments["annotations"] = json!(false);
                }
                if let Some(budget) = budget {
                    arguments["max_reply_bytes"] = json!(budget);
                }
                let (mut joined, mut pages) = (String::new(), 0);
                loop {
                    let page = server.call("decompile", arguments);
                    let size = page.to_string().len();
                    assert!(budget.is_none_or(|budget| size <= budget), "{size}: {page}");
                    let text = page["pseudocode"].as_str();
                    let text = text.unwrap_or_else(|| panic!("{name} {budget:?}: {page}"));
                    joined += if pages > 0 && !plain {
                        text.strip_prefix(repeated.as_str()).unwrap()
                    } else {
                        text
                    };
                    pages += 1;
                    let Some(next) = page["next_offset"].as_u64() else {
                        return (joined, pages);
                    };
                    // The next page starts with the line after these.
                    let in_front = if plain { 0 } else { front.lines().count() };
                    let in_front = in_front + usize::from(is_partial);
                    assert_eq!(next as usize, joined.lines().count() - in_front, "{page}");
                    arguments = page["next_call"]["arguments"].clone();
                    assert_eq!(arguments["offset"], next);
                }
            };
            let (joined, pages) = read(false);
            assert!(pages > 1);
            assert!(joined == whole, "{name} {budget:?}: {joined}");
            let (joined, _) = read(true);
            assert!(joined == code, "{name} {budget:?}: {joined}");
        }
    }
}

/// The guesses of a readable text are made on the whole of it, and a page of
/// it has them too.
#[test]
fn a_readable_text_too_long_for_the_reply_comes_in_pages() {
    let scratch = fixtures::Scratch::new("annotations-mcp-readable");
    let inputs = scratch.0.join("inputs");
    std::fs::create_dir_all(&inputs).unwrap();
    let path = inputs.join("long.elf");
    std::fs::write(&path, long_function(0, &[])).unwrap();
    let store = scratch.0.join("store");
    let args = ["decompile", path.to_str().unwrap(), "0x1000"];
    let args = [&args[..], &["--max-bytes", "100000"]].concat();
    let quiet = zword(&store, &[&args[..], &["--quiet"]].concat());
    let whole = zword(&store, &[&args[..], &["--readable"]].concat());
    assert_ne!(whole["pseudocode"], quiet["pseudocode"], "no guess is made");
    let mut server = Server::start(&store, &inputs);
    let asked = json!({
        "path": "long.elf", "address": "0x1000", "readable": true, "max_bytes": 100_000,
    });
    let (joined, pages) = joined_pages(|arguments| server.call("decompile", arguments), asked);
    assert!(pages > 1);
    assert_eq!(joined, whole["pseudocode"]);
}

/// The text of the pages `call` answers from `arguments` on, and how many
/// they are.
fn joined_pages(mut call: impl FnMut(Value) -> Value, arguments: Value) -> (String, usize) {
    let mut arguments = arguments;
    let (mut joined, mut pages) = (String::new(), 0);
    let mut offset = 0;
    loop {
        let page = call(arguments);
        let text = page["pseudocode"].as_str();
        joined += text.unwrap_or_else(|| panic!("{page}"));
        pages += 1;
        assert_eq!(page["offset"].as_u64().unwrap_or(0), offset, "{page}");
        let Some(next) = page["next_offset"].as_u64() else {
            assert_eq!(page["complete_text"], pages == 1, "{page}");
            assert!(page.get("next_call").is_none(), "{page}");
            return (joined, pages);
        };
        assert_eq!(page["complete_text"], false, "{page}");
        assert!(next > offset, "{page}");
        offset = next;
        arguments = page["next_call"]["arguments"].clone();
        assert_eq!(arguments["offset"], next, "{page}");
    }
}

/// What is decided over a whole function is so on each of its pages: which
/// values of a register are a variable of their own, the objects of the frame
/// and their names. The functions are those of fixture `shown_pages`.
#[test]
fn the_pages_of_a_function_are_parts_of_one_text() {
    let scratch = fixtures::Scratch::new("annotations-one-text");
    let inputs = scratch.0.join("inputs");
    std::fs::create_dir_all(&inputs).unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/shown_pages");
    let [dll, pdb] = ["pages.dll", "pages.pdb"].map(|name| {
        let target = inputs.join(name);
        std::fs::copy(source.join(name), &target).unwrap();
        target.to_str().unwrap().to_owned()
    });
    let store = scratch.0.join("store");
    zword(&store, &["types-load", &dll, &pdb]);
    let mut server = Server::start(&store, &inputs);
    let (mut cut, mut cut_replies) = (0, 0);
    for (function, said) in [
        // The two pointers have a type each, and what is read last is the one
        // `find_item` returned.
        (
            "two_kinds",
            [
                "struct node *v1 = find_node(k);",
                "struct item *v3 = find_item(k);",
                "use_item(v3, k);",
            ],
        ),
        (
            "in_frame",
            ["struct place here;", "fill(&here, ", " = here.held;"],
        ),
        (
            "looped",
            [
                "int __cdecl looped(int k, struct board *b)",
                "items[",
                "return ",
            ],
        ),
    ] {
        for view in [&[][..], &["--readable"], &["--quiet"], &["--no-types"]] {
            let shown = |more: &[&str]| {
                zword(
                    &store,
                    &[&["decompile", &dll, function, "--no-pdb"], view, more].concat(),
                )
            };
            let whole = shown(&["--max-bytes", "1000000"]);
            assert_eq!(whole["complete_text"], true, "{whole}");
            let whole = whole["pseudocode"].as_str().unwrap();
            if view == ["--readable"] {
                for said in said {
                    assert!(whole.contains(said), "{function} {said}: {whole}");
                }
            }
            for percent in [12, 60, 80, 90, 97, 100, 103, 110, 125, 160] {
                let bytes = whole.len() * percent / 100;
                let read = |arguments: Value| {
                    let offset = arguments["offset"].as_u64();
                    if offset.is_some() {
                        // The next page is asked for as the same text.
                        let readable = arguments["readable"] == true;
                        assert_eq!(readable, view == ["--readable"], "{arguments}");
                        let types = arguments["types"] != false;
                        assert_eq!(types, view != ["--no-types"], "{arguments}");
                    }
                    let (offset, bytes) = (offset.unwrap_or(0).to_string(), bytes.to_string());
                    shown(&["--max-bytes", &bytes, "--offset", &offset])
                };
                let (joined, pages) = joined_pages(read, json!({}));
                assert_eq!(joined, whole, "{function} {view:?} {percent}");
                cut += usize::from(pages > 1);
                if view != ["--readable"] && !view.is_empty() {
                    continue;
                }
                for budget in ["max_bytes", "max_reply_bytes"] {
                    // The reply has more in it than its text.
                    let bytes = bytes + if budget == "max_bytes" { 0 } else { 3000 };
                    let arguments = json!({
                        "path": "pages.dll", "name": function, "pdb": false,
                        "readable": !view.is_empty(), (budget): bytes,
                    });
                    let read = |arguments: Value| {
                        let page = server.call("decompile", arguments);
                        if page["error"] != "reply_budget_too_small" {
                            return page;
                        }
                        // Followed as a client does.
                        server.call("decompile", page["retry"]["arguments"].clone())
                    };
                    let (joined, pages) = joined_pages(read, arguments);
                    assert_eq!(joined, whole, "{function} {view:?} {budget} {percent}");
                    if budget == "max_bytes" {
                        cut += usize::from(pages > 1);
                    } else {
                        cut_replies += usize::from(pages > 1);
                    }
                }
            }
        }
        // The first page lists what the types show, the next ones count it, and
        // every page of a full answer lists it.
        let mut page = |offset: usize, detail: &str| {
            server.call(
                "decompile",
                json!({"path": "pages.dll", "name": function, "pdb": false, "detail": detail,
                       "max_bytes": 1000, "offset": offset, "max_reply_bytes": 60_000}),
            )["types"]
                .clone()
        };
        let first = page(0, "brief");
        assert!(first["substitutions"].is_array(), "{first}");
        assert!(first.get("not_listed").is_none(), "{first}");
        let second = page(9, "brief");
        assert!(second.get("substitutions").is_none(), "{second}");
        assert_eq!(
            second["not_listed"]["substitutions"], first["substitution_count"],
            "{second}"
        );
        assert_eq!(page(9, "full")["substitutions"], first["substitutions"]);
        // The line records of the same text.
        let rows = |offset: usize, bytes: usize| {
            let (offset, bytes) = (offset.to_string(), bytes.to_string());
            let more = ["--evidence", "--max-bytes", &bytes, "--offset", &offset];
            zword(
                &store,
                &[&["decompile", &dll, function, "--no-pdb"], &more[..]].concat(),
            )
        };
        let whole = rows(0, 1_000_000)["lines"].clone();
        for bytes in [2_000, 6_000] {
            let (mut joined, mut offset) = (Vec::new(), 0);
            loop {
                let page = rows(offset, bytes);
                joined.extend(page["lines"].as_array().unwrap().iter().cloned());
                let Some(next) = page["next_offset"].as_u64() else {
                    break;
                };
                offset = next as usize;
                assert_eq!(offset, joined.len(), "{function}");
            }
            assert!(offset > 0, "{function}");
            assert_eq!(json!(joined), whole, "{function} {bytes}");
        }
    }
    // The five sizes under the whole text, of three functions in six ways.
    assert!(cut >= 90, "{cut}");
    assert!(cut_replies > 0);
}
