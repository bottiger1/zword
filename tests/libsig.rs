//! Library signatures through the `zword` CLI and the `zword-mcp` server:
//! a set is applied to a binary without symbols, its names show at read
//! time in other answers and resolve as names, and clearing removes them.
//!
//! The binary is `elf64_code`: `main` at 0x1000 calls a 24-byte function
//! at 0x1010 that no table names; the set describes that function as
//! `lib_mix` with its call field masked.

use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use serde_json::{Value, json};
use zword::libsig::format::{Arch, SetHeader, SigSet, Signature, apply_masks, masked_hash, write};

#[path = "common/native_fixtures.rs"]
mod fixtures;

/// main: call 0x1010; ret; padding. lib_mix at 0x1010.
fn code() -> Vec<u8> {
    let mut code = vec![0xe8, 0x0b, 0, 0, 0, 0xc3];
    code.resize(0x10, 0xcc);
    code.extend_from_slice(&lib_mix());
    code
}

/// push rbx; mov eax, 0x12345678; imul eax, eax, 0x3b; xor eax, 0x55aa55aa;
/// mov ebx, eax; shr ebx, 7; add eax, ebx; pop rbx; ret
fn lib_mix() -> Vec<u8> {
    vec![
        0x53, 0xb8, 0x78, 0x56, 0x34, 0x12, 0x6b, 0xc0, 0x3b, 0x35, 0xaa, 0x55, 0xaa, 0x55, 0x89,
        0xc3, 0xc1, 0xeb, 0x07, 0x01, 0xd8, 0x5b, 0xc3,
    ]
}

fn set() -> SigSet {
    let body = lib_mix();
    // Nothing in it is relocated: no masks, and no fields to confirm, so
    // a match is exact.
    let masks = Vec::new();
    SigSet {
        data: Vec::new(),
        header: SetHeader {
            name: "libdemo".into(),
            version: "1.0".into(),
            arch: Some(Arch::X86_64),
            object_format: "elf".into(),
            source: "test".into(),
            source_sha256: "0".repeat(64),
            generator: "test".into(),
            ..SetHeader::default()
        },
        signatures: vec![Signature {
            name: "lib_mix".into(),
            aliases: vec!["__lib_mix".into()],
            len: body.len() as u32,
            hash: masked_hash(&body, &masks),
            prefix: apply_masks(&body, &masks),
            masks,
            refs: Vec::new(),
            member: "mix.o".into(),
            fields: Some(Vec::new()),
        }],
    }
}

/// Standard base64 (the export's text column), decoded.
fn decode_base64(text: &str) -> String {
    let value = |byte: u8| -> u32 {
        match byte {
            b'A'..=b'Z' => u32::from(byte - b'A'),
            b'a'..=b'z' => u32::from(byte - b'a') + 26,
            b'0'..=b'9' => u32::from(byte - b'0') + 52,
            b'+' => 62,
            _ => 63,
        }
    };
    let bytes: Vec<u8> = text.bytes().filter(|byte| *byte != b'=').collect();
    let mut out = Vec::new();
    for chunk in bytes.chunks(4) {
        let mut acc = 0_u32;
        for (index, byte) in chunk.iter().enumerate() {
            acc |= value(*byte) << (18 - 6 * index);
        }
        for index in 0..chunk.len().saturating_sub(1) {
            out.push((acc >> (16 - 8 * index)) as u8);
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Run `zword` with its JSON answer.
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

fn inputs(directory: &Path) -> (PathBuf, PathBuf) {
    std::fs::create_dir_all(directory).unwrap();
    let binary = directory.join("stripped.elf");
    std::fs::write(&binary, fixtures::elf64_code(&code())).unwrap();
    let set_file = directory.join("demo.zls");
    std::fs::write(&set_file, write(&set())).unwrap();
    (binary, set_file)
}

#[test]
fn applied_signatures_name_functions_in_later_answers() {
    let scratch = fixtures::Scratch::new("libsig-cli");
    let store = scratch.0.join("store");
    let (binary, set_file) = inputs(&scratch.0.join("inputs"));
    let binary = binary.to_str().unwrap();

    let before = zword(&store, &["decompile", binary, "0x1000"]);
    let id = before["binary_id"].as_str().unwrap().to_owned();
    let before_text = before["pseudocode"].as_str().unwrap().to_owned();
    assert!(before_text.contains("sub_1010"), "{before}");
    assert!(before.get("library_signatures").is_none(), "{before}");
    let matches = zword(&store, &["libsig-matches", &id]);
    assert_eq!(matches["status"], "not_applied", "{matches}");

    let applied = zword(
        &store,
        &[
            "libsig-apply",
            &id,
            "--set-file",
            set_file.to_str().unwrap(),
            "--no-build-system",
        ],
    );
    assert_eq!(applied["revision"], 1, "{applied}");
    assert_eq!(applied["counts"]["shown"], 1, "{applied}");
    assert_eq!(applied["shown"][0]["name"], "lib_mix", "{applied}");
    assert_eq!(
        applied["shown"][0]["name_inferred_from"],
        "library_signature"
    );

    // The decompiler names the call by the library name, and its
    // assumption line says where the name came from.
    let after = zword(&store, &["decompile", &id, "0x1000"]);
    let text = after["pseudocode"].as_str().unwrap();
    // XMM0 at the return still holds what the function received (the
    // callee keeps it): the return claims no type.
    assert!(text.contains("return /*?*/ lib_mix("), "{after}");
    assert!(
        text.contains("callee matched by library signatures: lib_mix = sub_1010"),
        "{after}"
    );
    assert!(!text.contains("sub_1010("), "{after}");
    // The stored text has the name: nothing is left to substitute.
    assert!(
        after["library_signatures"].get("substitutions").is_none(),
        "{after}"
    );
    // The function's own definition is labelled with the name, as other
    // names inferred from code are.
    let own = zword(
        &store,
        &["decompile", &id, "0x1010", "--no-annotations", "--quiet"],
    );
    assert!(
        own["pseudocode"]
            .as_str()
            .unwrap()
            .starts_with("// name: lib_mix (inferred)\n"),
        "{own}"
    );

    // The name resolves, and find_function lists it.
    let by_name = zword(&store, &["decompile", &id, "lib_mix"]);
    assert_eq!(by_name["library_match"]["address"], "0x1010", "{by_name}");
    assert!(
        by_name["library_match"].get("library_match").is_none(),
        "{by_name}"
    );
    let alias = zword(&store, &["callers", &id, "__lib_mix"]);
    assert_eq!(alias["library_match"]["address"], "0x1010", "{alias}");
    let found = zword(&store, &["find-function", &id, "lib_mix"]);
    assert_eq!(
        found["signature_matches"]["rows"][0]["address"], "0x1010",
        "{found}"
    );
    assert!(
        found["signature_matches"]["rows"][0]
            .get("library_match")
            .is_none(),
        "{found}"
    );
    let at = zword(&store, &["function-at", &id, "0x1012"]);
    assert!(at.to_string().contains("\"library_match\""), "{at}");

    // A sweep of the binary names it as well: its plan is keyed by the
    // applied signatures.
    let tsv = scratch.0.join("export.tsv");
    let exported = Command::new(env!("CARGO_BIN_EXE_zword"))
        .args(["sweep-export", "--store"])
        .arg(&store)
        .arg(&id)
        .arg("--output")
        .arg(&tsv)
        .args([
            "--workers",
            "1",
            "--verbose",
            "--no-annotations",
            "--no-classes",
        ])
        .output()
        .expect("running zword");
    assert!(
        exported.status.success(),
        "{}",
        String::from_utf8_lossy(&exported.stderr)
    );
    let rows = std::fs::read_to_string(&tsv).unwrap();
    let main_row = rows
        .lines()
        .find(|line| line.starts_with("0x1000\t"))
        .expect("a row for 0x1000");
    let text = decode_base64(main_row.split('\t').nth(2).unwrap());
    assert!(text.contains("return /*?*/ lib_mix("), "{main_row}: {text}");

    // Without annotations the answer is the stored text, which names it.
    let raw = zword(&store, &["decompile", &id, "0x1000", "--no-annotations"]);
    assert!(
        raw["pseudocode"].as_str().unwrap().contains("lib_mix("),
        "{raw}"
    );

    let listed = zword(
        &store,
        &["libsig-matches", &id, "--min-confidence", "medium"],
    );
    assert_eq!(listed["total"], 1, "{listed}");
    assert_eq!(listed["rows"][0]["aliases"][0], "__lib_mix");
    assert_eq!(listed["rows"][0]["set"], "libdemo");

    // Clearing removes the names; the revision moves on.
    let cleared = zword(&store, &["libsig-apply", &id, "--clear"]);
    assert_eq!(cleared["revision"], 2, "{cleared}");
    let after_clear = zword(&store, &["decompile", &id, "0x1000"]);
    assert_eq!(after_clear["pseudocode"].as_str().unwrap(), before_text);
    assert!(after_clear.get("library_signatures").is_none());
}

/// A name the prototype database declares gives the call its declared
/// argument count, and its parameter and result types reach the caller.
#[test]
fn a_signature_name_brings_its_declared_prototype() {
    let scratch = fixtures::Scratch::new("libsig-proto");
    let store = scratch.0.join("store");
    let (binary, _) = inputs(&scratch.0.join("inputs"));
    let mut declared = set();
    declared.signatures[0].name = "strlen".into();
    declared.signatures[0].aliases.clear();
    let set_file = scratch.0.join("inputs/declared.zls");
    std::fs::write(&set_file, write(&declared)).unwrap();
    let binary = binary.to_str().unwrap();

    let before = zword(&store, &["decompile", binary, "0x1000"]);
    let id = before["binary_id"].as_str().unwrap().to_owned();
    assert_eq!(
        before["decompilation"]["confidence"]["prototype_calls"], 0,
        "{before}"
    );
    let applied = zword(
        &store,
        &[
            "libsig-apply",
            &id,
            "--set-file",
            set_file.to_str().unwrap(),
            "--no-build-system",
        ],
    );
    assert_eq!(applied["counts"]["shown"], 1, "{applied}");
    let after = zword(&store, &["decompile", &id, "0x1000"]);
    let text = after["pseudocode"].as_str().unwrap();
    assert!(text.contains("strlen("), "{after}");
    assert!(!text.contains("strlen(?)"), "{after}");
    assert_eq!(
        after["decompilation"]["confidence"]["prototype_calls"], 1,
        "{after}"
    );
    // The declaration types the parameter it is handed and the result.
    assert!(text.contains("size_t sub_1000(const char *rdi)"), "{after}");
}

/// The rows of a sweep export of `id`, decoded: (address, text).
fn exported_rows(store: &Path, id: &str, tsv: &Path) -> Vec<(String, String)> {
    let exported = Command::new(env!("CARGO_BIN_EXE_zword"))
        .args(["sweep-export", "--store"])
        .arg(store)
        .arg(id)
        .arg("--output")
        .arg(tsv)
        .args(["--workers", "1"])
        .output()
        .expect("running zword");
    assert!(
        exported.status.success(),
        "{}",
        String::from_utf8_lossy(&exported.stderr)
    );
    std::fs::read_to_string(tsv)
        .unwrap()
        .lines()
        .map(|line| {
            let mut fields = line.split('\t');
            let address = fields.next().unwrap().to_owned();
            let text = decode_base64(fields.nth(1).unwrap_or(""));
            (address, text)
        })
        .collect()
}

/// The shipped sets, applied, name a static musl program built by zig
/// (tests/fixtures/libsig_musl): the C library functions are named, and
/// their declarations give the calls their arguments. Importing alone
/// applies nothing, whichever command imports: a binary's text does not
/// depend on how it entered the store.
#[test]
fn shipped_sets_name_a_static_musl_program_once_applied() {
    let scratch = fixtures::Scratch::new("libsig-musl");
    let store = scratch.0.join("store");
    let binary = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/libsig_musl/musl.elf");
    let binary = binary.to_str().unwrap();

    let imported = zword(&store, &["import", binary]);
    let id = imported["binary_id"].as_str().unwrap().to_owned();
    let plain = zword(&store, &["libsig-matches", &id]);
    assert_eq!(plain["status"], "not_applied", "{plain}");
    // The entry point decompiled after `import` and in a store a one-call
    // command imported into: the same text.
    let bytes = std::fs::read(binary).unwrap();
    let entry = format!(
        "0x{:x}",
        u64::from_le_bytes(bytes[0x18..0x20].try_into().unwrap())
    );
    let imported_text = zword(&store, &["decompile", &id, &entry]);
    let cold = zword(&scratch.0.join("cold"), &["decompile", binary, &entry]);
    assert!(imported_text["pseudocode"].is_string(), "{imported_text}");
    assert_eq!(imported_text["status"], cold["status"]);
    assert_eq!(imported_text["pseudocode"], cold["pseudocode"]);
    // A sweep given the path applies nothing either.
    let swept = scratch.0.join("swept");
    zword(&swept, &["sweep-prepare", binary]);
    let plain = zword(&swept, &["libsig-matches", &id]);
    assert_eq!(plain["status"], "not_applied", "{plain}");

    zword(&store, &["libsig-apply", &id, "--no-build-system"]);
    let matches = zword(&store, &["libsig-matches", &id, "--shown-only", "--all"]);
    assert_eq!(matches["revision"], 1, "{matches}");
    let names: Vec<&str> = matches["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["name"].as_str())
        .collect();
    for name in ["strlen", "memcpy"] {
        assert!(names.contains(&name), "{name} missing: {names:?}");
    }
    // malloc calls a function longer than the 64 bytes the set records of
    // it: another function with the same first bytes would match too.
    assert!(!names.contains(&"malloc"), "{names:?}");
    // free's thread-local fields hold in the static program's block, but
    // a callee it records reads a variable the set does not name: it is
    // not shown.
    assert!(!names.contains(&"free"), "{names:?}");
    assert!(
        matches["sets"]
            .as_array()
            .unwrap()
            .iter()
            .any(|set| set["name"] == "musl"),
        "{matches}"
    );

    let rows = exported_rows(&store, &id, &scratch.0.join("musl.tsv"));
    let texts: Vec<&str> = rows.iter().map(|(_, text)| text.as_str()).collect();
    assert!(
        texts
            .iter()
            .any(|text| text.contains("strlen(") && text.contains("matched by library signatures")),
        "{texts:#?}"
    );
    assert!(
        texts.iter().any(|text| text.contains("memcpy(")),
        "{texts:#?}"
    );
    // The declarations give every call its arguments.
    for name in ["strlen(", "memcpy(", "malloc("] {
        assert!(
            !texts
                .iter()
                .any(|text| text.contains(&format!("{name}?"))
                    || text.contains(&format!("{name}/*?*/"))),
            "{name}: {texts:#?}"
        );
    }
}

#[test]
fn a_damaged_applied_revision_is_reported_not_shown() {
    let scratch = fixtures::Scratch::new("libsig-damaged");
    let store = scratch.0.join("store");
    let (binary, set_file) = inputs(&scratch.0.join("inputs"));
    let before = zword(&store, &["decompile", binary.to_str().unwrap(), "0x1000"]);
    let id = before["binary_id"].as_str().unwrap().to_owned();
    zword(
        &store,
        &[
            "libsig-apply",
            &id,
            "--set-file",
            set_file.to_str().unwrap(),
            "--no-build-system",
        ],
    );
    let revision = store
        .join("objects")
        .join(&id[..2])
        .join(&id)
        .join("libsig")
        .join("v1")
        .join("rev-1.json");
    let mut bytes = std::fs::read(&revision).unwrap();
    bytes[5] ^= 1;
    std::fs::write(&revision, bytes).unwrap();
    let after = zword(&store, &["decompile", &id, "0x1000"]);
    assert_eq!(after["library_signatures"]["status"], "failed", "{after}");
    assert_eq!(
        after["pseudocode"].as_str().unwrap(),
        before["pseudocode"].as_str().unwrap()
    );
}

#[test]
fn the_generator_reads_objects_and_refuses_damaged_input() {
    let scratch = fixtures::Scratch::new("libsig-build");
    let store = scratch.0.join("store");
    std::fs::create_dir_all(&scratch.0).unwrap();
    let object = scratch.0.join("object.o");
    std::fs::write(&object, fixtures::elf64_relocatable()).unwrap();
    let built = zword(&store, &["libsig-build", object.to_str().unwrap()]);
    assert_eq!(built["status"], "complete", "{built}");
    let junk = scratch.0.join("junk.a");
    std::fs::write(&junk, b"!<arch>\nthis is not a member header").unwrap();
    let built = zword(&store, &["libsig-build", junk.to_str().unwrap()]);
    let row = &built["sets"][0];
    assert!(
        row["status"] == "failed" || row["status"] == "unsupported",
        "{built}"
    );
    let listed = zword(&store, &["libsig-build", "--list"]);
    assert!(listed["sets"].is_array(), "{listed}");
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
                "clientInfo": {"name": "libsig-test", "version": "1"},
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
fn the_mcp_tools_apply_list_and_show_signatures() {
    let scratch = fixtures::Scratch::new("libsig-mcp");
    let store = scratch.0.join("store");
    let inputs_dir = scratch.0.join("inputs");
    inputs(&inputs_dir);
    zword::libsig::stored::save_set(&store, &set()).unwrap();
    let mut server = Server::start(&store, &inputs_dir);
    let before = server.call(
        "decompile",
        json!({"path": "stripped.elf", "address": "0x1000"}),
    );
    let id = before["binary_id"].as_str().unwrap().to_owned();
    // A cached answer by ID before the apply.
    let cached = server.call("decompile", json!({"binary_id": id, "address": "0x1000"}));
    assert!(cached["pseudocode"].as_str().unwrap().contains("sub_1010"));

    let none = server.call("signature_matches", json!({"binary_id": id}));
    assert_eq!(none["status"], "not_applied");
    let applied = server.call(
        "apply_signatures",
        json!({"binary_id": id, "build_system_sets": false}),
    );
    assert_eq!(applied["counts"]["shown"], 1, "{applied}");
    assert_eq!(applied["sets"][0]["name"], "libdemo");

    // The new revision is a new answer, not the cached one.
    let after = server.call("decompile", json!({"binary_id": id, "address": "0x1000"}));
    assert!(
        after["pseudocode"].as_str().unwrap().contains("lib_mix"),
        "{after}"
    );
    let listed = server.call(
        "signature_matches",
        json!({"binary_id": id, "status": "matched", "limit": 1}),
    );
    assert_eq!(listed["rows"][0]["name"], "lib_mix", "{listed}");
    assert_eq!(listed["next_offset"], Value::Null);
    let callers = server.call("callers", json!({"binary_id": id, "name": "lib_mix"}));
    assert_eq!(callers["library_match"]["address"], "0x1010", "{callers}");

    // A bad filter is refused with a message.
    let result = server.request(
        "tools/call",
        json!({"name": "signature_matches", "arguments": {"binary_id": id, "status": "maybe"}}),
    );
    assert_eq!(result["isError"], true, "{result}");
}

/// A sweep planned before signatures were applied does not run after:
/// its rows would mix texts named with and without them.
#[test]
fn a_sweep_planned_under_other_signatures_does_not_run() {
    let scratch = fixtures::Scratch::new("libsig-sweep-plan");
    let store = scratch.0.join("store");
    let (binary, set_file) = inputs(&scratch.0.join("inputs"));
    let imported = zword(&store, &["import", binary.to_str().unwrap()]);
    let id = imported["binary_id"].as_str().unwrap().to_owned();
    let prepared = zword(&store, &["sweep-prepare", &id]);
    let sweep = prepared["sweep_id"].as_str().unwrap().to_owned();
    zword(
        &store,
        &[
            "libsig-apply",
            &id,
            "--set-file",
            set_file.to_str().unwrap(),
            "--no-build-system",
        ],
    );
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .args([
            "sweep-run",
            &id,
            &sweep,
            "--all",
            "--workers",
            "1",
            "--store",
        ])
        .arg(&store)
        .output()
        .expect("running zword");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(!output.status.success(), "{stdout}");
    assert!(
        stdout.contains("library signatures changed after this sweep was planned"),
        "{stdout}"
    );
    // A sweep planned now runs.
    let prepared = zword(&store, &["sweep-prepare", &id]);
    let current = prepared["sweep_id"].as_str().unwrap().to_owned();
    assert_ne!(current, sweep);
    zword(
        &store,
        &["sweep-run", &id, &current, "--all", "--workers", "1"],
    );
}

/// The rows `libsig-matches` lists for `id`, by name (candidates for an
/// ambiguous row).
fn rows_named<'a>(rows: &'a [Value], name: &str) -> Vec<&'a Value> {
    rows.iter()
        .filter(|row| {
            row["name"] == name
                || row["candidates"]
                    .as_array()
                    .is_some_and(|list| list.iter().any(|item| item == name))
        })
        .collect()
}

/// `tests/fixtures/libsig_exact`: a set built from the static library,
/// applied to the stripped program that links it. Only exact matches name
/// a start; the others are evidence, named only in the readable view.
fn exact_and_inexact_matches(name: &str, program: &str, library: &str, imports: bool) {
    let set = library.trim_end_matches(".a");
    let scratch = fixtures::Scratch::new(name);
    let store = scratch.0.join("store");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/libsig_exact");
    let binary = fixture.join(program);
    let binary = binary.to_str().unwrap();
    zword(
        &store,
        &["libsig-build", fixture.join(library).to_str().unwrap()],
    );
    let imported = zword(&store, &["import", binary]);
    let id = imported["binary_id"].as_str().unwrap().to_owned();
    let applied = zword(
        &store,
        &["libsig-apply", &id, "--no-builtin", "--no-build-system"],
    );
    let listed = zword(
        &store,
        &["libsig-matches", &id, "--all", "--min-confidence", "low"],
    );
    let rows = listed["rows"].as_array().unwrap();
    let flag = |row: &Value, key: &str| row[key] == true;

    // The table's bytes confirm lsx_lookup; the same code reading another
    // table is refuted, and named nowhere.
    let lookup = rows_named(rows, "lsx_lookup");
    assert_eq!(lookup.len(), 2, "{listed}");
    assert_eq!(
        lookup.iter().filter(|row| flag(row, "exact")).count(),
        1,
        "{listed}"
    );
    let refuted = lookup
        .iter()
        .find(|row| flag(row, "refuted"))
        .unwrap_or_else(|| panic!("no refuted copy: {listed}"));
    assert!(!flag(refuted, "shown") && !flag(refuted, "tentative"));
    let refuted = refuted["address"].as_str().unwrap().to_owned();
    // lsx_outer calls only lsx_lookup: exact because that callee is.
    let outer = rows_named(rows, "lsx_outer");
    assert!(
        outer.len() == 1 && flag(outer[0], "exact") && flag(outer[0], "shown"),
        "{listed}"
    );
    // lsx_alloc calls malloc and abort: imports confirm them by name; in a
    // stripped static program nothing does, and its wrapper is no more
    // exact than it is.
    for wrapper in ["lsx_alloc", "lsx_alloc_array"] {
        let found = rows_named(rows, wrapper);
        assert!(
            found.len() == 1
                && flag(found[0], "exact") == imports
                && flag(found[0], "shown") == imports
                && flag(found[0], "tentative") != imports,
            "{wrapper}: {listed}"
        );
    }
    // Identical twins are ambiguous; too small a function names nothing.
    let twins = rows_named(rows, "lsx_twin_a");
    assert!(
        twins.len() == 2
            && twins
                .iter()
                .all(|row| row["status"] == "ambiguous" && !flag(row, "exact")),
        "{listed}"
    );
    for row in rows_named(rows, "lsx_zero") {
        assert!(!flag(row, "shown") && !flag(row, "tentative"), "{listed}");
    }
    assert_eq!(
        applied["counts"]["shown"],
        if imports { 4 } else { 2 },
        "{applied}"
    );

    // use_all calls each of them.
    let callers = zword(
        &store,
        &["callers", &id, outer[0]["address"].as_str().unwrap()],
    );
    let use_all = callers["callers"][0]["address"]
        .as_str()
        .unwrap()
        .to_owned();
    let alloc = rows_named(rows, "lsx_alloc")[0]["address"]
        .as_str()
        .unwrap()
        .trim_start_matches("0x")
        .to_owned();
    let default = zword(&store, &["decompile", &id, &use_all, "--quiet"]);
    let text = default["pseudocode"].as_str().unwrap();
    assert!(
        text.contains("lsx_outer(") && text.contains("lsx_lookup("),
        "{text}"
    );
    assert!(
        text.contains(&format!("~ one of lsx_twin_a, lsx_twin_b (set {set})")),
        "{text}"
    );
    assert!(
        text.contains(&format!("sub_{}(", refuted.trim_start_matches("0x")))
            && !text.contains("~ lsx_lookup"),
        "{text}"
    );
    assert!(!text.contains("/*~*/"), "{text}");
    let readable = zword(&store, &["decompile", &id, &use_all, "--readable"]);
    let readable = readable["pseudocode"].as_str().unwrap();
    if imports {
        assert!(
            text.contains("lsx_alloc(") && text.contains("lsx_alloc_array("),
            "{text}"
        );
        assert!(!readable.contains("lsx_alloc/*~*/"), "{readable}");
    } else {
        assert!(
            text.contains(&format!("sub_{alloc}("))
                && text.contains(&format!("sub_{alloc} ~ possibly lsx_alloc (set {set})"))
                && !text.contains("lsx_alloc("),
            "{text}"
        );
        // No prototype declares these names: candidates only, in the
        // readable view too.
        assert!(
            !readable.contains("lsx_alloc/*~*/") && !readable.contains("library name"),
            "{readable}"
        );
        // The function's own answer says what it resembles.
        let own = zword(&store, &["decompile", &id, &format!("0x{alloc}")]);
        let resembles = &own["library_signatures"]["resembles"];
        assert!(
            resembles["name"] == "lsx_alloc" && resembles["exact"] == false,
            "{own}"
        );
        assert!(own["library_signatures"].get("function").is_none(), "{own}");
    }
    // The twins keep their address names in every view.
    assert!(!readable.contains("lsx_twin_a/*~*/"), "{readable}");
    // A sweep prints the same evidence as a one-call answer.
    let rows = exported_rows(&store, &id, &scratch.0.join("exact.tsv"));
    let (_, swept) = rows
        .iter()
        .find(|(address, _)| *address == use_all)
        .unwrap_or_else(|| panic!("no row for {use_all}"));
    assert!(
        swept.contains(&format!("~ one of lsx_twin_a, lsx_twin_b (set {set})")),
        "{swept}"
    );
}

#[test]
fn only_exact_library_matches_name_starts_in_a_stripped_elf() {
    exact_and_inexact_matches("libsig-exact-elf", "prog.elf", "liblsx.a", false);
}

#[test]
fn only_exact_library_matches_name_starts_in_a_stripped_pe() {
    exact_and_inexact_matches("libsig-exact-pe", "prog.exe", "liblsx-win.a", true);
}

/// Applies the set built from `library` to `program` of
/// `tests/fixtures/libsig_msvc`; the store, the binary id and the listed rows.
fn msvc_matches(
    scratch: &fixtures::Scratch,
    program: &str,
    library: &str,
) -> (PathBuf, String, Value) {
    fixture_matches(scratch, "libsig_msvc", program, library)
}

/// [`msvc_matches`] for the fixtures in `tests/fixtures/<directory>`.
fn fixture_matches(
    scratch: &fixtures::Scratch,
    directory: &str,
    program: &str,
    library: &str,
) -> (PathBuf, String, Value) {
    let store = scratch.0.join(program);
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(directory);
    zword(
        &store,
        &["libsig-build", fixture.join(library).to_str().unwrap()],
    );
    let imported = zword(&store, &["import", fixture.join(program).to_str().unwrap()]);
    let id = imported["binary_id"].as_str().unwrap().to_owned();
    zword(
        &store,
        &["libsig-apply", &id, "--no-builtin", "--no-build-system"],
    );
    let listed = zword(
        &store,
        &["libsig-matches", &id, "--all", "--min-confidence", "low"],
    );
    (store, id, listed)
}

/// A user function with a library function's code on its own state (an
/// initialised or a zero-filled variable) next to the library function:
/// each library object is one place, so neither copy is exact, and the
/// caller of both does not read as calling one function twice. A byte copy
/// of a pure library function is exact under the library name.
#[test]
fn library_state_is_one_place() {
    let scratch = fixtures::Scratch::new("libsig-one-place");
    let flag = |row: &Value, key: &str| row[key] == true;
    for (program, library, copied) in [
        ("prog.exe", "mylib.lib", "lib_seed"),
        ("prog2.exe", "mylib2.lib", "lib_count"),
    ] {
        let (store, id, listed) = msvc_matches(&scratch, program, library);
        let rows = listed["rows"].as_array().unwrap();
        let copies = rows_named(rows, copied);
        assert!(
            copies.len() == 2
                && copies.iter().all(|row| !flag(row, "exact")
                    && !flag(row, "shown")
                    && flag(row, "tentative")),
            "{listed}"
        );
        if program != "prog2.exe" {
            continue;
        }
        for pure in ["lib_mix", "lib_wrap2"] {
            let found = rows_named(rows, pure);
            assert!(
                !found.is_empty() && found.iter().all(|row| flag(row, "exact")),
                "{pure}: {listed}"
            );
        }
        let callers = zword(
            &store,
            &["callers", &id, copies[0]["address"].as_str().unwrap()],
        );
        let main = callers["callers"][0]["address"]
            .as_str()
            .unwrap()
            .to_owned();
        let text = zword(&store, &["decompile", &id, &main, "--quiet"]);
        let text = text["pseudocode"].as_str().unwrap();
        assert!(
            !text.contains("lib_count(") && text.contains("~ possibly lib_count (set mylib2)"),
            "{text}"
        );
    }
}

/// A library function whose callee no applied set names is inexact:
/// evidence in the default view. With no declared prototype for its name
/// it is a candidate only, so the readable view does not name it either.
#[test]
fn unnamed_callee_leaves_a_match_inexact() {
    let scratch = fixtures::Scratch::new("libsig-unnamed-callee");
    let (store, id, listed) = msvc_matches(&scratch, "prog3.exe", "mylib3.lib");
    let rows = listed["rows"].as_array().unwrap();
    let found = rows_named(rows, "lib_rnd");
    assert!(
        found.len() == 1 && found[0]["tentative"] == true && found[0]["exact"] != true,
        "{listed}"
    );
    let address = found[0]["address"].as_str().unwrap();
    let callers = zword(&store, &["callers", &id, address]);
    let main = callers["callers"][0]["address"]
        .as_str()
        .unwrap()
        .to_owned();
    let sub = format!("sub_{}", address.trim_start_matches("0x"));
    let text = zword(&store, &["decompile", &id, &main, "--quiet"]);
    let text = text["pseudocode"].as_str().unwrap();
    assert!(
        text.contains(&format!("{sub}("))
            && text.contains(&format!("{sub} ~ possibly lib_rnd (set mylib3)")),
        "{text}"
    );
    assert!(
        !text.contains("/*~*/") && !text.contains("lib_rnd("),
        "{text}"
    );
    let readable = zword(&store, &["decompile", &id, &main, "--readable"]);
    let readable = readable["pseudocode"].as_str().unwrap();
    assert!(
        !readable.contains("lib_rnd/*~*/") && readable.contains(&format!("{sub}(")),
        "{readable}"
    );
}

/// Data mixing plain bytes with pointers (a vtable, `{id, function}` rows):
/// a copy of a library function over such data of other functions is
/// never exact under the library name, whatever its plain bytes.
#[test]
fn tables_of_other_functions_do_not_confirm_a_copy() {
    let scratch = fixtures::Scratch::new("libsig-tables");
    for (program, library, names) in [
        ("prog6.elf", "lib6.a", &["_Z5initAPvi"][..]),
        ("prog6-nortti.elf", "lib6-nortti.a", &["_Z5initAPvi"]),
        ("prog8.elf", "lib8.a", &["lib_dispatch"]),
        ("prog8-copy.elf", "lib8.a", &["lib_dispatch"]),
        ("prog9.exe", "lib9.lib", &["lib_dispatch", "lib_apply"]),
        // Tables equal in their first 64 bytes, different after.
        ("prog10.elf", "lib10.a", &["lib_lookup"]),
        ("prog10-copy.elf", "lib10.a", &["lib_lookup"]),
        // A call the assembler resolved, to a static helper over another
        // callee.
        ("prog13.elf", "lib13.a", &["lib_entry"]),
        ("prog13-copy.elf", "lib13.a", &["lib_entry"]),
        // An MSVC class copied under another name: only its run-time
        // type information differs.
        ("prog11.exe", "lib11.lib", &["?initA@@YAPEAUA@@PEAXH@Z"]),
        (
            "prog11-copy.exe",
            "lib11.lib",
            &["?initA@@YAPEAUA@@PEAXH@Z"],
        ),
        // A table naming a static function another object's shares its
        // name with.
        ("prog16.exe", "lib16.lib", &["lib_apply"]),
        ("prog16-copy.exe", "lib16.lib", &["lib_apply"]),
    ] {
        let (_, _, listed) = fixture_matches(&scratch, "libsig_tables", program, library);
        let rows = listed["rows"].as_array().unwrap();
        for name in names {
            let mut found = rows_named(rows, name);
            found.sort_by_key(|row| {
                u64::from_str_radix(&row["address"].as_str().unwrap()[2..], 16).unwrap()
            });
            // The user's copy is linked first, at the lowest address.
            assert!(
                found
                    .first()
                    .is_some_and(|row| row["exact"] != true && row["shown"] != true),
                "{program} {name}: {listed}"
            );
            // The library's own function, where the program links it and
            // its data's pointers reach only what the set names, and its
            // static helper, is exact.
            if matches!(program, "prog6-nortti.elf" | "prog8.elf" | "prog13.elf") {
                assert!(
                    found.len() == 2 && found[1]["exact"] == true,
                    "{program} {name}: {listed}"
                );
            }
        }
    }
}
