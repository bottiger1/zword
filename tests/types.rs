//! Types and debug info through the `zword` CLI: load DWARF from an ELF and
//! a PDB for a PE (the fixtures of `tests/fixtures/types`), refuse a debug
//! file of another build, define and apply C types, and see them in
//! `decompile`, with `--no-types` giving the text without them.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use serde_json::Value;

#[path = "common/native_fixtures.rs"]
mod fixtures;

fn run(store: &Path, args: &[&str]) -> Value {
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

/// Every file below `root`.
fn walk(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(&directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files
}

fn fixture(name: &str, into: &Path) -> PathBuf {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/types")
        .join(name);
    std::fs::create_dir_all(into).unwrap();
    let target = into.join(source.file_name().unwrap());
    std::fs::copy(&source, &target).unwrap();
    target
}

#[test]
fn dwarf_of_the_binary_is_loaded_and_applied() {
    let scratch = fixtures::Scratch::new("types-dwarf");
    let store = scratch.0.join("store");
    let elf = fixture("dwarf/c_gcc_dwarf4_O0.elf", &scratch.0.join("in"));
    let elf = elf.to_str().unwrap();
    let plain = run(&store, &["decompile", elf, "process"]);
    let id = plain["binary_id"].as_str().unwrap().to_owned();
    let plain_text = plain["pseudocode"].as_str().unwrap().to_owned();
    assert!(
        plain_text.contains("uint64_t process(uint64_t rdi"),
        "{plain_text}"
    );

    let loaded = run(&store, &["types-load", &id]);
    assert_eq!(loaded["status"], "applied", "{loaded}");
    assert_eq!(loaded["debug_file"]["match"]["result"], "same_file");
    assert!(loaded["imported"]["function_signature"].as_u64().unwrap() >= 5);

    let typed = run(&store, &["decompile", &id, "process"]);
    let text = typed["pseudocode"].as_str().unwrap();
    assert!(
        text.contains("int process(node_t *n, int count, const char *label)"),
        "{text}"
    );
    assert!(text.contains("g_counter = total + g_counter;"), "{text}");
    assert_eq!(typed["types"]["applied"], true);
    assert_eq!(typed["types"]["signature"]["source"], "debug_info");
    // Same line count: paging keeps its meaning.
    assert_eq!(text.lines().count(), plain_text.lines().count());
    // Without types, the stored text.
    let untyped = run(&store, &["decompile", &id, "process", "--no-types"]);
    assert_eq!(untyped["pseudocode"].as_str().unwrap(), plain_text);
    assert_eq!(untyped["types"]["applied"], false);

    let listed = run(&store, &["types", &id, "--name", "node", "--full"]);
    let row = &listed["rows"][0];
    assert_eq!(row["source"], "debug_info", "{listed}");
    assert_eq!(row["definition"]["size"], 128);

    // A debug file of another build is refused, then forced.
    let other = fixture("dwarf/c_gcc_dwarf5_O0.debug", &scratch.0.join("in"));
    let refused = run(&store, &["types-load", &id, other.to_str().unwrap()]);
    assert_eq!(refused["status"], "refused", "{refused}");
    let forced = run(
        &store,
        &[
            "types-load",
            &id,
            other.to_str().unwrap(),
            "--force",
            "--dry-run",
        ],
    );
    assert_eq!(forced["debug_file"]["forced"], true, "{forced}");
    // T2: stored, a forced import leaves the matched entries in place and
    // marks its own.
    let forced = run(
        &store,
        &["types-load", &id, other.to_str().unwrap(), "--force"],
    );
    assert_eq!(forced["status"], "applied", "{forced}");
    assert!(forced["skipped_matched"].as_u64().unwrap() > 0, "{forced}");
    let listed = run(&store, &["types", &id, "--name", "node", "--full"]);
    assert_eq!(listed["rows"][0]["source"], "debug_info", "{listed}");
    let forced_file = forced["debug_file"]["sha256"].as_str().unwrap().to_owned();
    let removed = run(&store, &["types-remove", &id, "--debug-file", &forced_file]);
    assert_eq!(removed["status"], "applied", "{removed}");

    // Removing the import restores the plain text.
    let file = loaded["debug_file"]["sha256"].as_str().unwrap();
    let removed = run(&store, &["types-remove", &id, "--debug-file", file]);
    assert_eq!(removed["status"], "applied", "{removed}");
    let again = run(&store, &["decompile", &id, "process"]);
    assert_eq!(again["pseudocode"].as_str().unwrap(), plain_text);
}

/// `long_gcc_O2.so` (`tests/fixtures/types/dwarf`, from `long.cpp`): four
/// instances of one template whose names agree on their first 256 bytes are
/// four types, not two and two numbered copies. A name past the reader's
/// limit keeps its start and ends in a hash of the whole name.
#[test]
fn template_instances_whose_long_names_agree_on_a_prefix_stay_apart() {
    let mid = format!("Mid{}", "_abcdefghij".repeat(30));
    let huge = format!("Huge{}", "_klmnopqrst".repeat(200));
    let keys = |store: &Path, so: &str| {
        let loaded = run(store, &["types-load", so]);
        // Partial: the cut names are a problem line.
        assert_eq!(loaded["status"], "partial", "{loaded}");
        let problems = loaded["debug_file"]["problems"].to_string();
        assert!(!problems.contains("defined differently"), "{problems}");
        assert!(
            problems.contains("longer than 496 bytes were cut"),
            "{problems}"
        );
        let id = loaded["binary_id"].as_str().unwrap().to_owned();
        let listed = run(store, &["types", &id, "--query", "pair<"]);
        let mut keys: Vec<String> = listed["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["key"].as_str().unwrap().to_owned())
            .collect();
        keys.sort();
        (id, keys)
    };
    let scratch = fixtures::Scratch::new("types-long-names");
    let so = fixture("dwarf/long_gcc_O2.so", &scratch.0.join("in"));
    let so = so.to_str().unwrap();
    let store = scratch.0.join("store");
    let (id, listed) = keys(&store, so);
    assert_eq!(listed.len(), 4, "{listed:?}");
    assert!(listed.iter().all(|key| !key.contains('#')), "{listed:?}");
    // Past 256 bytes and within the limit: whole.
    assert_eq!(listed[2], format!("Pair<{mid}, 1>"));
    assert_eq!(listed[3], format!("Pair<{mid}, 2>"));
    let whole = run(&store, &["types", &id, "--name", &mid]);
    assert_eq!(whole["rows"].as_array().unwrap().len(), 1, "{whole}");
    let two = run(&store, &["types", &id, "--address", "1110"]);
    assert!(
        two["rows"][0]["decl"]
            .as_str()
            .unwrap()
            .contains(&format!("struct Pair<{mid}, 2> *")),
        "{two}"
    );
    // Past the limit: cut, apart, and cut the same way by a second load.
    let start = format!("Pair<{}", &huge[..400]);
    for key in &listed[..2] {
        assert!(key.len() <= 496 && key.starts_with(&start), "{key}");
        assert!(key.contains('…'), "{key}");
    }
    assert_ne!(listed[0], listed[1]);
    let (_, again) = keys(&scratch.0.join("store2"), so);
    assert_eq!(again, listed);
}

/// Names that agree on more than the reader keeps: two types under a scope
/// prefix of more than 2,048 bytes, and two instances of a template over a
/// 131,072-byte identifier. Each name ends in a hash of all of it, so the
/// four stay four types; the answer counts the names it cut, first.
#[test]
fn names_that_agree_past_what_is_kept_still_stay_apart() {
    let scratch = fixtures::Scratch::new("types-deep-names");
    let so = fixture("dwarf/scope_gcc_O2.so", &scratch.0.join("in"));
    let store = scratch.0.join("store");
    let loaded = run(&store, &["types-load", so.to_str().unwrap()]);
    assert_eq!(loaded["status"], "partial", "{loaded}");
    let file = &loaded["debug_file"];
    let problems = file["problems"].to_string();
    assert!(!problems.contains("defined differently"), "{problems}");
    assert!(
        file["problems"][0]
            .as_str()
            .unwrap()
            .contains("longer than 496 bytes were cut"),
        "{problems}"
    );
    // Seven distinct names, each counted once however often it is read.
    assert_eq!(file["counts"]["names_cut"], 7, "{file}");
    let id = loaded["binary_id"].as_str().unwrap().to_owned();
    let listed = run(&store, &["types", &id]);
    let structs: Vec<(String, u64)> = listed["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["kind"] == "struct")
        .map(|row| {
            (
                row["key"].as_str().unwrap().to_owned(),
                row["size"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(structs.len(), 7, "{structs:?}");
    for (key, _) in &structs {
        assert!(key.len() <= 496 && key.contains('…'), "{key}");
        assert!(!key.contains('#'), "{key}");
    }
    let decl = |address: &str| -> String {
        let row = run(&store, &["types", &id, "--address", address]);
        row["rows"][0]["decl"].as_str().unwrap().to_owned()
    };
    // `leaf2` takes the 40-byte `Leaf`, not the 8-byte one.
    let big = &structs.iter().find(|(_, size)| *size == 40).unwrap().0;
    let small = &structs.iter().find(|(_, size)| *size == 8).unwrap().0;
    assert!(decl("1110").contains(big.as_str()), "{}", decl("1110"));
    assert!(decl("1100").contains(small.as_str()), "{}", decl("1100"));
    // `R<b…, int>` and `R<b…, double>`: two types.
    let (int, double) = (decl("1120"), decl("1130"));
    assert!(int.contains("struct R<") && double.contains("struct R<"));
    assert_ne!(int, double);
}

/// `dwarf/tombs_gcc_O2_gc.so`: ld.lld --gc-sections removed a function and
/// a variable whose DWARF entries stay with the address 0. Nothing is
/// stored for them; what the linker kept is.
#[test]
fn debug_entries_of_removed_code_and_data_store_nothing() {
    let scratch = fixtures::Scratch::new("types-tombstones");
    let so = fixture("dwarf/tombs_gcc_O2_gc.so", &scratch.0.join("in"));
    let store = scratch.0.join("store");
    let loaded = run(&store, &["types-load", so.to_str().unwrap()]);
    assert_eq!(loaded["status"], "applied", "{loaded}");
    let id = loaded["binary_id"].as_str().unwrap().to_owned();
    let listed = run(&store, &["types", &id]).to_string();
    assert!(!listed.contains("unused_scale"), "{listed}");
    assert!(!listed.contains("unused_level"), "{listed}");
    assert!(listed.contains("kept_sum"), "{listed}");
    assert!(listed.contains("kept_level"), "{listed}");
    let at_zero = run(&store, &["types", &id, "--address", "0"]);
    assert!(
        at_zero["rows"]
            .as_array()
            .is_none_or(|rows| rows.is_empty()),
        "{at_zero}"
    );
}

/// An image linked with its code or its data at 0: entries at 0 there are
/// real where the image's symbol at 0 is theirs (name, kind, binding, and a
/// local one's file), and are stored. With --gc-sections, GNU ld writes 0 for what it removed: those
/// entries stay tombstones (`zero_gc_*`).
#[test]
fn debug_entries_at_0_are_stored_where_the_image_has_their_symbol_at_0() {
    let scratch = fixtures::Scratch::new("types-zero");
    for (name, at_zero, elsewhere) in [
        ("dwarf/zero_text", "first_mix", "second_mix"),
        ("dwarf/zero_data", "second_count", "first_count"),
        ("dwarf/zero_gc_text", "kept_mix", "dropped_"),
        ("dwarf/zero_gc_data", "kept_total", "dropped_"),
        ("dwarf/zero_api.so", "api_mix", "dropped_"),
    ] {
        let image = fixture(name, &scratch.0.join("in"));
        let store = scratch.0.join(name.replace('/', "_"));
        let loaded = run(&store, &["types-load", image.to_str().unwrap()]);
        assert_eq!(loaded["status"], "applied", "{loaded}");
        let id = loaded["binary_id"].as_str().unwrap().to_owned();
        let rows = run(&store, &["types", &id, "--address", "0"]).to_string();
        assert!(rows.contains(at_zero), "{name}: {rows}");
        assert!(!rows.contains(elsewhere), "{name}: {rows}");
    }
    // A kept symbol at 0 and a removed entry of its name that is not it:
    // a static of another file, a static beside a global.
    for (name, removed) in [
        ("dwarf/zero_local_text", "scale"),
        ("dwarf/zero_local_data", "tally"),
        ("dwarf/zero_global_text", "fetch"),
        ("dwarf/zero_dir_text", "step"),
    ] {
        let image = fixture(name, &scratch.0.join("in"));
        let store = scratch.0.join(name.replace('/', "_"));
        let loaded = run(&store, &["types-load", image.to_str().unwrap()]);
        let id = loaded["binary_id"].as_str().unwrap().to_owned();
        let rows = run(&store, &["types", &id, "--address", "0"]).to_string();
        assert!(!rows.contains(removed), "{name}: {rows}");
    }
}

/// `cut_gcc_O2.so` (from `cut.py`): an enum of 4,100 constants, past the
/// reader's member cap. Its entry says it was cut. A part is removed by its
/// key, the enum with all its parts, and a shorter enum of the name
/// imported over it leaves none of the longer one's parts.
#[test]
fn a_cut_enum_says_so_and_its_parts_leave_with_it() {
    let scratch = fixtures::Scratch::new("types-cut-enum");
    let store = scratch.0.join("store");
    let so = fixture("dwarf/cut_gcc_O2.so", &scratch.0.join("in"));
    let short = fixture("dwarf/cut_short_gcc_O2.so", &scratch.0.join("in"));
    let load = || {
        let loaded = run(&store, &["types-load", so.to_str().unwrap()]);
        assert_eq!(loaded["status"], "partial", "{loaded}");
        loaded["binary_id"].as_str().unwrap().to_owned()
    };
    let id = load();
    let parts = || {
        run(&store, &["types", &id, "--kind", "enum_part"])["rows"]
            .as_array()
            .map_or(0, Vec::len)
    };
    let listed = run(&store, &["types", &id, "--name", "long_enum", "--full"]);
    let row = &listed["rows"][0];
    assert_eq!(row["members_cut"], true, "{:.400}", row.to_string());
    let enumerators = row["definition"]["enumerators"].as_array().unwrap();
    assert_eq!(enumerators.len(), 4096);
    // The C text does not give what was read as the total (4,100 exist),
    // and the lookup says the definition is not whole, by kind and without
    // --full too.
    for args in [
        &["types", &id, "--name", "long_enum", "--full"][..],
        &["types", &id, "--kind", "enum", "--name", "long_enum"][..],
    ] {
        let listed = run(&store, args);
        assert_eq!(listed["status"], "complete", "{listed:.400}");
        let decl = listed["rows"][0]["decl"].as_str().unwrap();
        assert!(
            decl.contains("/* ... 3840 more read, and more cut when the debug file was read: the total is not known */"),
            "{decl:.200}"
        );
        assert!(!decl.contains("3840 more */"), "{decl:.200}");
        let notes = listed["partial_imports"].as_array().unwrap();
        assert_eq!(notes.len(), 1, "{notes:?}");
        let note = notes[0].as_str().unwrap();
        assert!(
            note.starts_with("enum long_enum: the import of debug file (the binary itself) (")
                && note.contains("cut the rest; their count is not known"),
            "{note}"
        );
    }
    let total = parts();
    assert!(total >= 2, "{total}");
    // One part by its key: the enum is no longer read.
    let removed = run(
        &store,
        &[
            "types-remove",
            &id,
            "--kind",
            "enum_part",
            "--name",
            "1:long_enum",
        ],
    );
    assert_eq!(removed["removed"], 1, "{removed}");
    assert_eq!(parts(), total - 1);
    let listed = run(&store, &["types", &id, "--name", "long_enum", "--full"]);
    assert!(
        listed["rows"][0].get("definition").is_none(),
        "{listed:.400}"
    );
    // With a part missing the lookup says so, also through a typedef of
    // the enum, whose own row shows no enumerator.
    let defined = run(
        &store,
        &[
            "types-define",
            &id,
            "--c",
            "typedef enum long_enum long_enum_t;",
        ],
    );
    assert_eq!(defined["status"], "applied", "{defined}");
    for name in ["long_enum", "long_enum_t"] {
        let listed = run(&store, &["types", &id, "--name", name]);
        let notes = listed["partial_imports"].to_string();
        assert!(
            notes.contains("enum long_enum: not every part of its enumerators is stored"),
            "{name}: {notes}"
        );
        assert!(notes.contains("cut the rest"), "{name}: {notes}");
    }
    // The enum with its parts, also the ones its entry no longer reads.
    let removed = run(
        &store,
        &["types-remove", &id, "--kind", "enum", "--name", "long_enum"],
    );
    assert_eq!(removed["removed"], total, "{removed}");
    assert_eq!(parts(), 0);
    // A shorter enum of the name over the long one.
    load();
    assert_eq!(parts(), total);
    let loaded = run(
        &store,
        &[
            "types-load",
            &id,
            short.to_str().unwrap(),
            "--force",
            "--replace",
        ],
    );
    assert_eq!(loaded["status"], "applied", "{loaded}");
    assert_eq!(parts(), 0);
    let listed = run(&store, &["types", &id, "--name", "long_enum", "--full"]);
    let row = &listed["rows"][0];
    assert!(row.get("members_cut").is_none(), "{row}");
    // Counter-case: whole, no note and no cut in its text, nor for the
    // typedef of it.
    assert!(listed.get("partial_imports").is_none(), "{listed}");
    let alias = run(&store, &["types", &id, "--name", "long_enum_t"]);
    assert_eq!(alias["total"], 1, "{alias}");
    assert!(alias.get("partial_imports").is_none(), "{alias}");
    assert!(!row["decl"].as_str().unwrap().contains("cut when"), "{row}");
    assert_eq!(
        row["definition"]["enumerators"],
        serde_json::json!([["long_enum_short_a", 1], ["long_enum_short_b", 2]]),
        "{row}"
    );
}

#[test]
fn types_only_import_takes_the_types_of_another_build_and_no_addresses() {
    let scratch = fixtures::Scratch::new("types-only");
    let store = scratch.0.join("store");
    let elf = fixture("dwarf/c_gcc_dwarf4_O0.elf", &scratch.0.join("in"));
    let other = fixture("dwarf/c_gcc_dwarf5_O0.debug", &scratch.0.join("in"));
    let plain = run(&store, &["decompile", elf.to_str().unwrap(), "process"]);
    let id = plain["binary_id"].as_str().unwrap().to_owned();
    // The file describes another build: its signatures and globals name
    // that build's addresses, so only its types are taken, and they say
    // where they came from.
    let loaded = run(
        &store,
        &["types-load", &id, other.to_str().unwrap(), "--types-only"],
    );
    assert_eq!(loaded["status"], "applied", "{loaded}");
    assert_eq!(
        loaded["debug_file"]["match"]["result"], "forced",
        "{loaded}"
    );
    assert_eq!(loaded["debug_file"]["forced"], true, "{loaded}");
    let imported = loaded["imported"].as_object().unwrap();
    assert!(imported.get("function_signature").is_none(), "{loaded}");
    assert!(imported.get("global").is_none(), "{loaded}");
    assert!(
        imported.get("struct").and_then(Value::as_u64).unwrap_or(0) > 0,
        "{loaded}"
    );
    assert!(loaded["types_only"].is_string(), "{loaded}");
    let listed = run(&store, &["types", &id, "--name", "node", "--full"]);
    let row = &listed["rows"][0];
    assert_eq!(row["source"], "debug_info", "{listed}");
    assert_eq!(row["definition"]["size"], 128, "{listed}");
    // No signature was planted: the text keeps its inferred prototype.
    let after = run(&store, &["decompile", &id, "process"]);
    let text = after["pseudocode"].as_str().unwrap();
    assert!(text.contains("uint64_t process(uint64_t rdi"), "{text}");
    assert!(after["types"]["signature"].is_null(), "{after}");
}

/// `tests/fixtures/dwarf_same_names` (see its README): two types the debug
/// information names alike are stored as `Pick<64>` and `Pick<64>#2`, and
/// each reference names the one its DIE is, in its own unit, in a unit
/// with both and in a unit with the other. A reference by a declaration
/// alone, which could be either, gives no signature, and in a type an
/// unknown type, also in a unit that defines one of them; a declared type
/// with one definition is used as before.
#[test]
fn references_to_types_of_one_name_follow_their_definitions() {
    let scratch = fixtures::Scratch::new("types-same-names");
    let store = scratch.0.join("store");
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/dwarf_same_names/same.so");
    std::fs::create_dir_all(scratch.0.join("in")).unwrap();
    let so = scratch.0.join("in/same.so");
    std::fs::copy(&source, &so).unwrap();
    let imported = run(&store, &["import", so.to_str().unwrap()]);
    let id = imported["binary_id"].as_str().unwrap().to_owned();
    let loaded = run(&store, &["types-load", &id]);
    assert_eq!(loaded["status"], "partial", "{loaded}");
    let text = loaded.to_string();
    assert!(text.contains("kept as Pick<64>#2"), "{loaded}");
    assert!(
        text.contains(
            "struct Pick<64> names 2 different types, and a declaration does not say which: 1 \
             function (declared first) and 0 globals that name it only by a declaration were \
             not loaded, and 2 types show it as unknown"
        ),
        "{loaded}"
    );
    let size = |name: &str| {
        let listed = run(&store, &["types", &id, "--name", name, "--full"]);
        listed["rows"][0]["definition"]["size"].as_u64()
    };
    assert_eq!(size("Pick<64>"), Some(0x28));
    assert_eq!(size("Pick<64>#2"), Some(0x18));
    let signature = |address: &str| {
        let listed = run(&store, &["types", &id, "--address", address]);
        listed["rows"]
            .as_array()
            .and_then(|rows| rows.first())
            .map(|row| row["decl"].as_str().unwrap_or_default().to_owned())
    };
    for (address, decl) in [
        ("0x1120", "long int first(struct Pick<64> *p)"),
        ("0x1160", "long int second(struct Pick<64>#2 *p)"),
        (
            "0x1190",
            "long int Pick<64>::g(struct Pick<64>#2 *const this)",
        ),
        ("0x11b0", "long int both_int(struct Pick<64>#2 *p)"),
        ("0x11c0", "long int both_unsigned(struct Pick<64> *p)"),
        ("0x11e0", "long int solo(struct Solo *s)"),
        ("0x1200", "long int hold(struct Holder *h)"),
        ("0x1210", "long int mixed(struct Mixed *m)"),
    ] {
        assert_eq!(signature(address).as_deref(), Some(decl), "{address}");
    }
    assert_eq!(signature("0x11d0"), None);
    let holder = run(&store, &["types", &id, "--name", "Holder"]);
    let decl = holder["rows"][0]["decl"].as_str().unwrap_or_default();
    assert!(
        decl.contains(
            "/* struct Pick<64>: the debug information defines more than one type of this name */ \
             *pick;"
        ),
        "{decl}"
    );
    assert!(decl.contains("struct Solo *solo;"), "{decl}");
    let mixed = run(&store, &["types", &id, "--name", "Mixed"]);
    let decl = mixed["rows"][0]["decl"].as_str().unwrap_or_default();
    assert!(decl.contains("struct Pick<64>#2 *i;"), "{decl}");
    assert!(
        decl.contains(
            "/* struct Pick<64>: the debug information defines more than one type of this name */ \
             *u;"
        ),
        "{decl}"
    );
}

#[test]
fn declared_types_are_laid_out_and_applied() {
    let scratch = fixtures::Scratch::new("types-declared");
    let store = scratch.0.join("store");
    let elf = fixture("dwarf/c_gcc_dwarf4_O0.elf", &scratch.0.join("in"));
    let elf = elf.to_str().unwrap();
    let first = run(&store, &["decompile", elf, "process"]);
    let id = first["binary_id"].as_str().unwrap().to_owned();

    let defined = run(
        &store,
        &[
            "types-define",
            &id,
            "--c",
            "struct item { struct item *next; long id; int tag[4]; unsigned f : 3; };",
        ],
    );
    assert_eq!(defined["status"], "applied", "{defined}");
    let fields = &defined["types"][0]["fields"];
    assert_eq!(fields[1]["offset"], 8);
    assert_eq!(fields[2]["offset"], 16);
    assert_eq!(defined["types"][0]["size"], 40);

    let bad = run(
        &store,
        &["types-define", &id, "--c", "struct x { conn_t a; };"],
    );
    assert_eq!(bad["status"], "rejected", "{bad}");
    assert!(bad["errors"][0]["line"].as_u64().is_some());

    let applied = run(
        &store,
        &[
            "types-apply",
            &id,
            "--address",
            "0x1175",
            "--signature",
            "int process(struct item *items, int count, const char *label)",
        ],
    );
    assert_eq!(applied["status"], "applied", "{applied}");
    let typed = run(&store, &["decompile", &id, "process"]);
    let text = typed["pseudocode"].as_str().unwrap();
    assert!(
        text.contains("int process(struct item *items, int count, const char *label)"),
        "{text}"
    );
    let builtin = run(
        &store,
        &[
            "types",
            &id,
            "--builtin",
            "--name",
            "timespec",
            "--kind",
            "struct",
        ],
    );
    assert_eq!(builtin["source"], "builtin", "{builtin}");
}

#[test]
fn a_pdb_is_matched_by_guid_and_age() {
    let scratch = fixtures::Scratch::new("types-pdb");
    let store = scratch.0.join("store");
    let exe = fixture("pdb/t64.exe", &scratch.0.join("in"));
    let pdb = fixture("pdb/t64.pdb", &scratch.0.join("debug-files"));
    let other = fixture("pdb/c64.pdb", &scratch.0.join("in"));
    let exe = exe.to_str().unwrap();
    let refused = run(&store, &["types-load", exe, other.to_str().unwrap()]);
    assert_eq!(refused["status"], "refused", "{refused}");
    let loaded = run(&store, &["types-load", exe, pdb.to_str().unwrap()]);
    assert_eq!(loaded["status"], "applied", "{loaded}");
    assert_eq!(loaded["debug_file"]["match"]["result"], "match");
    let id = loaded["binary_id"].as_str().unwrap().to_owned();
    // E2: the stored record names the file, not its host path; no store
    // file holds the directory it was read from.
    let directory = scratch.0.join("debug-files");
    let directory = directory.to_str().unwrap();
    for entry in walk(&store) {
        let bytes = std::fs::read(&entry).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(
            !text.contains(directory) && !text.contains(&directory.replace('\\', "\\\\")),
            "{} holds the debug file's directory",
            entry.display()
        );
    }
    // A name from the PDB resolves to its address.
    let helper = run(&store, &["decompile", &id, "helper"]);
    let text = helper["pseudocode"].as_str().unwrap();
    assert!(
        text.contains("int __cdecl helper(int x, struct Node *n)"),
        "{text}"
    );
    assert_eq!(helper["annotation_match"]["source"], "debug_info");
    let main = run(&store, &["decompile", &id, "main"]);
    let text = main["pseudocode"].as_str().unwrap();
    assert!(text.contains("g_root.callback = "), "{text}");
}

/// `tests/fixtures/type_flow` (see its README): a type applied to one
/// function's parameter is carried to the variables that hold the same
/// value in its callers and to a member loaded through it, on the lines
/// after the call that shows it; removing the type removes all of it.
/// `make_dog` returns its object as one, so it stores into one before.
/// `groom` passes `pet` a pointer it did not pass to `feed` on one way: that
/// is not shown to hold a `Dog`.
#[test]
fn applied_types_travel_to_other_functions() {
    let struct_dog = "struct Dog { int legs; int age; struct Dog *next; long weight; };";
    for (file, feed, functions, shown) in [
        (
            "../type_flow/dogs.so",
            "0x15e0",
            ["0x1610", "0x1600", "0x14d0", "0x1570", "0x15b0", "0x1520"],
            [
                ("0x1610", "        v1->legs = 4;"),
                ("0x15e0", "    if (v1 != 0) v1->legs = 3;"),
                ("0x14d0", "        v2->age = v2->age + 1;"),
                ("0x1570", "    return /*?*/ (uint32_t)v1->legs;"),
            ],
        ),
        (
            "../type_flow/dogs.dll",
            "0x180001150",
            [
                "0x180001180",
                "0x180001170",
                "0x180001050",
                "0x1800010e0",
                "0x180001120",
                "0x1800010a0",
            ],
            [
                ("0x180001180", "        v1->legs = 4;"),
                ("0x180001150", "    if (v1 != 0) v1->legs = 3;"),
                ("0x180001050", "        v2->age = v2->age + 1;"),
                ("0x1800010e0", "    return /*?*/ (uint32_t)v1->legs;"),
            ],
        ),
    ] {
        let scratch = fixtures::Scratch::new("types-flow");
        let store = scratch.0.join("store");
        let path = fixture(file, &scratch.0.join("in"));
        let path = path.to_str().unwrap();
        // Types travel through the functions of a finished sweep.
        let first = run(&store, &["decompile", path, feed]);
        let id = first["binary_id"].as_str().unwrap().to_owned();
        let plain: Vec<String> = functions
            .iter()
            .map(|address| {
                run(&store, &["decompile", &id, address])["pseudocode"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        sweep(&store, &id);
        let defined = run(&store, &["types-define", &id, "--c", struct_dog]);
        assert_eq!(defined["status"], "applied", "{defined}");
        let applied = run(
            &store,
            &[
                "types-apply",
                &id,
                "--address",
                feed,
                "--signature",
                "void feed(struct Dog *d)",
                "--propagate",
            ],
        );
        assert_eq!(applied["status"], "applied", "{applied}");
        // The report lists what the signature now types around it.
        let report = &applied["propagated"];
        assert!(
            report["summary"].as_str().unwrap().starts_with("typed "),
            "{applied}"
        );
        let typed = report["typed"].as_array().unwrap();
        for (address, _) in shown {
            if address != feed {
                assert!(
                    typed.iter().any(|row| row["function"] == address
                        && row["type"] == "struct Dog *"
                        && row["chain"]
                            .as_array()
                            .is_some_and(|chain| !chain.is_empty())),
                    "{file} {address}: {applied}"
                );
            }
        }
        assert!(report.get("untyped").is_none(), "{applied}");
        for (address, line) in shown {
            let answer = run(&store, &["decompile", &id, address]);
            let text = answer["pseudocode"].as_str().unwrap();
            assert!(
                text.lines().any(|shown| shown == line),
                "{file} {address}: {text}"
            );
            let propagated = &answer["types"]["propagated"];
            assert!(propagated["count"].as_u64().unwrap() >= 1, "{answer}");
            assert!(
                propagated["variables"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|row| row["source"] == "propagated" && row["type"] == "struct Dog *"),
                "{answer}"
            );
        }
        let answer = run(&store, &["decompile", &id, functions[1]]);
        let text = answer["pseudocode"].as_str().unwrap();
        assert!(!text.contains("struct Dog"), "{file}: {text}");
        // A loaded member passed on is not a variable: nothing travels.
        let walk = run(&store, &["decompile", &id, functions[4]]);
        assert!(walk["types"].get("propagated").is_none(), "{walk}");
        // Without types, and after the signature is removed, the stored text.
        let untyped = run(&store, &["decompile", &id, functions[0], "--no-types"]);
        assert_eq!(untyped["pseudocode"].as_str().unwrap(), plain[0]);
        let removed = run(
            &store,
            &[
                "types-remove",
                &id,
                "--kind",
                "signature",
                "--address",
                feed,
            ],
        );
        assert_eq!(removed["status"], "applied", "{removed}");
        for (address, text) in functions.iter().zip(&plain) {
            let again = run(&store, &["decompile", &id, address]);
            assert_eq!(again["pseudocode"].as_str().unwrap(), text, "{address}");
            assert!(again["types"].get("propagated").is_none(), "{again}");
        }
    }
}

/// Sweep every function of the binary `id`.
fn sweep(store: &Path, id: &str) {
    let prepared = run(store, &["sweep-prepare", id]);
    let sweep_id = prepared["sweep_id"].as_str().unwrap().to_owned();
    run(store, &["sweep-run", id, &sweep_id, "--all"]);
}

/// The text of `decompile --text` for the function at `address`.
fn text(store: &Path, binary: &str, address: &str, flags: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_zword"))
        .args(["decompile", binary, address, "--text"])
        .args(flags)
        .arg("--store")
        .arg(store)
        .output()
        .expect("running zword");
    assert!(output.status.success(), "{binary} {address}");
    String::from_utf8(output.stdout).unwrap()
}

/// `tests/fixtures/extra_argument` (see its README): the caller sets a
/// second argument register that the callee, whose prototype has one
/// parameter, never reads. The text of the call is the same whether or not
/// the callee was decompiled before.
#[test]
fn a_typed_call_shows_the_same_arguments_whatever_was_decompiled_before() {
    let scratch = fixtures::Scratch::new("types-extra-argument");
    let path = fixture("../extra_argument/extra.so", &scratch.0.join("in"));
    let path = path.to_str().unwrap();
    let mut shown = Vec::new();
    for (number, order) in [
        &["0x1000", "0x1020", "0x1040"][..],
        &["0x1040", "0x1020", "0x1000"][..],
    ]
    .into_iter()
    .enumerate()
    {
        let store = scratch.0.join(format!("store-{number}"));
        let applied = run(
            &store,
            &[
                "types-apply",
                path,
                "--address",
                "0x1040",
                "--signature",
                "long scale(long a)",
            ],
        );
        assert_eq!(applied["status"], "applied", "{applied}");
        let mut texts: Vec<(&str, String)> = order
            .iter()
            .map(|address| (*address, text(&store, path, address, &[])))
            .collect();
        texts.sort();
        // `b * 5` is not among what the callee takes.
        assert!(texts[0].1.contains("return scale(rdi + 1)"), "{texts:?}");
        assert!(
            texts[0]
                .1
                .contains("a callee's prototype lists every parameter it reads"),
            "{texts:?}"
        );
        shown.push(texts);
    }
    assert_eq!(shown[0], shown[1]);
}

/// `tests/fixtures/callee_exits` (see its README): functions with two
/// parameters, declared with the first only. The second argument of a call
/// goes only where the source of the callee shows that nothing takes it: not
/// where it reaches code that is not in the image, by a jump or by a call,
/// from the function itself or from one it jumps to. What the C library's
/// functions take is known; a function of that name in the program's own
/// library is not the C library's.
#[test]
fn an_extra_argument_goes_only_where_no_unread_code_can_take_it() {
    // Address of the function and its caller in the ELF and the PE, and
    // whether something may take `b * 3`. What follows a trap is not read,
    // so it stays there too.
    let rows: [CalleeRow; 17] = [
        ("returns", [(0x1060, 0x1270), (0x1140, 0x13d0)], false),
        ("switches", [(0x1070, 0x1290), (0x1170, 0x1410)], false),
        ("traps", [(0x1110, 0x12b0), (0x1200, 0x1430)], true),
        ("jumps_read", [(0x1130, 0x12d0), (0x10f0, 0x1350)], false),
        ("sets_other", [(0x1140, 0x12f0), (0x1150, 0x13f0)], false),
        ("jumps_import", [(0x1160, 0x1310), (0x10b0, 0x12d0)], true),
        ("jumps_pointer", [(0x1170, 0x1330), (0x10e0, 0x1330)], true),
        ("jumps_slot", [(0x1180, 0x1350), (0x1110, 0x1390)], true),
        ("jumps_read_on", [(0x1190, 0x1370), (0x1100, 0x1370)], true),
        ("calls_import", [(0x11a0, 0x1390), (0x1010, 0x1230)], true),
        ("calls_pointer", [(0x11c0, 0x13b0), (0x1070, 0x1290)], true),
        ("calls_twice", [(0x11e0, 0x13d0), (0x1090, 0x12b0)], true),
        ("reads_after", [(0x1200, 0x13f0), (0x1120, 0x13b0)], true),
        ("jumps_known", [(0x1210, 0x1410), (0x10c0, 0x12f0)], false),
        ("calls_known", [(0x1220, 0x1430), (0x1030, 0x1250)], false),
        ("jumps_own", [(0x1240, 0x1450), (0x10d0, 0x1310)], true),
        ("calls_own", [(0x1250, 0x1470), (0x1050, 0x1270)], true),
    ];
    assert_extra_arguments("callee_exits", ["exits.so", "exits.dll"], &rows);
}

/// `tests/fixtures/callee_clobbers` (see its README): the second argument
/// goes where the callee has called an import, or a function that uses the
/// register itself or in what it calls, before any code that was not read: no
/// compiler relies on an argument register over that call. It stays where the
/// callee saves it, makes that call on one path only, or calls a function
/// that leaves the register as it was, also when it goes on in another one.
#[test]
fn an_extra_argument_goes_after_a_call_that_loses_its_register() {
    let rows: [CalleeRow; 13] = [
        ("then_import", [(0x11a0, 0x1470), (0x11d0, 0x1480)], false),
        ("then_pointer", [(0x11d0, 0x1490), (0x1200, 0x14a0)], false),
        ("then_seen", [(0x1200, 0x14b0), (0x1230, 0x14c0)], false),
        ("then_calls", [(0x12f0, 0x14d0), (0x1190, 0x1440)], false),
        ("then_ends", [(0x1310, 0x14f0), (0x11b0, 0x1460)], false),
        ("one_path", [(0x1230, 0x1510), (0x10c0, 0x1380)], true),
        ("over_seen", [(0x1270, 0x1530), (0x1170, 0x1420)], true),
        ("over_known", [(0x1290, 0x1550), (0x1120, 0x13e0)], true),
        ("tls", [(0x12c0, 0x1570), (0x1260, 0x14e0)], true),
        ("over_chain", [(0x1330, 0x1590), (0x1100, 0x13c0)], true),
        ("over_address", [(0x13e0, 0x15b0), (0x12d0, 0x13a0)], true),
        ("over_moved", [(0x1350, 0x15d0), (0x1150, 0x1400)], true),
        ("handles", [(0x10cc, 0x15f0), (0x12f0, 0x1360)], true),
    ];
    assert_extra_arguments("callee_clobbers", ["clobbers.so", "clobbers.dll"], &rows);
}

/// `tests/fixtures/callee_ends` (see its README): the code behind a path that
/// cannot be reached is the next function's, and the registers it uses are
/// not lost over a call of the function before it.
#[test]
fn an_extra_argument_stays_over_a_call_that_cannot_run_past_its_end() {
    let rows: [CalleeRow; 3] = [
        ("over_end", [(0x126c, 0x12b3), (0x1318, 0x1370)], true),
        ("over_stop", [(0x1283, 0x12c5), (0x1338, 0x1388)], true),
        ("after_loss", [(0x129a, 0x12d7), (0x12a4, 0x1358)], false),
    ];
    assert_extra_arguments("callee_ends", ["ends.so", "ends.dll"], &rows);
}

/// A function's name, its address and that of its caller in the ELF and in
/// the PE image, and whether something may take the second argument.
type CalleeRow = (&'static str, [(u64, u64); 2], bool);

/// Declares each function of the two images of `folder` with one parameter
/// and checks that the call in its caller shows `b * 3` where it says so.
fn assert_extra_arguments(folder: &str, files: [&str; 2], rows: &[CalleeRow]) {
    let mut wrong = Vec::new();
    for (image, (file, base)) in [(files[0], 0), (files[1], 0x1_8000_0000u64)]
        .into_iter()
        .enumerate()
    {
        let scratch = fixtures::Scratch::new(&format!("types-{folder}-{image}"));
        let path = fixture(&format!("../{folder}/{file}"), &scratch.0.join("in"));
        let path = path.to_str().unwrap();
        let store = scratch.0.join("store");
        for (name, addresses, _) in rows {
            let applied = run(
                &store,
                &[
                    "types-apply",
                    path,
                    "--address",
                    &format!("{:#x}", base + addresses[image].0),
                    "--signature",
                    &format!("long long {name}(long long a)"),
                ],
            );
            assert_eq!(applied["status"], "applied", "{applied}");
        }
        for (name, addresses, taken) in rows {
            let caller = format!("{:#x}", base + addresses[image].1);
            let shown = text(&store, path, &caller, &[]);
            let call = shown
                .lines()
                .find(|line| line.contains(&format!("{name}(")) && !line.contains("to_"))
                .unwrap_or_else(|| panic!("no call of {name}: {shown}"));
            assert!(call.contains(" + 1"), "{shown}");
            if call.contains(" * 3") != *taken {
                wrong.push(format!("{file} {call}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The types a signature gives other functions travel through a finished
/// sweep only: without one, each function's text is the same in whatever
/// order the functions are decompiled, and the answer says that no other
/// function was read.
#[test]
fn types_do_not_travel_through_what_happens_to_be_stored() {
    let scratch = fixtures::Scratch::new("types-order");
    let path = fixture("../type_flow/dogs.so", &scratch.0.join("in"));
    let path = path.to_str().unwrap();
    let functions = [
        "0x15e0", "0x1610", "0x1600", "0x14d0", "0x1570", "0x15b0", "0x1520",
    ];
    let mut shown = Vec::new();
    for reversed in [false, true] {
        let store = scratch.0.join(format!("store-{reversed}"));
        let struct_dog = "struct Dog { int legs; int age; struct Dog *next; long weight; };";
        run(&store, &["types-define", path, "--c", struct_dog]);
        let applied = run(
            &store,
            &[
                "types-apply",
                path,
                "--address",
                "0x15e0",
                "--signature",
                "void feed(struct Dog *d)",
            ],
        );
        assert_eq!(applied["status"], "applied", "{applied}");
        let mut order = functions;
        if reversed {
            order.reverse();
        }
        let mut texts: Vec<(&str, String)> = order
            .iter()
            .map(|address| (*address, text(&store, path, address, &[])))
            .collect();
        texts.sort();
        let answer = run(&store, &["decompile", path, "0x1570"]);
        assert!(
            answer["types"]["other_functions"]
                .as_str()
                .is_some_and(|other| other.starts_with("not read")),
            "{answer}"
        );
        let id = answer["binary_id"].as_str().unwrap().to_owned();
        sweep(&store, &id);
        let answer = run(&store, &["decompile", path, "0x1570"]);
        assert!(
            answer["types"]["other_functions"]["sweep_id"].is_string(),
            "{answer}"
        );
        assert_eq!(answer["types"]["propagated"]["count"], 1, "{answer}");
        shown.push(texts);
    }
    assert_eq!(shown[0], shown[1]);
}

/// `tests/fixtures/msvc_members` (see its README): an MSVC DLL and its PDB.
/// A member function's `this` is RCX and its declared parameters follow
/// it; a static member has no `this`; a result returned through a hidden
/// pointer takes the register after `this` (a member) or the first (a free
/// function), and where the signature does not say whether the result is
/// returned in memory no parameter is named; operator functions print as
/// C++ writes them.
/// `dwarf/ret_gcc_O2.so` (see the README): an 8-byte class the debug
/// information gives a member function (a destructor) may be returned in
/// memory under the Itanium C++ ABI, its address taking RDI, so the
/// parameters are not named by position; a trivial one is in RAX and they
/// are.
#[test]
fn a_small_class_result_with_member_functions_names_no_system_v_parameter() {
    let scratch = fixtures::Scratch::new("types-sysv-small-class");
    let so = fixture("dwarf/ret_gcc_O2.so", &scratch.0.join("in"));
    let store = scratch.0.join("store");
    let loaded = run(&store, &["types-load", so.to_str().unwrap()]);
    let id = loaded["binary_id"].as_str().unwrap().to_owned();
    let text = |name: &str| -> String {
        let shown = run(&store, &["decompile", &id, name]);
        let text = shown["pseudocode"].as_str().unwrap_or_default().to_owned();
        eprintln!("==== {name}\n{text}");
        text
    };
    let held = text("make_held");
    let member = text("Keeper::held");
    let plain = text("make_plain");
    let plain_member = text("Keeper::plain");
    // RDI is the result's address, not `a` or `this`: the registers keep
    // their names.
    assert!(
        held.contains("make_held(uint64_t rdi, uint32_t rsi, uint32_t rdx) {"),
        "{held}"
    );
    assert!(held.contains("seen_first = (int32_t)rsi;"), "{held}");
    assert!(
        member.contains("Keeper::held(uint64_t rdi, uint64_t *rsi, int32_t rdx, int32_t rcx) {"),
        "{member}"
    );
    assert!(!member.contains("this"), "{member}");
    assert!(
        plain.contains("struct Plain make_plain(int a, int b) {"),
        "{plain}"
    );
    assert!(plain.contains("seen_second = (int32_t)b;"), "{plain}");
    assert!(
        plain_member.contains("Keeper::plain(struct Keeper *const this, int k, int m) {"),
        "{plain_member}"
    );
    assert!(
        plain_member.contains("seen_first = (int32_t)k;"),
        "{plain_member}"
    );
}

/// `tests/fixtures/types/dwarf/fp16_{gcc,clang}_O2.so` (from `fp16.c`): a
/// System V `_Float16` takes XMM0, so the floats after it are in XMM1 and
/// XMM2; a `float _Complex` is no INTEGER class and is not classified here,
/// so no parameter after it is named.
#[test]
fn floats_after_a_half_or_complex_parameter_name_their_own_registers() {
    for so in ["fp16_gcc_O2.so", "fp16_clang_O2.so"] {
        let scratch = fixtures::Scratch::new("types-sysv-half");
        let so = fixture(&format!("dwarf/{so}"), &scratch.0.join("in"));
        let store = scratch.0.join("store");
        let loaded = run(&store, &["types-load", so.to_str().unwrap()]);
        let id = loaded["binary_id"].as_str().unwrap().to_owned();
        let text = |name: &str| -> String {
            let shown = run(&store, &["decompile", &id, name]);
            let text = shown["pseudocode"].as_str().unwrap_or_default().to_owned();
            eprintln!("==== {so:?} {name}\n{text}");
            text
        };
        let pair = text("h16_pair");
        assert!(
            pair.contains("(a - b)")
                || pair.contains("= a - b;")
                || pair.contains("_mm_cvtss_f32((__m128)a) - _mm_cvtss_f32((__m128)b)"),
            "{pair}"
        );
        assert!(
            !pair.contains("b - b") && !pair.contains("b - _mm"),
            "{pair}"
        );
        let sub = text("h16_sub");
        assert!(sub.contains("return x - y;"), "{sub}");
        // Counter-case: the integer after a complex keeps its register.
        let mixed = text("cfi_sub");
        assert!(!mixed.contains("&c"), "{mixed}");
        assert!(mixed.contains("rdi"), "{mixed}");
    }
}

/// `tests/fixtures/types/dwarf/{trivial,vec,dup,calls,anon}_*.so` (see the README):
/// a class that declares nothing but holds a member or base with a
/// destructor, or a member with a copy constructor, comes back in memory
/// (RDI); a record that is one `__m256` comes back in YMM0 with AVX; and
/// two units' classes of one name are told apart. Where the result's
/// place is not known no parameter is named; `seen_first` shows which
/// register holds `p`.
#[test]
fn a_result_class_that_is_not_trivial_through_its_members_or_one_vector_names_no_parameter() {
    let scratch = fixtures::Scratch::new("types-sysv-nontrivial");
    let mut wrong = Vec::new();
    for (file, cases) in [
        (
            "dwarf/trivial_gcc_O2.so",
            &[
                ("make_by_member", "rsi"),
                ("make_by_base", "rsi"),
                ("make_by_copy", "rsi"),
                ("make_flat", "p"),
            ][..],
        ),
        (
            "dwarf/trivial_clang_O2.so",
            &[
                ("make_by_member", "rsi"),
                ("make_by_base", "rsi"),
                ("make_by_copy", "rsi"),
                ("make_flat", "p"),
            ][..],
        ),
        (
            "dwarf/vec_gcc_O2.so",
            &[("make_lane", "rdi"), ("make_triple", "p")][..],
        ),
        (
            "dwarf/vec_clang_O2.so",
            &[("make_lane", "rdi"), ("make_triple", "p")][..],
        ),
        (
            "dwarf/dup_gcc_O2.so",
            &[("make_twin_a", "p"), ("make_twin_b", "rsi")][..],
        ),
        // Special members only declared: clang gives them no linkage name
        // but states how each class is passed; gcc names them.
        (
            "dwarf/calls_clang_O2.so",
            &[
                ("make_by_member", "rsi"),
                ("make_by_base", "rsi"),
                ("make_by_copy", "rsi"),
                ("make_by_virtual", "rsi"),
                ("make_by_empty_base", "rsi"),
                ("make_by_array", "rsi"),
                ("make_by_nested", "rsi"),
                ("make_by_anon", "rsi"),
                ("make_holds_union", "p"),
                ("make_bits", "p"),
                ("make_by_trivial_base", "p"),
                ("make_with_method", "p"),
            ][..],
        ),
        // gcc states no calling convention: a class declaring a member
        // function is not known to be trivial, so its result names nothing.
        (
            "dwarf/calls_gcc_O2.so",
            &[
                ("make_by_member", "rsi"),
                ("make_by_base", "rsi"),
                ("make_by_copy", "rsi"),
                ("make_by_virtual", "rsi"),
                ("make_by_empty_base", "rsi"),
                ("make_by_array", "rsi"),
                ("make_by_nested", "rsi"),
                ("make_by_anon", "rsi"),
                ("make_holds_union", "p"),
                ("make_bits", "p"),
                ("make_by_trivial_base", "p"),
                ("make_with_method", "rdi"),
            ][..],
        ),
        (
            "dwarf/anon_clang_O2.so",
            &[("make_pair_a", "p"), ("make_pair_b", "rsi")][..],
        ),
    ] {
        let store = scratch.0.join(file.replace('/', "_"));
        let so = fixture(file, &scratch.0.join("in"));
        let loaded = run(&store, &["types-load", so.to_str().unwrap()]);
        let id = loaded["binary_id"].as_str().unwrap().to_owned();
        for &(name, held) in cases {
            let shown = run(&store, &["decompile", &id, name]);
            let text = shown["pseudocode"].as_str().unwrap_or_default().to_owned();
            eprintln!("==== {file} {name}\n{text}");
            let line = text
                .lines()
                .map(str::trim)
                .find(|line| line.starts_with("seen_first = "))
                .unwrap_or_default();
            let named = text.contains(" p,") || text.contains(" p)");
            let right = line.ends_with(&format!("{held};")) && (named == (held == "p"));
            if !right {
                wrong.push(format!("{file} {name}: {line:?} (named {named})"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// `tests/fixtures/msvc_adjust` (see its README): an override whose
/// `this` points at a base subobject is not read through the class, and
/// a __vectorcall homogeneous aggregate comes back in XMM registers, not
/// through a hidden pointer that would shift the parameters.
#[test]
fn a_pdb_adjusted_this_and_a_vectorcall_aggregate_result_name_the_right_registers() {
    let scratch = fixtures::Scratch::new("types-pdb-adjust");
    let store = scratch.0.join("store");
    let dll = fixture("../msvc_adjust/adjust.dll", &scratch.0.join("in"));
    let pdb = fixture("../msvc_adjust/adjust.pdb", &scratch.0.join("in"));
    let loaded = run(
        &store,
        &["types-load", dll.to_str().unwrap(), pdb.to_str().unwrap()],
    );
    assert_eq!(loaded["status"], "applied", "{loaded}");
    let id = loaded["binary_id"].as_str().unwrap().to_owned();
    let all: Vec<(&str, String)> = ["Both::right_value", "Mixer::spread", "splat", "triple"]
        .into_iter()
        .map(|name| {
            let shown = run(&store, &["decompile", &id, name]);
            let text = shown["pseudocode"].as_str().unwrap_or_default().to_owned();
            eprintln!("==== {name}\n{text}");
            (name, text)
        })
        .collect();
    let of = |name: &str| &all.iter().find(|(n, _)| *n == name).unwrap().1;
    let mut wrong = Vec::new();
    for (name, line) in [
        ("Both::right_value", "(void *this, int k) {"),
        ("Mixer::spread", "seen_a = a;"),
        ("Mixer::spread", "seen_b = b;"),
        ("Mixer::spread", "= (uint32_t)c;"),
        ("splat", "seen_a = a;"),
        ("splat", "seen_b = b;"),
        ("triple", "seen_a = a;"),
        ("triple", "seen_b = b;"),
    ] {
        if !of(name).contains(line) {
            wrong.push(format!("{name}: {line}\n{}", of(name)));
        }
    }
    // No field of `Both` through the adjusted pointer.
    for (name, line) in [
        ("Both::right_value", "this->"),
        ("Both::right_value", "struct Both *this"),
    ] {
        if of(name).contains(line) {
            wrong.push(format!("{name}: no {line}\n{}", of(name)));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

#[test]
fn a_pdb_member_signature_names_this_and_then_the_declared_parameters() {
    let scratch = fixtures::Scratch::new("types-pdb-members");
    let store = scratch.0.join("store");
    let dll = fixture("../msvc_members/members.dll", &scratch.0.join("in"));
    let pdb = fixture("../msvc_members/members.pdb", &scratch.0.join("in"));
    let loaded = run(
        &store,
        &["types-load", dll.to_str().unwrap(), pdb.to_str().unwrap()],
    );
    assert_eq!(loaded["status"], "applied", "{loaded}");
    let id = loaded["binary_id"].as_str().unwrap().to_owned();
    let text = |name: &str| -> String {
        let shown = run(&store, &["decompile", &id, name]);
        let text = shown["pseudocode"].as_str().unwrap_or_default().to_owned();
        eprintln!("==== {name}\n{text}");
        text
    };
    let all: Vec<(&str, String)> = [
        "Grid::add_cell",
        "Grid::clamp_count",
        "Grid::corner",
        "Grid::sum",
        "Grid::grow",
        "make_wide",
        "make_pair",
        // The copy assignment the export defines.
        "0x180001000",
    ]
    .into_iter()
    .map(|name| (name, text(name)))
    .collect();
    let of = |name: &str| &all.iter().find(|(n, _)| *n == name).unwrap().1;
    let mut wrong = Vec::new();
    let mut want = |name: &str, holds: bool, what: &str| {
        if !holds {
            wrong.push(format!("{name}: {what}\n{}", of(name)));
        }
    };
    let has = |name: &str, line: &str| of(name).contains(line);
    for (name, line) in [
        // `this` in RCX, `value` in RDX, `weight` in XMM2; the PDB's
        // prototype and the class's fields through `this`.
        (
            "Grid::add_cell",
            "int __cdecl Grid::add_cell(struct Grid *this, long long value, float weight) {",
        ),
        ("Grid::add_cell", "(weight * this->scale)"),
        ("Grid::add_cell", "this->count = v2 + 1;"),
        // A static member: no `this`.
        (
            "Grid::clamp_count",
            "int __cdecl Grid::clamp_count(int n, int top) {",
        ),
        // The result's buffer in RDX after `this`: `k` is R8.
        (
            "Grid::corner",
            "struct Point *__cdecl Grid::corner(const struct Grid *this, \
             struct Point *__return_storage_ptr, int k) {",
        ),
        (
            "Grid::corner",
            "__return_storage_ptr->x = v1 * this->scale;",
        ),
        // A variadic member: `this` in RCX, `n` in RDX.
        (
            "Grid::sum",
            "int __cdecl Grid::sum(struct Grid *this, int n, ...) {",
        ),
        // A free function's buffer in RCX: `seed` is RDX.
        ("make_wide", "__return_storage_ptr->a = seed;"),
        // Returned in RAX or in memory by rules the PDB does not state:
        // the registers keep their names.
        ("make_pair", "make_pair(uint32_t rcx, uint32_t rdx) {"),
        // Operator functions as C++ writes them.
        ("Grid::grow", "operator new[]("),
        ("Grid::grow", "operator delete[](this->cells)"),
        ("0x180001000", "Grid::operator=("),
    ] {
        want(name, has(name, line), line);
    }
    for (name, line) in [
        ("Grid::corner", "Point Grid::corner"),
        ("Grid::grow", "\\u{"),
        ("0x180001000", "\\u{"),
    ] {
        want(name, !has(name, line), &format!("no {line}"));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// `msvc_wide_enum` (from `wide.c`): an enum of 2,049 constants, whose
/// field list MSVC chains with `LF_INDEX`, is more than one store entry
/// holds. It is stored whole, read back whole, and removed with its file.
#[test]
fn an_enum_longer_than_one_entry_is_stored_whole() {
    let scratch = fixtures::Scratch::new("types-wide-enum");
    let store = scratch.0.join("store");
    let dll = fixture("../msvc_wide_enum/wide.dll", &scratch.0.join("in"));
    let pdb = fixture("../msvc_wide_enum/wide.pdb", &scratch.0.join("in"));
    let loaded = run(
        &store,
        &["types-load", dll.to_str().unwrap(), pdb.to_str().unwrap()],
    );
    assert_eq!(loaded["status"], "applied", "{loaded}");
    let id = loaded["binary_id"].as_str().unwrap().to_owned();
    let listed = run(&store, &["types", &id, "--name", "Signal", "--full"]);
    let row = &listed["rows"][0];
    assert_eq!(row["kind"], "enum", "{listed}");
    // Under the member cap: whole, not cut.
    assert!(row.get("members_cut").is_none(), "{listed:.300}");
    let enumerators = row["definition"]["enumerators"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert_eq!(enumerators.len(), 2049, "{:.300}", row.to_string());
    for (n, enumerator) in enumerators.iter().enumerate() {
        let name = if n == 2048 {
            "signal_last".to_owned()
        } else {
            format!("signal_level_with_a_long_name_{n:04o}")
        };
        assert_eq!(enumerator, &serde_json::json!([name, n]), "{n}");
    }
    // A short enum stays one entry.
    let small = run(&store, &["types", &id, "--name", "Small"]);
    assert!(
        small["rows"][0]["decl"]
            .as_str()
            .is_some_and(|decl| decl.contains("small_on")),
        "{small}"
    );
    let shown = run(&store, &["decompile", &id, "signal_pick"]);
    let text = shown["pseudocode"].as_str().unwrap_or_default();
    eprintln!("{text}");
    assert!(text.contains("enum Signal"), "{text}");
    // The parts go with the file.
    let file = loaded["debug_file"]["sha256"].as_str().unwrap();
    let removed = run(&store, &["types-remove", &id, "--debug-file", file]);
    assert_eq!(removed["status"], "applied", "{removed}");
    let parts = run(&store, &["types", &id, "--kind", "enum_part"]);
    assert_eq!(parts["rows"].as_array().map(Vec::len), Some(0), "{parts}");
}

/// `typed_text` (from `typed.cpp` and `typed.h`; see its README), as MSVC
/// built it with its PDB and as g++ built it with the header: enum
/// constants, float and pointer members, prototypes and pointer locals are
/// the source's, and where the source reads or writes a member at another
/// type or width, the text does too.
#[test]
fn typed_text_is_the_source_again() {
    let scratch = fixtures::Scratch::new("types-typed-text");
    let input = scratch.0.join("in");
    let store = scratch.0.join("store");
    let dll = fixture("../typed_text/typed.dll", &input);
    let pdb = fixture("../typed_text/typed.pdb", &input);
    let loaded = run(
        &store,
        &["types-load", dll.to_str().unwrap(), pdb.to_str().unwrap()],
    );
    assert_eq!(loaded["status"], "applied", "{loaded}");
    let msvc = loaded["binary_id"].as_str().unwrap().to_owned();

    let so = fixture("../typed_text/typed.so", &input);
    let first = run(&store, &["decompile", so.to_str().unwrap(), "set_mode"]);
    let gcc = first["binary_id"].as_str().unwrap().to_owned();
    let header = include_str!("fixtures/typed_text/typed.h");
    let defined = run(&store, &["types-define", &gcc, "--c", header]);
    assert_eq!(defined["status"], "applied", "{defined}");
    for (address, prototype) in [
        ("0x1050", "void set_mode(struct Item *item)"),
        ("0x1060", "int is_end(struct Item *item)"),
        ("0x1070", "void set_caps(struct Item *item)"),
        ("0x1080", "void set_odd_caps(struct Item *item)"),
        ("0x1090", "void set_wide(struct Item *item)"),
        ("0x10a0", "void slot_float(struct Item *item, float value)"),
        ("0x10b0", "int slot_byte(struct Item *item)"),
        ("0x10c0", "int kind_of(struct Item *item)"),
        ("0x10d0", "unsigned weight_bits(struct Item *item)"),
        ("0x10e0", "void mode_byte(struct Item *item)"),
        ("0x10f0", "void clear_pair(struct Item *item)"),
        (
            "0x1100",
            "void move_to(struct Item *item, const struct Item *from)",
        ),
        (
            "0x1130",
            "void link(struct Item **place, struct Item *item)",
        ),
        (
            "0x1140",
            "void place(struct Item *item, enum Mode mode, float weight)",
        ),
        ("0x1160", "void place_end(struct Item *item)"),
        ("0x1190", "void reset(struct Point *point)"),
        ("0x11b0", "void reset_at(struct Item *item)"),
        ("0x1210", "struct Item copy_of(const struct Item *from)"),
        // Not what the code does: it returns the sum in EAX.
        ("0x1240", "float count_up(int *count)"),
    ] {
        let applied = run(
            &store,
            &[
                "types-apply",
                &gcc,
                "--address",
                address,
                "--signature",
                prototype,
            ],
        );
        assert_eq!(applied["status"], "applied", "{prototype}: {applied}");
    }

    let shown = |id: &str, name: &str| run(&store, &["decompile", id, name]);
    let text = |id: &str, name: &str| {
        shown(id, name)["pseudocode"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    // In both: what a line of the text holds, and what none may.
    for (name, holds, never) in [
        ("is_end", "item->mode == MODE_END;", "== 7"),
        ("set_caps", "item->caps = (CAP_SWIM | CAP_DIG);", "= 9"),
        // No names add up to 5, and it is not said to be CAP_SWIM alone.
        ("set_odd_caps", "5;", "CAP_"),
        // The field is a `long long`: no constant of an enum.
        ("set_wide", "item->wide_mode = 7;", "MODE_"),
        ("slot_float", "item->slot.f = value;", "xmm"),
        ("slot_byte", "item->slot.b[1];", "slot.i"),
        ("weight_bits", "*(uint32_t*)&item->weight;", " item->weight"),
        // One byte of the enum, and two fields at once, are not `mode`.
        ("mode_byte", " = 3;", "item->mode"),
        ("clear_pair", "*(uint64_t*)", "item->mode"),
        ("kind_of", "item->kind", " >> "),
        ("place", "item->weight = weight;", "xmm"),
        ("place", "item->mode = mode;", "xmm"),
        ("place_end", "place(item->next, ", "xmm"),
        ("place_end", ", item->weight)", "/*float*/"),
        ("reset_at", "reset(&item->at)", "(uint64_t)item"),
        ("copy_of", "return __return_storage_ptr;", "rdi"),
        (
            "copy_of",
            "copy_of(struct Item *__return_storage_ptr, const struct Item *from) {",
            "rcx",
        ),
    ] {
        for id in [&msvc, &gcc] {
            let text = text(id, name);
            assert!(text.contains(holds), "{name}: no `{holds}` in\n{text}");
            assert!(!text.contains(never), "{name}: `{never}` in\n{text}");
        }
    }
    // A structure of the function nothing in the text names is left out.
    for id in [&msvc, &gcc] {
        let place_end = text(id, "place_end");
        assert!(!place_end.contains("struct s_"), "{place_end}");
    }
    for id in [&msvc, &gcc] {
        // Both names are 3.
        let set_mode = text(id, "set_mode");
        assert!(
            ["RUN", "GO"]
                .iter()
                .any(|name| set_mode.contains(&format!("item->mode = MODE_{name};"))),
            "{set_mode}"
        );
        // The source returns nothing from these.
        for name in ["slot_float", "move_to", "link", "place"] {
            let text = text(id, name);
            assert!(text.contains(&format!(
                "void {}",
                if id == &msvc { "__cdecl " } else { "" }
            )));
            assert!(
                text.lines()
                    .all(|line| !line.trim_start().starts_with("return ")),
                "{name}:\n{text}"
            );
        }
        // Without types the text is what it is without any.
        let plain = run(&store, &["decompile", id, "place", "--no-types"]);
        let plain = plain["pseudocode"].as_str().unwrap();
        assert!(!plain.contains("item"), "{plain}");
    }
    for id in [&msvc, &gcc] {
        let moved = text(id, "move_to");
        assert!(moved.contains("float v1 = from->weight;"), "{moved}");
        assert!(moved.contains("item->at.y = v1;"), "{moved}");
    }
    // A pointer that is a global, held in a local.
    let select = text(&msvc, "select_caps");
    assert!(select.contains("struct Item *v1 = current;"), "{select}");
    assert!(select.contains("v1->caps = CAP_FLY;"), "{select}");
    // What the prototype returns is not in the code: not proven.
    let count = shown(&gcc, "count_up");
    assert_eq!(count["status"], "partial", "{count}");
    assert!(count["types"]["partial"].as_str().is_some(), "{count}");
    // Nor is what EAX holds the result: it is not shown as one.
    let count = text(&gcc, "count_up");
    assert!(count.contains("return /*?*/;"), "{count}");
    assert!(!count.contains("__float_from_bits"), "{count}");
}

/// `typed_elements` (from `elements.cpp`), as MSVC built it with its PDB and
/// as g++ built it with its DWARF. The code reads and writes one or two bytes
/// through pointers to wider types, so under the prototype every such access
/// says its element: `*p` alone would be the type's.
#[test]
fn an_access_through_a_prototype_s_pointer_says_its_element() {
    let scratch = fixtures::Scratch::new("types-typed-elements");
    let input = scratch.0.join("in");
    let store = scratch.0.join("store");
    let dll = fixture("../typed_elements/elements.dll", &input);
    let pdb = fixture("../typed_elements/elements.pdb", &input);
    let so = fixture("../typed_elements/elements.so", &input);
    for files in [&[&dll, &pdb][..], &[&so][..]] {
        let mut arguments = vec!["types-load"];
        arguments.extend(files.iter().map(|path| path.to_str().unwrap()));
        let loaded = run(&store, &arguments);
        assert_eq!(loaded["status"], "applied", "{loaded}");
        let id = loaded["binary_id"].as_str().unwrap();
        for (name, declared, element, accesses) in [
            ("tone8", "const enum Tone *p", "uint8_t", 2),
            ("tone16", "const enum Tone *p", "uint16_t", 2),
            ("wide8", "*p", "uint8_t", 2),
            ("word8", "*p", "uint8_t", 2),
            ("text8", "const char **p", "uint8_t", 2),
            ("real16", "const double *p", "uint16_t", 2),
            ("slot8", "const struct Slot *p", "uint8_t", 2),
            ("rowtone8", "const enum Tone *p", "uint8_t", 2),
            ("rowwide8", "*p", "uint8_t", 2),
            ("rowslot16", "const struct Slot *p", "uint16_t", 2),
            ("marktext8", "char **p", "uint8_t", 1),
            ("markword8", "*p", "uint8_t", 1),
            ("markslot16", "struct Slot *p", "uint16_t", 1),
        ] {
            let text = run(&store, &["decompile", id, name])["pseudocode"]
                .as_str()
                .unwrap()
                .to_owned();
            let (header, body) = text
                .lines()
                .position(|line| line.contains(&format!("{name}(")) && line.ends_with(") {"))
                .map(|at| {
                    let lines: Vec<&str> = text.lines().collect();
                    (lines[at].to_owned(), lines[at + 1..].join("\n"))
                })
                .unwrap();
            assert!(header.contains(declared), "{text}");
            // Each access converts the pointer to its element first.
            let body = body.replace(&format!("({element}*)p"), &format!("({element} *)p"));
            let cast = format!("({element} *)p");
            assert_eq!(body.matches(&cast).count(), accesses, "{text}");
            let rest = body.replace(&cast, "");
            assert!(
                !rest
                    .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .any(|word| word == "p"),
                "{text}"
            );
        }
    }
}

/// `typed_byref` (from `byref.cpp`), as MSVC built it with its PDB and as
/// g++ built it with its DWARF. A structure passed by reference is read
/// through the register that has its address, which the prototype declares
/// as the structure: the stored header, which declares that register,
/// stays. An element of a `float *` the code moves as four bytes is moved
/// as a `float` or through an integer pointer, not converted.
#[test]
fn a_prototype_declares_what_the_text_names() {
    let scratch = fixtures::Scratch::new("types-typed-byref");
    let input = scratch.0.join("in");
    let store = scratch.0.join("store");
    let dll = fixture("../typed_byref/byref.dll", &input);
    let pdb = fixture("../typed_byref/byref.pdb", &input);
    let so = fixture("../typed_byref/byref.so", &input);
    let mut ids = Vec::new();
    for files in [&[&dll, &pdb][..], &[&so][..]] {
        let mut arguments = vec!["types-load"];
        arguments.extend(files.iter().map(|path| path.to_str().unwrap()));
        let loaded = run(&store, &arguments);
        // `kept` and `plain` keep their parameters at places the PDB's
        // records do not pair, which the answer says.
        assert!(
            matches!(loaded["status"].as_str(), Some("applied" | "partial")),
            "{loaded}"
        );
        ids.push(loaded["binary_id"].as_str().unwrap().to_owned());
    }
    let words = |text: &str| -> Vec<String> {
        text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .map(str::to_owned)
            .collect()
    };
    let registers = |x64: &[&str]| -> Vec<String> {
        x64.iter()
            .map(|name| (*name).to_owned())
            .chain((0..8).map(|n| format!("xmm{n}")))
            .collect()
    };
    for (id, registers) in [
        (&ids[0], registers(&["rcx", "rdx", "r8", "r9"])),
        (
            &ids[1],
            registers(&["rdi", "rsi", "rdx", "rcx", "r8", "r9"]),
        ),
    ] {
        for name in [
            "Vec::add",
            "Vec::scaled",
            "wordat",
            "halfat",
            "byteat",
            "kept",
            "plain",
            "made",
            "fill",
            "turn",
        ] {
            let text = run(&store, &["decompile", id, name])["pseudocode"]
                .as_str()
                .unwrap()
                .to_owned();
            let code: Vec<&str> = text
                .lines()
                .filter(|line| !line.starts_with("//"))
                .collect();
            let header = code
                .iter()
                .position(|line| !line.starts_with([' ', '}']) && line.ends_with(") {"))
                .unwrap();
            let declared = words(code[header]);
            let body: Vec<String> = code[header + 1..]
                .iter()
                .flat_map(|line| {
                    // `/*xmm0*/` names what a value stands for.
                    let mut line = (*line).to_owned();
                    while let Some(from) = line.find("/*") {
                        let to = line[from..]
                            .find("*/")
                            .map_or(line.len(), |at| from + at + 2);
                        line.replace_range(from..to, " ");
                    }
                    words(&line)
                })
                .collect();
            for register in &registers {
                assert!(
                    !body.contains(register) || declared.contains(register),
                    "{register} is not declared: {text}"
                );
            }
        }
    }
    let text = |id: &str, name: &str| {
        run(&store, &["decompile", id, name])["pseudocode"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    // The element read is the one the code reads.
    for (name, element) in [
        ("wordat", "->y = a->u.w["),
        ("halfat", "->y = a->u.h["),
        ("byteat", "->y = a->u.b["),
    ] {
        // `Arg`, by value and of more than 8 bytes, is at the address in RDX.
        let shown = text(&ids[0], name);
        assert!(shown.contains("struct Arg *a, "), "{shown}");
        assert!(shown.contains(element), "{shown}");
    }
    // A pointer the stored header declares otherwise has its own type.
    let kept = text(&ids[1], "kept");
    assert!(
        kept.contains("(struct Big *__return_storage_ptr,")
            && kept.contains("    __return_storage_ptr->x[1] ="),
        "{kept}"
    );
    // The prototype stays where it declares everything.
    let made = text(&ids[0], "made");
    assert!(
        made.contains("const struct Arg *a, unsigned int k) {"),
        "{made}"
    );
    // Bits are not converted to a number.
    let fill = text(&ids[0], "fill");
    assert!(
        fill.contains("float v1 = v->y;") && fill.contains("    p[(uint64_t)i] = v1;"),
        "{fill}"
    );
    let turn = text(&ids[0], "turn");
    assert!(
        turn.contains("uint32_t v1 = ((uint32_t *)p)[(uint64_t)j];")
            && turn.contains("((uint32_t *)p)[(uint64_t)i] = v1;"),
        "{turn}"
    );
}

/// `copies_gcc_O2.so` and `copies_gcc_O2_icf.so` (`tests/fixtures/types/dwarf`,
/// from `copies.c`): a prototype is not applied to calls of a compiler's
/// copy of the function that takes its values otherwise, nor to calls of
/// functions folded at one address whose parameters have other types.
#[test]
fn copies_and_folded_callees_keep_their_arguments() {
    let text_of = |so: &str| {
        let scratch = fixtures::Scratch::new("types-copies");
        let so_path = fixture(&format!("dwarf/{so}"), &scratch.0.join("in"));
        let store = scratch.0.join("store");
        let loaded = run(&store, &["types-load", so_path.to_str().unwrap()]);
        let id = loaded["binary_id"].as_str().unwrap().to_owned();
        let so = so.to_owned();
        move |name: &str| -> String {
            let shown = run(&store, &["decompile", &id, name]);
            let text = shown["pseudocode"].as_str().unwrap_or_default().to_owned();
            eprintln!("==== {so} {name}\n{text}");
            let _ = &scratch;
            text
        }
    };
    let plain = text_of("copies_gcc_O2.so");
    // The copy reads ESI too: no argument goes. It is not `split`, which
    // takes a pointer.
    let split = plain("use_split");
    assert!(split.contains("split_isra_0(x, y)"), "{split}");
    // Whole registers go on, to a copy that uses 32 bits of each.
    assert!(split.contains("use_split(int x, int y) {"), "{split}");
    assert!(!split.contains("lists every parameter"), "{split}");
    // Counter-case: unfolded, each call names its own enum.
    let both = plain("use_both");
    assert!(both.contains("tone(TONE_UNO)"), "{both}");
    assert!(both.contains("tint(HUE_TWO)"), "{both}");
    // Folded: ld.lld binds `tone` to the copy whose debug information
    // names `tint` (its own entry's address is cut to 0). The call through
    // `tone` names no enumerator of `tint`'s enum; the call through
    // `tint` still names its own.
    let folded = text_of("copies_gcc_O2_icf.so");
    let both = folded("use_both");
    assert!(both.contains("tone(1)"), "{both}");
    assert!(
        !both.contains("TONE_") && !both.contains("tone(HUE"),
        "{both}"
    );
}

/// `msvc_fold` (from `fold.c`): a PDB's two procedures at one address
/// whose parameters have other enums name neither; an enumerator named
/// from a PDB's prototype says which function the PDB names there.
/// `dwarf/nocall_clang_O2.so`: clang's dead-argument elimination drops
/// `skip`'s first parameter and keeps its name; the DWARF entry lists all
/// three with DW_CC_nocall: its prototype names neither a call's values nor
/// the header. `msvc_ltcg`: under link-time code generation the PDB lists
/// `skip`'s parameter records in another order than its prototype's
/// positions; each name goes to the position its register or its type
/// proves.
#[test]
fn a_prototype_the_compiler_changed_names_no_argument_or_parameter() {
    let scratch = fixtures::Scratch::new("types-nocall");
    let so = fixture("dwarf/nocall_clang_O2.so", &scratch.0.join("in"));
    let store = scratch.0.join("store");
    let loaded = run(&store, &["types-load", so.to_str().unwrap()]);
    assert_eq!(loaded["status"], "applied", "{loaded}");
    let id = loaded["binary_id"].as_str().unwrap().to_owned();
    let text = |store: &Path, id: &str, name: &str| -> String {
        let shown = run(store, &["decompile", id, name]);
        let text = shown["pseudocode"].as_str().unwrap_or_default().to_owned();
        eprintln!("==== {name}\n{text}");
        text
    };
    // The calls pass LEVEL_MID and PACE_FAST in edi and esi.
    let calls = text(&store, &id, "use_skip");
    assert!(calls.contains("skip("), "{calls}");
    assert!(
        !calls.contains("LEVEL_") && !calls.contains("PACE_"),
        "{calls}"
    );
    let shown = text(&store, &id, "skip");
    let header = shown
        .lines()
        .find(|line| !line.starts_with("//") && line.ends_with('{'))
        .unwrap();
    assert!(
        !header.contains("ignored") && !header.contains("enum"),
        "{header}"
    );
    // Counter-case: the function that keeps its prototype is still typed.
    assert!(calls.contains("int use_skip(void)"), "{calls}");

    let store = scratch.0.join("store-ltcg");
    let dll = fixture("../msvc_ltcg/ltcg.dll", &scratch.0.join("in-ltcg"));
    let pdb = fixture("../msvc_ltcg/ltcg.pdb", &scratch.0.join("in-ltcg"));
    let loaded = run(
        &store,
        &["types-load", dll.to_str().unwrap(), pdb.to_str().unwrap()],
    );
    assert_eq!(loaded["status"], "applied", "{loaded}");
    let id = loaded["binary_id"].as_str().unwrap().to_owned();
    let shown = text(&store, &id, "skip");
    let header = shown
        .lines()
        .find(|line| !line.starts_with("//") && line.ends_with('{'))
        .unwrap();
    assert!(
        header.contains("skip(int ignored, enum level l, enum pace p)"),
        "{header}"
    );
    assert!(
        !shown
            .lines()
            .any(|line| line.contains("ignored")
                && (line.contains("LEVEL_") || line.contains("PACE_"))),
        "{shown}"
    );
    // Counter-case: a PDB whose parameters sit where their positions put
    // them still names and types the header.
    let store = scratch.0.join("store-fold");
    let dll = fixture("../msvc_fold/fold.dll", &scratch.0.join("in-fold"));
    let pdb = fixture("../msvc_fold/fold.pdb", &scratch.0.join("in-fold"));
    let loaded = run(
        &store,
        &["types-load", dll.to_str().unwrap(), pdb.to_str().unwrap()],
    );
    let id = loaded["binary_id"].as_str().unwrap().to_owned();
    let shown = text(&store, &id, "shade");
    assert!(shown.contains("shade(enum hue h)"), "{shown}");
}

/// `msvc_ltcg/dead.dll` (from `dead.c`): under link-time code generation a
/// dead parameter (first, in the middle, last) keeps no register, the live
/// ones keep their positions' registers but none for the whole function,
/// and the PDB lists the dead parameter's record last. Each name goes to the
/// position its register or its type proves; where nothing proves it (one
/// type for all three), the header names no parameter.
#[test]
fn parameter_records_out_of_order_name_the_positions_they_are_proven_for() {
    let scratch = fixtures::Scratch::new("types-ltcg-dead");
    let store = scratch.0.join("store");
    let dll = fixture("../msvc_ltcg/dead.dll", &scratch.0.join("in"));
    let pdb = fixture("../msvc_ltcg/dead.pdb", &scratch.0.join("in"));
    let loaded = run(
        &store,
        &["types-load", dll.to_str().unwrap(), pdb.to_str().unwrap()],
    );
    let id = loaded["binary_id"].as_str().unwrap().to_owned();
    let text = |name: &str| -> (String, String) {
        let shown = run(&store, &["decompile", &id, name]);
        let text = shown["pseudocode"].as_str().unwrap_or_default().to_owned();
        eprintln!("==== {name}\n{text}");
        let header = text
            .lines()
            .find(|line| !line.starts_with("//") && line.ends_with('{'))
            .unwrap_or_default()
            .to_owned();
        (header, text)
    };
    // The callee's code reads its one parameter only, so no register goes to
    // the calls beside it and the declared header stands.
    for (name, params) in [
        ("dead_first", "(int unused, enum tier t, enum gait g)"),
        ("dead_middle", "(enum tier t, int unused, enum gait g)"),
        ("dead_last", "(enum tier t, enum gait g, int unused)"),
    ] {
        let (header, shown) = text(name);
        let stored = run(
            &store,
            &[
                "types",
                &id,
                "--kind",
                "signature",
                "--name",
                name,
                "--full",
            ],
        );
        assert!(
            stored["rows"][0]["decl"]
                .as_str()
                .is_some_and(|decl| decl.contains(&format!("{name}{params}"))),
            "{stored}"
        );
        assert!(header.contains(&format!("{name}{params}")), "{header}");
        // The dead parameter is compared with nothing.
        assert!(
            !shown.lines().any(|line| line.contains("unused")
                && (line.contains("TIER_") || line.contains("GAIT_"))),
            "{shown}"
        );
    }
    // One type for all three: the dead parameter's record proves no
    // position, so no name is placed.
    let (header, shown) = text("dead_same");
    assert!(
        !header.contains("unused") && !header.contains(" a,") && !header.contains(" c)"),
        "{header}"
    );
    assert!(header.contains("rcx") && header.contains("r8"), "{header}");
    assert!(!shown.contains("unused"), "{shown}");
    // Its entry says so; records as many as the parameters give no count.
    let row = |name: &str| {
        run(
            &store,
            &[
                "types",
                &id,
                "--kind",
                "signature",
                "--name",
                name,
                "--full",
            ],
        )["rows"][0]
            .clone()
    };
    let same = row("dead_same");
    assert_eq!(same["params_unpaired"], true, "{same}");
    assert!(same["param_records"].is_null(), "{same}");
    let first = row("dead_first");
    assert!(
        first["params_unpaired"].is_null() && first["param_records"].is_null(),
        "{first}"
    );
    // The calls set two of the three registers: no name of the prototype's.
    let (_, calls) = text("use_middle");
    assert!(calls.contains("dead_middle("), "{calls}");
    assert!(!calls.contains("unused"), "{calls}");
}

#[test]
fn a_pdb_prototype_names_an_enumerator_only_with_its_assumption() {
    let scratch = fixtures::Scratch::new("types-msvc-fold");
    let store = scratch.0.join("store");
    let dll = fixture("../msvc_fold/fold.dll", &scratch.0.join("in"));
    let pdb = fixture("../msvc_fold/fold.pdb", &scratch.0.join("in"));
    let loaded = run(
        &store,
        &["types-load", dll.to_str().unwrap(), pdb.to_str().unwrap()],
    );
    assert_eq!(loaded["status"], "applied", "{loaded}");
    let id = loaded["binary_id"].as_str().unwrap().to_owned();
    let text = |name: &str| -> String {
        let shown = run(&store, &["decompile", &id, name]);
        let text = shown["pseudocode"].as_str().unwrap_or_default().to_owned();
        eprintln!("==== {name}\n{text}");
        text
    };
    let both = text("use_both");
    assert!(!both.contains("HUE_") && !both.contains("TONE_"), "{both}");
    let shade = text("use_shade");
    assert!(shade.contains("shade(HUE_ONE)"), "{shade}");
    assert!(
        shade.contains(
            "the callee at 0x180001000 is the function its PDB names \
             (identical-code folding may merge others)"
        ),
        "{shade}"
    );
}

/// The typed text of a named function.
type TextOf = Box<dyn Fn(&str) -> String>;

/// The typed text of each named function of `NAME.dll` (with its PDB) and
/// `NAME.so` of a fixture directory.
fn both_images(scratch: &Path, name: &str) -> [TextOf; 2] {
    both_images_as(scratch, name, false)
}

fn both_images_as(scratch: &Path, name: &str, readable: bool) -> [TextOf; 2] {
    let input = scratch.join("in");
    let store = scratch.join("store");
    let file = |ending: &str| fixture(&format!("../typed_{name}/{name}.{ending}"), &input);
    let (dll, pdb, so) = (file("dll"), file("pdb"), file("so"));
    [vec![dll, pdb], vec![so]].map(|files| {
        let mut arguments = vec!["types-load"];
        arguments.extend(files.iter().map(|file| file.to_str().unwrap()));
        let loaded = run(&store, &arguments);
        assert_eq!(loaded["status"], "applied", "{loaded}");
        let id = loaded["binary_id"].as_str().unwrap().to_owned();
        let store = store.clone();
        Box::new(move |name: &str| {
            let mut arguments = vec!["decompile", id.as_str(), name];
            arguments.extend(readable.then_some("--readable"));
            run(&store, &arguments)["pseudocode"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        }) as TextOf
    })
}

/// `typed_consts`: `int put(Cell *cell, int amount, float weight);` and then
/// `int put(Cell *const cell, const int amount, const float weight) {` are one
/// function, whose parameters have their names and types. A class with a copy
/// constructor of its own arrives by address, whatever its size: the parameter
/// is a pointer to it where its record says so, and no class elsewhere.
#[test]
fn a_parameter_const_in_one_place_only_is_named_and_typed() {
    let scratch = fixtures::Scratch::new("types-consts");
    let input = scratch.0.join("in");
    for name in ["consts", "consts-od"] {
        let [dll, pdb] = ["dll", "pdb"]
            .map(|ending| fixture(&format!("../typed_consts/{name}.{ending}"), &input));
        let store = scratch.0.join(name);
        let files = [dll.to_str().unwrap(), pdb.to_str().unwrap()];
        let loaded = run(&store, &["types-load", files[0], files[1]]);
        let problems = loaded["debug_file"]["problems"].as_array().unwrap();
        assert!(problems.is_empty(), "{loaded}");
        let id = loaded["binary_id"].as_str().unwrap();
        for (function, parameters, body) in [
            (
                "Cell::add",
                "(struct Cell *this, int by, struct Cell *after) {",
                "this->next = after;",
            ),
            (
                "put",
                "(struct Cell *cell, int amount, float weight) {",
                "cell->count = amount;",
            ),
            (
                "differ",
                "(int from, int to, const struct Cell *cell) {",
                "cell->count",
            ),
            (
                "wait_for",
                "(int turns, struct Cell *cell) {",
                "-= cell->count;",
            ),
            (
                "total",
                "(const int first, struct Cell *const cell) {",
                "cell->count",
            ),
        ] {
            let shown = run(&store, &["decompile", id, function, "--readable"]);
            let text = shown["pseudocode"].as_str().unwrap_or_default();
            assert!(text.contains(parameters), "{name} {function}: {text}");
            assert!(text.contains(body), "{name} {function}: {text}");
        }
        let shown = run(&store, &["decompile", id, "index_of", "--readable"]);
        let text = shown["pseudocode"].as_str().unwrap_or_default();
        assert!(text.contains("index_of("), "{name}: {text}");
        // At `/Od` the records of parameters do not say that they are some.
        if name == "consts" {
            let header = "index_of(struct Handle *handle, int step) {";
            assert!(text.contains(header), "{text}");
            assert!(text.contains("handle->index"), "{text}");
        } else {
            assert!(!text.contains("Handle"), "{text}");
        }
    }
}

/// `typed_local`: the function fills its `struct Search s;` by a call and
/// reads pointers from it. The debug information says where `s` is in the
/// frame, so a variable that gets `s.parcel` is a `struct Parcel *`. A member
/// of a union and a number say no type.
#[test]
fn a_pointer_read_from_a_variable_in_the_frame_has_its_type() {
    let scratch = fixtures::Scratch::new("types-local");
    let [msvc, gcc] = both_images_as(&scratch.0, "local", true);
    for text in [&msvc, &gcc] {
        for (name, kind, members) in [
            ("weigh_found", " = s.parcel;", ["->weight", "->marks"]),
            ("weigh_all", " = s.parcel;", ["->weight", "->next"]),
            ("read_plate", " = s.van;", ["->seats", "->plate"]),
        ] {
            let text = text(name);
            let of = if name == "read_plate" {
                "struct Van *"
            } else {
                "struct Parcel *"
            };
            let gets = text.lines().find(|line| line.ends_with(kind));
            assert!(
                gets.is_some_and(|line| line.trim_start().starts_with(of)),
                "{name}:\n{text}"
            );
            for member in members {
                assert!(text.contains(member), "{name} {member}:\n{text}");
            }
            assert!(!text.contains("field_"), "{name}:\n{text}");
        }
        for name in ["weigh_either", "stamp_of"] {
            let text = text(name);
            for of in ["struct Parcel *", "struct Van *"] {
                assert!(!text.contains(of), "{name}:\n{text}");
            }
        }
    }
}

/// `typed_local`: an object without a name (`Hire(i).get()`) lies in the place of
/// the variable `s`, after its use in the same round of a loop (MSVC) or before
/// it (g++), and no debug information tells. What is read from there is no
/// `struct Parcel *`, whose members would be `->weight` and `->marks`: the source
/// has each of them as often as it says here. `hire` is given the object as
/// what it is, and the other is filled by stores and given to a `const void *`.
#[test]
fn an_object_in_the_place_of_a_variable_has_not_the_type_of_its_members() {
    let scratch = fixtures::Scratch::new("types-place");
    let [msvc, gcc] = both_images_as(&scratch.0, "local", true);
    let mut wrong = Vec::new();
    for (image, text) in [("msvc", &msvc), ("g++", &gcc)] {
        for (name, weights, marks) in [
            ("weigh_then_hire", 1, 0),
            ("weigh_then_lend", 1, 0),
            ("weigh_after_hire", 1, 1),
            ("weigh_after_lend", 1, 1),
            ("weigh_either_way", 0, 0),
        ] {
            let text = text(name);
            if text.matches("->weight").count() > weights || text.matches("->marks").count() > marks
            {
                wrong.push(format!("{image} {name}:\n{text}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // Behind `find` it is the variable again (MSVC's text has no type for bytes
    // both callees are given).
    let text = gcc("weigh_after_hire");
    let found = text.split_once("find(").map(|(_, rest)| rest);
    assert!(
        found.is_some_and(|rest| rest.contains("struct Parcel *v")
            && rest.contains("->weight")
            && rest.contains("->marks")),
        "{text}"
    );
}

/// `typed_local`: `hand_on` has three pointers and a number in RAX one after
/// another. MSVC leaves no line for a variable of each: the text is then the one
/// without them, whole and with every value.
#[test]
fn values_without_a_line_to_be_declared_in_stay_one_variable() {
    let scratch = fixtures::Scratch::new("types-handed");
    let [msvc, _] = both_images_as(&scratch.0, "local", true);
    let text = msvc("hand_on");
    for line in [
        "uint64_t v1 = d->item;",
        "if (((struct Item *)v1)->kind == 0) return;",
        "v1 = d->van;",
        "if (((struct Van *)v1)->seats == 0) return;",
        "v1 = crate->serial;",
    ] {
        assert!(text.contains(line), "{line}:\n{text}");
    }
}

/// `typed_local`: a function returning nothing has `RAX` as the last call or
/// load left it, which the stored text returns. No caller reads it: a pointer
/// that was in the register before is a variable of its type. Where the
/// function returns the register, or a later line reads either value, it is
/// one number.
#[test]
fn what_a_function_returning_nothing_leaves_in_rax_is_no_value_of_a_variable() {
    let scratch = fixtures::Scratch::new("types-left");
    let [msvc, _] = both_images_as(&scratch.0, "local", true);
    let first = msvc("weigh_first");
    assert!(first.contains("struct Parcel *v1 = first(n);"), "{first}");
    assert!(first.contains("v1->weight = n;"), "{first}");
    assert!(first.contains("wall_clock->now"), "{first}");
    let decay = msvc("decay");
    assert!(decay.contains("wall_clock->now"), "{decay}");
    assert!(!decay.contains("(struct Clock *)"), "{decay}");
    let third = msvc("restock");
    assert!(third.contains("struct Parcel *v"), "{third}");
    assert!(third.contains("->marks;"), "{third}");
    assert!(third.contains("\n    count_up("), "{third}");
    for (name, last) in [
        ("weigh_and_tell", "return v1;"),
        ("mark_or_count", "v1 >> 3"),
    ] {
        let text = msvc(name);
        assert!(text.contains("uint64_t v1 = "), "{name}:\n{text}");
        assert!(text.contains(last), "{name}:\n{text}");
    }
}

/// `typed_kept`: memory a function returns as `void *` is what the member it
/// is stored to says, also where two calls give the one variable. A `void *`
/// member, one of a union, a value that is a number too and a store on one
/// path only do not say it.
#[test]
fn memory_a_call_returns_is_what_the_member_it_is_kept_in_says() {
    let scratch = fixtures::Scratch::new("types-kept");
    let [msvc, gcc] = both_images_as(&scratch.0, "kept", true);
    // The declarations of the variables that get what the calls return.
    let kinds = |text: &str| -> Vec<String> {
        let calls = ["take(", "grow(", "number("];
        let mut kinds: Vec<String> = text
            .lines()
            .filter(|line| {
                calls.iter().any(|call| {
                    line.contains(&format!(" = {call}")) || line.contains(&format!("){call}"))
                })
            })
            .map(|line| {
                let (place, value) = line.split_once(" = ").unwrap();
                let place = place.trim();
                // `l->any = (uint64_t)take(v2);`, of the variable that was.
                if let Some((kind, _)) =
                    (value.strip_prefix('(')).and_then(|cast| cast.split_once(')'))
                {
                    return kind.to_owned();
                }
                let (kind, name) = match place.rsplit_once([' ', '*']) {
                    Some((_, name)) => (place.strip_suffix(name).unwrap(), name),
                    None => ("", place),
                };
                if !kind.is_empty() {
                    return kind.trim().to_owned();
                }
                // `struct Item *v3; uint64_t v5;`
                let declared = text.split([';', '\n']).find_map(|code| {
                    let code = code.strip_suffix(name)?;
                    code.ends_with([' ', '*']).then(|| code.trim().to_owned())
                });
                declared.unwrap_or_else(|| panic!("no `{name};` in\n{text}"))
            })
            .collect();
        kinds.dedup();
        kinds
    };
    for text in [&msvc, &gcc] {
        for (name, kind) in [
            ("grow_items", "struct Item *"),
            ("fill_items", "struct Item *"),
            ("grow_marks", "int *"),
            ("fill_marks", "int *"),
            ("grow_sorted", "struct Item **"),
            ("new_marks", "int *"),
            ("grow_any", "uint64_t"),
            ("grow_either", "uint64_t"),
            ("keep_number", "uint64_t"),
            ("keep_some", "uint64_t"),
            ("keep_checked", "struct Item *"),
            ("keep_rows", "struct Item *"),
            ("keep_ports", "volatile int *"),
            // Written before it is `const`, more than its base has, and two
            // members that disagree.
            ("keep_fixed", "uint64_t"),
            ("keep_named", "uint64_t"),
            ("keep_twice", "uint64_t"),
            ("give_marks", "uint64_t"),
        ] {
            let text = text(name);
            // Its PDB says what the source declares: `Named *named`.
            let recorded = name == "keep_named" && text.contains(" *named = ");
            let kind = if recorded { "struct Named *" } else { kind };
            assert_eq!(kinds(&text), [kind], "{name}:\n{text}");
        }
        assert!(msvc("keep_named").contains("struct Named *named = take("));
        // The elements are those the source writes.
        let filled = text("fill_items");
        assert!(filled.contains(".size = "), "{filled}");
    }
}

/// `typed_lanes`: the low lane of the register a `float` or `double`
/// parameter arrives in is the parameter, moved as a number into a place
/// the source declares a number and as its bits into an integer.
#[test]
fn a_float_lane_is_the_parameter() {
    let scratch = fixtures::Scratch::new("types-lanes");
    let [msvc, gcc] = both_images(&scratch.0, "lanes");
    for text in [&msvc, &gcc] {
        for (name, holds) in [
            ("put_f", "    m->f = value;"),
            ("put_d", "    m->d = value;"),
            ("put_union", "    m->u.f = value;"),
            ("put_at", "    m->v[i] = value;"),
            ("put_second", "    m->f = b;"),
            ("put_second", " = a;"),
            ("bits_f", "__float_bits(value)"),
            ("bits_d", "__double_bits(value)"),
            ("put_bits_f", "    m->bits = __float_bits(value);"),
            ("put_bits_d", "    m->wide = __double_bits(value);"),
            ("pass_f", " value)"),
            ("pass_d", " value)"),
            ("both", "    m->f = value;"),
        ] {
            let text = text(name);
            assert!(text.contains(holds), "{name}: no `{holds}` in\n{text}");
            assert!(
                !text.contains("uint128_t") && !text.contains("(uint32_t)xmm"),
                "{name}:\n{text}"
            );
        }
    }
    // In the other register than the result. g++ leaves it where it is.
    assert!(msvc("same_f").contains("return value;"));
    assert!(msvc("same_d").contains("return value;"));
}

/// `gathered_lanes/pair.cpp`: the floats g++ puts together in XMM0 to store
/// them are still there when the function returns. Its prototype says that it
/// returns nothing, and names the parameters.
#[test]
fn a_vector_a_void_function_leaves_is_no_result() {
    let scratch = fixtures::Scratch::new("types-gathered-pair");
    let image = fixture("../gathered_lanes/pair.so", &scratch.0.join("in"));
    let store = scratch.0.join("store");
    let loaded = run(&store, &["types-load", image.to_str().unwrap()]);
    assert_eq!(loaded["status"], "applied", "{loaded}");
    let id = loaded["binary_id"].as_str().unwrap();
    for (name, holds) in [
        (
            "put_pair",
            [
                "\nvoid put_pair(struct Pair &p, float x, float y, int n) {",
                "_mm_setr_ps(x, y * p.x, 0.0f, 0.0f)",
            ],
        ),
        (
            "put_both",
            [
                "\nvoid put_both(struct Pair &p, float x, float y) {",
                "_mm_setr_ps(x, y, ",
            ],
        ),
        ("fill", ["\nvoid fill(float *p, ", "_mm_setr_ps("]),
    ] {
        let shown = run(&store, &["decompile", id, name]);
        let text = shown["pseudocode"].as_str().unwrap();
        for holds in holds {
            assert!(text.contains(holds), "no `{holds}` in\n{text}");
        }
        assert!(!text.contains("return /"), "{text}");
        assert!(!text.contains("return _"), "{text}");
        assert!(!text.contains("return v"), "{text}");
    }
}

/// `gathered_lanes/named.cpp`: a `double` parameter moved into the high half of
/// a vector is read for its low half alone, so it keeps the type and the name
/// of its prototype.
#[test]
fn a_double_moved_into_the_high_half_stays_a_double() {
    let scratch = fixtures::Scratch::new("types-gathered-named");
    let image = fixture("../gathered_lanes/named.so", &scratch.0.join("in"));
    let store = scratch.0.join("store");
    let loaded = run(&store, &["types-load", image.to_str().unwrap()]);
    assert_eq!(loaded["status"], "applied", "{loaded}");
    let id = loaded["binary_id"].as_str().unwrap();
    for (name, header, vector) in [
        (
            "set_high",
            "\nvoid set_high(struct Two *p, double y) {",
            "_mm_set_pd(y, p->a)",
        ),
        (
            "scale_high",
            "\nvoid scale_high(struct Two *p, int k, int m, double y) {",
            "_mm_set_pd(y, v1 * p->a)",
        ),
        (
            "add_high",
            "\nvoid add_high(struct Two *p, int k, double y) {",
            "_mm_add_pd(_mm_set_pd(y, p->a), ",
        ),
    ] {
        let shown = run(&store, &["decompile", id, name]);
        assert_eq!(shown["status"], "complete", "{shown}");
        let text = shown["pseudocode"].as_str().unwrap();
        for holds in [header, vector] {
            assert!(text.contains(holds), "no `{holds}` in\n{text}");
        }
    }
}

/// `gathered_lanes/masks.so`: `below` and `below_moved` return the low lane of
/// a mask they also store, and have the bits of another number in EAX. The
/// prototype says that the lane is the result, and the text returns it. In
/// `doubled` XMM0 holds the same bits as EAX.
#[test]
fn bits_left_in_eax_are_no_float_result() {
    let scratch = fixtures::Scratch::new("types-gathered-masks");
    let image = fixture("../gathered_lanes/masks.so", &scratch.0.join("in"));
    let store = scratch.0.join("store");
    let loaded = run(&store, &["types-load", image.to_str().unwrap()]);
    assert_eq!(loaded["status"], "applied", "{loaded}");
    let id = loaded["binary_id"].as_str().unwrap();
    let cases: [(&str, &[&str]); 3] = [
        (
            "below",
            &[
                "\nfloat below(struct Marks *p, float x) {",
                "float v3 = __float_from_bits((v2[0] < v1) ? 0xffffffff : 0);",
                "__m128 v4 = _mm_setr_ps(v3, ",
                "    return v4[0];",
            ],
        ),
        (
            "below_moved",
            &[
                "\nfloat below_moved(struct Marks *p, float x) {",
                " < v1) ? 0xffffffff : 0);",
                "    p->out[0] = v3;",
                "    return v3;",
            ],
        ),
        (
            "doubled",
            &[
                "\nfloat doubled(struct Marks *p) {",
                "    float v2 = v1 + v1;",
                "    return v2;",
            ],
        ),
    ];
    for (name, lines) in cases {
        for more in [&[][..], &["--readable"][..]] {
            let shown = run(&store, &[&["decompile", id, name][..], more].concat());
            let text = shown["pseudocode"].as_str().unwrap();
            assert_eq!(shown["status"], "complete", "{text}");
            for holds in lines {
                assert!(text.contains(holds), "no `{holds}` in\n{text}");
            }
            assert!(!text.contains("return type"), "{text}");
        }
    }
}

/// `typed_refs`: under `T &r` the name is the object, so the address the
/// code computes with is `&r`.
#[test]
fn a_reference_is_the_object() {
    let scratch = fixtures::Scratch::new("types-refs");
    let [msvc, gcc] = both_images(&scratch.0, "refs");
    for text in [&msvc, &gcc] {
        for (name, holds) in [
            ("low", ")&r + n;"),
            ("get", "return n + r;"),
            ("address", "return (uint64_t)&r;"),
            ("pointer", "return &r;"),
            ("itself", "return r;"),
            ("larger", "(int64_t)a < (int64_t)b ? &b : &a;"),
            ("larger_ref", "(int64_t)a < (int64_t)b ? b : a;"),
            ("part", "((uint64_t)&item + 0x20);"),
            ("put", "    r = "),
            ("put_moved", "    r = "),
            ("link", "*place = &item;"),
            ("member", "    item.kind = from.kind;"),
            ("after", "&r)[(uint64_t)i]"),
            // Given on to a reference.
            ("both", "    put(r, "),
            ("given", "= pointer(r);"),
            ("walk", "struct Item *v2 = &first;"),
        ] {
            let text = text(name);
            assert!(text.contains(holds), "{name}: no `{holds}` in\n{text}");
            let header = text.lines().find(|line| line.ends_with(") {")).unwrap();
            assert!(header.contains(" &"), "{name}:\n{text}");
            assert!(!text.contains("->") || name == "walk", "{name}:\n{text}");
        }
    }
    assert!(msvc("same").contains("return &a == &b;"));
    assert!(gcc("same").contains("return &b == &a;"));
}

/// `typed_kinds`: `float &r` declares a number, so the bits the code reads or
/// writes there go through an integer pointer or `__float_bits`, and the
/// reverse for `uint32_t &r`. A plain `r` would convert the value.
#[test]
fn a_reference_of_another_kind_is_cast() {
    let scratch = fixtures::Scratch::new("types-kinds");
    let [msvc, gcc] = both_images(&scratch.0, "kinds");
    for text in [&msvc, &gcc] {
        for (name, header, holds) in [
            ("bits", "float &r", "*(uint32_t*)&r;"),
            ("bits_seventh", "float &r", "*(uint32_t*)&r"),
            ("bits_below", "float &r", "return *(uint32_t*)&r <"),
            ("put_bits", "float &r", "    *(uint32_t*)&r = n;"),
            ("put_bits_third", "float &r", "    *(uint32_t*)&r = n / 3;"),
            (
                "add_bits",
                "float &r",
                "*(uint32_t*)&r = *(uint32_t*)&r + n;",
            ),
            ("move_bits", "float &r", "    *(uint32_t*)&r = v1;"),
            ("number", " &r", "*(float*)&r;"),
            ("number_twice", " &r", "float v1 = *(float*)&r;"),
            ("number_below", " &r", "> *(float*)&r"),
            ("put_number", " &r", "    r = __float_bits(v);"),
            ("put_number_half", " &r", "    *(float*)&r = v"),
            ("add_number", " &r", "v + *(float*)&r;"),
            ("wide_bits", "double &r", "*(uint64_t*)&r / 7"),
            ("put_wide_number", " &r", "    *(double*)&r = v"),
            // The declared kind: the object itself.
            ("same_number", "float &r", "float v1 = r;"),
            ("put_same", "float &r", "    r = v"),
        ] {
            let text = text(name);
            assert!(text.contains(holds), "{name}: no `{holds}` in\n{text}");
            let first = text.lines().find(|line| line.ends_with(") {")).unwrap();
            assert!(first.contains(header), "{name}:\n{text}");
        }
    }
    assert!(msvc("same_bits").contains("uint32_t v1 = r;"));
    assert!(gcc("same_bits").contains("r / 7"));
}

/// `typed_given`: what is given to a callee's reference parameter is the
/// object, not its address, and `&f(x)` is the address of what a callee
/// returns by reference.
#[test]
fn a_pointer_given_to_a_reference_is_its_object() {
    let scratch = fixtures::Scratch::new("types-given");
    let [msvc, gcc] = both_images(&scratch.0, "given");
    for text in [&msvc, &gcc] {
        for (name, holds) in [
            ("of_pointer", "total(*p, 3)"),
            ("of_member", "total(p->second, 1)"),
            ("of_next", "total(*p->next, 2)"),
            ("of_part", "bump(p->parts[1], "),
            ("of_number", "total(*(const struct Item *)(n + 8), 1)"),
            // A pointer parameter takes the pointer.
            ("still", "settle(p)"),
            ("kind_of", "chosen(*a, *b, which).kind"),
            ("address_of", "return (uint64_t)&chosen("),
        ] {
            let text = text(name);
            assert!(text.contains(holds), "{name}: no `{holds}` in\n{text}");
        }
        let local = text("of_local");
        assert!(local.contains("bump(*("), "{local}");
    }
    let again = gcc("again");
    assert!(again.contains("return chosen(a, *a.next, "), "{again}");
}

/// `typed_made`: a free list has its links in the memory a constructor then
/// makes an object of. What is read there before is no member of that object;
/// what is stored before its table may be, and what a function takes that
/// makes none was there before.
#[test]
fn what_is_read_before_an_object_is_made_is_not_of_it() {
    let scratch = fixtures::Scratch::new("types-made");
    let [msvc, gcc] = both_images_as(&scratch.0, "made", true);
    let line = |text: &str, holds: &str| -> String {
        let found = text.lines().find(|line| line.contains(holds));
        found
            .unwrap_or_else(|| panic!("no `{holds}` in\n{text}"))
            .to_owned()
    };
    for text in [&msvc, &gcc] {
        for name in [
            "reuse_plain",
            "reuse_and_grow",
            "reuse_shape",
            "reuse_counted",
        ] {
            let text = text(name);
            let link = line(&text, "    spare = ");
            for member in ["->first", "vftable", "_vptr"] {
                assert!(!link.contains(member), "{name}:\n{text}");
            }
        }
        let shape = text("reuse_shape");
        assert!(!shape.contains("->area"), "{shape}");
        assert!(shape.contains("length = v"), "{shape}");
        // The memory's own bytes, then the member of the new object.
        let counted = text("reuse_counted");
        assert!(counted.contains("->field_c;"), "{counted}");
        assert!(counted.contains("->limit = 9;"), "{counted}");
        assert!(counted.contains("->count = n;"), "{counted}");
        let counted = text("make_counted");
        assert!(
            counted.contains("struct Counted *v1 = fresh(n);"),
            "{counted}"
        );
        let grown = text("read_and_grow");
        assert!(line(&grown, "seen = ").contains("->third;"), "{grown}");
    }
}

/// `typed_starts`: an object that begins where the place the text names does
/// is given to a reference as itself, and what a callee returns by reference
/// as the call. Another type at the same address stays a cast, and so does
/// what C++ would read as another object or give to another function: a member
/// the class hides, an object as its base, and a member of a `const` object,
/// which is not `const` if it is `mutable`.
#[test]
fn an_object_at_the_start_of_a_place_is_given_by_name() {
    let scratch = fixtures::Scratch::new("types-starts");
    let [msvc, gcc] = both_images(&scratch.0, "starts");
    for text in [&msvc, &gcc] {
        for (name, holds) in [
            ("of_value", "far_off(*(const struct Point *)&s->at)"),
            ("of_held", "changes(s->at)"),
            ("of_first", "far_off(*(const struct Point *)held)"),
            ("of_base", "far_off(*(const struct Point *)&s->mark)"),
            ("of_mark", "far_off(*(const struct Point *)mark)"),
            ("of_picked", "far_off(pick(*a, *b, which))"),
            (
                "of_held_pick",
                "far_off(*(const struct Point *)&pick_held(*a, *b, which))",
            ),
            (
                "of_second",
                "far_off(*(const struct Point *)&s->at.value.y)",
            ),
            ("of_other", "far_off(*(const struct Point *)&s->other"),
            ("of_floats", "far_off(*(const struct Point *)&s->more"),
            ("of_smaller", "changes(*(const struct Held *)&s->mark"),
            (
                "of_picked_as",
                "changes(*(const struct Held *)&pick(*a, *b, which))",
            ),
            ("ref_value", "far_off(*(const struct Point *)&h)"),
            ("ref_whole", "changes(h)"),
            ("ref_mark", "far_off(*(const struct Point *)&m)"),
            // `n->pos` is another member, `t->at` no one of the two.
            ("hidden", "far_off(*(const struct Point *)n)"),
            ("hiding", "far_off(n->pos)"),
            ("hidden_ref", "far_off(*(const struct Point *)&n)"),
            (
                "hidden_picked",
                "far_off(*(const struct Point *)&pick_named(*a, *b, which))",
            ),
            ("first_of_two", "far_off(*(const struct Point *)t)"),
            // `feed(*d)` calls the function for a `Dog`.
            ("fed_as_animal", "feed(*(const struct Animal *)d)"),
            ("fed_as_dog", "feed(*d)"),
            ("fed_inside", "feed(*(const struct Animal *)&p->dog)"),
            ("fed_ref", "feed(*(const struct Animal *)&d)"),
        ] {
            // g++ hands on the whole register, which the text says.
            let text = text(name)
                .replace(" /* arguments inferred */", "")
                .replace("(int)which", "which");
            assert!(text.contains(holds), "{name}: no `{holds}` in\n{text}");
        }
    }
    // A PDB lists all a class declares; DWARF may leave out what hides it.
    let text = msvc("inherited");
    assert!(text.contains("far_off(*(const struct Point *)p)"), "{text}");
}

/// `typed_overloads`: a function may have an overload for the class of the
/// object that no code calls (`d10`), that is a template's (`d3`), always
/// inlined (`d5`) or defined elsewhere (`d7`), so an object of a derived class
/// is given to a reference to its base through a cast always. Without one it
/// is only given where the parameter is of its class.
#[test]
fn an_object_of_a_derived_class_is_given_as_its_base() {
    let scratch = fixtures::Scratch::new("types-overloads");
    let [msvc, gcc] = both_images(&scratch.0, "overloads");
    for text in [&msvc, &gcc] {
        for (name, holds) in [
            ("a1", "held(*q->r)"),
            ("a5", "take(*(const struct Point *)&s.at)"),
            ("a5", "held(s.at)"),
            ("a5", "markf(s.mk)"),
            ("a5", "take(*(const struct Point *)&s.mk)"),
            ("a13", "take(*(const struct Point *)&h)"),
            ("a18", "take(*(const struct Point *)&h)"),
            ("b0", "take(*(const struct Point *)d)"),
            ("b1", "take(d->pos)"),
            ("b4", "take(*(const struct Point *)&d)"),
            ("b5", "take(d.d.pos)"),
            ("b5", "take(*(const struct Point *)&d.d)"),
            ("b6", "take(*(const struct Point *)t)"),
            // The class has the name for a function, a static member, a
            // type, an enumerator, a bit-field and more.
            ("c0", "take(*(const struct Point *)d)"),
            ("c1", "take(*(const struct Point *)d)"),
            ("c2", "take(*(const struct Point *)d)"),
            ("c3", "take(*(const struct Point *)d)"),
            ("c4", "take(*(const struct Point *)d)"),
            ("c5", "take(*(const struct Point *)d)"),
            ("c6", "take(*(const struct Point *)d)"),
            ("c7", "take(*(const struct Point *)d)"),
            ("d0", "feed(*(const struct Ani *)d)"),
            ("d1", "feed(*d)"),
            ("d2", "feed(*(const struct Ani *)&d)"),
            ("d3", "show(*(const struct Ani *)d)"),
            ("d5", "inl(*(const struct Ani *)d)"),
            ("d7", "Sv::put(s, *(const struct Ani *)d)"),
            ("d8", "Sv::one(s, *(const struct Ani *)d)"),
            ("d9", "Sv::two(s, *(const struct Ani *)d)"),
            ("d10", "Sv::thr(s, *(const struct Ani *)d)"),
            ("e4", "na::eat(*(const struct Ani *)a)"),
            ("e4", "nb::eat(*a)"),
            ("e5", "Bs::go(b, *(const struct Ani *)a)"),
            ("e5", "Bd::go(b, *a)"),
        ] {
            let text = text(name).replace(" /* arguments inferred */", "");
            assert!(text.contains(holds), "{name}: no `{holds}` in\n{text}");
        }
    }
    // Operators and constructors by the names a PDB gives them.
    for (name, holds) in [
        ("e0", "*(const struct Ani *)d)"),
        ("e1", "*(const struct Ani *)d)"),
        (
            "e2",
            "operator==(*(const struct Ani *)a, *(const struct Ani *)b)",
        ),
        ("e3", "operator+(*(const struct Ani *)a, 3)"),
    ] {
        let text = msvc(name);
        assert!(text.contains(holds), "{name}: no `{holds}` in\n{text}");
    }
}

/// `typed_letters`: a call through the PLT names the whole function, with the
/// letters outside ASCII (`caché` is not `cach`), and has its prototype, a
/// template's instance too.
#[test]
fn a_call_through_the_plt_names_the_whole_function() {
    let scratch = fixtures::Scratch::new("types-letters");
    let store = scratch.0.join("store");
    let library = fixture("../typed_letters/letters.so", &scratch.0.join("in"));
    let library = library.to_str().unwrap();
    let text = |id: &str, name: &str| {
        let answer = run(&store, &["decompile", id, name, "--readable"]);
        answer["pseudocode"].as_str().unwrap_or_default().to_owned()
    };
    for (name, holds) in [
        ("e0", ")cach_u00e9(rdi)"),
        ("e1", ")_u00e9t_u00e9(rdi + 2)"),
        ("e2", ")Cr_u00e8me::p_u00e2te(rdi, 3)"),
        ("e3", ")cach(rdi)"),
        ("e4", ")read_as_Tag(rdi, "),
    ] {
        let text = text(library, name);
        assert!(text.contains(holds), "{name}: no `{holds}` in\n{text}");
    }
    let loaded = run(&store, &["types-load", library]);
    assert_eq!(loaded["status"], "applied", "{loaded}");
    let id = loaded["binary_id"].as_str().unwrap();
    for (name, holds) in [
        ("e0", " cach_u00e9(t)"),
        ("e1", " _u00e9t_u00e9(k + 2"),
        ("e2", " Cr_u00e8me::p_u00e2te(c, 3)"),
        ("e3", " cach(d)"),
        // Where the float stands among the arguments, the prototype says.
        ("e4", " read_as_Tag(t, /*xmm0*/ by)"),
    ] {
        let text = text(id, name);
        assert!(text.contains(holds), "{name}: no `{holds}` in\n{text}");
    }
}

/// `typed_nearest`: of the functions of one name C++ takes the one whose
/// parameter is nearest to the pointer, so the pointer is converted where that
/// is not the one the code calls: a base of its class, `const`, `void *`. It
/// stays bare where no other function takes it as well.
#[test]
fn a_pointer_is_given_to_the_function_the_code_calls() {
    let scratch = fixtures::Scratch::new("types-nearest");
    let [msvc, gcc] = both_images_as(&scratch.0, "nearest", true);
    for text in [&msvc, &gcc] {
        for (name, holds) in [
            ("a0", "feed((struct Ani *)d)"),
            ("a1", "feed(d)"),
            ("a2", "feed((const struct Dog *)d)"),
            // `Dog *` is nearer than `Ani *` and `const Dog *`.
            ("a3", "feed(d)"),
            ("a4", "feed((struct Ani *)d)"),
            ("a5", "look((const int *)p)"),
            ("a6", "look(p)"),
            // `hold` has no other function.
            ("a7", "hold(d)"),
            ("a8", "(struct Ani *)d, 2.0f)"),
            ("b1", "(b->cd)"),
            ("b1", "((struct Ani *)b->cd)"),
            ("b4", "tagged((struct Tag *)(void *)m)"),
            // What `this` is converted to chooses as well.
            ("b9", "Pen::at((const struct Pen *)p, i)"),
            ("c0", "Pen::at(p, i)"),
            // Locals and globals.
            ("d0", "feed((struct Ani *)&d)"),
            ("d1", "look((const int *)v)"),
            ("d2", "tagged((struct Tag *)(void *)&m)"),
            ("d7", "feed((struct Ani *)d)"),
            // The other functions take another number of arguments, or none
            // of this class.
            ("e0", "wide(d, 3)"),
            ("e1", "wide(d)"),
            ("e2", "any((void *)d)"),
            ("e3", "any(d)"),
            ("e4", "any(d)"),
            // Two bases, none nearer: C++ would refuse it.
            ("e5", "wide((struct Ani *)m)"),
        ] {
            let text = text(name).replace(" /* arguments inferred */", "");
            assert!(text.contains(holds), "{name}: no `{holds}` in\n{text}");
        }
    }
    // The other image reaches its globals through a table.
    let text = msvc("d4");
    assert!(text.contains("feed((struct Ani *)&gd)"), "{text}");
}

/// `typed_constness`: a `const T &` is given an object that is not `const`
/// through a cast where the address is that of an object around it too, or
/// what a call returned: an overload for a `T &` would take it bare.
#[test]
fn an_object_is_given_to_a_reference_as_const_as_it_is() {
    let scratch = fixtures::Scratch::new("types-constness");
    let [msvc, gcc] = both_images(&scratch.0, "constness");
    for text in [&msvc, &gcc] {
        for (name, holds) in [
            ("a0", "cn(*(const struct Point *)&s->at)"),
            ("a1", "cn(s->at.value)"),
            ("a4", "cn(*(const struct Point *)h)"),
            ("a5", "cn(*(const struct Point *)&h)"),
            // `value` may be `mutable`.
            ("a6", "cn(*(const struct Point *)h)"),
            ("a9", "cn(*(const struct Point *)&ph(*h))"),
            ("b0", "rv(*(const struct Point *)&s->at)"),
            // Two types of one name.
            ("c0", "n1::g(*(const struct n1::Same *)w)"),
            // No function is chosen by what is returned.
            ("d0", "return *m;"),
            ("d1", "return m;"),
            ("d3", "return *m;"),
            ("d6", "return *d;"),
        ] {
            let text = text(name).replace(" /* arguments inferred */", "");
            assert!(text.contains(holds), "{name}: no `{holds}` in\n{text}");
        }
    }
}

/// `typed_qualified`: of two functions that differ in the `const` or the
/// `volatile` of what they refer to C++ takes the one for the place as it is
/// written, so the place is given bare only where it is known to be exactly
/// that. That a member is `mutable` (`m0`, `m1`) no debug information says.
#[test]
fn an_object_is_given_bare_only_as_what_the_parameter_refers_to() {
    let scratch = fixtures::Scratch::new("types-qualified");
    let [msvc, gcc] = both_images(&scratch.0, "qualified");
    for text in [&msvc, &gcc] {
        for (name, holds) in [
            // Members that are `const` by themselves.
            ("a0", "cn(s->c)"),
            ("a1", "cn(*(struct Point *)s)"),
            ("a2", "cn(s->m.c)"),
            ("a3", "cn(*(struct Point *)&s->m)"),
            ("a8", "cn(s->cm.c)"),
            ("m0", "cn(*(struct Point *)m)"),
            ("m1", "cn(*(const struct Point *)m)"),
            ("m2", "cn(*(const struct Point *)m)"),
            ("m3", "cn(*(struct Point *)m)"),
            ("c0", "cn(*(struct Point *)a)"),
            ("c1", "cn(*(const struct Point *)a)"),
            ("d0", "vo(*(const volatile struct Point *)h)"),
            ("d1", "vo(*(volatile struct Point *)h)"),
            ("d2", "vw(*(volatile struct Point *)h)"),
            ("d3", "vw(*(const struct Point *)h)"),
            ("d4", "vw(h->value)"),
            ("d5", "vw(*h)"),
            ("d6", "vw(*(volatile struct Point *)&h->at)"),
            ("f0", "cn(pr(*h).value)"),
            ("f1", "cn(*(const struct Point *)&pr(*h))"),
            ("f2", "cn(*(const struct Point *)&pc(*h))"),
            ("f3", "cn(*(struct Point *)&pc(*h))"),
            ("f4", "cn(qr(*h))"),
            ("f5", "cn(*(const struct Point *)&qr(*h))"),
            ("f6", "cn(qc(*h))"),
            ("f7", "cn(*(struct Point *)&qc(*h))"),
            ("h0", "cn(*(const struct Point *)&h)"),
            ("h1", "cn(*(const struct Point *)&h)"),
            ("h2", "cn(h.value)"),
            // `const` by a typedef's name.
            ("h3", "cn(t->c)"),
            ("h4", "cn(*(struct Point *)t)"),
            // A pointer in a `const` object is not one to `const`.
            ("h7", "cn(*(const struct Point *)l->p)"),
            ("h8", "cn(l->k->value)"),
            ("h9", "cn(l->p->value)"),
            ("i0", "cn(*(const struct Point *)l->k)"),
        ] {
            let text = text(name).replace(" /* arguments inferred */", "");
            assert!(text.contains(holds), "{name}: no `{holds}` in\n{text}");
        }
    }
}

/// `typed_alike`: two types the debug information has as one, or under one
/// name, are two to C++, which calls another function for each. A name that
/// may stand for two gives nothing by it: DWARF has the types of `An` and
/// `Bn` without a name, and `Au<1>` is `Au<1L>` in both. `typed_equal`: of
/// types with names of their own each part counts.
#[test]
fn types_that_look_alike_keep_the_cast() {
    let scratch = fixtures::Scratch::new("types-alike");
    let [msvc, gcc] = both_images(&scratch.0, "alike");
    let holds = |text: &dyn Fn(&str) -> String, cases: &[(&str, &str)]| {
        for (name, holds) in cases {
            let text = text(name).replace(" /* arguments inferred */", "");
            assert!(text.contains(holds), "{name}: no `{holds}` in\n{text}");
        }
    };
    holds(
        &gcc,
        &[
            ("a0", "an(*(An *)w)"),
            ("a1", "an(*(Bn *)w)"),
            ("a3", "an(*(Bn *)w)"),
            ("a4", "an(*(An *)w)"),
        ],
    );
    // The typedef's name is the type's there.
    holds(
        &msvc,
        &[
            ("a0", "an(w->u.a)"),
            ("a1", "an(w->u.b)"),
            ("a3", "an(w->b)"),
        ],
    );
    for text in [&msvc, &gcc] {
        holds(
            text,
            &[
                ("b1", "Be *)w)"),
                ("d0", "au(*(struct Au<1> *)w)"),
                ("d1", "au(*(struct Au<1> *)w)"),
                ("e0", "na(w->u.a)"),
                ("e1", "na(w->u.b)"),
            ],
        );
        assert!(text("c0").contains("un(*(struct "));
    }
    let scratch = fixtures::Scratch::new("types-equal");
    for text in &both_images(&scratch.0, "equal") {
        holds(
            text,
            &[
                ("a0", "cn(s->n.a)"),
                ("a5", "cn(*(const struct Point *)&s->v)"),
                ("a9", "cn(*(volatile struct Point *)&s->n)"),
                ("c1", "sm(*(struct n2::S *)w)"),
                ("c2", "sm(w->s)"),
                ("e0", "in(o->i)"),
                ("e1", "in(*(struct O2::In *)o)"),
                ("f1", "te(*(struct Ve<int,"),
            ],
        );
    }
}

/// `typed_stepped`: C++ adds the offset of the base where a pointer to a
/// derived class is stored in one to the base, and says nothing. The text
/// stores the address as it is, bare only where the types are the same.
#[test]
fn a_pointer_is_stored_in_a_member_of_its_own_type() {
    let scratch = fixtures::Scratch::new("types-stepped");
    let [msvc, gcc] = both_images_as(&scratch.0, "stepped", true);
    let holds = |text: &dyn Fn(&str) -> String, cases: &[(&str, &str)]| {
        for (name, holds) in cases {
            let text = text(name).replace(" /* arguments inferred */", "");
            assert!(text.contains(holds), "{name}: no `{holds}` in\n{text}");
        }
    };
    for text in [&msvc, &gcc] {
        holds(
            text,
            &[
                ("a1", "*(uint64_t*)&h.t = *(uint64_t*)&h.p = d;"),
                ("a2", "*(uint64_t*)&h.t = (uint64_t)d + 0x18;"),
                // `Obj *const c` and `Obj *volatile v`.
                ("e0", "*(uint64_t*)&h.c = o;"),
                ("e0", "*(uint64_t*)&h.v = q;"),
                ("e0", "h.pp = 0;"),
                // A `bool`.
                ("f2", "*(uint64_t*)&h.a[2] = b;"),
                ("g1", "h.a = o;"),
                ("g1", "h.b = q;"),
                ("p3", "*(uint64_t*)&h.p = mkv(v);"),
            ],
        );
    }
    holds(
        &msvc,
        &[
            ("a4", "*(uint64_t*)&h.t = mkp(d);"),
            ("a6", "*(uint64_t*)&h.t = d;"),
            ("p1", "*(uint64_t*)&h.t = d;"),
            ("p2", "*(uint64_t*)&h.t = o->w;"),
        ],
    );
    holds(
        &gcc,
        &[
            // An address the text keeps as a number.
            ("a4", "uint64_t v1 = mkp(d);"),
            ("a4", "h.t = v1;"),
            ("p2", "struct Two *v1 = o->w;"),
            ("p2", "*(uint64_t*)&h.t = v1;"),
        ],
    );
}

/// `typed_moved`: C++ moves a pointer to a class where it converts it to one
/// to a second base. A pointer the code hands on as it is goes through a
/// `void *` there, and only there.
#[test]
fn a_pointer_read_as_another_class_keeps_its_address() {
    let scratch = fixtures::Scratch::new("types-moved");
    let [msvc, gcc] = both_images_as(&scratch.0, "moved", true);
    let holds = |text: &dyn Fn(&str) -> String, cases: &[(&str, &str)]| {
        for (name, holds) in cases {
            let text = text(name).replace(" /* arguments inferred */", "");
            assert!(text.contains(holds), "{name}: no `{holds}` in\n{text}");
        }
    };
    for text in [&msvc, &gcc] {
        holds(
            text,
            &[
                ("given", "use_tag((const struct Tag *)(void *)d)"),
                ("given_ref", "ref_tag(*(const struct Tag *)(void *)d)"),
                (
                    "given_found",
                    "use_tag((const struct Tag *)(void *)find(d))",
                ),
                (
                    "given_member",
                    "use_tag((const struct Tag *)(void *)&b->two)",
                ),
                ("given_third", "use_tag((const struct Tag *)(void *)d)"),
                ("given_inner", "use_two((struct Two *)(void *)d)"),
                // A virtual base: no debug information read here lists it.
                ("given_far", "use_tag((const struct Tag *)(void *)f)"),
                ("returned", "return (struct Tag *)(void *)d;"),
                ("stored", "h->t = (struct Tag *)(void *)d;"),
                // What C++ converts to the same address or not at all.
                ("first", "use_obj(d)"),
                ("first_kept", "h->o = d;"),
                ("unrelated", "use_other(d)"),
                // C++ takes the offset off again on the way back.
                ("down", "use_two((struct Two *)(void *)t)"),
                ("returned_down", "return (struct Two *)(void *)t;"),
                ("over_tag", "over((struct Tag *)(void *)d)"),
                ("over_const", "over((const struct Tag *)(void *)d)"),
                ("over_down", "over((struct Two *)(void *)d)"),
                ("over_object", "over((struct Tag *)(void *)&d)"),
                ("ref_object", "over_ref(*(const struct Tag *)(void *)&d)"),
                ("ref_found", "over_ref(*(struct Tag *)(void *)&same(*d))"),
                ("returned_object", "return *(struct Tag *)(void *)&d;"),
                (
                    "in_strings",
                    "said(\"d = d, (d)\", (struct Tag *)(void *)d, ",
                ),
                ("element", "] = (struct Tag *)(void *)d;"),
                ("read_twice", "over((struct Tag *)(void *)h->vw)"),
                // A letter the text escapes is one of the name.
                ("letter_first", r"cach_u00e9(h)->t = t;"),
                ("letter_second", r"cach_u00e9(h)->w = d;"),
                (
                    "letter_moved",
                    r"cach_u00e9(h)->t = (struct Tag *)(void *)d;",
                ),
                (
                    "letter_given",
                    r"use_tag((const struct Tag *)(void *)id_u00e9(d))",
                ),
                (
                    "letter_back",
                    r"use_tag((const struct Tag *)(void *)id_u00e9((struct Two *)(void *)t))",
                ),
                ("letter_names", r"->cl_u00e9 = (struct Tag *)(void *)na"),
                (
                    "letter_member",
                    r"use_two((struct Two *)(void *)c->cl_u00e9)",
                ),
                ("letter_class", " *)(void *)t)"),
                // The base begins the class.
                ("wide_given", "use_wide(v)"),
            ],
        );
        // The third, the seventh and the ninth; the object is at its start.
        let many = text("many");
        assert_eq!(many.matches("struct Tag *)(void *)d").count(), 3, "{many}");
        assert_eq!(many.matches("(void *)").count(), 3, "{many}");
        // A number, which C++ converts to no pointer.
        assert!(text("again").contains("uint64_t v3 = d;"));
        assert!(!text("first_same").contains("void *"));
    }
    // The compiler steps to the base itself, and null stays null: both arms are
    // the address passed.
    holds(
        &msvc,
        &[(
            "stepped",
            "d == 0 ? 0 : (const struct Tag *)((uint64_t)d + 8)",
        )],
    );
    holds(
        &gcc,
        &[(
            "stepped",
            "d != 0 ? (const struct Tag *)((uint64_t)d + 8) : (const struct Tag *)(void *)d",
        )],
    );
    holds(
        &msvc,
        &[
            (
                "chain",
                "h->ta[1] = h->ta[0] = h->t = (struct Tag *)(void *)d;",
            ),
            ("kept", "last_tag = (struct Tag *)(void *)d;"),
            ("either", "(const struct Tag *)(void *)(n <= 1 ? d : o);"),
            // The other one calls it through its PLT, by a name alone.
            ("template_of", "read_as<Tag>((struct Tag *)(void *)d, 3)"),
            ("compared", "(void *)d == t"),
            ("given_one", "n <= 3 ? (void *)d : t;"),
        ],
    );
    holds(
        &gcc,
        &[
            ("given_one", "n > 3 ? t : (const struct Tag *)(void *)d"),
            ("compared", "t == (void *)d"),
            ("chain", "h->t = (struct Tag *)(void *)d;"),
            ("chain", "h->ta[0] = h->ta[1] = (struct Tag *)(void *)d;"),
        ],
    );
}

/// `typed_results`: a callee that returns `T &` gives an address, which C
/// steps by the size of a `T`. The text counts in bytes, so it computes with
/// the number, through any element or cast the source reads it by; the whole
/// of a member is that member.
#[test]
fn a_returned_reference_is_a_number_in_byte_arithmetic() {
    let scratch = fixtures::Scratch::new("types-results");
    let [msvc, gcc] = both_images(&scratch.0, "results");
    // MSVC's `passed` keeps the pointer in RAX over the call of `settle`.
    let passed = [("v1 = &", ";"), ("settle(&", ")")];
    for (text, passed) in [&msvc, &gcc].into_iter().zip(passed) {
        // The callee, what stands before the call and what after it.
        for (name, callee, before, after) in [
            // `Item` is 32 bytes: `b` at 8, `c` at 12, `next` at 24.
            ("member", "pick", "return (uint32_t)", ".b;"),
            ("chain", "pick", "*(uint32_t*)((uint64_t)", ".next + 8)"),
            ("address", "pick", "return (uint64_t)&", " + 8;"),
            ("element", "slot", "*(uint64_t*)((uint64_t)&", " + 8)"),
            ("half", "slot", "*(uint32_t*)((uint64_t)&", " + 4)"),
            ("scaled", "pick", "*(uint16_t*)((uint64_t)&", " + "),
            ("byte", "octet", "*(uint8_t*)((uint64_t)&", " + 3)"),
            ("distance", "slot", "return (uint64_t)&", " - "),
            ("method", "Box::at", "return (uint32_t)", ".b;"),
            // No arithmetic: the pointer is the address.
            ("first", "pick", "return (uint64_t)", ".a + 1;"),
            ("passed", "pick", passed.0, passed.1),
            ("plain", "pick", "return &", ";"),
        ] {
            let text = text(name).replace(" /* arguments inferred */", "");
            // Only the PDB says that each returns something.
            let text = text.replace("return /*?*/ ", "return ");
            let call = format!("{before}{callee}(");
            let Some(at) = text.find(&call) else {
                panic!("{name}: no `{call}` in\n{text}");
            };
            let rest = &text[at + call.len()..];
            let mut depth = 1;
            let close = rest.find(|c| {
                depth += i32::from(c == '(') - i32::from(c == ')');
                depth == 0
            });
            let rest = &rest[close.unwrap() + 1..];
            assert!(rest.starts_with(after), "{name}: `{after}` in\n{text}");
        }
    }
    assert!(msvc("passed").contains("settle(v1)"));
}

/// `typed_calls`: a callee's prototype says what a call passes and gives. A
/// `bool` is the low byte of its register, whatever stands above it; an enum
/// is passed, stored and compared as itself; what returns nothing gives no
/// value; and a reference is given the object.
#[test]
fn a_call_reads_as_its_prototype_declares_it() {
    let scratch = fixtures::Scratch::new("types-calls");
    let [msvc, gcc] = both_images(&scratch.0, "calls");
    for text in [&msvc, &gcc] {
        for (name, holds, never) in [
            // The caller only writes DL: the rest of RDX is no parameter.
            ("tire", "tire(struct Rider *r) {", "rdx"),
            ("tire", "    rest(r, true)", "| 1"),
            ("wake", "    rest(r, false)", "| 0"),
            ("same_gait", "weight(r, r->gait)", "(uint32_t)r->gait"),
            ("stop", "    set_gait(r, STAND)", " = set_gait"),
            ("stop", "    rest(r, true)", " = rest"),
            ("next_gait", "LEAP", "(uint32_t)LEAP"),
            ("by_gait", "    r->gait = g;", "(uint32_t)g;"),
            ("is_running", "r->gait != RUN", "(uint32_t)r->gait"),
            ("guard", "Lock::open(", "return"),
            ("draw", "    line(", "return"),
            // `n * 5` is stored where `taken` is pointed to, and read back
            // from there: one place under one name.
            ("give", "taken(*(", " v "),
        ] {
            let text = text(name);
            assert!(text.contains(holds), "{name}: no `{holds}` in\n{text}");
            let code: Vec<&str> = text.lines().filter(|l| !l.starts_with("//")).collect();
            assert!(
                !code.join("\n").contains(never),
                "{name}: `{never}` in\n{text}"
            );
        }
    }
}

/// `typed_calls`: an object of the frame whose address a call passes to a
/// `T *` or `T &`, or a constructor receives, is a `T` of the readable view,
/// under the name the source declares it with.
#[test]
fn a_frame_object_has_the_type_its_callee_takes() {
    let scratch = fixtures::Scratch::new("types-objects");
    let [msvc, gcc] = both_images_as(&scratch.0, "calls", true);
    for text in [&msvc, &gcc] {
        let guard = text("guard");
        assert!(guard.contains("    struct Lock lock;"), "{guard}");
        assert!(guard.contains("Lock::Lock(&lock, r)"), "{guard}");
        let draw = text("draw");
        assert!(draw.contains("    struct Vec a;"), "{draw}");
        assert!(draw.contains("    struct Vec b;"), "{draw}");
        // `z` is stored by itself in both objects.
        assert_eq!(draw.matches(".z = ").count(), 2, "{draw}");
        assert!(draw.contains("line(a, b)"), "{draw}");
        let look = text("look");
        assert!(look.contains("    struct Hit hit;"), "{look}");
        assert!(look.contains("hit.gait"), "{look}");
    }
}

/// `typed_rooms`: `post` fills the 0x40 bytes of a `Letter` that starts with
/// a `Head` of 8, and the constructor `plant` calls is the one of a base: no
/// variable has fewer bytes than the functions called write.
#[test]
fn a_frame_object_is_as_large_as_its_callees_use() {
    let scratch = fixtures::Scratch::new("types-rooms");
    let [msvc, gcc] = both_images_as(&scratch.0, "rooms", true);
    for text in [&msvc, &gcc] {
        let post = text("post");
        assert!(!post.contains("    struct Head "), "{post}");
        assert!(post.contains("    struct Letter l;"), "{post}");
        assert!(post.contains("l.head.length = 0x40;"), "{post}");
        let plant = text("plant");
        assert!(!plant.contains("struct Plant "), "{plant}");
        assert!(plant.contains("    struct Tree t;"), "{plant}");
    }
    let post = gcc("post");
    assert!(post.contains("start((struct Head *)&l, 3)"), "{post}");
    // Without the types of the locals only the prototype of `start` types
    // the object, and `fill` and `mail` say that it is larger.
    let input = scratch.0.join("in");
    let store = scratch.0.join("given");
    let image = fixture("../typed_rooms/rooms_lines.so", &input);
    let image = image.to_str().unwrap();
    let defined = run(
        &store,
        &[
            "types-define",
            image,
            "--c",
            "struct Head { int kind; int length; };",
        ],
    );
    assert_eq!(defined["status"], "applied", "{defined}");
    let found = run(&store, &["decompile", image, "start"]);
    let applied = run(
        &store,
        &[
            "types-apply",
            image,
            "--address",
            found["address"]
                .as_str()
                .unwrap_or_else(|| panic!("{found}")),
            "--signature",
            "void start(struct Head *h, int kind)",
        ],
    );
    assert_eq!(applied["status"], "applied", "{applied}");
    let shown = run(&store, &["decompile", "--readable", image, "post"]);
    let post = shown["pseudocode"].as_str().unwrap();
    assert!(!post.contains("struct Head local_"), "{post}");
    assert!(post.contains("    struct Head obj"), "{post}");
    assert!(post.contains("    uint8_t pad_8[0x40];"), "{post}");
    assert!(post.contains(".length = 0x40;"), "{post}");
}

/// `typed_rooms`: a prototype without parameters (`-g1`, `int64_t (*)()`) and
/// one with `...` do not say that a call passes nothing. The callees hand
/// their registers on, so the values stay, and with them the caller's own
/// parameters.
#[test]
fn an_argument_a_callee_hands_on_stays() {
    let scratch = fixtures::Scratch::new("types-handed-on");
    let [msvc, gcc] = both_images_as(&scratch.0, "rooms", true);
    let lines = |name: &str| {
        let input = scratch.0.join(name);
        let store = scratch.0.join(format!("{name}.store"));
        let so = fixture(&format!("../typed_rooms/{name}"), &input);
        let loaded = run(&store, &["types-load", so.to_str().unwrap()]);
        let id = loaded["binary_id"].as_str().unwrap().to_owned();
        Box::new(move |function: &str| {
            run(&store, &["decompile", &id, function, "--readable"])["pseudocode"]
                .as_str()
                .unwrap()
                .to_owned()
        }) as TextOf
    };
    let (fast, plain) = (lines("rooms_lines.so"), lines("rooms_lines0.so"));
    // `f(a + 1, b * 2)`: both values, written there or in a variable.
    let texts = [(&msvc, "a"), (&gcc, "a"), (&fast, "rdi"), (&plain, "rdi")];
    for (text, a) in texts {
        for (name, callee) in [("passed", "passes("), ("hooked", "call_hook(")] {
            let text = text(name);
            let call = text
                .lines()
                .find(|line| line.starts_with("    return ") && line.contains(callee))
                .unwrap_or_else(|| panic!("{name}:\n{text}"));
            assert!(
                call.contains(&format!("{a} + 1, ")) && text.contains(" * 2"),
                "{name}:\n{text}"
            );
            let header = text.lines().find(|line| line.ends_with(") {")).unwrap();
            assert_eq!(header.matches(", ").count(), 1, "{name}:\n{text}");
        }
    }
    for text in [&fast, &plain] {
        let summed = text("summed");
        assert!(summed.contains("sum(3, "), "{summed}");
        // Nor do they say that nothing is returned.
        let post = text("post");
        assert!(post.contains("return /*?*/ mail("), "{post}");
    }
}

/// `typed_sums`: a load or store whose address the code computes is the
/// element the source names, through parameters, globals and loaded pointers;
/// where the address may be of two arrays it stays an address.
#[test]
fn a_computed_index_names_the_element() {
    let scratch = fixtures::Scratch::new("types-sums");
    let [msvc, gcc] = both_images(&scratch.0, "sums");
    for (image, text) in [("msvc", &msvc), ("gcc", &gcc)] {
        for (name, holds) in [
            ("by_index", "t->entries[i].serial"),
            ("by_int", "t->entries[i].key"),
            ("spot_y", "t->spots[i][j].y"),
            ("slot_key", "t->slots[i]->key"),
            ("page_key", "t->pages[t->used]->key"),
            ("global_serial", "g_table->entries[i].serial"),
            ("global_key", "g_items[i].key"),
            ("take", "t->entries[i].serial = 0;"),
            ("take", "t->entries[i].spare"),
            // Rows counted from 1. The vectors are read as floats, which
            // the integers before them are not.
            ("seen_before", "c->seen[i - 1][slot]"),
            ("at_before", "c->at[i - 1][slot].x"),
            ("at_before", "c->at[i - 1][slot].y"),
            ("at_before", "c->at[i - 1][slot].z"),
            ("second", "t->b[i]"),
            ("walk", "g_list->entries[i].thing"),
        ] {
            let text = text(name);
            assert!(
                text.contains(holds),
                "{image} {name}: no `{holds}` in\n{text}"
            );
        }
        for (name, never) in [
            // `(&p->x)[i]`, and `b[i - 1]` that may be `a[i + 63]`.
            ("component", &["more", "p->"][..]),
            ("second_before", &["t->a", "t->b"]),
            // Whole numbers of the elements of the array before.
            ("cell_before", &["few", "more"]),
            ("diagonal", &["flat"]),
            // No index is a pointer.
            ("mark", &["uint8_t *", "flat", "rows"]),
            // The floats are stored from integer registers or may be: the
            // rows before `at` hold values of that size too.
            ("put_before", &["seen"]),
        ] {
            let text = text(name);
            let body = text.split_once("{\n").map_or("", |(_, body)| body);
            assert!(!body.is_empty(), "{image} {name}");
            for never in never {
                assert!(
                    !body.contains(never),
                    "{image} {name}: `{never}` in\n{text}"
                );
            }
        }
    }
    // The pointer to the base class goes to a function of the derived class
    // after its last use: nothing says before that what it points to.
    let walk = msvc("walk");
    assert!(!walk.contains("struct Thing"), "{walk}");
    assert!(walk.contains("touch(v1, "), "{walk}");
    let before = msvc("at_before");
    let address = "float *v1 = (float *)&c->at[i - 1][slot];";
    assert!(before.contains(address), "{before}");
    let keep = msvc("keep");
    assert!(keep.contains("extern struct Node *g_node;"), "{keep}");
    assert!(keep.contains("return v1->key + k;"), "{keep}");
    // The declaration has the name and the type the uses have.
    assert!(walk.contains("extern struct List *g_list;"), "{walk}");
}

/// `typed_widths`, the readable view: a conversion stays where the reader
/// takes more bits than are right without it, an element keeps the counter
/// it was reached with, and a member of a returned reference is one of an
/// object.
#[test]
fn a_width_that_decides_a_value_stays() {
    let scratch = fixtures::Scratch::new("types-widths");
    let [msvc, gcc] = both_images_as(&scratch.0, "widths", true);
    // `switch ((unsigned char)v)` takes `case 0` for 0x100.
    let narrow = msvc("narrow_switch");
    assert!(narrow.contains("switch ((uint8_t)v"), "{narrow}");
    for (image, text) in [("msvc", &msvc), ("gcc", &gcc)] {
        // `p + (n - m)` is before `p` where `n < m`: the index is an `int`.
        for name in [
            "address_back",
            "member_back",
            "name_back",
            // `short unsigned int *`, `long long unsigned int *` in DWARF.
            "short_back",
            "const_back",
            "rows_back",
            "byte_back",
            "signed_back",
            "wide_back",
            "long_back",
            "ulong_back",
        ] {
            let text = text(name);
            assert!(text.contains("(int32_t)("), "{image} {name}:\n{text}");
        }
        // The low 32 bits are all an `int` has, and `int`s are what the
        // difference is of and is returned as.
        let number = text("number_back");
        assert!(number.contains("return n - m;"), "{image}:\n{number}");
        let member = text("by_reference");
        assert!(
            member.contains("    cell(r, i).mark = v;"),
            "{image}:\n{member}"
        );
        assert!(!member.contains(")->"), "{image}:\n{member}");
    }
    // `cl /O1` takes 1 from the counter before the store to the element.
    let down = msvc("count_down");
    let lines: Vec<&str> = down.lines().map(str::trim).collect();
    let (at, counter) = (lines.iter().enumerate())
        .find_map(|(at, line)| Some((at, line.strip_suffix("--;")?)))
        .unwrap_or_else(|| panic!("{down}"));
    let store = lines[at + 1];
    assert!(store.contains("] = v"), "{down}");
    assert!(!store.contains(counter), "{down}");
}

/// `typed_negated`, the readable view: the code negates a register, which
/// wraps where the value is `INT_MIN`; the source has `0u - (u32)k` for it.
#[test]
fn a_negated_value_wraps() {
    let scratch = fixtures::Scratch::new("types-negated");
    for text in both_images_as(&scratch.0, "negated", true) {
        for (name, holds) in [
            ("neg_back", "return 0u - k;"),
            ("neg_given", "0u - k"),
            ("neg_stored", "c->step = 0u - k;"),
            ("neg_member", "return 0u - c->step;"),
            ("neg_kept", " = 0u - k;"),
            ("neg_long", "c->total = 0 - (uint64_t)k;"),
            ("neg_result", "return 0u - look(k, c);"),
            // `1 - k` may be the source's own difference of two `int`s.
            ("one_less", "return 1 - k;"),
        ] {
            let text = text(name);
            assert!(text.contains(holds), "{name}: {holds}\n{text}");
            assert!(!text.contains("0 - k") && !text.contains("0 - c"), "{text}");
        }
        // Negated as a whole, the sum of the two wraps as well.
        let sum = text("neg_sum");
        assert!(!sum.contains("(c->key + k)"), "{sum}");
        assert!(!sum.contains("(k + c->key)"), "{sum}");
    }
}

/// `typed_negated`: a parameter whose type is a typedef inside a class
/// template, a class or a namespace is signed as the type is.
#[test]
fn a_type_named_in_a_template_has_its_sign() {
    let scratch = fixtures::Scratch::new("types-named-signs");
    let [msvc, gcc] = both_images_as(&scratch.0, "negated", true);
    // DWARF keeps the names, the PDB has the plain types.
    let header = gcc("mul_value");
    assert!(header.contains("Val<int&>::value v,"), "{header}");
    for text in [&msvc, &gcc] {
        for (name, holds) in [
            ("mul_value", "v * 3u"),
            ("mul_wide", "(uint64_t)v * 5"),
            ("mul_same", "v * 7u"),
            ("mul_unsigned", "v * 7;"),
            ("mul_two", "v * 9u"),
            ("mul_count", "v * 0xbu"),
            ("mul_num", "v * 0xdu"),
            ("mul_const", "v * 0x11u"),
            ("shift_value", "(uint32_t)v << 5"),
            ("add_value", "(v + 7u) >> 3"),
            ("less_value", "(int32_t)(v + 7u) "),
            ("neg_value", "= 0u - v;"),
            ("half_value", "return v / 2;"),
        ] {
            let text = text(name);
            assert!(text.contains(holds), "{name}: {holds}\n{text}");
        }
    }
}

/// `typed_tested`: the program loads or divides to test something, and both
/// ways of the test do the same for the text. The access stays all the same,
/// in the condition or in a statement of its own; a test without one goes.
#[test]
fn an_access_made_only_for_a_test_stays() {
    let scratch = fixtures::Scratch::new("types-tested");
    for (view, readable) in [("exact", false), ("readable", true)] {
        let own = scratch.0.join(view);
        for (image, text) in ["msvc", "gcc"]
            .iter()
            .zip(both_images_as(&own, "tested", readable))
        {
            for (name, accesses) in [
                ("one_load", &["*p"][..]),
                ("member_load", &["i->count"]),
                ("second_load", &["*q"]),
                ("either_load", &["*p", "*q"]),
                ("through_next", &["i->next", "->key"]),
                ("divided", &["k / n"]),
                ("rest_of", &["k != 5", "k % n"]),
                ("nested", &["i->count", "*p"]),
                ("each_time", &["q["]),
                ("before_store", &["*p"]),
                ("used_twice", &["*p"]),
                ("by_kind", &["i->kind"]),
            ] {
                let text = text(name);
                // `rest_of` of g++ asks the other way round.
                let shown = ["(uint32_t)", "(int32_t)"]
                    .iter()
                    .fold(text.replace("k == 5", "k != 5"), |shown, cast| {
                        shown.replace(cast, "")
                    });
                for access in accesses {
                    assert!(
                        shown.contains(access),
                        "{image} {view} {name}: {access}\n{text}"
                    );
                }
            }
            // The access of the test comes before the store to its place.
            let store = text("before_store").replace("(int32_t)", "");
            let at = |part: &str| store.find(part).unwrap_or_else(|| panic!("{store}"));
            assert!(at("*p <= 3") < at("*p = "), "{store}");
            // cl.exe has no call left whose argument could show the test. The
            // exact view keeps the argument's variable.
            if *image == "msvc" && readable {
                for name in ["no_access", "by_constant", "own_memory"] {
                    let text = text(name);
                    assert!(!text.contains("if ("), "{view} {name}:\n{text}");
                }
            }
        }
    }
}

/// `typed_spread`: a `double` for `...` goes into the XMM register and, copied,
/// into the integer register of its position. The program passes a number:
/// its text may not name the whole register there, sixteen bytes in C and
/// so a pointer to them for the callee.
#[test]
fn a_number_for_variable_arguments_is_no_register() {
    let scratch = fixtures::Scratch::new("types-spread");
    for (view, readable) in [("exact", false), ("readable", true)] {
        for text in both_images_as(&scratch.0.join(view), "spread", readable) {
            for name in ["either_constant", "later_number", "changed_sign"] {
                let text = text(name);
                // The variable holds a `double` and nothing else. The readable
                // view needs none for the choice of two constants.
                let chosen = [
                    "__double_bits(k <= 2 ? 2.0 : 1.0)",
                    "__double_bits(k > 2 ? 1.0 : 2.0)",
                ];
                let number = text.contains(" double v")
                    || readable && chosen.iter().any(|choice| text.contains(choice));
                assert!(number && !text.contains("uint128_t"), "{view}:\n{text}");
            }
            // What the program passes as an integer stays one.
            let text = text("whole_number");
            assert!(
                !text.contains("__m128d") && !text.contains("double"),
                "{view}:\n{text}"
            );
        }
    }
}

/// `typed_lookalike`: the callees take an integer or a pointer, by a name the
/// library's list has too, and the program passes the low half of an XMM
/// register. No text may make a number of it: C converts a number to an
/// integer parameter, which then has other bits.
#[test]
fn an_integer_cut_from_a_register_is_no_number() {
    let scratch = fixtures::Scratch::new("types-lookalike");
    let input = scratch.0.join("bare");
    let calls = [
        ("memory_given_back", "free(", 0),
        ("offset_sought", "_lseeki64(", 1),
        ("text_shown", "puts(", 0),
        ("memory_grown", "realloc(", 1),
        ("size_read", "fread(", 1),
        ("format_chosen", "printf(", 0),
        ("size_of_buffer", "snprintf(", 1),
        ("buffer_written", "snprintf(", 0),
        ("integer_printed", "snprintf(", 3),
    ];
    for (view, readable) in [("exact", false), ("readable", true)] {
        let typed = both_images_as(&scratch.0.join(view), "lookalike", readable);
        let bare = ["dll", "so"].map(|ending| {
            let file = fixture(&format!("../typed_lookalike/lookalike.{ending}"), &input);
            let store = scratch.0.join(format!("bare-{view}"));
            Box::new(move |name: &str| {
                let mut arguments = vec!["decompile", file.to_str().unwrap(), name];
                arguments.extend(readable.then_some("--readable"));
                run(&store, &arguments)["pseudocode"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned()
            }) as TextOf
        });
        for text in typed.iter().chain(&bare) {
            for (function, callee, at) in calls {
                let text = text(function);
                let (_, after) = (text.lines())
                    .filter(|line| !line.starts_with("//"))
                    .find_map(|line| line.split_once(callee))
                    .unwrap_or_else(|| panic!("{view} {function}:\n{text}"));
                // The variable's name, behind one cast to an integer or a
                // pointer at most.
                let passed = after.split([',', ';']).nth(at).unwrap_or_default().trim();
                let name = match passed
                    .strip_prefix('(')
                    .and_then(|rest| rest.split_once(')'))
                {
                    Some((ty, name)) => {
                        assert!(
                            !["double", "float", "__m128"]
                                .iter()
                                .any(|no| ty.contains(no)),
                            "{view} {function}:\n{text}"
                        );
                        name
                    }
                    None => passed,
                };
                assert!(
                    name.starts_with('v') && !text.contains("double"),
                    "{view} {function}: {passed}\n{text}"
                );
                // C knows no type of `...`: the cut is in the text.
                assert!(
                    at < 3 || passed.starts_with("(uint64_t)v") || text.contains("uint64_t v2 ="),
                    "{view} {function}: {passed}\n{text}"
                );
            }
        }
    }
}

/// `typed_ends`: a pointer that a condition compares with null behind `&&`,
/// or loads, is one of its class everywhere.
#[test]
fn a_pointer_a_condition_asks_for_keeps_its_class() {
    let scratch = fixtures::Scratch::new("types-ends");
    for text in both_images(&scratch.0, "ends") {
        let compared = text("compared");
        for call in ["->__vftable->area(", "->__vftable->sides("] {
            assert!(compared.contains(call), "{compared}");
        }
        assert!(compared.contains("    struct Shape *v"), "{compared}");
        let loaded = text("loaded");
        assert!(loaded.contains(" = s->inner"), "{loaded}");
        assert!(loaded.contains("->size"), "{loaded}");
        // No other type is made up for it, and nothing converts it.
        for other in ["s_1", "(struct Shape *)", "*(uint"] {
            assert!(!loaded.contains(other), "{loaded}");
        }
    }
}

/// `typed_ends`: what several branches go on to prints once, with what they
/// left in a variable, not once for each constant one of them left there.
#[test]
fn what_branches_with_constants_go_on_to_prints_once() {
    let scratch = fixtures::Scratch::new("types-ends-once");
    let [msvc, gcc] = both_images(&scratch.0, "ends");
    // cl unrolls the loop and tests the third step once: `release` runs at
    // the first two and at the end.
    let steps = msvc("far_off");
    assert_eq!(steps.matches("release(s, 0)").count(), 3, "{steps}");
    // g++ has one call of it, behind three steps.
    let each = gcc("far_each");
    assert!(each.matches("release(s, 0)").count() <= 2, "{each}");
    for text in [&steps, &each] {
        assert_eq!(text.matches("to[1]").count(), 1, "{text}");
        assert!(!text.contains("goto "), "{text}");
    }
    // The jump out of the loop stands behind the last test before it.
    let marked = gcc("marked");
    assert_eq!(
        marked.matches("            break;\n").count(),
        1,
        "{marked}"
    );
    assert_eq!(marked.matches("break;").count(), 1, "{marked}");
}

/// `typed_wide`, the readable view: one store of a constant over two members
/// is what each of them is given. With a byte no member has, a bit-field or a
/// union among its bytes it stays one store.
#[test]
fn a_constant_over_several_members_is_given_to_each() {
    let scratch = fixtures::Scratch::new("types-wide");
    let [msvc, gcc] = both_images_as(&scratch.0, "wide", true);
    for (image, text) in [("msvc", &msvc), ("gcc", &gcc)] {
        let stores = |name: &str| -> Vec<String> {
            let text = text(name);
            let body = text.split_once(") {\n").expect("a body").1;
            body.lines()
                .map(str::trim)
                .filter(|line| line.contains("->") && !line.contains("->id"))
                .map(str::to_owned)
                .collect()
        };
        let cases: [(&str, &[&str]); 8] = [
            ("clear_pair", &["j->first = j->last = 0;"]),
            ("clear_floats", &["j->scale = j->shift = 0.0f;"]),
            ("both_unset", &["j->first = j->last = -1;"]),
            ("one_scale", &["j->scale = 1.0f;", "j->shift = 0.0f;"]),
            (
                "small_ones",
                &["j->on = 1;", "j->dirty = 0;", "j->kind = -1;"],
            ),
            ("clear_gap", &["*(uint64_t*)&g->size = 0;"]),
            ("clear_bits", &["*(uint64_t*)&b->size = 0;"]),
            ("clear_either", &["*(uint64_t*)&e->size = 0;"]),
        ];
        for (name, expected) in cases {
            assert_eq!(stores(name), expected, "{image} {name}");
        }
        let cases: [(&str, &[&str]); 3] = [
            (
                "one_and_number",
                &["t->length = 1.0f;", "t->count = 0x3f800000;"],
            ),
            ("no_mode", &["t->now = MODE_OFF;", "t->count = 0;"]),
            // No name for it.
            ("odd_mode", &["t->now = t->count = 0x11;"]),
        ];
        for (name, expected) in cases {
            assert_eq!(stores(name), expected, "{image} {name}");
        }
        // g++ tests one byte: `test byte ptr [rdi + 0x21], 0x40`.
        let flagged = text("flagged");
        assert!(
            flagged.contains("(j->flags & 0x4000)"),
            "{image}:\n{flagged}"
        );
    }
    // g++ loads these numbers from its constants.
    let cases: [(&str, &str); 5] = [
        ("unset_times", "t->started = t->length = -1.0f;"),
        ("same_modes", "t->now = t->after = MODE_FAST;"),
        ("both_flags", "t->on = t->done = 1;"),
        // The name is the parameter's.
        ("named_alike", "MODE_FAST->now = MODE_FAST->after = 3;"),
        // No assignment to a `const` member.
        (
            "fixed_too",
            "*(uint32_t*)&t->length = *(uint32_t*)&t->fixed = 0x3f800000;",
        ),
    ];
    for (name, expected) in cases {
        let text = msvc(name);
        assert!(
            text.contains(&format!("    {expected}\n")),
            "{name}: {text}"
        );
    }
    // g++ clears both pointers with one register, each has its statement.
    let links = gcc("clear_links");
    assert!(
        links.contains("    j->next = 0;\n    j->prev = 0;\n"),
        "{links}"
    );
    let table = msvc("clear_table");
    assert!(
        table.contains("    tables[2].from = tables[2].to = 0;"),
        "{table}"
    );
}

/// The readable exports of the images of `typed_widened`, by function.
fn widened(scratch: &Path) -> [TextOf; 3] {
    let file = |name: &str| fixture(&format!("../typed_widened/{name}"), &scratch.join("in"));
    [
        &["widened_o1.dll", "widened_o1.pdb"][..],
        &["widened_o2.dll", "widened_o2.pdb"][..],
        &["widened.so"][..],
    ]
    .map(|names| {
        let files: Vec<PathBuf> = names.iter().map(|name| file(name)).collect();
        let files: Vec<&str> = files.iter().map(|file| file.to_str().unwrap()).collect();
        let store = scratch.join(names[0]);
        let loaded = run(&store, &[&["types-load"][..], &files].concat());
        assert_eq!(loaded["status"], "applied", "{loaded}");
        let id = loaded["binary_id"].as_str().unwrap().to_owned();
        let rows = scratch.join(format!("{}.tsv", names[0]));
        let rows = rows.to_str().unwrap();
        run(
            &store,
            &["sweep-export", files[0], "--output", rows, "--readable"],
        );
        Box::new(move |name: &str| {
            run(&store, &["decompile", id.as_str(), name, "--readable"])["pseudocode"]
                .as_str()
                .unwrap()
                .to_owned()
        }) as TextOf
    })
}

/// `t->rows[(unsigned)n]` of an `int n`: the code zero-extends the index
/// (`mov eax, ebx`), and `t->rows[n]` is another row for a negative one. The
/// product is computed once before both uses. So it is for a held, a compared
/// and a converted value.
#[test]
fn a_widened_parameter_keeps_its_zero_extension() {
    let scratch = fixtures::Scratch::new("types-widened");
    let texts = widened(&scratch.0);
    for text in &texts {
        for name in ["set_twice", "held_product", "below", "as_double"] {
            let text = text(name);
            assert!(text.contains("int n"), "{text}");
            assert!(text.contains("(uint32_t)n"), "{text}");
            for signed in [
                "[n]",
                "[(uint64_t)n]",
                "(int64_t)n",
                "(uint64_t)n",
                "(double)n",
            ] {
                assert!(!text.contains(signed), "{signed}: {text}");
            }
        }
    }
    for text in &texts[..2] {
        let text = text("set_twice");
        assert!(text.contains("t->rows[(uint32_t)n].e = n;"), "{text}");
    }
}

/// `bool finish(bool first, bool second)`: `first` goes on to a function that
/// leaves CL to another, which sets it (`mov cl, 1`) for a third. Nothing uses
/// more of the register than the byte.
#[test]
fn a_byte_handed_on_leaves_the_prototype() {
    let scratch = fixtures::Scratch::new("types-byte-on");
    for text in &widened(&scratch.0) {
        let text = text("finish");
        let header = text.lines().find(|line| line.ends_with(") {")).unwrap();
        assert!(
            header.ends_with("finish(bool first, bool second) {"),
            "{text}"
        );
    }
}

/// `typed_held` and `typed_unions`, the readable view: the store of a constant
/// to a `const` or `volatile` member, or to one of a union, stays as it was.
#[test]
fn a_constant_keeps_its_bytes_in_const_volatile_and_union_members() {
    let scratch = fixtures::Scratch::new("types-held");
    let [msvc, gcc] = both_images_as(&scratch.0, "held", true);
    let [msvc_unions, gcc_unions] = both_images_as(&scratch.0, "unions", true);
    type Text<'t> = &'t dyn Fn(&str) -> String;
    let cases: [(&str, Text, &str, &[&str]); 21] = [
        // `const Lev m`, `const Lev lv; int z`.
        ("msvc", &msvc, "k7", &["*(uint32_t*)&p->m = 0;"]),
        ("gcc", &gcc, "k7", &["*(uint32_t*)&p->m = 0;"]),
        ("msvc", &msvc, "k8", &["*(uint32_t*)&p->lv = p->z = 0;"]),
        ("gcc", &gcc, "k8", &["*(uint32_t*)&p->lv = p->z = 0;"]),
        ("gcc", &gcc, "k9", &["*(uint32_t*)&p->lv = 5;"]),
        ("gcc", &gcc, "k6", &["*(uint32_t*)&p->m = 5;"]),
        // `const In in`; `typedef const Lev Set`.
        ("gcc", &gcc, "k12", &["*(uint32_t*)&p->in.lv = 5;"]),
        ("gcc", &gcc, "k15", &["*(uint32_t*)&p->l = 5;"]),
        // In the frame: `volatile Lev lv; volatile float f`, then `const
        // float a; float b; const Lev m`.
        ("msvc", &msvc, "k2", &["*(uint32_t*)&t.lv = t.f = 0;"]),
        (
            "msvc",
            &msvc,
            "k3",
            &[
                "*(uint32_t*)&t.a = 0x3f800000;",
                "t.b = 2.0f;",
                "*(uint32_t*)&t.m = 5;",
            ],
        ),
        // `const In t`, `volatile In t`: the PDB has neither word.
        (
            "gcc",
            &gcc,
            "k16",
            &["*(uint64_t*)&t.lv = 0x3f80000000000005;"],
        ),
        ("gcc", &gcc, "k17", &["*(uint32_t*)&t.lv = 5;"]),
        // Neither.
        ("gcc", &gcc, "k18", &["p->lv = LEV_MID;", "p->f = 1.0f;"]),
        ("msvc", &msvc, "k21", &["open_.f = 1.0f;"]),
        // A union with a name, the last with its neighbour in one store.
        ("msvc", &msvc_unions, "k1", &["*(uint32_t*)&p->u.l[1] = 5;"]),
        ("gcc", &gcc_unions, "k1", &["*(uint32_t*)&p->u.l[1] = 5;"]),
        ("gcc", &gcc_unions, "k5", &["*(uint32_t*)&p->u.l = 5;"]),
        (
            "msvc",
            &msvc_unions,
            "k2",
            &["*(uint32_t*)&p->u.f[1] = *(uint32_t*)&p->u.f[2] = *(uint32_t*)&p->g = 0x3f800000;"],
        ),
        // A structure in one.
        (
            "gcc",
            &gcc_unions,
            "k24",
            &["*(uint64_t*)&p->u.s = 0x3f80000000000005;"],
        ),
        // None. `i` and `count` are enumerators.
        (
            "gcc",
            &gcc_unions,
            "k25",
            &["p->l = LEV_MID;", "p->f = 1.0f;"],
        ),
        (
            "msvc",
            &msvc_unions,
            "k10",
            &["e.f = 1.0f;", "e.a = i;", "e.b = count;"],
        ),
    ];
    for (image, text, name, expected) in cases {
        let text = text(name);
        for line in expected {
            assert!(
                text.contains(&format!("    {line}\n")),
                "{image} {name}: {line}\n{text}"
            );
        }
    }
}

/// `typed_unnamed`: a PDB calls every parameter without a name `__formal`.
/// The others keep their places, a local variable is not taken for one, and
/// the header does not repeat that name.
#[test]
fn parameters_without_a_name_leave_the_others_in_place() {
    let scratch = fixtures::Scratch::new("types-unnamed");
    let input = scratch.0.join("in");
    for name in ["unnamed", "unnamed-od"] {
        let [dll, pdb] = ["dll", "pdb"]
            .map(|ending| fixture(&format!("../typed_unnamed/{name}.{ending}"), &input));
        let store = scratch.0.join(name);
        let files = [dll.to_str().unwrap(), pdb.to_str().unwrap()];
        let loaded = run(&store, &["types-load", files[0], files[1]]);
        assert_eq!(loaded["status"], "applied", "{loaded}");
        let id = loaded["binary_id"].as_str().unwrap();
        for (function, names) in [
            ("Cell::take", &["this", "", "", "by"][..]),
            ("on_event", &["", "", "code"]),
            ("no_name", &["", ""]),
            ("one_between", &["before", "", "after"]),
            ("every_other", &["one", "", "three", "", "", "six"]),
            ("of_floats", &["", "share", "", "count"]),
            ("inner_name", &["", "width", ""]),
        ] {
            let shown = run(&store, &["decompile", id, function, "--readable"]);
            let text = shown["pseudocode"].as_str().unwrap_or_default();
            let header = (text.lines())
                .find_map(|line| {
                    line.strip_suffix(") {")?
                        .split_once(&format!("{function}("))
                })
                .unwrap_or_else(|| panic!("{name} {function}: {text}"));
            let parameters: Vec<&str> = header.1.split(", ").collect();
            assert_eq!(parameters.len(), names.len(), "{name}: {text}");
            for (parameter, expected) in parameters.iter().zip(names) {
                let last = parameter.rsplit([' ', '*']).next().unwrap();
                // One without a name has its type alone, or its register or
                // place on the stack.
                let own = [
                    "int", "float", "rcx", "rdx", "r8", "r9", "xmm0", "xmm2", "stack_28",
                ];
                match expected.is_empty() {
                    true => assert!(own.contains(&last), "{name}: {parameter} in {text}"),
                    false => assert_eq!(last, *expected, "{name}: {text}"),
                }
            }
        }
    }
}

/// `typed_temps`, the readable view: an object the debug information has no
/// variable for is of the class whose table is stored in it or of the
/// structure the virtual function called takes.
/// A place two classes use has neither type, nor one that later or in another
/// branch is an object whose class no call names.
#[test]
fn an_object_without_a_variable_has_the_type_its_calls_and_tables_say() {
    let scratch = fixtures::Scratch::new("types-temps");
    let [msvc, gcc] = both_images_as(&scratch.0, "temps", true);
    for (image, text) in [("msvc", &msvc), ("gcc", &gcc)] {
        let holds = |name: &str, parts: &[&str]| {
            let text = text(name);
            for part in parts {
                assert!(
                    text.contains(part),
                    "{image} {name}: no `{part}` in\n{text}"
                );
            }
        };
        // The compilers call the constructor of `Filter` alone.
        holds(
            "to_one",
            &["Filter::Filter(", "struct OneFilter ", ".only = id;"],
        );
        holds("to_any", &["struct Filter "]);
        let either = text("to_either");
        for class in ["struct OneFilter ", "struct FarFilter ", ".only", ".reach"] {
            assert!(!either.contains(class), "{image}: `{class}` in\n{either}");
        }
    }
    // g++ calls through a pointer it compares first.
    let ray = msvc("first_thing");
    for part in [
        "struct Ray ",
        ".kind = 5;",
        ".pad = 0;",
        ".straight = 1;",
        ".moves = 0;",
    ] {
        assert!(ray.contains(part), "no `{part}` in\n{ray}");
    }
    // Microsoft x64 returns 12 bytes in memory of the caller, System V in
    // two registers. Both results are in one place, the first of a virtual
    // call inside an expression.
    let points = msvc("spread");
    assert!(points.contains("    struct Point local_28"), "{points}");
    for (image, text) in [("msvc", &msvc), ("gcc", &gcc)] {
        for name in ["above_and_color", "above_or_angles", "above_or_table"] {
            let text = text(name);
            assert!(text.contains(name), "{image} {name}: {text}");
            assert!(!text.contains(".limit"), "{image} {name}: {text}");
        }
    }
}

/// `typed_loads`: a value loaded from a member is of the type the member is
/// declared with, the member of a union the one the bytes are read as, and a
/// computed address in a global array the element. Where the code reads
/// something else, or two arrays have the address, it stays as it was.
#[test]
fn loaded_values_have_the_declared_type() {
    let scratch = fixtures::Scratch::new("types-loads");
    let [msvc, gcc] = both_images_as(&scratch.0, "loads", true);
    let check = |image: &str, text: &TextOf, name: &str, holds: &[&str], never: &[&str]| {
        let text = text(name);
        assert!(
            text.contains(&format!("{name}(")),
            "{image} {name}:\n{text}"
        );
        for holds in holds {
            assert!(
                text.contains(holds),
                "{image} {name}: no `{holds}` in\n{text}"
            );
        }
        for never in never {
            assert!(
                !text.contains(never),
                "{image} {name}: `{never}` in\n{text}"
            );
        }
    };
    for (image, text) in [("msvc", &msvc), ("gcc", &gcc)] {
        for (name, holds, never) in [
            // `(T *)*p`, the first member of a structure.
            (
                "detach_first",
                &["struct Step *v1 = c->first;", "->room", "->flags = "][..],
                &["struct s_", "field_"][..],
            ),
            ("detach", &["struct Step *v1 = r->first;"], &["struct s_"]),
            ("label_length", &["char *v1 = s->label;"], &[]),
            // The source reads other numbers through it, or one variable
            // holds pointers to both.
            ("bytes_as_longs", &["s->bytes"], &["char *v"]),
            ("two_kinds", &["uint8_t*)"], &["int *v", "char *v"]),
            // One place, three members.
            ("value_real", &["v->real"], &["number", "text"]),
            ("value_number", &["v->number"], &["real", "text"]),
            ("set_number", &["v->number = "], &["real", "text"]),
            ("number_as_real", &["v->number"], &["v->real", "text"]),
            // Bytes moved: the first member of that size, as before.
            ("move_value", &["a->number = "], &["real", "text"]),
            // The table of functions is no array of data.
            ("shape_sum", &[], &["void **"]),
            // `g_low[i]` is `g_high[i - 4]`.
            ("low", &["(uint64_t)&g_"], &["g_high[", "g_low["]),
            ("high", &["(uint64_t)&g_"], &["g_high[", "g_low["]),
        ] {
            // MSVC's debug information names what is in a register.
            let variable = match (image, name) {
                ("msvc", "detach_first" | "detach") => "*s = ",
                _ => "*v1 = ",
            };
            let holds: Vec<String> = (holds.iter())
                .map(|part| part.replace("*v1 = ", variable))
                .collect();
            let holds: Vec<&str> = holds.iter().map(String::as_str).collect();
            check(image, text, name, &holds, never);
        }
    }
    check("gcc", &gcc, "set_real", &["v->real = "], &["number"]);
    // Read and written through a pointer to the member.
    check(
        "gcc",
        &gcc,
        "raise_flags",
        // The pointer to it is used up.
        &["v1->flags = "],
        &["(uint32_t)*v2"],
    );
    check("gcc", &gcc, "set_bit", &["b->words[v1] |= "], &[]);
    // `bool &`: the pointer it is, and no address of what it points to.
    for (image, text) in [("msvc", &msvc), ("gcc", &gcc)] {
        check(image, text, "mark", &["bool *v1 = b->changed;"], &["&*"]);
    }
    for (name, holds, never) in [
        ("push", &["g_step = &g_spare_step;"][..], &[][..]),
        ("push_behind", &["s->next = &g_spare_step;"], &[]),
        // The arrays of `int`s behind may be read in such steps too.
        ("rate_factor", &[], &["g_low[", "g_high["]),
        ("set_other", &[], &["g_low[", "g_high["]),
        // Eight bytes before the array.
        ("rate_step", &[], &["g_rates["]),
        // An `int` read as a `float` is not named as one.
        ("rate_step_as_float", &[], &["return /*?*/ g_rates"]),
    ] {
        check("msvc", &msvc, name, holds, never);
    }
}

/// `typed_number_results`: what a function returns as `char *`, `int *` or `float *`
/// is kept in a variable of that type and read through it, also in place of a
/// null: `label ? label : "none"`. A sum with the conditional is one of
/// numbers, and a variable that holds two types stays a number.
#[test]
fn a_result_that_points_to_numbers_has_the_declared_type() {
    let scratch = fixtures::Scratch::new("types-number-results");
    let [msvc, gcc] = both_images_as(&scratch.0, "number_results", true);
    for (image, text) in [("msvc", &msvc), ("gcc", &gcc)] {
        for (name, holds, never) in [
            (
                "show_label",
                &["const char *v1 = label_of(t);", "\"none\""][..],
                &["uint64_t"][..],
            ),
            (
                "show_member",
                &["const char *v1 = t->label;", "\"none\""],
                &["uint64_t"],
            ),
            (
                "label_or_none",
                &["const char *v1 = label_of(t);", "\"none\""],
                &["uint64_t"],
            ),
            (
                "log_or_default",
                &["int *v1 = marks_of(t);", "(int *)&g_marks"],
                &["uint64_t"],
            ),
            (
                "show_twice",
                &["const char *v2 = v1 ", "\"none\""],
                &["uint64_t"],
            ),
            // `v1[2]`, not `v1 + 8`.
            ("third_mark", &["int *v1 = marks_of(t);", "v1[2]"], &["0x"]),
            (
                "second_rate",
                &["float *v1 = rates_of(t);", "v1[3]"],
                &["0xc"],
            ),
            // `char *` or `int *`.
            ("either", &["uint64_t v1;"], &["char *v", "int *v"]),
            ("plain_number", &["uint64_t v1 = number_of(t);"], &["*v"]),
            // The code wraps, `int` does not.
            ("scale_octet", &["(uint32_t)by"], &[]),
        ] {
            let text = text(name);
            // The PDB has the name; the source calls it that.
            let named = match name {
                "show_label" | "show_member" | "label_or_none" => "label",
                "log_or_default" => "marks",
                "plain_number" => "value",
                _ => "v1",
            };
            for holds in holds {
                let holds = match image {
                    "msvc" => &holds.replace("v1", named),
                    _ => *holds,
                };
                assert!(text.contains(holds), "{image} {name}: {holds}:\n{text}");
            }
            for never in never {
                assert!(!text.contains(never), "{image} {name}: {never}:\n{text}");
            }
        }
        // `n` bytes further, not `n` marks.
        let sum = text("add_to_choice");
        assert!(!sum.contains("&g_marks) +"), "{image}:\n{sum}");
        assert!(
            !(sum.contains(": v1) +") || sum.contains(": marks) +"))
                || sum.contains("uint64_t v1")
                || sum.contains("uint64_t marks"),
            "{image}:\n{sum}"
        );
    }
    // An argument of a call through the table.
    let renamed = msvc("rename_sink");
    assert!(
        renamed.contains("const char *label = t->label;") && renamed.contains(": \"none\")"),
        "{renamed}"
    );
    // A virtual function, `int *Marks()`.
    let set = msvc("set_marks");
    assert!(
        set.contains("int *v1 = ") && set.contains("v1[3] = mark + 1;"),
        "{set}"
    );
}

/// `typed_neighbours`: `g_grid[r * 4]` of `float`s right before an array of
/// structures of 16 bytes is no element of that one, and an element of the
/// structures is only named where nothing before or behind them can be read
/// alike, be it of another kind, as large as one element or without a type.
#[test]
fn an_element_is_of_the_array_its_address_lies_in() {
    let scratch = fixtures::Scratch::new("types-neighbours");
    let store = scratch.0.join("store");
    let text = |files: &[String], name: &str| {
        let files: Vec<PathBuf> = (files.iter())
            .map(|file| {
                fixture(
                    &format!("../typed_neighbours/{file}"),
                    &scratch.0.join("in"),
                )
            })
            .collect();
        let mut arguments = vec!["types-load"];
        arguments.extend(files.iter().map(|file| file.to_str().unwrap()));
        let loaded = run(&store, &arguments);
        let id = loaded["binary_id"].as_str().unwrap();
        // The image has no exports.
        let arguments = ["decompile", id, name, "--readable", "--assume-entry"];
        let found = run(&store, &arguments);
        let text = found["pseudocode"]
            .as_str()
            .unwrap_or_else(|| panic!("{files:?} {name}: {found}"))
            .to_owned();
        assert!(
            text.contains(&format!("{name}(")),
            "{files:?} {name}: {text}"
        );
        text
    };
    let of_tasks = ["serial", "state", "title", "state_before", "state_behind"];
    // The functions of each image that read or write the first array, and the
    // names of the other.
    let cases: [(u32, &[&str], &[&str]); 4] = [
        (
            1,
            &["row", "row_loop", "set_row", "row_before", "row_behind"],
            &["g_tasks[", ".serial", ".state", ".title"],
        ),
        (
            2,
            &["third", "set_third", "third_from_end"],
            &["g_pairs[", ".left", ".right"],
        ),
        (
            3,
            &["range_last", "range_last_before"],
            &["g_tasks[", ".serial", ".state", ".title"],
        ),
        (4, &["plain"], &["g_tasks[", ".serial", ".state", ".title"]),
    ];
    for (case, names, never) in cases {
        for files in [
            vec![format!("n{case}.dll"), format!("n{case}.pdb")],
            vec![format!("n{case}.so")],
        ] {
            let first = |name: &str| text(&files, name);
            for name in names {
                let text = first(name);
                for never in never {
                    assert!(!text.contains(never), "{files:?} {name}: {text}");
                }
            }
            // `g_tasks[i]` is named as nothing else.
            let other = ["g_grid[", "g_range[", "g_plain["];
            for name in of_tasks.iter().filter(|_| case != 2) {
                let text = first(name);
                for never in other {
                    assert!(!text.contains(never), "{files:?} {name}: {text}");
                }
            }
        }
    }
    // Numbers alone before and behind: no other array can be meant.
    let files = ["n5.dll", "n5.pdb"].map(str::to_owned);
    for (name, holds) in [
        ("serial", "g_tasks[i].serial"),
        ("state", "g_tasks[i].state"),
        ("title", "g_tasks[i].title"),
    ] {
        let text = text(&files, name);
        assert!(text.contains(holds), "{name}: {text}");
    }
    // The address is that of an element before the array.
    let before = text(&files, "state_before");
    assert!(!before.contains("g_tasks["), "{before}");
}

/// `pair_number`: a member of a two-register result holds the bits of its
/// register (`include/zword.h`), so a number stands in it as its bits: C
/// would convert `1.5` to the integer 1.
#[test]
fn a_number_in_a_two_register_result_is_its_bits() {
    let scratch = fixtures::Scratch::new("types-pair-number");
    let so = fixture("../pair_number/pair.so", &scratch.0);
    let store = scratch.0.join("store");
    for (name, member) in [
        ("fixed_rate", "/*double*/ __double_bits(1.5"),
        ("bounds", "/*double*/ __double_bits(2.5"),
        ("scaled", "/*double*/ __double_bits("),
    ] {
        let found = run(&store, &["decompile", so.to_str().unwrap(), name]);
        let text = found["pseudocode"].as_str().unwrap();
        assert!(text.contains(member), "{name}: {text}");
    }
}

/// `typed_past`: registers a `switch` computed with are still there for a
/// callee declared to take one pointer. The readable view leaves them out and
/// says which; a value set for the call alone stays, and so does all a call
/// of a function folded with one of another prototype passes. The default
/// text leaves out none.
#[test]
fn registers_left_over_from_other_work_are_no_arguments() {
    let scratch = fixtures::Scratch::new("types-past");
    let [dll, pdb] =
        ["dll", "pdb"].map(|end| fixture(&format!("../typed_past/past.{end}"), &scratch.0));
    // An export keeps no evidence of the call sites a line prints.
    for swept in [false, true] {
        let store = scratch.0.join(format!("store{swept}"));
        let loaded = run(
            &store,
            &["types-load", dll.to_str().unwrap(), pdb.to_str().unwrap()],
        );
        let id = loaded["binary_id"].as_str().unwrap();
        if swept {
            let output = scratch.0.join("rows.tsv");
            let output = output.to_str().unwrap();
            run(
                &store,
                &["sweep-export", dll.to_str().unwrap(), "--output", output],
            );
        }
        let text = |name: &str, view: &[&str]| {
            let arguments = [&["decompile", id, name], view].concat();
            run(&store, &arguments)["pseudocode"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let picked = text("picked", &["--readable"]);
        assert!(
            picked.contains("picked(struct Item *i, unsigned int k) {"),
            "{picked}"
        );
        assert!(picked.contains("step(i) "), "{picked}");
        assert!(
            picked.contains("though their code does not show it: step\n"),
            "{picked}"
        );
        // The clause says so of the callee, no mark at the call.
        assert!(!picked.contains("/*~"), "{picked}");
        assert!(!picked.contains("// guesses: "), "{picked}");
        let plain = text("picked", &[]);
        assert!(!plain.contains("code does not show it"), "{plain}");
        assert!(plain.contains("step(i /* rdx=v1, r8=i? */)"), "{plain}");
        let forced = text("forced", &["--readable"]);
        assert!(forced.contains("return step(i, 5) + 1;"), "{forced}");
        let folded = text("folded", &["--readable"]);
        assert!(!folded.contains("code does not show it"), "{folded}");
    }
}

/// `left_values`: the caller's own numbers in registers at a call of `draw`,
/// which has no parameters, are no arguments; 5 and 7, which the source
/// passes it, are shown. The PDB's header holds where nothing but leftovers
/// asked for more parameters.
#[test]
fn a_function_without_parameters_is_passed_what_the_caller_sets_for_it() {
    let scratch = fixtures::Scratch::new("types-left");
    let [dll, pdb] =
        ["dll", "pdb"].map(|end| fixture(&format!("../left_values/left_O2.{end}"), &scratch.0));
    // An export keeps no evidence of the call sites a line prints.
    for swept in [false, true] {
        let store = scratch.0.join(format!("store{swept}"));
        let loaded = run(
            &store,
            &["types-load", dll.to_str().unwrap(), pdb.to_str().unwrap()],
        );
        let id = loaded["binary_id"].as_str().unwrap();
        if swept {
            let output = scratch.0.join("rows.tsv");
            let output = output.to_str().unwrap();
            run(
                &store,
                &["sweep-export", dll.to_str().unwrap(), "--output", output],
            );
        }
        let text = |name: &str| {
            run(&store, &["decompile", id, name, "--readable"])["pseudocode"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let drawn = text("drawn");
        assert!(drawn.contains("return draw() % 0x64;"), "{drawn}");
        assert!(drawn.contains("code does not show it: draw"), "{drawn}");
        let with = text("drawn_with");
        assert!(with.contains("return draw(5, 7) % 0x64;"), "{with}");
        let shaped = text("shaped");
        assert!(
            shaped.contains("shaped(struct Shape *s, int change) {"),
            "{shaped}"
        );
        assert_eq!(shaped.matches("mark(s);").count(), 4, "{shaped}");
    }
}

/// `typed_void`: MSVC leaves the address a function stored last, or the
/// result of the call it ends in, in RAX. The PDB says that the function
/// returns nothing, so that the text returns nothing and leaves no return
/// type open; where a caller reads RAX all the same, the value stays, and so
/// does that of a function that returns it.
#[test]
fn a_function_declared_void_returns_nothing() {
    let scratch = fixtures::Scratch::new("types-void");
    let [dll, pdb] =
        ["dll", "pdb"].map(|end| fixture(&format!("../typed_void/void.{end}"), &scratch.0));
    let store = scratch.0.join("store");
    let loaded = run(
        &store,
        &["types-load", dll.to_str().unwrap(), pdb.to_str().unwrap()],
    );
    let id = loaded["binary_id"].as_str().unwrap();
    for view in [&[][..], &["--readable"]] {
        let text = |name: &str| text(&store, id, name, view);
        for (name, header) in [
            ("enlist", "enlist(void) {"),
            ("drain", "drain(struct Entry *e) {"),
            ("open", "open(void) {"),
        ] {
            let text = text(name);
            assert!(text.contains(header), "{text}");
            assert!(!text.contains("// return type: unknown"), "{text}");
            assert!(
                !text.contains("return /*") && !text.contains("return ("),
                "{text}"
            );
            assert_eq!(
                text.contains("// return type: void"),
                view.is_empty() && name != "open",
                "{text}"
            );
        }
        // Both calls through the object's table are still made, the first
        // to end its path.
        let drain = text("drain");
        assert_eq!(drain.matches("(v1, ").count(), 2, "{drain}");
        assert_eq!(drain.matches("return;").count(), 1, "{drain}");
        for name in ["enter", "newest"] {
            let text = text(name);
            // With the declared pointer type or as a number.
            let bare = text.replace("(uint64_t)", "").replace("(int)", "");
            assert!(bare.contains("return &first;"), "{text}");
        }
    }
}

/// `typed_public`: of the library's functions the PDB has only decorated
/// names. A call takes what the name states, though registers behind it
/// hold values too, and the function's header declares it. Where the name
/// leaves the parameters or the way of the result open, or stands for two
/// functions the linker made one, the call keeps all it may take.
#[test]
fn a_decorated_name_gives_a_prototype() {
    let scratch = fixtures::Scratch::new("types-public");
    let [dll, pdb] =
        ["dll", "pdb"].map(|end| fixture(&format!("../typed_public/public.{end}"), &scratch.0));
    let store = scratch.0.join("store");
    let loaded = run(
        &store,
        &["types-load", dll.to_str().unwrap(), pdb.to_str().unwrap()],
    );
    let id = loaded["binary_id"].as_str().unwrap();
    let calls = |caller: &str, callee: &str| {
        let text = text(&store, id, caller, &["--readable"]);
        let found: Vec<String> = text
            .lines()
            .filter(|line| line.starts_with("    "))
            .filter_map(|line| line.split_once(callee))
            .filter(|(_, rest)| rest.starts_with('('))
            .map(|(_, rest)| rest.split(';').next().unwrap().to_owned())
            .collect();
        assert!(!found.is_empty(), "{text}");
        found
    };
    for (caller, callee, call) in [
        ("use_one", "one", "(7)"),
        ("use_add", "Pool::add", "(p, i)"),
        ("use_count", "Pool::count", "(p)"),
        ("use_trim", "Pool::trim", "(8)"),
        ("use_link", "link", "(i, i, \"ab\", i)"),
        ("use_mode", "mode", "(Fast, done)"),
    ] {
        assert_eq!(calls(caller, callee), [call], "{caller}");
    }
    for (caller, callee, least) in [
        // Variadic; two functions in one; a structure of eight bytes, which
        // RAX or a hidden pointer has; a pointer to a member; `__restrict`;
        // `__vectorcall`.
        ("use_logged", "logged", 1),
        ("use_same_a", "same_a", 1),
        ("use_small", "small", 1),
        ("use_through", "through", 1),
        ("use_copy", "copy", 2),
        ("use_fast", "sub_1800010a0", 1),
        // The flag for the virtual base.
        ("use_joined", "Joined::Joined", 2),
    ] {
        let call = calls(caller, callee).pop().unwrap();
        assert!(call.matches(", ").count() >= least, "{caller}: {call}");
    }
    for view in [&[][..], &["--readable"]] {
        for (name, header) in [
            ("one", "void one(int32_t rcx) {"),
            (
                "Pool::add",
                "void Pool::add(struct Pool *this, struct Item *rdx) {",
            ),
            ("Pool::count", "int Pool::count(const struct Pool *this) {"),
            // Returned through a pointer the caller passes: after `this`,
            // or first.
            (
                "Pool::sizes",
                "struct Large *Pool::sizes(struct Pool *this, struct Large *__return_storage_ptr, \
                 int32_t r8) {",
            ),
            (
                "large",
                "struct Large *large(struct Large *__return_storage_ptr, int32_t rdx) {",
            ),
        ] {
            let text = text(&store, id, name, view);
            assert!(text.contains(header), "{text}");
        }
        // Whether eight bytes come back in RAX its class decides.
        let small = text(&store, id, "small", view);
        assert!(!small.contains("struct Small"), "{small}");
        // Another name of the same code may have other parameters.
        let text = text(&store, id, "same_a", view);
        assert!(!text.contains("void same_a("), "{text}");
    }
}

/// `typed_public`, `bases`: a function that overrides one of a second base
/// or of a virtual one is called with the address of that base in the
/// object. Its decorated name gives its class, not that: `this` has no
/// class unless the class has one table, and the name's other types stay.
#[test]
fn a_virtual_members_name_does_not_type_this() {
    let scratch = fixtures::Scratch::new("types-public-bases");
    let [dll, pdb] =
        ["dll", "pdb"].map(|end| fixture(&format!("../typed_public/bases.{end}"), &scratch.0));
    let store = scratch.0.join("store");
    let loaded = run(
        &store,
        &["types-load", dll.to_str().unwrap(), pdb.to_str().unwrap()],
    );
    let id = loaded["binary_id"].as_str().unwrap();
    for view in [&[][..], &["--readable"]] {
        for (name, header) in [
            ("Both::right", "int Both::right(void *this, "),
            ("Both::set", "void Both::set(void *this, "),
            ("Below::set", "void Below::set(void *this, "),
            ("Shared::set", "void Shared::set(void *this, "),
        ] {
            let text = text(&store, id, name, view);
            assert!(text.contains(header), "{text}");
            // The members of `Both` are not at these offsets.
            for member in ["a0", "a1", "p0", "p1", "d0", "d1", "e0", "s0"] {
                assert!(!text.contains(&format!("->{member}")), "{text}");
            }
        }
        for (name, header, members) in [
            // Not virtual.
            (
                "Both::plain",
                "int Both::plain(struct Both *this, ",
                ["this->a0", "this->p0"],
            ),
            // Virtual, with one table.
            (
                "Only::left",
                "int Only::left(struct Only *this, ",
                ["this->a1", "this->o0"],
            ),
        ] {
            let text = text(&store, id, name, view);
            assert!(text.contains(header), "{text}");
            assert!(members.iter().all(|member| text.contains(member)), "{text}");
        }
        for (caller, call) in [
            ("use_right", "Both::right(&both->__base_1, 3)"),
            ("use_set", "Both::set(&both->__base_1, 4)"),
            ("use_below", "Below::set(&below->__base_0.__base_1, 8)"),
            ("use_left", "Only::left(only, 6)"),
        ] {
            let text = text(&store, id, caller, view);
            assert!(text.contains(call), "{text}");
        }
    }
}

/// `typed_given`: `bare` and `bare_step` have no prototype of their own, but
/// a call types their parameter: the header declares what the body reads.
#[test]
fn a_parameter_a_call_types_is_declared_so() {
    let scratch = fixtures::Scratch::new("types-bare");
    let [msvc, gcc] = both_images(&scratch.0, "given");
    for (text, names) in [
        (&msvc, ["0x180001170", "0x1800011a0"]),
        (&gcc, ["bare", "bare_step"]),
    ] {
        for name in names {
            let text = text(name);
            let header = text.lines().find(|line| line.ends_with(") {")).unwrap();
            let reads = text.contains("->kind") || text.contains("->parts");
            assert_eq!(header.contains("struct Item *r"), reads, "{name}:\n{text}");
        }
    }
}

/// `typed_refs`: C takes a sum that starts at a pointer as one that stays in
/// its object, which is never null; one the code tests or compares as a
/// number is computed as one.
#[test]
fn a_sum_that_is_a_number_is_computed_as_one() {
    let scratch = fixtures::Scratch::new("types-sums");
    let [msvc, gcc] = both_images(&scratch.0, "refs");
    for text in [&msvc, &gcc] {
        for (name, pointer) in [
            ("sum_set", "p"),
            ("sum_three", "end"),
            ("below", "p"),
            ("low_bits", "p"),
            ("eighth", "p"),
        ] {
            let text = text(name);
            let line = text
                .lines()
                .find(|line| line.starts_with("    return"))
                .unwrap();
            assert!(line.contains(&format!("(uint64_t){pointer}")), "{text}");
        }
        assert!(text("is_set").contains("return p != 0;"));
        assert!(text("further").contains("return p + n;"));
        let left = text("span_left");
        assert!(left.contains("(uint64_t)n->cur"), "{left}");
    }
    let between = gcc("between");
    assert!(
        between.contains("(uint64_t)end - (uint64_t)cur"),
        "{between}"
    );
    let left = msvc("span_left");
    assert!(left.contains("(uint64_t)s->end != 0;"), "{left}");
    let left = gcc("span_left");
    assert!(
        left.contains("uint64_t v1 = (uint64_t)s->end + 3;"),
        "{left}"
    );
}

/// `note` returns nothing and leaves RAX alone, and its callers keep a value
/// there over the call (fixtures `kept_result` and `lost_result`). The code of
/// `note` proves it, so the text shows that value and is complete with the
/// types and without. In `call.so` the callee writes XMM0, where its result may
/// be: the text returns what that call does, which only the prototypes
/// contradict, and is partial with the types. A row of `sweep-export` says so
/// as `decompile` does, in its status, its metadata and its first line, and
/// without the types neither does.
#[test]
fn an_exported_row_has_the_status_decompile_gives_the_function() {
    // By the source: `reset`, `plain` and `says` keep `p`, `kept` its result; MSVC
    // inlined `note` into `kept`. `done` keeps nothing.
    // Its address, and whether its text with the types is partial.
    type Function = (u64, bool);
    let images: [(&str, &str, &[Function]); 8] = [
        // -g1: every function is `void name(void)`. `kept` says that its
        // return type is unknown.
        (
            "kept_result/lines.so",
            "",
            &[
                (0x1010, false),
                (0x1030, false),
                (0x1050, false),
                (0x1070, false),
                (0x1090, false),
            ],
        ),
        // `after_note` and `after_pair` call functions with old-style
        // definitions, `void (void)` in the PDB, `after_typed` one with a
        // prototype. All keep `p`; `done` keeps nothing.
        (
            "kept_result/old.dll",
            "kept_result/old.pdb",
            &[
                (0x1_8000_1050, false),
                (0x1_8000_1070, false),
                (0x1_8000_1090, false),
                (0x1_8000_10b0, false),
            ],
        ),
        (
            "kept_result/kept.so",
            "",
            &[
                (0x1010, false),
                (0x1030, false),
                (0x1050, false),
                (0x1070, false),
                (0x1090, false),
            ],
        ),
        (
            "kept_result/call.so",
            "",
            &[(0x1030, true), (0x1040, true), (0x1060, false)],
        ),
        (
            "kept_result/kept.dll",
            "kept_result/kept.pdb",
            &[
                (0x1_8000_1010, false),
                (0x1_8000_1030, false),
                (0x1_8000_1050, false),
                (0x1_8000_1070, false),
                (0x1_8000_1090, false),
            ],
        ),
        // Every `keep_...` returns what it read before the call, and the
        // text shows it, saved or kept in RAX over a callee that leaves RAX
        // alone. `after_...` returns
        // what its callee left, which is no value of its own where the
        // callee is known to write RAX.
        (
            "lost_result/lost.so",
            "",
            &[
                (0x10e0, true),  // after_note
                (0x10f0, false), // after_cold
                (0x1100, false), // after_outer
                (0x1110, false), // after_through
                (0x1130, false), // keep_note
                (0x1150, false), // keep_spin: in RDX, which GCC moves to RAX
                (0x1170, false), // keep_pool
                (0x1180, false), // keep_cold
                (0x11a0, false), // keep_outer
                (0x11c0, false), // keep_through
                (0x11e0, false), // keep_early
                (0x1200, false), // keep_half
                (0x1220, false), // keep_unused
            ],
        ),
        // `long after_double(double x)` leaves a `double` in XMM0 and nothing
        // in RAX; `double twice(double x)` returns it.
        (
            "lost_result/float.so",
            "",
            &[(0x1000, true), (0x1010, false)],
        ),
        // MSVC ends most of them in a jump to the callee. The text of a jump
        // to `note` has its code. `cold` has no unwind record that says
        // where it ends, so what it writes is not counted.
        (
            "lost_result/lost.dll",
            "lost_result/lost.pdb",
            &[
                (0x1_8000_10c0, false), // after_note
                (0x1_8000_10d0, true),  // after_cold
                (0x1_8000_10e0, true),  // after_outer
                (0x1_8000_10f0, false), // after_through
                (0x1_8000_1100, false), // keep_note
                (0x1_8000_1120, false), // keep_spin
                (0x1_8000_1130, false), // keep_pool
                (0x1_8000_1140, false), // keep_cold
                (0x1_8000_1160, false), // keep_outer
                (0x1_8000_1180, false), // keep_through
                (0x1_8000_11a0, false), // keep_early
                (0x1_8000_11c0, false), // keep_half
                (0x1_8000_11e0, false), // keep_unused
            ],
        ),
    ];
    for (file, debug, functions) in images {
        let scratch = fixtures::Scratch::new(&format!("types-{}", file.replace('/', "-")));
        let input = scratch.0.join("in");
        let path = fixture(&format!("../{file}"), &input);
        let path = path.to_str().unwrap();
        let store = scratch.0.join("store");
        let mut load = vec!["types-load".to_owned(), path.to_owned()];
        if !debug.is_empty() {
            let debug = fixture(&format!("../{debug}"), &input);
            load.push(debug.to_str().unwrap().to_owned());
        }
        run(&store, &load.iter().map(String::as_str).collect::<Vec<_>>());
        for view in ["", "--readable", "--no-types"] {
            let options: Vec<&str> = Some(view)
                .filter(|view| !view.is_empty())
                .into_iter()
                .collect();
            let output = scratch.0.join(format!("rows{view}.tsv"));
            let mut args = vec!["sweep-export", path, "--output", output.to_str().unwrap()];
            args.extend(&options);
            let summary = run(&store, &args);
            let rows = std::fs::read_to_string(&output).unwrap();
            let typed = view != "--no-types";
            let expected = functions.iter().filter(|(_, partial)| *partial).count();
            assert_eq!(
                summary["partial_under_types"],
                if typed { expected } else { 0 },
                "{file} {view}: {summary}"
            );
            for &(address, partial) in functions {
                let row: Vec<&str> = rows
                    .lines()
                    .find(|row| row.starts_with(&format!("{address:#x}\t")))
                    .unwrap_or_else(|| panic!("no row {address:#x}"))
                    .split('\t')
                    .collect();
                let details: Value = serde_json::from_str(row[3]).unwrap();
                let text = {
                    use base64::Engine;
                    let bytes = base64::engine::general_purpose::STANDARD.decode(row[2]);
                    String::from_utf8(bytes.unwrap()).unwrap()
                };
                let mut args = vec!["decompile", path];
                let entry = format!("{address:#x}");
                args.push(&entry);
                args.extend(&options);
                let shown = run(&store, &args);
                let status = if partial && typed {
                    "partial"
                } else {
                    "complete"
                };
                let at = format!("{file} {view} {entry}: {details}\n{text}\n{shown}");
                assert_eq!(shown["status"], status, "{at}");
                assert_eq!(shown["decompilation"]["status"], status, "{at}");
                assert_eq!(row[1], status, "{at}");
                // Also a page past the last line.
                let end = details["line_count"].to_string();
                args.extend(["--offset", &end]);
                let page = run(&store, &args);
                assert_eq!(page["pseudocode"], "", "{at}");
                assert_eq!(page["status"], status, "{at}: {page}");
                assert_eq!(details["status"], status, "{at}");
                assert_eq!(details["sweep_status"], status, "{at}");
                assert_eq!(
                    details["partial_under_types"].is_string(),
                    partial && typed,
                    "{at}"
                );
                assert_eq!(text.starts_with("// partial: "), partial && typed, "{at}");
            }
        }
    }
}

/// CVTSS2SI and CVTSD2SI round as MXCSR says when they run, so the text keeps
/// each where the instruction stands among the calls that change the mode, and
/// their operand is the `float` or `double` the prototype declares, as is every
/// other parameter of the fixture, whole register or not.
#[test]
fn a_rounding_conversion_stays_between_the_calls_around_it() {
    const X: &str = "(uint32_t)_mm_cvtss_si32(_mm_set_ss(x))";
    const D: &str = "(uint32_t)_mm_cvtsd_si32(_mm_set_sd(x))";
    const UP: &str = "set_mode(0x5f80)";
    const NEAR: &str = "set_mode(0x1f80)";
    // By the source: the parameters, and what comes one after the other. GCC
    // rounds once in `round_twice` and MSVC, under /fp:strict, twice.
    let functions: &[(&str, &str, &[&str])] = &[
        ("round_then_set", "(float x)", &[X, UP, "return"]),
        (
            "round_up",
            "(float x)",
            &[UP, "_mm_cvtss_si32(", NEAR, "return"],
        ),
        ("round_maybe", "(double x, int k)", &[D, UP, "return"]),
        (
            "round_load",
            "(const float *p)",
            &["(uint32_t)_mm_cvtss_si32(_mm_set_ss(p[3]))", UP, "return"],
        ),
        ("round_twice", "(float x)", &[X, UP, NEAR, "return"]),
        ("round_inline", "(float x)", &[X, "0x5f80", "return"]),
        ("float_param", "(float x)", &[X]),
        ("double_param", "(int k, double x)", &[D, " + "]),
        ("float_twice", "(float x)", &[X, "return x - (float)"]),
        ("truncated", "(float x)", &["(int32_t)x"]),
        (
            "float_sum",
            "(float x)",
            &["_mm_cvtss_si32(_mm_set_ss(x + x))"],
        ),
        ("spread", "(float *o, float x)", &[]),
        ("spread_d", "(double *o, double x)", &[]),
        ("shifted", "(float x)", &["<< 1"]),
        ("signs", "(int *o, float x)", &["31"]),
        ("quads", "(long long", &["1"]),
    ];
    for (file, debug) in [("rounding.so", ""), ("rounding.dll", "rounding.pdb")] {
        let scratch = fixtures::Scratch::new(&format!("types-{file}"));
        let input = scratch.0.join("in");
        let path = fixture(&format!("../rounding_mode/{file}"), &input);
        let path = path.to_str().unwrap();
        let store = scratch.0.join("store");
        let mut load = vec!["types-load".to_owned(), path.to_owned()];
        if !debug.is_empty() {
            let debug = fixture(&format!("../rounding_mode/{debug}"), &input);
            load.push(debug.to_str().unwrap().to_owned());
        }
        run(&store, &load.iter().map(String::as_str).collect::<Vec<_>>());
        for view in ["", "--readable"] {
            for &(name, parameters, order) in functions {
                let mut args = vec!["decompile", path, name];
                args.extend(Some(view).filter(|view| !view.is_empty()));
                let shown = run(&store, &args);
                let text = shown["pseudocode"].as_str().unwrap();
                let start = text
                    .find(&format!("{name}{parameters}"))
                    .unwrap_or_else(|| panic!("{file} {name}: {text}"));
                let mut rest = &text[start..];
                assert!(
                    !rest.contains("__m128 x") && !rest.contains("__m128d x"),
                    "{text}"
                );
                for part in order {
                    let at = rest
                        .find(part)
                        .unwrap_or_else(|| panic!("{file} {name}, `{part}`: {text}"));
                    rest = &rest[at + part.len()..];
                }
                // CVTSI2SS reads a signed integer, which a `uint32_t` of the
                // same bits is not.
                if name == "float_twice" {
                    assert!(
                        text.contains("(float)(int32_t)v1")
                            || text.contains("int32_t v1 = ")
                                && !text.contains("uint32_t v1 = ")
                                && text.contains("- (float)v1"),
                        "{file}: {text}"
                    );
                }
                // The conversion is printed once per instruction.
                let twice = name == "round_twice" && file == "rounding.dll";
                let rounds = text.matches("_mm_cvts").count();
                if order.iter().any(|part| part.contains("_mm_cvts")) {
                    assert_eq!(rounds, if twice { 2 } else { 1 }, "{file} {name}: {text}");
                }
            }
        }
        // Without the types the parameter is the lane that is read.
        for (name, header) in [
            ("float_param", "(float xmm0)"),
            ("float_sum", "(float xmm0)"),
        ] {
            let shown = run(&store, &["decompile", path, name, "--no-types"]);
            let text = shown["pseudocode"].as_str().unwrap();
            assert!(text.contains(header), "{file} {name}: {text}");
        }
    }
}

/// `typed_taken`: a virtual function takes what its class declares, so an
/// integer declared so is given to it bare. What changes the number stays,
/// and so does every conversion where two functions of the name take
/// different things, or it takes any number of arguments.
#[test]
fn an_integer_goes_to_a_virtual_function_as_it_is_declared() {
    let scratch = fixtures::Scratch::new("types-taken");
    let [msvc, gcc] = both_images_as(&scratch.0, "taken", true);
    for text in [&msvc, &gcc] {
        for (name, holds) in [
            ("a0", "->set(m, m->count)"),
            ("a1", ", o->count)"),
            ("a2", "->set(c, c->hour)"),
            ("a3", "->set(m, k"),
            ("a4", "->mix(m, m->count, m->flags, m->big, "),
            // `wide((unsigned)m->count)` is another number than `m->count`.
            ("b0", "->wide(m, (uint32_t)m->count)"),
            ("b1", "->wide(m, m->count)"),
            ("b2", "->pick(m, (uint32_t)m->count)"),
            ("b4", "->only(m, (uint32_t)m->count)"),
            ("b5", ", (uint32_t)m->count"),
            ("b6", "->set(m, m->small)"),
            ("b7", "->set(m, *(uint16_t*)&m->count)"),
        ] {
            let text = text(name).replace(" /* arguments inferred */", "");
            assert!(text.contains(holds), "{name}: no `{holds}` in\n{text}");
        }
    }
}

/// A call through the table an object begins with, by the classes' own
/// declarations: which function of the class has the entry, and what the
/// prototype says of what is passed and returned.
#[test]
fn a_virtual_call_names_the_function_of_the_table() {
    let scratch = fixtures::Scratch::new("types-virtuals");
    let [msvc, gcc] = both_images(&scratch.0, "virtuals");
    for (image, text) in [("msvc", &msvc), ("gcc", &gcc)] {
        for (name, holds) in [
            ("call_area", "s->__vftable->area("),
            ("call_move", "v1->__vftable->move(v1, &h->spot, 3)"),
            ("call_next", "s->__vftable->next("),
            ("call_set", "s->__vftable->set(s, 7)"),
            // The result is a pointer to a class.
            ("next_sum", "struct Shape *v1 = "),
            ("next_sum", "v1->at.y"),
            ("square_area", "s->__vftable->area(s, 2)"),
            ("square_next", "s->__vftable->next("),
            // The table of the base goes on in the class.
            ("square_side", "s->__vftable->side(s, &h->spot)"),
            ("square_move", "s->__vftable->move(s, &h->spot, 1)"),
            // The first base has no table.
            ("tagged_kind", "t->__vftable->kind(t, &h->spot)"),
            ("both_both", "__vftable->both(v1, &h->spot"),
            ("label_words", "l->__vftable->words(l, &h->spot)"),
            ("far_reach", "f->__vftable->reach(f, &h->spot)"),
            ("far_reach", "f->far"),
            // The table is of the one, the object passed the other.
            ("other_table", "s->__vftable->area(t, 2"),
        ] {
            let text = text(name);
            assert!(
                text.contains(holds),
                "{image} {name}: no `{holds}` in\n{text}"
            );
        }
        // A table of functions that is no class's.
        let text = text("table_call");
        assert!(!text.contains("__vftable"), "{image}: {text}");
    }
    let scratch = fixtures::Scratch::new("types-virtuals-readable");
    let [readable, _] = both_images_as(&scratch.0, "virtuals", true);
    // `?` for what the function was called with: the prototype says how much
    // of it is passed. The other ABI's callee is not looked at.
    for (name, holds) in [
        ("call_area", "s->__vftable->area(s, unit)"),
        ("call_next", "s->__vftable->next(s)"),
        ("next_sum", "s->__vftable->next(s)"),
        ("square_next", "s->__vftable->next(s)"),
        ("square_area", "s->__vftable->area(s, 2)"),
    ] {
        let text = readable(name);
        assert!(text.contains(holds), "{name}: no `{holds}` in\n{text}");
        assert!(!text.contains("/*~"), "{text}");
    }
    let text = readable("call_next");
    assert!(text.contains("code does not show it: next"), "{text}");
    // The destructor's entry is the compiler's own function, which takes
    // more than the source says. The other ABI has two.
    let text = msvc("destroy");
    assert!(text.contains("s->__vftable->__vecDelDtor(s, 0)"), "{text}");
    let text = gcc("destroy");
    assert!(!text.contains("__vftable"), "{text}");
    // The classes MSVC gives no place for an override: it calls it through
    // the base that brings the function, the second one's table included.
    let words = gcc("both_words");
    assert!(
        words.contains("v1->__vftable->words(v1, &h->spot"),
        "{words}"
    );
    // An override's own result.
    let length = gcc("next_length");
    assert!(length.contains("struct Square *v1 = "), "{length}");
    assert!(length.contains("v1->length"), "{length}");
    let length = msvc("next_length");
    assert!(!length.contains("struct Shape *v1"), "{length}");
}

/// The text of each function of `typed_names` has what is held against it
/// first and nothing of the rest, comments left out.
fn names_hold(image: &str, text: &TextOf, cases: &[(&str, &str, &[&str])]) {
    for (name, holds, never) in cases {
        let text = text(name);
        let body = text.split_once("{\n").map_or("", |(_, body)| body);
        assert!(
            body.contains(holds),
            "{image} {name}: no `{holds}` in\n{text}"
        );
        for never in *never {
            assert!(
                !body.contains(never),
                "{image} {name}: `{never}` in\n{text}"
            );
        }
    }
}

/// `typed_names`: a function has the name of the entry in the table that is
/// read. The PDB gives the destructor that the compiler adds for a second
/// base a place too, which is one of the second table.
#[test]
fn an_entry_of_another_table_names_no_function() {
    let scratch = fixtures::Scratch::new("types-names-tables");
    let [msvc, gcc] = both_images(&scratch.0, "names");
    for (image, text) in [("msvc", &msvc), ("gcc", &gcc)] {
        names_hold(
            image,
            text,
            &[
                ("implicit_second", "a->__vftable->second(a, 3)", &[]),
                ("declared_second", "a->__vftable->second(a, 3)", &[]),
                ("later_first", "a->__vftable->first(a, 3)", &[]),
                ("later_later", "a->__vftable->later(a, 3)", &[]),
            ],
        );
    }
}

/// `typed_names`: the table was read before the object is the next one, so
/// the function called is not that of the object passed.
#[test]
fn a_table_read_before_the_object_changes_names_nothing() {
    let scratch = fixtures::Scratch::new("types-names-object");
    let [msvc, gcc] = both_images(&scratch.0, "names");
    for (image, text) in [("msvc", &msvc), ("gcc", &gcc)] {
        names_hold(image, text, &[("old_table", "[2])(", &["visit"])]);
    }
    // The object is the same one, but the call before may have written it.
    names_hold("msvc", &msvc, &[("same_table", "[2])(node, ", &["visit"])]);
}

/// `typed_names`: `p->id` is a base's member only where nothing nearer has
/// the name. DWARF does not say that: g++ leaves out what is not used.
#[test]
fn a_hidden_member_of_a_base_keeps_the_base() {
    let scratch = fixtures::Scratch::new("types-names-hidden");
    let [msvc, gcc] = both_images(&scratch.0, "names");
    for (image, text) in [("msvc", &msvc), ("gcc", &gcc)] {
        names_hold(
            image,
            text,
            &[
                ("counted_id", "p->__base_0.id", &["p->id"]),
                ("below_id", "p->__base_0.__base_0.id = ", &["p->id"]),
                ("listed_id", "p->__base_0.id", &["p->id"]),
                ("named_id", "p->__base_0.id", &["p->id"]),
                ("asked_id", "p->__base_0.id", &["p->id"]),
                ("typed_id", "p->__base_0.id", &["p->id"]),
            ],
        );
    }
    names_hold(
        "msvc",
        &msvc,
        &[
            ("plain_id", "p->id", &["__base_0"]),
            ("counted_far", "p->far", &["__base_0"]),
        ],
    );
    names_hold("gcc", &gcc, &[("plain_id", "p->__base_0.id", &[])]);
}

/// `typed_names`: the 0 stored into an integer comes from the register that
/// is cleared to convert to a floating-point number: `0.0f` does not say
/// that a `float` is stored.
#[test]
fn a_stored_zero_is_of_no_kind() {
    let scratch = fixtures::Scratch::new("types-names-zero");
    let [msvc, gcc] = both_images(&scratch.0, "names");
    for (image, text) in [("msvc", &msvc), ("gcc", &gcc)] {
        names_hold(
            image,
            text,
            &[
                ("clear_count", "m->at[j]", &["left"]),
                ("clear_two", "m->at[j]", &["left"]),
            ],
        );
    }
}

/// `typed_names`: the array is the one the values the index has lie in, not
/// the one the constant is the start of, and has members of the kind read.
#[test]
fn an_index_outside_an_array_does_not_name_it() {
    let scratch = fixtures::Scratch::new("types-names-ranges");
    let [msvc, gcc] = both_images(&scratch.0, "names");
    for (image, text) in [("msvc", &msvc), ("gcc", &gcc)] {
        names_hold(
            image,
            text,
            &[
                ("high_guarded", "h->high[", &["low"]),
                ("low_guarded", "h->low[", &["high"]),
                // `high[i - 8]` is the same address.
                ("low_any", "return ", &["low", "high"]),
                ("high_loop", "h->high[", &["low"]),
                ("spot_y", "return ", &["rows", "last", "spots"]),
                ("last_c", "return ", &["rows", "spots", "last"]),
                ("spot_w", "k->spots[", &[]),
            ],
        );
    }
}

/// `typed_hooks`: a call or a store through another pointer may write the
/// table of the object after it was read, as hooks do. The function called
/// is one of the table that was read.
#[test]
fn a_table_that_may_be_written_since_names_nothing() {
    let scratch = fixtures::Scratch::new("types-hooks-tables");
    let [msvc, gcc] = both_images(&scratch.0, "hooks");
    for (image, text) in [("msvc", &msvc), ("gcc", &gcc)] {
        names_hold(
            image,
            text,
            &[
                ("after_call", "[1])(", &["__vftable->", "scale"]),
                ("after_store", "[1])(", &["__vftable->", "scale"]),
                ("after_one_way", "[1])(", &["__vftable->", "scale"]),
                ("in_loop", "[1])(", &["__vftable->", "scale"]),
                ("as_argument", "(shape, v2)", &["__vftable->", "scale"]),
                ("plain_call", "shape->__vftable->scale(", &[]),
            ],
        );
    }
}

/// `typed_hooks`: an index that is not proven to lie in the array names
/// none where another one has such members.
#[test]
fn an_index_of_no_proven_array_names_none() {
    let scratch = fixtures::Scratch::new("types-hooks-arrays");
    let [msvc, gcc] = both_images(&scratch.0, "hooks");
    for (image, text) in [("msvc", &msvc), ("gcc", &gcc)] {
        names_hold(
            image,
            text,
            &[
                ("by_switch", "look(", &["low"]),
                ("by_mask", "look(", &["low"]),
                ("by_byte", "look(", &["low"]),
                ("by_memory", "look(", &["low"]),
                ("by_nothing", "return ", &["low", "high"]),
                ("by_low_mask", "h->low[", &["high"]),
                ("alone", "a->low[", &["high"]),
            ],
        );
    }
}

/// `typed_hooks`: C takes no pointer as an index.
#[test]
fn an_index_is_no_pointer() {
    let scratch = fixtures::Scratch::new("types-hooks-index");
    let [msvc, gcc] = both_images(&scratch.0, "hooks");
    for (image, text) in [("msvc", &msvc), ("gcc", &gcc)] {
        names_hold(
            image,
            text,
            &[
                ("clear_cell", "g->cells[", &["*)k"]),
                ("read_cell", "g->cells[", &["*)k"]),
            ],
        );
    }
}

/// The text of `function` of `image` (`given_names`) with its types loaded.
fn typed_text(image: &str, function: &str) -> String {
    let scratch = fixtures::Scratch::new(&format!("types-names-{image}-{function}"));
    let so = fixture(&format!("../given_names/{image}"), &scratch.0);
    let store = scratch.0.join("store");
    let so = so.to_str().unwrap();
    run(&store, &["types-load", so]);
    let found = run(&store, &["decompile", so, function]);
    assert_eq!(found["status"], "complete", "{found}");
    found["pseudocode"].as_str().unwrap().to_owned()
}

/// `loops` has three variables `i`, each of a loop of its own. The text
/// declares its variables at the start, so each needs a name.
#[test]
fn variables_of_one_name_in_several_scopes_get_names_of_their_own() {
    let text = typed_text("names_plain.so", "loops");
    let declared: Vec<&str> = text
        .lines()
        .find_map(|line| line.trim().strip_prefix("uint32_t "))
        .unwrap_or_else(|| panic!("{text}"))
        .trim_end_matches(';')
        .split(", ")
        .collect();
    for name in ["s", "i", "i_2", "i_3"] {
        let count = declared.iter().filter(|other| **other == name).count();
        assert_eq!(count, 1, "{name}: {text}");
    }
    // Each loop counts its own.
    for step in ["i = i + 1;", "i_2 = i_2 - 1;", "i_3 = i_3 + 2;"] {
        assert!(text.contains(step), "{step}: {text}");
    }
    // A variable `count` in a function that calls `count`.
    let text = typed_text("shadow_plain.so", "looped");
    assert!(text.contains(" = count("), "{text}");
    for line in ["count_2 = count_2 + count_2 * i;", "seen = count_2;"] {
        assert!(text.contains(line), "{line}: {text}");
    }
    assert!(!text.contains(" count = "), "{text}");
}

/// The parameters of `named` are called `v1` and `v2`, as the text numbers
/// the results of its calls: the parameters keep their names.
#[test]
fn a_parameter_does_not_take_the_name_of_a_value() {
    let text = typed_text("names_fast.so", "named");
    assert!(text.contains("int named(int v1, int v2) {"), "{text}");
    for name in ["v101", "v102"] {
        assert_eq!(
            text.matches(&format!(" {name} = loops(")).count(),
            1,
            "{text}"
        );
    }
    let last = text
        .lines()
        .find(|line| line.trim_start().starts_with("return "))
        .unwrap();
    // `r * q + z + v1`: the parameter, not `r`.
    assert!(
        last.trim_end_matches(';').ends_with("(uint32_t)v1"),
        "{text}"
    );
    // Nothing else is renamed.
    let text = typed_text("names_plain.so", "hides");
    assert!(text.contains("int s = loops("), "{text}");
    assert!(text.contains("seen = s + 4;"), "{text}");
    assert!(text.contains("int hides(int a) {"), "{text}");
}

/// GCC calls a copy of `part` made for the constants 3 and 5, which takes `c`
/// alone; `source` calls `part` itself.
#[test]
fn a_call_of_a_compilers_copy_does_not_name_the_function() {
    let text = typed_text("names_fast.so", "copied");
    assert!(text.contains("part_constprop_0("), "{text}");
    let text = typed_text("names_fast.so", "source");
    assert!(text.contains("part(a, b, c)"), "{text}");
}

/// `-g1` describes functions by name and line alone: `handed` and `after`
/// return numbers, `pick` nothing, and nothing says so. `-g1 -gdwarf-5` has
/// every type.
#[test]
fn debug_information_without_types_states_no_result() {
    let text = typed_text("lines.so", "handed");
    assert!(!text.contains("void handed("), "{text}");
    assert!(text.contains("return lone("), "{text}");
    let text = typed_text("lines.so", "after");
    assert!(text.contains("return handed("), "{text}");
    let text = typed_text("lines.so", "pick");
    assert!(!text.contains("prototype"), "{text}");
    for (name, header) in [
        ("reset", "void reset(struct item *i) {"),
        ("nothing", "void nothing(void) {"),
        ("pick", "void pick(struct item *i, int k) {"),
        ("caller", "long int caller(struct item *i) {"),
    ] {
        let text = typed_text("raised.so", name);
        assert!(text.lines().any(|line| line == header), "{name}: {text}");
    }
}

/// The text of `function` of `image` (`parked_names`), with its debug
/// information loaded where `typed`.
fn parked_text(image: &str, function: &str, typed: bool, more: &[&str]) -> String {
    let kind = more.concat();
    let scratch = fixtures::Scratch::new(&format!("types-parked-{image}-{function}-{typed}{kind}"));
    let input = scratch.0.join("in");
    let image = fixture(&format!("../parked_names/{image}"), &input);
    let store = scratch.0.join("store");
    if typed {
        let mut arguments = vec!["types-load", image.to_str().unwrap()];
        let pdb = image.with_extension("pdb");
        if image.extension().is_some_and(|ending| ending == "dll") {
            let name = pdb.file_name().unwrap().to_str().unwrap();
            fixture(&format!("../parked_names/{name}"), &input);
            arguments.push(pdb.to_str().unwrap());
        }
        assert_eq!(run(&store, &arguments)["status"], "applied");
    }
    let mut arguments = vec!["decompile", image.to_str().unwrap(), function];
    arguments.extend(more);
    let found = run(&store, &arguments);
    found["pseudocode"]
        .as_str()
        .unwrap_or_else(|| panic!("{found}"))
        .to_owned()
}

/// A program calls a function, a structure, a union, an enumerator or a
/// global as the text calls a value (`v3`). The variable's name goes to the
/// value alone, or the text stays without it.
#[test]
fn a_variables_name_goes_to_no_function_type_or_global_called_as_its_value() {
    let scratch = fixtures::Scratch::new("types-parked-words");
    let input = scratch.0.join("in");
    let words = |name: &str| fixture(&format!("../parked_words/{name}"), &input);
    let debug = words("stripped.debug");
    for (image, debug) in [
        (words("words.so"), None),
        (words("stripped.so"), Some(debug)),
    ] {
        let store = scratch.0.join(image.file_stem().unwrap());
        let mut arguments = vec!["types-load", image.to_str().unwrap()];
        arguments.extend(debug.as_ref().map(|path| path.to_str().unwrap()));
        assert_eq!(run(&store, &arguments)["status"], "applied");
        for more in [None, Some("--readable")] {
            for (function, there, never) in [
                (
                    "function",
                    &["int first = v3(", "int second = work("][..],
                    &["third("][..],
                ),
                ("structure", &["struct v1 *item = get("], &["struct alpha"]),
                (
                    "variant",
                    &["int alpha = work(", "union v2 *"],
                    &["union beta"],
                ),
                ("enumerator", &["int one = work("], &["== chosen"]),
                (
                    "global",
                    &["int one = work("],
                    &["five + five", "uint32_t five"],
                ),
            ] {
                let mut arguments = vec!["decompile", image.to_str().unwrap(), function];
                arguments.extend(more);
                let found = run(&store, &arguments);
                let text = found["pseudocode"].as_str().unwrap();
                for part in there {
                    assert!(text.contains(part), "{function}, {part}: {text}");
                }
                for part in never {
                    assert!(!text.contains(part), "{function}, {part}: {text}");
                }
            }
        }
    }
}

/// Without optimisation GCC stores every variable in its slot and loads it at
/// each use. The text has the value instead, which takes the variable's name
/// and type; what depends on the sign is computed as the code does.
#[test]
fn a_value_kept_in_a_named_slot_has_the_variables_name() {
    for more in [&[][..], &["--readable"][..]] {
        for (function, lines) in [
            ("once", &["int sum = work(", "seen = sum + 4;"][..]),
            // `sar`, a signed comparison, a signed division.
            (
                "signs",
                &["int left = work(", "left <= 8)", "left >> 3", "left / 4"],
            ),
            // `shr`, and the 32 bits zero-extended.
            (
                "wide",
                &["unsigned int low = uwork(", "seen = low >> 3;", " + low;"],
            ),
            (
                "member",
                &["struct item *it = find(", "seen = it->count;", "it->next"],
            ),
            // The first value is only used for `step + 1`.
            ("again", &["int step = work(", "seen = step * step;"]),
            ("kept", &["int stay = work("]),
        ] {
            let text = parked_text("gcc_o0.so", function, true, more);
            for line in lines {
                assert!(text.contains(line), "{function}, {line}: {text}");
            }
            // Declared `int`, it needs no conversion in either view.
            assert!(!text.contains("(int32_t)left"), "{text}");
            // Without the debug information nothing names the value.
            let text = parked_text("gcc_o0.so", function, false, more);
            assert!(text.contains("v1 = "), "{function}: {text}");
            assert!(!text.contains(lines[0]), "{function}: {text}");
        }
        // A `volatile` variable has a slot at -O2 too.
        let text = parked_text("gcc_o2.so", "kept", true, more);
        assert!(text.contains("int stay = work("), "{text}");
        assert!(text.contains("stay;"), "{text}");
    }
}

/// `from` and `to` are two variables of one value: either name would say too
/// little. Nor does a value take a name where the debug information gives no
/// slot of the frame (MSVC's records are relative to the stack pointer after
/// the prologue).
#[test]
fn a_value_of_two_variables_or_of_none_has_no_name() {
    for more in [&[][..], &["--readable"][..]] {
        let text = parked_text("gcc_o0.so", "both", true, more);
        assert!(text.contains("uint32_t v1 = work("), "{text}");
        assert!(!text.contains("from") && !text.contains(" to "), "{text}");
        for image in ["msvc_od.dll", "msvc_o2.dll"] {
            let text = parked_text(image, "both", true, more);
            assert!(text.contains(" v1 = work("), "{image}: {text}");
            assert!(
                !text.contains("from") && !text.contains(" to "),
                "{image}: {text}"
            );
            let text = parked_text(image, "kept", true, more);
            assert!(text.contains(" = work("), "{image}: {text}");
            // `a` is the parameter's name alone.
            assert!(!text.contains(" a = "), "{image}: {text}");
        }
    }
}

/// `tests/fixtures/types/globals.cpp` (see the READMEs): what the debug
/// information names prints by its name, and through its type as the member
/// at the access's offset and width. What the text must have is read off
/// the source.
#[test]
fn globals_and_function_addresses_print_as_the_source_names_them() {
    let everywhere: &[(&str, &[&str], &[&str])] = &[
        ("place", &["origin.y = ", "origin.label = "], &["g_"]),
        ("line_width", &["lines[", " & 7", "].width;"], &["g_"]),
        (
            "second_line",
            &["lines[2].ends[1].y = ", "lines[2].style = "],
            &["g_"],
        ),
        ("scoped", &["store::current.ends[1].x = "], &["g_"]),
        (
            "first_value",
            &["extern struct Node *head;", "->value"],
            &["g_"],
        ),
        ("push", &["->next = ", "head = "], &["g_"]),
        ("running", &["extern enum Mode mode;", "mode "], &["g_"]),
        ("stop", &["mode = MODE_STOP;"], &["g_"]),
        ("value_bits", &["extern union Value value;"], &["g_"]),
        ("value_real", &["extern float ratio;", "value"], &["g_"]),
        // Two members at once: the access is of neither, nor of both.
        ("move_both", &["g_"], &["origin"]),
        (
            "point_at",
            &[
                "&lines[3].ends[1]",
                "&origin",
                "slot = (uint64_t)&store::current.ends[0].y;",
            ],
            &["g_"],
        ),
        ("next_even", &["extern int count;", "+ 2"], &["g_"]),
        ("next_odd", &["extern int count;", "+ 2"], &["g_"]),
        ("shadow", &["last.x = ", "origin.y", "last.y"], &["g_"]),
        ("install", &["(uint64_t)twice"], &["sub_"]),
    ];
    // Of the file without debug information: the PDB has its public symbols.
    let public: &[(&str, &[&str], &[&str])] = &[
        ("flag_kind", &["flags"], &["g_"]),
        ("use_bare", &["scaled<7>(", "bare_total("], &["sub_"]),
        ("install_bare", &["(uint64_t)scaled<7>"], &["sub_"]),
    ];
    for (image, debug, inlined, msvc) in [
        ("pdb/globals_O2.dll", "pdb/globals_O2.pdb", true, true),
        ("pdb/globals_Od.dll", "pdb/globals_Od.pdb", false, true),
        (
            "dwarf/globals_gcc_O2.so",
            "dwarf/globals_gcc_O2.debug",
            true,
            false,
        ),
        (
            "dwarf/globals_gcc_O0.so",
            "dwarf/globals_gcc_O0.debug",
            false,
            false,
        ),
    ] {
        let scratch = fixtures::Scratch::new("types-globals");
        let store = scratch.0.join("store");
        let binary = fixture(image, &scratch.0.join("in"));
        let debug = fixture(debug, &scratch.0.join("debug-files"));
        let load = [
            "types-load",
            binary.to_str().unwrap(),
            debug.to_str().unwrap(),
        ];
        let loaded = run(&store, &load);
        assert_eq!(loaded["status"], "applied", "{loaded}");
        let id = loaded["binary_id"].as_str().unwrap().to_owned();
        let public = if msvc { public } else { &[] };
        for (function, shown, absent) in everywhere.iter().chain(public) {
            let text = text(&store, &id, function, &[]);
            for part in *shown {
                assert!(text.contains(part), "{image} {function}: {part}\n{text}");
            }
            for part in *absent {
                // `g_5000`, not `flag_kind`.
                let word = |c: char| !c.is_ascii_alphanumeric() && c != '_';
                assert!(
                    !text.split(word).any(|word| word.starts_with(part)),
                    "{image} {function}: {part}\n{text}"
                );
            }
        }
        // Two static locals of one name in one text are two names.
        if inlined {
            let text = text(&store, &id, "both", &[]);
            for (name, note) in [("ticks", ""), ("ticks_2", "ticks at ")] {
                let declared = format!("extern int {name} /* {note}0x");
                assert_eq!(text.matches(&declared).count(), 1, "{image}\n{text}");
                assert!(text.contains(&format!(" {name} = ")), "{image}\n{text}");
            }
            assert!(!text.contains("g_"), "{image}\n{text}");
        }
        // Folded, the code does not say which of the two is meant.
        let text = text(&store, &id, "install_two", &[]);
        let folded = msvc && inlined;
        assert_eq!(
            text.contains(" is one of the 2 names the debug information gives 0x"),
            folded,
            "{image}\n{text}"
        );
        assert!(
            text.contains("handler = (uint64_t)fold_two")
                || folded && text.contains("handler = (uint64_t)fold_one"),
            "{image}\n{text}"
        );
        // The same file again, and in another store, says the same.
        let rows = |store: &Path| {
            ["global", "public_function", "signature"].map(|kind| {
                let list = run(store, &["types", &id, "--kind", kind, "--limit", "200"]);
                assert!(list["rows"].is_array(), "{list}");
                let mut rows = list["rows"].clone();
                for row in rows.as_array_mut().unwrap() {
                    row.as_object_mut().unwrap().remove("revision");
                }
                rows
            })
        };
        let first = rows(&store);
        run(&store, &load);
        assert_eq!(rows(&store), first, "{image}");
        let other = scratch.0.join("other");
        run(&other, &load);
        assert_eq!(rows(&other), first, "{image}");
    }
}

/// `tests/fixtures/types/globals_places.cpp` (see the READMEs): an address
/// is only given a name the source can mean. What the text may have is read
/// off the source and the addresses of the objects.
#[test]
fn an_address_that_may_be_of_another_object_keeps_its_number() {
    // What every build must show, and what none may.
    let everywhere: &[(&str, &[&str], &[&str])] = &[
        // `after_*[i - n]`, whose number is in another object.
        ("bias_load", &["g_"], &["before_", "lone", "numbers"]),
        ("bias_store", &["g_"], &["before_i[", "before_t", "lone"]),
        ("bias_member", &["g_"], &["before_", "after_i", "lone"]),
        ("bias_width", &["g_"], &["before_", "after_i", "lone"]),
        ("bias_address", &["g_"], &["before_", "after_t", "lone"]),
        ("bias_item", &["g_"], &["before_", "after_i", "lone"]),
        ("bias_guard", &[], &["before_", "after_t", "lone"]),
        ("bias_part", &["g_"], &["before_", "after_t", "lone"]),
        ("plain_index", &["* 4"], &["before_", "after_t", "lone"]),
        // Every index is in the array.
        ("near_mask", &["after_i[", " & 7]"], &["g_"]),
        ("near_guard", &["after_i["], &["g_"]),
        ("near_item", &["after_t[", "].width"], &["g_"]),
        ("near_store", &["before_i["], &["g_"]),
        ("far_guard", &["g_"], &["before_i", "after_"]),
        // The loop ends behind its array.
        (
            "sum_items",
            &["g_"],
            &["after_", "before_i", "lone", "numbers"],
        ),
        ("is_name", &["g_"], &["Shape"]),
        ("real_of", &["reals->real"], &["g_"]),
        ("real_past", &["reals->real > 3.0f"], &["g_"]),
        ("wide_int", &["wides->real"], &["g_"]),
        ("number_bits", &["numbers", "* 3"], &["g_", "float"]),
        ("number_real", &["*(float *)numbers"], &["g_"]),
    ];
    let mut images = Vec::new();
    for build in ["Od", "O1", "O2"] {
        let file = |kind| format!("pdb/places_{build}.{kind}");
        images.push((file("dll"), file("pdb")));
    }
    for build in ["O0", "O2"] {
        let file = |kind| format!("dwarf/places_gcc_{build}.{kind}");
        images.push((file("so"), file("debug")));
    }
    for (image, debug) in &images {
        let scratch = fixtures::Scratch::new("types-places");
        let store = scratch.0.join("store");
        let binary = fixture(image, &scratch.0.join("in"));
        let debug = fixture(debug, &scratch.0.join("debug-files"));
        let binary = binary.to_str().unwrap();
        let loaded = run(&store, &["types-load", binary, debug.to_str().unwrap()]);
        assert_eq!(loaded["status"], "applied", "{loaded}");
        let shown = |function: &str| text(&store, binary, function, &[]);
        for (function, parts, absent) in everywhere {
            let mut text = shown(function);
            while let Some((before, comment)) = text.split_once("/*") {
                text = format!("{before}{}", comment.split_once("*/").unwrap().1);
            }
            for part in *parts {
                assert!(text.contains(part), "{image} {function}: {part}\n{text}");
            }
            // The header has the function's own name.
            let word = |c: char| !c.is_ascii_alphanumeric() && c != '_';
            for part in *absent {
                assert!(
                    !text.split(word).any(|word| word.starts_with(part)),
                    "{image} {function}: {part}\n{text}"
                );
            }
        }
        // Where an array ends another object begins, or none.
        for function in ["end_of", "is_end"] {
            let text = shown(function);
            let named = text.contains('&') && !text.contains("&g_");
            assert_eq!(
                named,
                text.contains("; also the end of before_i */"),
                "{image} {function}\n{text}"
            );
            assert!(named || text.contains("&g_"), "{image}\n{text}");
        }
        // Two functions or variables of one name are two values, and the text
        // says which each is. At /O1 the other handler has no name.
        let addresses = |function: &str, name: &str| {
            let text = shown(function);
            let word = |c: char| !c.is_ascii_alphanumeric() && c != '_';
            let mut found = std::collections::BTreeSet::new();
            for label in [name.to_owned(), format!("{name}_2")] {
                let shown = text.split(word).any(|word| word == label);
                // `extern int total /* 0x1000, ... */;`, `/* handle: ... at 0x1000 */`
                let notes = [
                    format!("{label} /* 0x"),
                    format!("{label} /* {name} at 0x"),
                    format!("{label}: "),
                ];
                let note = (notes.iter()).find_map(|note| text.find(note.as_str()));
                assert_eq!(shown, note.is_some(), "{image} {function} {label}\n{text}");
                if let Some(note) = note {
                    let address = text[note..].split_once("0x").unwrap().1;
                    let end = address.find(|c: char| !c.is_ascii_hexdigit()).unwrap();
                    assert!(found.insert(address[..end].to_owned()), "{image}\n{text}");
                }
            }
            found
        };
        let whole = !image.contains("_O1");
        if whole {
            assert_eq!(addresses("pick_twin", "twin").len(), 2, "{image}");
        }
        for (one, other, name) in [
            ("pick_handler", "other_handler", "handle"),
            ("pick_total", "other_total", "total"),
        ] {
            let (one, other) = (addresses(one, name), addresses(other, name));
            if whole || name == "total" {
                let all: std::collections::BTreeSet<_> = one.union(&other).collect();
                assert_eq!(all.len(), 2, "{image} {name}: {one:?} {other:?}");
            }
        }
    }
}

/// `tests/fixtures/types/globals_ends.cpp` (see the READMEs): one past an
/// object is where the next one starts, and the text says so; two objects of
/// one name in a text are two names, each said once.
#[test]
fn an_address_past_an_object_and_two_of_one_name_are_told() {
    for (image, debug, msvc) in [
        ("pdb/ends_O2.dll", "pdb/ends_O2.pdb", true),
        ("dwarf/ends_gcc_O2.so", "dwarf/ends_gcc_O2.debug", false),
    ] {
        let scratch = fixtures::Scratch::new("types-ends");
        let store = scratch.0.join("store");
        let binary = fixture(image, &scratch.0.join("in"));
        let debug = fixture(debug, &scratch.0.join("debug-files"));
        let binary = binary.to_str().unwrap();
        let loaded = run(&store, &["types-load", binary, debug.to_str().unwrap()]);
        assert_eq!(loaded["status"], "applied", "{loaded}");
        let shown = |function: &str| text(&store, binary, function, &[]);
        let words = |text: &str, name: &str| {
            let mut code = text.to_owned();
            while let Some((before, comment)) = code.split_once("/*") {
                code = format!("{before}{}", comment.split_once("*/").unwrap().1);
            }
            code.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .filter(|word| *word == name)
                .count()
        };
        // The end, by the name of what is there, or by its number where
        // nothing is, as GCC leaves room. The text says so at each use where
        // it has the object in front, else once.
        for (function, front, at_use) in [
            ("tab_total", "tab", true),
            ("set_range", "tab", true),
            ("one_number", "limit", true),
            ("tab_end", "tab", false),
            ("pair_end", "one", false),
        ] {
            let text = shown(function);
            let said = match at_use {
                true => format!(" /* or the end of {front} */"),
                false => format!("; also the end of {front} */"),
            };
            assert!(
                text.contains(&said) || !msvc && text.contains("&g_"),
                "{image}\n{text}"
            );
            assert!(at_use || !text.contains("or the end of"), "{image}\n{text}");
        }
        // `row` ends with an array.
        let text = shown("row_heads");
        assert!(
            text.contains("the end of row */") || text.contains("&g_"),
            "{image}\n{text}"
        );
        if msvc {
            // Nothing says the number in front of `spare` is meant, and the
            // object of a member function is one of its class.
            for (function, said) in [
                ("spare_at", None),
                ("gauge_span", None),
                ("meter_span", Some("; also the end of gauge */")),
            ] {
                let text = shown(function);
                assert_eq!(text.contains("the end of"), said.is_some(), "{text}");
                assert!(said.is_none_or(|said| text.contains(said)), "{text}");
            }
        }
        // One before the first is in the last of the array in front.
        for function in ["before_back", "is_before"] {
            let text = shown(function);
            assert!(text.contains("&g_"), "{image}\n{text}");
            assert_eq!(words(&text, "front"), 0, "{image}\n{text}");
        }
        assert!(shown("last_front").contains("front[3]"), "{image}");
        // `steps_2` is a name of the source: the second `steps` is no `steps_2`.
        let text = shown("all_steps");
        assert!(text.contains("extern int steps_2;"), "{image}\n{text}");
        assert!(text.contains("extern int steps /* 0x"), "{image}\n{text}");
        assert!(
            text.contains("extern int steps_3 /* steps at 0x"),
            "{image}\n{text}"
        );
        // A static local in its function has its name, and no comment.
        let text = shown("own_level");
        assert!(text.contains("extern int level;"), "{image}\n{text}");
        let text = shown("file_level");
        assert!(text.contains("extern int level /* 0x"), "{image}\n{text}");
        // Overloads: two in a text are told apart, one is not.
        let text = shown("both_scales");
        for (label, parameter) in [("scale", "int"), ("scale_2", "double")] {
            assert!(words(&text, label) == 1, "{image}\n{text}");
            let note = text.split_once(&format!("/* {label}: ")).unwrap().1;
            let note = note.split_once("*/").unwrap().0;
            assert!(
                note.contains(&format!("scale({parameter} v) at 0x")),
                "{note}"
            );
        }
        let text = shown("int_scale");
        assert!(
            text.contains("scale(") && !text.contains(" at 0x"),
            "{image}\n{text}"
        );
        assert!(!text.contains("scale_2"), "{image}\n{text}");

        // A name given back finds what has it, or says that several do.
        let asked = |name: &str| run(&store, &["decompile", binary, name]);
        for (name, places) in [
            ("scale", 2),
            ("steps", 2),
            ("level", 2),
            ("scale_2", 2),
            ("steps_3", 2),
        ] {
            let answer = asked(name);
            assert_eq!(answer["status"], "ambiguous", "{image} {name}: {answer}");
            let candidates = answer["candidates"].as_array().unwrap();
            assert_eq!(candidates.len(), places, "{image} {name}: {answer}");
            for candidate in candidates {
                assert!(candidate["address"].as_str().unwrap().starts_with("0x"));
            }
        }
        // The text of a function says its address, and that finds it.
        let answer = asked("scale");
        for candidate in answer["candidates"].as_array().unwrap() {
            let address = candidate["address"].as_str().unwrap();
            assert_eq!(asked(address)["address"], address, "{image}");
            assert!(shown("both_scales").contains(&format!(" at {address} */")));
        }
        let own = &asked("own_level")["address"];
        assert!(own.as_str().unwrap().starts_with("0x"), "{image}: {own}");
        assert_eq!(
            asked("nothing_so_named_2")["status"],
            "not_found",
            "{image}"
        );
    }
}

/// `tests/fixtures/types/globals_ends.cpp` where the image's own symbols are
/// in the text before the types: a name that ends in a number is the
/// source's as it stands. The PDB with public symbols alone has no sizes, so
/// what ends where a name is used as an address is not known.
#[test]
fn a_name_that_ends_in_a_number_is_kept_and_sizes_not_known_are_said() {
    const NOT_KNOWN: &str = "sizes of data are not known (public symbols only): \
         &name may also be the end of the object before it";
    for (image, debug, typed) in [
        ("pdb/ends_O2.dll", "pdb/ends_O2.pdb", true),
        ("pdb/ends_O2.dll", "pdb/ends_O2.pub.pdb", false),
        ("dwarf/ends_gcc_O2.so", "dwarf/ends_gcc_O2.debug", true),
        ("dwarf/ends_gcc_syms.so", "dwarf/ends_gcc_syms.so", true),
    ] {
        let scratch = fixtures::Scratch::new("types-numbered");
        let store = scratch.0.join("store");
        let binary = fixture(image, &scratch.0.join("in"));
        let file = fixture(debug, &scratch.0.join("debug-files"));
        let binary = binary.to_str().unwrap();
        let loaded = run(&store, &["types-load", binary, file.to_str().unwrap()]);
        assert_eq!(loaded["status"], "applied", "{loaded}");
        let shown = |function: &str| text(&store, binary, function, &[]);
        let count = |text: &str, name: &str| {
            text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .filter(|word| *word == name)
                .count()
        };
        // Each function, and the names its source has in the body.
        for (function, names) in [
            ("calls_step", &["step_2", "inner_2"][..]),
            ("rec_3", &["rec_3"]),
            ("pick_step", &["step_2", "inner_2"]),
            ("marks", &["mark_2"]),
            ("next_turn", &["turn_2"]),
        ] {
            // A number without a type is read by its address.
            if !typed && matches!(function, "marks" | "next_turn") {
                continue;
            }
            let text = shown(function);
            for name in names {
                assert!(count(&text, name) > 0, "{debug} {name}\n{text}");
                assert!(!text.contains(&format!("{name}_")), "{debug}\n{text}");
            }
        }
        if typed {
            assert!(count(&shown("marks"), "seen_2") > 0, "{debug}");
            assert!(count(&shown("own_mark"), "kept_2") > 0, "{debug}");
            let text = shown("turns");
            assert_eq!(count(&text, "turn_2"), 0, "{debug}\n{text}");
            assert!(count(&text, "turn") > 0, "{debug}\n{text}");
            assert!(count(&text, "turn_3") > 0, "{debug}\n{text}");
        }
        // Once at the head, where `&name` is a value and no size is known.
        for (function, value) in [
            ("tab_total", true),
            ("tab_end", true),
            ("last_front", false),
        ] {
            let text = shown(function);
            let said = usize::from(value && !typed);
            assert_eq!(text.matches(NOT_KNOWN).count(), said, "{debug}\n{text}");
            let head = text.lines().take(2).any(|line| line.contains(NOT_KNOWN));
            assert_eq!(head, said == 1, "{debug}\n{text}");
        }
    }
}

/// Type records that contain themselves. A type record of a PDB names
/// earlier ones, a file need not: each pointer, array and modifier of
/// `places_O2.pdb` in turn is made its own element, and all of them at once.
#[test]
fn types_that_contain_themselves_are_read_to_an_end() {
    let scratch = fixtures::Scratch::new("types-cycle");
    let binary = fixture("pdb/places_O2.dll", &scratch.0.join("in"));
    let whole = fixture("pdb/places_O2.pdb", &scratch.0.join("whole"));
    let whole = std::fs::read(whole).unwrap();
    let records = type_records(&whole);
    let chosen: Vec<(u32, usize)> = (records.iter())
        .filter(|(_, leaf, _)| [0x1001, 0x1002, 0x1503].contains(leaf))
        .map(|(index, _, at)| (*index, *at))
        .collect();
    assert!(chosen.len() > 20, "{}", chosen.len());
    let mut sets: Vec<Vec<(usize, u32)>> = Vec::new();
    // Itself; and the next of them, the last one the first.
    sets.push(chosen.iter().map(|(index, at)| (*at, *index)).collect());
    let next = chosen.iter().cycle().skip(1);
    sets.push(
        (chosen.iter().zip(next))
            .map(|((_, at), (index, _))| (*at, *index))
            .collect(),
    );
    for (index, at) in chosen.iter().step_by(chosen.len() / 6) {
        sets.push(vec![(*at, *index)]);
    }
    for (number, set) in sets.iter().enumerate() {
        let mut bytes = whole.clone();
        for (at, index) in set {
            bytes[*at..at + 4].copy_from_slice(&index.to_le_bytes());
        }
        let debug = scratch.0.join(format!("cycle{number}.pdb"));
        std::fs::write(&debug, bytes).unwrap();
        let store = scratch.0.join(format!("store{number}"));
        let binary = binary.to_str().unwrap();
        let loaded = run(&store, &["types-load", binary, debug.to_str().unwrap()]);
        assert_eq!(loaded["status"], "applied", "{number}: {loaded}");
        for function in [
            "bias_load",
            "near_item",
            "real_of",
            "sum_items",
            "pick_total",
        ] {
            assert!(text(&store, binary, function, &[]).contains(function));
        }
    }
}

/// The type records of a PDB: index, leaf and where in the file the record's
/// first field is.
fn type_records(pdb: &[u8]) -> Vec<(u32, u16, usize)> {
    let word = |at: usize| u32::from_le_bytes(pdb[at..at + 4].try_into().unwrap()) as usize;
    let (block, directory, map) = (word(32), word(44), word(52));
    let blocks = |bytes: usize| bytes.div_ceil(block);
    // The directory, then stream 2 of it, as the places of their bytes.
    let places = |list: &[usize]| -> Vec<usize> {
        (list.iter())
            .flat_map(|at| at * block..(at + 1) * block)
            .collect()
    };
    let listed: Vec<usize> = (0..blocks(directory))
        .map(|entry| word(map * block + 4 * entry))
        .collect();
    let directory = places(&listed);
    let entry = |number: usize| word(directory[4 * number]);
    let streams = entry(0);
    let before: usize = (1..3).map(|stream| blocks(entry(stream))).sum();
    let first = 1 + streams + before;
    let listed: Vec<usize> = (first..first + blocks(entry(3))).map(entry).collect();
    let stream = places(&listed);
    let half = |at: usize| u16::from_le_bytes([pdb[stream[at]], pdb[stream[at + 1]]]);
    let long = |at: usize| u32::from(half(at)) | u32::from(half(at + 2)) << 16;
    let mut at = long(4) as usize;
    let mut records = Vec::new();
    for index in long(8)..long(12) {
        // A field over two blocks is left out.
        if stream[at + 7] == stream[at + 4] + 3 {
            records.push((index, half(at + 2), stream[at + 4]));
        }
        at += 2 + usize::from(half(at));
    }
    records
}

/// The names of another build's PDB are not this image's.
#[test]
fn a_pdb_of_another_build_names_no_global() {
    let scratch = fixtures::Scratch::new("types-globals-other");
    let store = scratch.0.join("store");
    let binary = fixture("pdb/globals_O2.dll", &scratch.0.join("in"));
    let other = fixture("pdb/globals_Od.pdb", &scratch.0.join("debug-files"));
    let binary = binary.to_str().unwrap();
    let refused = run(&store, &["types-load", binary, other.to_str().unwrap()]);
    assert_eq!(refused["status"], "refused", "{refused}");
    let text = text(&store, binary, "place", &[]);
    assert!(text.contains("g_") && !text.contains("origin"), "{text}");
}

/// `tests/fixtures/class_anon` (see its README): a table's address keeps
/// the name RTTI gives it, which says the subobject and, for two classes of
/// one name, which table it is; the PDB's own name of a table says neither.
#[test]
fn a_vtable_keeps_the_name_rtti_gives_it_when_types_are_loaded() {
    let scratch = fixtures::Scratch::new("types-vtable-names");
    let store = scratch.0.join("store");
    let binary = fixture("../class_anon/anon_fold.dll", &scratch.0.join("in"));
    let pdb = fixture(
        "../class_anon/anon_fold.pdb",
        &scratch.0.join("debug-files"),
    );
    let binary = binary.to_str().unwrap();
    run(&store, &["types-load", binary, pdb.to_str().unwrap()]);
    for (function, table) in [
        ("0x180001050", "Cell::vftable_180002168;"),
        ("0x1800010f0", "Cell::vftable_180002180;"),
        ("0x1800012c0", "&type_info::vftable;"),
    ] {
        let text = text(&store, binary, function, &[]);
        assert!(text.contains(table), "{function}: {table}\n{text}");
    }
}

/// Load the debug information of a build of `typed_frame` (from
/// `frame.cpp`) into the store `store` and return the id of the image.
fn typed_frame(input: &Path, store: &Path, build: &str) -> String {
    let files = if build.ends_with(".so") {
        vec![fixture(&format!("../typed_frame/{build}"), input)]
    } else {
        ["dll", "pdb"]
            .iter()
            .map(|kind| fixture(&format!("../typed_frame/{build}.{kind}"), input))
            .collect()
    };
    let mut arguments = vec!["types-load"];
    arguments.extend(files.iter().map(|path| path.to_str().unwrap()));
    let loaded = run(store, &arguments);
    assert!(
        matches!(
            loaded["status"].as_str(),
            Some("applied" | "partial" | "unchanged")
        ),
        "{loaded}"
    );
    loaded["binary_id"].as_str().unwrap().to_owned()
}

/// The readable text of `name`, without its notes.
fn readable(store: &Path, id: &str, name: &str) -> String {
    let shown = run(store, &["decompile", "--readable", id, name]);
    shown["pseudocode"]
        .as_str()
        .unwrap_or_else(|| panic!("{shown}"))
        .lines()
        .filter(|line| !line.starts_with("//"))
        .map(|line| format!("{line}\n"))
        .collect()
}

/// A local the debug information places in the frame is an object of its
/// type and name, declared once: `box`, `values`, `both` and `three` of
/// `frame.cpp`. `/Od` keeps them all in the frame. An ELF does not say for
/// sure that nothing else is in the bytes of an object, at `-O0` either.
#[test]
fn frame_locals_have_their_types() {
    let scratch = fixtures::Scratch::new("types-typed-frame");
    let input = scratch.0.join("in");
    let store = scratch.0.join("store");
    for build in ["frame_od", "frame_o1", "frame_o2"] {
        let id = typed_frame(&input, &store, build);
        let text = readable(&store, &id, "boxed");
        assert_eq!(text.matches("struct Box box;").count(), 1, "{text}");
        assert!(text.contains("Box::Box(&"), "{text}");
        assert!(
            text.contains("box.width") && text.contains("box.height"),
            "{text}"
        );
        assert!(!text.contains("obj_"), "{text}");
    }
    let id = typed_frame(&input, &store, "frame_od");
    let text = readable(&store, &id, "array");
    assert_eq!(text.matches("float values[2];").count(), 1, "{text}");
    // An array is passed as its first element's address.
    assert!(
        text.contains("fill(values)") || text.contains("fill(frame.values)"),
        "{text}"
    );
    let text = readable(&store, &id, "shared");
    for declared in ["struct Pair both;", "struct Trio three;", "float result;"] {
        assert_eq!(text.matches(declared).count(), 1, "{declared}: {text}");
    }
    assert!(text.contains("pair(&frame.both)"), "{text}");
    assert!(text.contains("trio(&frame.three)"), "{text}");
    for member in ["both.a", "both.b", "three.x", "three.y", "three.z"] {
        assert!(text.contains(member), "{member}: {text}");
    }
    let id = typed_frame(&input, &store, "frame_o0.so");
    let text = readable(&store, &id, "shared");
    assert_eq!(text.matches("float result;").count(), 1, "{text}");
    for name in ["both", "three"] {
        assert!(!text.contains(name), "{name}: {text}");
    }
}

/// `bindings.cpp`, `/Od`: the PDB has the parts of `auto [corners, links] =
/// make_mesh(n);` as two variables, but the callee writes both through the
/// address of the first. Variables stand by themselves only where they do not
/// lie as the members of one object would.
#[test]
fn parts_of_one_object_stay_together() {
    let scratch = fixtures::Scratch::new("types-typed-bindings");
    let store = scratch.0.join("store");
    let id = typed_frame(&scratch.0.join("in"), &store, "bindings_od");
    for (name, together, given) in [
        // The object a callee returns, a constructor's and a base's.
        ("returned", true, "make_mesh(frame.corners, n)"),
        ("constructed", true, "Ends::Ends(&frame.from, "),
        (
            "wiped",
            true,
            "Wipe<Span>::wipe((struct Wipe<Span> *)&frame.from)",
        ),
        // A `void *` is to any number of bytes.
        ("filled", true, "fill(&frame.from, n)"),
        // The callee goes on from the first member to the whole.
        ("sent", true, "send(&frame.head)"),
        ("apart", false, "memset(&to, 0, 0xc)"),
    ] {
        let text = readable(&store, &id, name);
        assert!(text.contains(given), "{name}: no `{given}` in\n{text}");
        assert_eq!(text.contains("struct frame_"), together, "{name}: {text}");
    }
    let text = readable(&store, &id, "apart");
    assert!(text.contains("    struct Point from;"), "{text}");
    assert!(text.contains("    struct Point to;"), "{text}");
}

/// Bytes of the frame that hold one variable after another, `shared.cpp`: a
/// block's local and one of an inlined function, or those of two blocks. A
/// name stands only where the source has that variable: the last argument of
/// `tag` says which its first one is.
#[test]
fn shared_frame_bytes_have_the_name_of_their_variable() {
    let scratch = fixtures::Scratch::new("types-typed-frame-reused");
    let input = scratch.0.join("in");
    let store = scratch.0.join("store");
    let names = |text: &str| -> Vec<String> {
        let words = text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_');
        words.map(str::to_owned).collect()
    };
    for build in [
        "shared_od",
        "shared_o1",
        "shared_o2",
        "shared_o0.so",
        "shared_o1.so",
        "shared_o2.so",
    ] {
        let id = typed_frame(&input, &store, build);
        // `first` of the block and `other` or `second` of the inlined
        // function. `/Od` inlines nothing; optimized, all have one place.
        for (function, inlined) in [("r_type", "other"), ("r_same", "second")] {
            let text = readable(&store, &id, function);
            let shown = |name: &str| names(&text).iter().any(|word| word == name);
            if build == "shared_od" {
                assert!(shown("first"), "{build}: {text}");
            } else if build != "shared_o0.so" {
                assert!(!shown("first") && !shown(inlined), "{build}: {text}");
            }
        }
        // `un` reads an unnamed temporary: in `r_temp` in the bytes of
        // another block's local.
        for (function, local) in [("r_temp", "spot")] {
            let text = readable(&store, &id, function);
            let calls: Vec<&str> = text.lines().filter(|line| line.contains("un(")).collect();
            assert!(!calls.is_empty(), "{build}: {text}");
            for call in calls {
                assert!(
                    names(call).iter().all(|name| name != local),
                    "{build}: {text}"
                );
            }
        }
        // `v2` is a name the text gives its own values.
        let text = readable(&store, &id, "r_named");
        assert!(!text.contains("frame.v2"), "{build}: {text}");
        let text = readable(&store, &id, "r_tags");
        let mut calls = 0;
        for line in text.lines() {
            let Some((variable, tag)) = line
                .trim()
                .strip_prefix("tag(")
                .and_then(|call| call.strip_suffix(");")?.split_once(", "))
            else {
                continue;
            };
            let own = match tag {
                "0x65" => "one",
                "0x66" => "two",
                "0x67" => "three",
                "0x68" => "four",
                _ => panic!("{text}"),
            };
            calls += 1;
            for name in names(variable) {
                assert!(
                    !["whole", "one", "two", "three", "four"].contains(&name.as_str())
                        || name == own,
                    "{build}: {line}\n{text}"
                );
            }
        }
        assert_eq!(calls, 5, "{build}: {text}");
        // Nothing else is in its bytes, which at `-O0` is not known.
        assert_eq!(
            text.contains("lk(&frame.whole, "),
            build != "shared_o0.so",
            "{build}: {text}"
        );
    }
}

/// For the stack protector g++ packs the frame at `-O0` too: a temporary
/// takes the bytes of a block's object (`r_temp`), of an object of the
/// function's own scope before it is there (`r_late`), and of an `int` whose
/// address a call takes (`r_bound`). A variable nothing takes the address of
/// has bytes of its own, and its name.
#[test]
fn a_packed_frame_without_optimization_names_only_plain_variables() {
    let scratch = fixtures::Scratch::new("types-typed-frame-packed");
    let input = scratch.0.join("in");
    let store = scratch.0.join("store");
    let shown = |build: &str, function: &str, name: &str, view: &[&str]| {
        let id = typed_frame(&input, &store, build);
        let mut arguments = vec!["decompile", id.as_str(), function];
        arguments.extend(view);
        let answer = run(&store, &arguments);
        let text = answer["pseudocode"].as_str().unwrap().to_owned();
        let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let found = text.split(|c| !word(c)).any(|other| other == name);
        (found, text)
    };
    for view in [&[][..], &["--readable"][..]] {
        for (function, name) in [("r_temp", "spot"), ("r_late", "late"), ("r_bound", "box")] {
            let (found, text) = shown("packed_o0.so", function, name, view);
            assert!(!found, "{function}: {text}");
        }
        for (function, name) in [
            ("r_plain", "sum"),
            ("r_plain", "i"),
            ("r_plain", "odd"),
            ("r_bound", "r"),
        ] {
            let (found, text) = shown("packed_o0.so", function, name, view);
            assert!(found, "{function}, {name}: {text}");
        }
    }
}

/// `hard.cpp` at `-O0` with the protector on that no option names
/// (`-fhardened`), and with `o_*` optimized in a unit that is not: an unnamed
/// temporary is in the bytes of `first`. So is a large one of a block without
/// either (`t_list`). A `volatile` scalar has bytes of its own there (`t_vol`).
#[test]
fn an_unoptimized_unit_names_no_local_that_shares_its_bytes() {
    let scratch = fixtures::Scratch::new("types-typed-frame-hard");
    let input = scratch.0.join("in");
    let store = scratch.0.join("store");
    for build in ["hard_o0.so", "part_o0.so"] {
        let id = typed_frame(&input, &store, build);
        for function in [
            "t_block", "t_own", "t_list", "t_atom", "t_vol", "o_void", "o_atom", "o_vol",
        ] {
            let alone = build == "part_o0.so" && function == "t_vol";
            for view in [&[][..], &["--readable"][..]] {
                let mut arguments = vec!["decompile", id.as_str(), function];
                arguments.extend(view);
                let answer = run(&store, &arguments);
                let text = answer["pseudocode"].as_str().unwrap();
                let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
                let named = text.split(|c| !word(c)).any(|name| name == "first");
                assert!(
                    if alone {
                        named || view.is_empty()
                    } else {
                        !named
                    },
                    "{build}, {function}: {text}"
                );
            }
        }
        // Nothing takes the address of `r`.
        let text = readable(&store, &id, "t_block");
        assert!(text.contains(" r = "), "{build}: {text}");
    }
}

/// Two locals of two scopes in the same bytes, which g++ makes of `both`
/// and `three` at `-O2`, and the members of a union have no one type: the
/// text names none of them.
#[test]
fn frame_bytes_of_two_types_stay_raw() {
    let scratch = fixtures::Scratch::new("types-typed-frame-shared");
    let input = scratch.0.join("in");
    let store = scratch.0.join("store");
    let id = typed_frame(&input, &store, "frame_o2.so");
    let text = readable(&store, &id, "shared");
    assert!(text.contains("pair(") && text.contains("trio("), "{text}");
    for name in ["both", "three", "    struct Pair ", "    struct Trio "] {
        assert!(!text.contains(name), "{name}: {text}");
    }
    for build in [
        "frame_od",
        "frame_o1",
        "frame_o2",
        "frame_o0.so",
        "frame_o2.so",
    ] {
        let id = typed_frame(&input, &store, build);
        let text = readable(&store, &id, "either");
        assert!(
            !text.contains(".whole") && !text.contains(".real"),
            "{text}"
        );
    }
}

/// A variable the debug information names is declared where the text uses
/// it, once: `i` and `sum` of `total`, which the text of a build without
/// optimization reads from their slots.
#[test]
fn a_named_frame_variable_is_declared() {
    let scratch = fixtures::Scratch::new("types-typed-frame-declared");
    let input = scratch.0.join("in");
    let store = scratch.0.join("store");
    for build in ["frame_od", "frame_o0.so"] {
        let id = typed_frame(&input, &store, build);
        for flags in [&[][..], &["--readable"][..]] {
            for (name, variables) in [
                ("total", &["int i;", "int sum;"][..]),
                ("shared", &["float result;"][..]),
            ] {
                let mut arguments = vec!["decompile"];
                arguments.extend_from_slice(flags);
                arguments.extend([id.as_str(), name]);
                let shown = run(&store, &arguments);
                let text = shown["pseudocode"].as_str().unwrap();
                for variable in variables {
                    let count = text.lines().filter(|line| line.trim() == *variable).count();
                    assert_eq!(count, 1, "{variable}: {text}");
                }
            }
        }
    }
}

/// `pair(&next->at)` does not change `next`, which stays an `Item *`.
#[test]
fn the_address_of_a_member_keeps_the_pointer_typed() {
    let scratch = fixtures::Scratch::new("types-typed-frame-member");
    let input = scratch.0.join("in");
    let store = scratch.0.join("store");
    for build in [
        "frame_od",
        "frame_o1",
        "frame_o2",
        "frame_o0.so",
        "frame_o2.so",
    ] {
        let id = typed_frame(&input, &store, build);
        let text = readable(&store, &id, "linked");
        for part in ["struct Item *", "->next", "->at)", "->count = 3;", "->id"] {
            assert!(text.contains(part), "{part}: {text}");
        }
    }
}

/// A prototype that lacks a parameter the code reads: the text keeps the
/// header the code shows, on which the parameters the prototype has still
/// have their types.
#[test]
fn a_prototype_that_lacks_a_parameter_still_types_the_others() {
    let scratch = fixtures::Scratch::new("types-typed-frame-lacks");
    let input = scratch.0.join("in");
    let store = scratch.0.join("store");
    let id = typed_frame(&input, &store, "frame_o2");
    let found = run(&store, &["decompile", &id, "counted"]);
    let address = found["address"]
        .as_str()
        .unwrap_or_else(|| panic!("{found}"))
        .to_owned();
    let applied = run(
        &store,
        &[
            "types-apply",
            &id,
            "--address",
            &address,
            "--signature",
            "int counted(struct Item *item)",
        ],
    );
    assert_eq!(applied["status"], "applied", "{applied}");
    let text = readable(&store, &id, "counted");
    assert!(text.contains("struct Item *"), "{text}");
    assert!(text.contains("->count") && text.contains("->id"), "{text}");
    // The second parameter is read and stays a parameter.
    let header = text.lines().find(|line| line.ends_with(") {")).unwrap();
    assert_eq!(header.matches(',').count(), 1, "{text}");
}

/// The rows of `sweep-export` have the declarations `decompile` shows.
#[test]
fn the_export_declares_frame_locals() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let scratch = fixtures::Scratch::new("types-typed-frame-export");
    let input = scratch.0.join("in");
    let store = scratch.0.join("store");
    for build in ["frame_od", "frame_o0.so"] {
        let id = typed_frame(&input, &store, build);
        let image = if build.ends_with(".so") {
            input.join(build)
        } else {
            input.join(format!("{build}.dll"))
        };
        for (view, declared) in [
            (
                &["--readable"][..],
                match build {
                    "frame_od" => &["struct Box box;", "float values[2];"][..],
                    _ => &["float result;"],
                },
            ),
            (&[][..], &["int sum;", "float result;"][..]),
        ] {
            let output = scratch.0.join(format!("{build}{}.tsv", view.len()));
            let mut arguments = vec!["sweep-export", image.to_str().unwrap()];
            arguments.extend(["--output", output.to_str().unwrap()]);
            arguments.extend_from_slice(view);
            run(&store, &arguments);
            let rows: Vec<String> = std::fs::read_to_string(&output)
                .unwrap()
                .lines()
                .map(|row| {
                    let text = row.split('\t').nth(2).unwrap();
                    String::from_utf8(STANDARD.decode(text).unwrap()).unwrap()
                })
                .collect();
            for line in declared {
                assert!(
                    rows.iter()
                        .any(|text| text.lines().any(|shown| shown.trim() == *line)),
                    "{line}: {rows:?}"
                );
            }
        }
        assert!(!id.is_empty());
    }
}

/// Where the prototype does not replace the stored header, a parameter it
/// types is declared with that type: `this` and the result's address of
/// `Vec::add` (`typed_byref`), and `i` of `folded` and `picked`
/// (`typed_past`), which pass or store through what it points to.
#[test]
fn a_parameter_of_the_stored_header_is_declared_with_its_type() {
    let scratch = fixtures::Scratch::new("types-stored-header");
    let input = scratch.0.join("in");
    let store = scratch.0.join("store");
    for (image, name, declared, member, cast) in [
        (
            "byref",
            "Vec::add",
            "struct Vec *this,",
            "this->y",
            "struct Vec *)this",
        ),
        (
            "byref",
            "Vec::add",
            "struct Vec *__return_storage_ptr",
            "__return_storage_ptr->x = ",
            "struct Vec *)__return_storage_ptr",
        ),
        (
            "past",
            "folded",
            "struct Item *i",
            "i->id = 0x11;",
            "struct Item *)i",
        ),
        (
            "past",
            "picked",
            "struct Item *i",
            "i->id = 0x11;",
            "struct Item *)i",
        ),
    ] {
        let files =
            ["dll", "pdb"].map(|kind| fixture(&format!("../typed_{image}/{image}.{kind}"), &input));
        run(
            &store,
            &[
                "types-load",
                files[0].to_str().unwrap(),
                files[1].to_str().unwrap(),
            ],
        );
        for flags in [&[][..], &["--readable"][..]] {
            let mut arguments = vec!["decompile", files[0].to_str().unwrap(), name];
            arguments.extend_from_slice(flags);
            let shown = run(&store, &arguments);
            let text = shown["pseudocode"].as_str().unwrap();
            assert!(text.contains(declared), "{declared}: {text}");
            assert!(text.contains(member), "{member}: {text}");
            assert!(!text.contains(cast), "{cast}: {text}");
        }
    }
}

/// `typed_slots`: each callee computes with the bits of its stack parameter
/// as a `float`, and only some declare one. What is declared decides, in the
/// PDB or by a decorated name: a `float` parameter takes the number, any
/// other the bits of it, as the number converted to an integer is another
/// value.
#[test]
fn a_stack_argument_is_what_its_parameter_is_declared_as() {
    let scratch = fixtures::Scratch::new("types-slots");
    let [dll, pdb] =
        ["dll", "pdb"].map(|end| fixture(&format!("../typed_slots/slots.{end}"), &scratch.0));
    let store = scratch.0.join("store");
    let loaded = run(
        &store,
        &["types-load", dll.to_str().unwrap(), pdb.to_str().unwrap()],
    );
    let id = loaded["binary_id"].as_str().unwrap();
    for (caller, calls) in [
        (
            "call_bits",
            &["by_bits(p, 3, 5, 8, (unsigned long)(__float_bits(v1)));"][..],
        ),
        ("call_int", &["by_int(p, 3, 5, 9, k);"]),
        (
            "call_mode",
            &["by_mode(p, 3, 5, 0xa, (enum Mode)(__float_bits(v1)));"],
        ),
        (
            "call_pair",
            &["by_pair(p, 3, 5, 0xb, __float_bits(x * 0.5f"],
        ),
        ("call_value", &["by_value(p, 3, 5, 0xc, x * 0.5f"]),
        (
            "call_big_bits",
            &[", p, 3, 5, (unsigned long)(__float_bits(v1)))"],
        ),
        ("call_big_value", &[", p, 3, 5, /*float*/ x * 0.5f"]),
        (
            "call_named_bits",
            &["named_bits(p, 3, 5, 8, (unsigned long)(__float_bits(v1)));"],
        ),
        ("call_named_value", &["named_value(p, 3, 5, 8, x * 0.5f"]),
        (
            "call_constants",
            &[
                "by_bits(p, 3, 5, 8, 7);",
                "by_bits(p, 3, 5, 8, 0x3f000000);",
                "by_bits(p, 3, 5, 8, 0);",
                "by_mode(p, 3, 5, 0xa, MODE_ON);",
                "by_value(p, 3, 5, 0xc, 0.5f",
            ],
        ),
    ] {
        let text = text(&store, id, caller, &["--readable"]);
        for call in calls {
            assert!(text.contains(call), "{caller}: {call}\n{text}");
        }
    }
}

const STATED_TABLES: &str = "
struct Shape_vtbl {
    int (*area)(struct Shape *self, int unit);
    void (*move)(struct Shape *self, struct Spot *by, int steps);
    struct Shape *(*next)(struct Shape *self);
    short (*height)(struct Shape *self);
    long long (*wide)(struct Shape *self, long long by, int unit);
    float (*scale)(struct Shape *self, float by);
    bool (*hit)(struct Shape *self, int x);
    int (*many)(struct Shape *self, int a, int b, int c, int d, int e, int f);
};
struct Spot { int x; int y; };
struct Shape { const struct Shape_vtbl *vt; int id; struct Spot at; };
struct Holder { long long pad; struct Shape *shape; struct Spot spot; };
struct Codec {
    int version;
    int (*open)(struct Stream *s, int mode);
    void (*close)(struct Stream *s);
    long long (*seek)(struct Stream *s, long long to, int from);
    int (*spare[2])(struct Stream *s);
};
struct Stream {
    long long tag;
    const struct Codec *codec;
    int state;
    int (*notify)(struct Stream *s, int what);
};";

/// `tests/fixtures/stated_tables/tables.EXTENSION` with `types` stated and
/// the prototypes the source gives its functions: the texts of a function,
/// by its name and further arguments of `decompile`.
fn stated_tables(
    scratch: &Path,
    extension: &str,
    types: &str,
) -> impl Fn(&str, &[&str]) -> String + use<> {
    let signatures = [
        "int call_area(struct Shape *s, int unit)",
        "int call_move(struct Holder *h)",
        "int call_next(struct Shape *s)",
        "int call_height(struct Shape *s)",
        "long long call_wide(struct Shape *s, long long by)",
        "float call_scale(struct Shape *s, float by)",
        "int call_hit(struct Shape *s, int x)",
        "int call_many(struct Shape *s)",
        "int tail_area(struct Shape *s, int unit)",
        "void tail_move(struct Holder *h)",
        "int stream_open(struct Stream *s, int mode)",
        "int stream_close(struct Stream *s)",
        "int stream_spare(struct Stream *s)",
        "int stream_notify(struct Stream *s)",
        "int other_object(struct Shape *s, struct Shape *t)",
    ];
    stated(scratch, &format!("tables.{extension}"), types, &signatures)
}

/// The same of any `file` of the directory, with `signatures`.
fn stated(
    scratch: &Path,
    file: &str,
    types: &str,
    signatures: &[&str],
) -> impl Fn(&str, &[&str]) -> String + use<> {
    let image = fixture(&format!("../stated_tables/{file}"), &scratch.join("in"));
    let store = scratch.join("store");
    let path = image.to_str().unwrap().to_owned();
    let defined = run(&store, &["types-define", &path, "--c", types]);
    assert_eq!(defined["status"], "applied", "{defined}");
    for signature in signatures {
        let name = signature.split('(').next().unwrap();
        let name = name.rsplit([' ', '*']).next().unwrap();
        let found = run(&store, &["decompile", &path, name]);
        let address = found["address"].as_str().unwrap();
        let applied = run(
            &store,
            &[
                "types-apply",
                &path,
                "--address",
                address,
                "--signature",
                signature,
            ],
        );
        assert_eq!(applied["status"], "applied", "{name}: {applied}");
    }
    move |name, flags| text(&store, &path, name, flags)
}

/// `tests/fixtures/stated_tables` (see its README): images that say nothing
/// of their classes. A call through a member of a stated table reads as the
/// source writes it, with what the member's prototype takes and gives.
#[test]
fn a_call_through_a_stated_table_names_its_member() {
    for extension in ["dll", "so"] {
        let scratch = fixtures::Scratch::new(&format!("types-stated-tables-{extension}"));
        let text = stated_tables(&scratch.0, extension, STATED_TABLES);
        for (name, holds) in [
            // `unit` is handed on, which only the prototype says.
            ("call_area", "s->vt->area(s, unit"),
            ("call_move", "v1->vt->move(v1, &h->spot, 3)"),
            // `next()->at.y`, 16 bytes in: C would count in shapes.
            ("call_next", "(uint64_t)s->vt->next(s"),
            ("call_height", "s->vt->height(s"),
            ("call_wide", "s->vt->wide(s, (uint64_t)by, 2)"),
            ("call_scale", "s->vt->scale(s, by"),
            ("call_hit", "s->vt->hit(s, x"),
            ("call_many", "s->vt->many(s, 1, 2, 3, 4, 5, 6)"),
            ("tail_area", "return s->vt->area(s, unit"),
            // No class's table, with its functions 8 bytes in.
            ("stream_open", "s->codec->open(s, "),
            ("stream_close", "s->codec->close(s"),
            ("stream_spare", "s->codec->spare[1](s"),
            // A function in the object itself.
            ("stream_notify", "s->notify(s, 4)"),
            // The table is of the one, the object passed the other.
            ("other_object", "s->vt->area(t, 2"),
        ] {
            for flags in [&[][..], &["--readable"]] {
                let text = text(name, flags);
                assert!(
                    text.contains(holds),
                    "{extension} {name}: no `{holds}` in\n{text}"
                );
                assert!(!text.contains("(**("), "{extension} {name}: {text}");
                assert!(!text.contains("the prototype has"), "{extension}: {text}");
                assert!(!text.contains("// partial"), "{extension}: {text}");
            }
        }
        // Loaded first, called after.
        let tail = text("tail_move", &[]);
        assert!(tail.contains("->move"), "{extension}: {tail}");
        assert!(tail.contains("(v1, &h->spot, 9"), "{extension}: {tail}");
        assert!(!tail.contains("    return "), "{extension}: {tail}");
        // MSVC loads the table into r9 for the jump: no fourth argument.
        if extension == "dll" {
            let tail = text("tail_move", &["--readable"]);
            assert!(tail.contains("->move(v1, &h->spot, 9);"), "{tail}");
        }
    }
}

/// What a user states of a table can be wrong. The text says where the code
/// does not agree, and a member that does not start where the call reads
/// is not named.
#[test]
fn a_wrongly_stated_table_is_said_or_not_used() {
    let wrong = [
        (
            "int (*area)(struct Shape *self, int unit)",
            "short (*area)(struct Shape *self)",
        ),
        (
            "struct Spot *by, int steps)",
            "struct Spot *by, int steps, int more)",
        ),
        ("struct Shape *(*next)", "void (*next)"),
        ("float (*scale)", "int (*scale)"),
        ("bool (*hit)", "float (*hit)"),
        (
            "long long (*wide)(struct Shape *self, long long by, int unit)",
            "int (*wide)(struct Shape *self, long long by, float unit)",
        ),
    ]
    .iter()
    .fold(STATED_TABLES.to_owned(), |types, (is, was)| {
        assert!(types.contains(is), "{is}");
        types.replace(is, was)
    });
    // Each function 4 bytes from where the code reads it.
    let moved = STATED_TABLES.replace(
        "struct Shape_vtbl {",
        "#pragma pack(4)\nstruct Shape_vtbl { int before;",
    );
    for extension in ["dll", "so"] {
        let scratch = fixtures::Scratch::new(&format!("types-wrong-tables-{extension}"));
        let text = stated_tables(&scratch.0, extension, &wrong);
        for (name, holds) in [
            (
                "call_area",
                "whether the code reads more than the 2 bytes the prototype returns could not",
            ),
            (
                "call_move",
                "the arguments shown could not be checked against the prototype",
            ),
            (
                "call_next",
                "// partial: a value is taken from a call through a member whose prototype returns none",
            ),
            (
                "call_scale",
                "the prototype returns no float; the code reads XMM0",
            ),
            (
                "call_hit",
                "// partial: an integer is taken from a call through a member whose prototype returns a float",
            ),
            (
                "call_wide",
                "the code does not set the registers the prototype's parameters take",
            ),
            (
                "call_wide",
                "whether the code reads more than the 4 bytes the prototype returns could not",
            ),
        ] {
            let text = text(name, &[]);
            assert!(
                text.contains(holds),
                "{extension} {name}: no `{holds}` in\n{text}"
            );
        }
        let scratch = fixtures::Scratch::new(&format!("types-moved-tables-{extension}"));
        let text = stated_tables(&scratch.0, extension, &moved);
        for name in ["call_area", "call_height", "call_many", "other_object"] {
            let text = text(name, &[]);
            assert!(!text.contains("->vt->"), "{extension} {name}: {text}");
            assert!(text.contains("s->vt"), "{extension} {name}: {text}");
        }
    }
}

const CHECKED_TABLE: &str = "
struct Pair { float x; float y; };
struct Id { long long number; double weight; };
#pragma pack(push, 1)
struct Tight { char kind; double weight; };
#pragma pack(pop)
struct Noted { double weight; };
union By {
    int (*count)(struct Meter *m, int i);
    float (*size)(struct Meter *m, float x);
};
struct Table {
    int (*sum)(struct Meter *m, int i);
    float (*pick)(struct Meter *m, double x, int k);
    int (*at)(struct Meter *m, struct Pair p);
    union By by;
    int (*get)(struct Meter *m, int i);
    int (*put)(struct Meter *m, float x);
    double (*level)(struct Meter *m);
    signed char (*sign)(struct Meter *m, int i);
    void (*reset)(struct Meter *m);
    struct Meter *(*next)(struct Meter *m);
    struct Id (*id)(struct Meter *m, int i);
    int (*tight)(struct Meter *m, struct Tight t, float x, double y);
    int (*noted)(struct Meter *m, struct Noted n, double y, float x);
    struct Pair (*two)(struct Meter *m, int i);
    float (*half)(struct Meter *m, float x);
    int (*many)(struct Meter *m, int a, int b, int c, int d, int e);
    void (*fail)(struct Meter *m, int why);
    int (*stop)(struct Meter *m, int why);
};
struct Meter { const struct Table *table; int id; float f; double d; short last; };";

const CHECKED: [&str; 27] = [
    "int total(struct Meter *m, int n)",
    "float pick_one(struct Meter *m, int k)",
    "int place(struct Meter *m)",
    "float by_size(struct Meter *m, float x)",
    "int tail_get(struct Meter *m)",
    "int get_more(struct Meter *m)",
    "int put_twice(struct Meter *m, float x)",
    "int put_given(struct Meter *m, float x)",
    "double level_more(struct Meter *m)",
    "double tail_level(struct Meter *m)",
    "int keep_sign(struct Meter *m)",
    "int keep_low(struct Meter *m, unsigned char *to, int n)",
    "int reset_all(struct Meter *m)",
    "struct Meter *next_of(struct Meter *m)",
    "struct Meter *next_kept(struct Meter *m)",
    "double id_sum(struct Meter *m)",
    "int pass_tight(struct Meter *m)",
    "int pass_noted(struct Meter *m)",
    "float halves(struct Meter *m)",
    "int pass_many(struct Meter *m, int a, int b, int c)",
    "int get_twice(struct Meter *m, int i)",
    "float pick_or_fail(struct Meter *m, int k)",
    "void mark_one(struct Meter *m)",
    "float pick_or_stop(struct Meter *m, int k)",
    "void mark_two(struct Meter *m)",
    "struct Meter *next_or_stop(struct Meter *m, struct Meter *next)",
    "void mark_three(struct Meter *m)",
];

/// Whether `text` says that the code and a stated prototype do not agree, or
/// that this is not known.
fn speaks_of_a_prototype(text: &str) -> bool {
    text.contains("the prototype") || text.contains("// partial")
}

/// The table the source has: nothing the code does speaks against it, so
/// nothing is said.
#[test]
fn a_rightly_stated_table_gets_no_note() {
    for extension in ["dll", "so"] {
        let scratch = fixtures::Scratch::new(&format!("types-right-table-{extension}"));
        let file = format!("checked.{extension}");
        let text = stated(&scratch.0, &file, CHECKED_TABLE, &CHECKED);
        for (name, holds) in [
            // Added in 32 bits, whatever the width of the sum's variable.
            ("total", "->sum(m, i"),
            ("pick_one", "/*double*/ (double)m->f"),
            // g++ passes the pair in XMM0, MSVC in RDX.
            ("place", "->at(m, "),
            ("tail_get", "->get(m, 2"),
            ("get_more", "->get(m, 2"),
            ("put_twice", "->put("),
            ("put_given", "->put("),
            ("level_more", "->level(m"),
            ("tail_level", "->level(m"),
            ("keep_sign", "->sign(m, 7"),
            ("keep_low", "->sum(m, 1"),
            ("reset_all", "->reset(m"),
            ("next_of", "->next(m"),
            ("next_kept", "->next(m"),
            ("get_twice", "->get(m, "),
        ] {
            for flags in [&[][..], &["--readable"]] {
                let text = text(name, flags);
                assert!(text.contains(holds), "{extension} {name}: {text}");
                assert!(!speaks_of_a_prototype(&text), "{extension} {name}: {text}");
            }
        }
        // The union has two functions there, and the code does not say
        // which one the source calls.
        let text = text("by_size", &[]);
        assert!(text.contains("(**("), "{extension}: {text}");
        assert!(!text.contains("by."), "{extension}: {text}");
        assert!(!speaks_of_a_prototype(&text), "{extension}: {text}");
    }
}

/// The rows of `sweep-export` of `image`, by address.
fn exported(
    store: &Path,
    image: &str,
    output: &Path,
) -> std::collections::BTreeMap<String, String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    run(
        store,
        &["sweep-export", image, "--output", output.to_str().unwrap()],
    );
    std::fs::read_to_string(output)
        .unwrap()
        .lines()
        .map(|row| {
            let mut fields = row.split('\t');
            let address = fields.next().unwrap().to_owned();
            let text = STANDARD.decode(fields.nth(1).unwrap()).unwrap();
            (address, String::from_utf8(text).unwrap())
        })
        .collect()
}

/// Where an object goes by value hangs on more than its members, and one
/// moves the parameters after it. Of a right prototype with one, or with
/// more parameters than there are registers, a note says at most that it
/// could not be checked.
#[test]
fn a_call_that_does_not_come_back_has_its_result_returned_by_no_one() {
    for extension in ["dll", "so"] {
        let scratch = fixtures::Scratch::new(&format!("types-no-return-{extension}"));
        let file = format!("checked.{extension}");
        let text = stated(&scratch.0, &file, CHECKED_TABLE, &CHECKED);
        for (name, member) in [
            ("pick_or_fail", "->fail(m, 3"),
            ("pick_or_stop", "->stop(m, 3"),
            ("next_or_stop", "->stop(m, 3"),
        ] {
            let text = text(name, &[]);
            assert!(text.contains(member), "{extension} {name}: {text}");
            for line in text.lines().filter(|line| line.contains("the prototype")) {
                assert!(
                    line.contains("could not be checked"),
                    "{extension} {name}: {text}"
                );
            }
        }
    }
}

/// Seven arrays of 16 around one of none are 16 to the 7th elements of no
/// size: none of them is out of its place, and none is looked at.
#[test]
fn an_object_with_nested_arrays_of_nothing_is_shown_in_time() {
    let member = "struct Noted { double weight;";
    let none = format!("{member} int none{}[0];", "[16]".repeat(7));
    let table = CHECKED_TABLE.replace(member, &none);
    assert_ne!(table, CHECKED_TABLE);
    let scratch = fixtures::Scratch::new("types-objects-of-nothing");
    let text = stated(&scratch.0, "checked.so", &table, &CHECKED);
    let start = std::time::Instant::now();
    let text = text("pass_noted", &[]);
    assert!(text.contains("->noted"), "{text}");
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

#[test]
fn objects_by_value_are_never_said_not_to_fit() {
    for extension in ["dll", "so"] {
        let scratch = fixtures::Scratch::new(&format!("types-objects-{extension}"));
        let file = format!("checked.{extension}");
        let text = stated(&scratch.0, &file, CHECKED_TABLE, &CHECKED);
        for (name, member) in [
            // g++ returns the number in RAX and the weight in XMM0.
            ("id_sum", "->id("),
            // On the stack, the float in XMM0 and the double in XMM1: what
            // g++ passes is no list of the parameters.
            (
                "pass_tight",
                if extension == "so" {
                    "->tight)("
                } else {
                    "->tight("
                },
            ),
            // By its address, in RSI or RDX.
            ("pass_noted", "->noted("),
            // `p.x` is the lower half of the register `p` came in.
            ("halves", "->half("),
            // The code sets five registers and stack slots, and hands on `c`.
            ("pass_many", "->many("),
        ] {
            let text = text(name, &[]);
            assert!(
                text.contains(member) || name == "halves",
                "{extension} {name}: {text}"
            );
            for line in text.lines().filter(|line| speaks_of_a_prototype(line)) {
                assert!(
                    line.contains("could not be checked"),
                    "{extension} {name}: {text}"
                );
                for accusation in [
                    "the call shows",
                    "the code reads 8",
                    "the code passes",
                    "this function returns 8",
                ] {
                    assert!(!line.contains(accusation), "{extension} {name}: {text}");
                }
            }
        }
    }
}

/// The lines of a sweep do not say which calls they print. A note on one of
/// two calls of a member is there all the same.
#[test]
fn a_sweep_says_of_a_stated_table_what_decompile_says() {
    let wrong = CHECKED_TABLE.replace("int (*get)", "double (*get)");
    for extension in ["dll", "so"] {
        let scratch = fixtures::Scratch::new(&format!("types-table-sweep-{extension}"));
        let file = format!("checked.{extension}");
        let _ = stated(&scratch.0, &file, &wrong, &CHECKED);
        let store = scratch.0.join("store");
        let image = scratch.0.join("in").join(&file);
        let image = image.to_str().unwrap();
        let rows = exported(&store, image, &scratch.0.join("rows.tsv"));
        let notes = |text: &str| -> Vec<String> {
            text.split("/* ")
                .skip(1)
                .filter_map(|part| part.split(" */").next())
                .chain(text.lines().filter(|line| line.starts_with("// partial")))
                .filter(|note| speaks_of_a_prototype(note))
                .map(str::to_owned)
                .collect()
        };
        for signature in CHECKED {
            let name = signature.split('(').next().unwrap();
            let name = name.rsplit([' ', '*']).next().unwrap();
            let one = run(&store, &["decompile", image, name]);
            let one_text = one["pseudocode"].as_str().unwrap();
            let row = &rows[one["address"].as_str().unwrap()];
            assert_eq!(notes(row), notes(one_text), "{extension} {name}: {row}");
            if name == "get_twice" {
                let note = "the prototype returns nothing in RAX; whether this function returns it could not";
                assert!(row.contains(note), "{extension}: {row}");
            }
        }
    }
}

/// Where the code contradicts a stated prototype, the call says how, in tail
/// position too; what it does not contradict gets no note.
#[test]
fn a_prototype_the_code_contradicts_is_said_at_each_call() {
    let with = |changes: &[(&str, &str)]| {
        changes
            .iter()
            .fold(CHECKED_TABLE.to_owned(), |types, (is, was)| {
                assert!(types.contains(is), "{is}");
                types.replace(is, was)
            })
    };
    let widths = with(&[
        ("int (*sum)", "short (*sum)"),
        ("struct Meter *m, double x,", "struct Meter *m, float x,"),
        ("int (*get)", "short (*get)"),
        (
            "int (*put)(struct Meter *m, float",
            "int (*put)(struct Meter *m, double",
        ),
        ("double (*level)", "float (*level)"),
        ("struct Meter *(*next)", "int (*next)"),
    ]);
    let kinds = with(&[
        ("int (*get)", "void (*get)"),
        (
            "int (*put)(struct Meter *m, float x)",
            "int (*put)(struct Meter *m, int x)",
        ),
        ("double (*level)", "long long (*level)"),
        ("signed char (*sign)", "void (*sign)"),
        ("float (*pick)", "int (*pick)"),
    ]);
    // Without its first function, each member is the one after it.
    let shifted = with(&[("    int (*sum)(struct Meter *m, int i);\n", "")]);
    let no_float = "the prototype returns no float; the code reads XMM0";
    // A jump at the end: whether the callee comes back cannot be known.
    let maybe_xmm0 = "the prototype returns no float; whether the code reads XMM0 could not";
    let void =
        "// partial: a value is taken from a call through a member whose prototype returns none";
    let maybe_void = "// partial: whether a value is taken from a call through a member whose prototype returns none could not be checked";
    let maybe_float = "// partial: whether an integer is taken from a call through a member whose prototype returns a float could not be checked";
    let registers = "the code does not set the registers the prototype's parameters take";
    for (what, types, notes) in [
        (
            "widths",
            &widths,
            &[
                // Of a sum of more bytes fewer may be used.
                (
                    "total",
                    "whether the code reads more than the 2 bytes the prototype returns could not",
                ),
                (
                    "pick_one",
                    "parameter 2 of the prototype is a float; the code passes a double",
                ),
                (
                    "tail_get",
                    "whether the code reads more than the 2 bytes the prototype returns could not",
                ),
                (
                    "get_more",
                    "whether the code reads more than the 2 bytes the prototype returns could not",
                ),
                (
                    "next_of",
                    "whether the code reads more than the 4 bytes the prototype returns could not",
                ),
                (
                    "next_kept",
                    "the prototype returns 4 bytes; this function returns 8",
                ),
                (
                    "put_twice",
                    "parameter 2 of the prototype is a double; the code passes a float",
                ),
                // Handed on: how wide it is only the header says.
                ("put_given", "the arguments shown could not be checked"),
                (
                    "level_more",
                    "the prototype returns a float; the code reads a double",
                ),
                (
                    "tail_level",
                    "whether the code reads the float the prototype returns could not",
                ),
            ][..],
        ),
        (
            "kinds",
            &kinds,
            &[
                (
                    "tail_get",
                    "the prototype returns nothing in RAX; whether this function returns it could not",
                ),
                ("get_more", maybe_void),
                ("put_twice", registers),
                ("put_given", "the arguments shown could not be checked"),
                ("level_more", no_float),
                ("tail_level", maybe_xmm0),
                ("keep_sign", void),
                ("pick_one", no_float),
            ],
        ),
        (
            "shifted",
            &shifted,
            &[
                ("total", maybe_float),
                // `at` takes an object, which leaves nothing certain.
                (
                    "pick_one",
                    "the prototype returns no float; whether the code reads XMM0 could not",
                ),
                ("tail_get", registers),
                ("get_more", registers),
                ("put_twice", maybe_float),
                ("level_more", no_float),
                ("tail_level", maybe_xmm0),
                ("keep_sign", void),
            ],
        ),
    ] {
        for extension in ["dll", "so"] {
            let scratch = fixtures::Scratch::new(&format!("types-{what}-{extension}"));
            let file = format!("checked.{extension}");
            let text = stated(&scratch.0, &file, types, &CHECKED);
            for (name, holds) in notes {
                let text = text(name, &[]);
                assert!(
                    text.contains(holds),
                    "{what} {extension} {name}: no `{holds}` in\n{text}"
                );
            }
            if what == "widths" {
                // One byte of the sum is stored: two are enough.
                for name in ["keep_low", "keep_sign", "reset_all", "place"] {
                    let text = text(name, &[]);
                    assert!(!speaks_of_a_prototype(&text), "{extension} {name}: {text}");
                }
            }
        }
    }
}

/// A table that ends before the member a call reads, or whose members do not
/// start where it reads, names nothing.
#[test]
fn a_table_without_the_member_a_call_reads_names_none() {
    let end = CHECKED_TABLE.find("    int (*at)").unwrap();
    let close = CHECKED_TABLE.find("};\nstruct Meter {").unwrap();
    let short = format!("{}{}", &CHECKED_TABLE[..end], &CHECKED_TABLE[close..]);
    let moved = CHECKED_TABLE.replace(
        "struct Table {",
        "#pragma pack(4)\nstruct Table { int before;",
    );
    for (what, types, still) in [("short", &short, true), ("moved", &moved, false)] {
        for extension in ["dll", "so"] {
            let scratch = fixtures::Scratch::new(&format!("types-table-{what}-{extension}"));
            let file = format!("checked.{extension}");
            let text = stated(&scratch.0, &file, types, &CHECKED);
            assert_eq!(text("total", &[]).contains("->sum("), still, "{what}");
            for name in ["place", "tail_get", "put_twice", "level_more"] {
                let text = text(name, &[]);
                assert!(text.contains("(**("), "{what} {extension} {name}: {text}");
                for member in ["at", "get", "put", "level", "sign", "pick"] {
                    assert!(
                        !text.contains(&format!("->{member}(")),
                        "{what} {extension} {name}: {text}"
                    );
                }
            }
        }
    }
}

/// `configure` hands the whole register to an import: `int count` would be
/// another number, so the declaration stays, and the reply of `types-apply`
/// says that and why. `sum` uses 32 bits of its own (`rcx * 2 + 1 + rcx`):
/// the text declares them unsigned, and shows that type alone.
#[test]
fn applying_a_type_the_text_does_not_show_says_so() {
    let scratch = fixtures::Scratch::new("types-apply-shown");
    let image = fixture("../scalar_floats/msvc_o2.dll", &scratch.0.join("in"));
    let store = scratch.0.join("store");
    let path = image.to_str().unwrap();
    let [configure, sum] = ["0x18000238e", "0x180001060"];
    let apply = |address: &str, ty: &str| {
        run(
            &store,
            &[
                "types-apply",
                path,
                "--address",
                address,
                "--variable",
                "rcx",
                "--type",
                ty,
                "--name",
                "count",
            ],
        )
    };
    for (address, stored, why) in [
        (configure, "uint64_t", "8 bytes for rcx, and int has 4"),
        (sum, "uint32_t", "declares rcx by how the code uses it"),
    ] {
        for ty in ["int", "double"] {
            let answer = apply(address, ty);
            assert_eq!(answer["status"], "applied", "{answer}");
            let shown = &answer["shown"];
            assert_eq!(shown["in_text"], false, "{answer}");
            let declaration = format!("{stored} count");
            assert_eq!(shown["declaration"], *declaration, "{answer}");
            assert!(shown["instead"].as_str().unwrap().contains("signature"));
            assert!(text(&store, path, address, &[]).contains(&format!("({declaration})")));
            if ty == "int" {
                let reason = shown["reason"].as_str().unwrap();
                assert!(reason.contains(why), "{reason}");
                assert!(!reason.contains("something else"), "{reason}");
            }
        }
    }
    for (address, ty, shown) in [
        (configure, "struct Node *", "(struct Node *count)"),
        (sum, "unsigned int", "(uint32_t count)"),
    ] {
        let answer = apply(address, ty);
        assert_eq!(answer["shown"]["in_text"], true, "{answer}");
        assert!(text(&store, path, address, &[]).contains(shown));
    }
}

/// The steps of docs/stating-classes.md. `walk` goes through the shapes from
/// `last` on, calls `area` of each and adds `k` where `rank` is not 0.
#[test]
fn a_class_is_stated_step_by_step() {
    for (file, last, walk, low_half, low) in [
        (
            "calls.dll",
            "0x180003088",
            "0x180001380",
            "0x1800011d0",
            "rcx",
        ),
        ("calls.so", "0x4000", "0x1150", "0x12f0", "rdi"),
    ] {
        let scratch = fixtures::Scratch::new(&format!("types-steps-{file}"));
        let image = fixture(&format!("../stated_calls/{file}"), &scratch.0.join("in"));
        let store = scratch.0.join("store");
        let path = image.to_str().unwrap();
        run(
            &store,
            &[
                "types-define",
                path,
                "--c",
                "struct Shape;
                 struct ShapeTable {
                     int (*area)(struct Shape *s, int n);
                     int (*rim)(struct Shape *s, int n);
                     int (*rank)(struct Shape *s, int n);
                 };
                 struct Shape { struct ShapeTable *table; int k; struct Shape *next; };",
            ],
        );
        let typed = |flags: &[&str]| {
            let mut arguments = vec!["types-apply", path, "--address"];
            arguments.extend(flags);
            run(&store, &arguments)
        };
        let check = |name: &str| {
            let text = text(&store, path, walk, &[]);
            for part in [
                format!("struct Shape *{name} = "),
                format!("{name}->table->area({name}, {low})"),
                format!("{name}->table->rank({name}, 1)"),
                format!("{name}->k"),
                format!("{name} = {name}->next;"),
            ] {
                assert!(text.contains(&part), "{file}: no {part} in {text}");
            }
            text
        };
        // Named, the variable keeps its type and has one name throughout.
        let answer = typed(&[
            walk,
            "--variable",
            "v1",
            "--type",
            "struct Shape *",
            "--name",
            "s",
        ]);
        assert_eq!(answer["shown"]["in_text"], true, "{file}: {answer}");
        assert_eq!(answer["shown"]["declaration"], "struct Shape *s", "{file}");
        assert!(!check("s").contains("v1"), "{file}");
        typed(&[
            last,
            "--global",
            "--type",
            "struct Shape *",
            "--name",
            "first_shape",
        ]);
        let text = check("s");
        // The library reads its own global through the GOT.
        assert_eq!(
            text.contains("struct Shape *s = first_shape;"),
            file == "calls.dll"
        );

        // The code uses the low half of the register, and so does the text.
        for (ty, shown) in [("int", false), ("unsigned int", true)] {
            let answer = typed(&[low_half, "--variable", low, "--type", ty]);
            assert_eq!(answer["shown"]["in_text"], shown, "{file}: {answer}");
            let reason = answer["shown"]["reason"].as_str().unwrap_or_default();
            assert!(!reason.contains("something else"), "{file}: {reason}");
            assert!(!reason.contains("computes"), "{file}: {reason}");
        }
    }
}

/// `names.cpp`: `halt` does not come back. MSVC jumps to it at the end of a
/// function with another result, as to `get`, whose result is handed on; to
/// `level` both compilers make a call, and a return of the function follows.
#[test]
fn a_jump_at_the_end_does_not_say_what_the_callee_returns() {
    let table = |level: &str| {
        format!(
            "struct Unit;
             struct UnitTable {{
                 int (*halt)(struct Unit *u, int n);
                 char (*get)(struct Unit *u, int n);
                 {level} (*level)(struct Unit *u, int n);
             }};
             struct Unit {{ struct UnitTable *table; int id; float f; char *text; }};"
        )
    };
    let signatures = [
        "float number_or_halt(struct Unit *u, int n)",
        "char *text_or_halt(struct Unit *u, int n)",
        "int hand_on(struct Unit *u, int n)",
        "float level_kept(struct Unit *u, int n)",
    ];
    for extension in ["dll", "so"] {
        let of = |level: &str| {
            let scratch = fixtures::Scratch::new(&format!("types-halt-{level}-{extension}"));
            let file = format!("../stated_calls/names.{extension}");
            let shown = stated(&scratch.0, &file, &table(level), &signatures);
            ["number_or_halt", "text_or_halt", "hand_on", "level_kept"].map(|name| shown(name, &[]))
        };
        let [number, text, hand_on, right] = of("float");
        for shown in [&number, &text] {
            assert!(shown.contains("->halt("), "{extension}: {shown}");
            for line in shown.lines().filter(|line| line.contains("->halt(")) {
                assert!(!line.contains("this function returns XMM0"), "{line}");
                assert!(!line.contains("this function returns 8"), "{line}");
            }
        }
        // `char get`, whose `int` the function returns: it may not come back.
        assert!(
            hand_on.contains("whether the code reads more than the 1 byte"),
            "{extension}: {hand_on}"
        );
        assert!(right.contains("->level(u"), "{extension}: {right}");
        assert!(
            !right.contains("the prototype returns"),
            "{extension}: {right}"
        );
        let [.., wrong] = of("int");
        assert!(
            wrong.contains("the prototype returns no float; this function returns XMM0"),
            "{extension}: {wrong}"
        );
    }
}

/// A variable's name is no reason for another text: whichever pointer is
/// stated for a value, whether it fits every use or not, the text with
/// `--name` is the one without it but for the name. In `fill`, `int *` fits
/// the stores at 8 and 12 and not the eight bytes at 0.
#[test]
fn a_name_changes_nothing_else_in_the_text() {
    let mut converted = 0;
    for (file, functions) in [
        ("stated_calls/names.dll", &["fill"][..]),
        ("stated_calls/names.so", &["fill"]),
        ("stated_calls/calls.dll", &["walk", "spread"]),
        ("stated_calls/calls.so", &["walk", "rarely"]),
        ("stated_tables/tables.dll", &["call_move"]),
        ("stated_tables/tables.so", &["call_move"]),
    ] {
        let scratch = fixtures::Scratch::new(&format!("types-named-{}", file.replace('/', "-")));
        let image = fixture(&format!("../{file}"), &scratch.0.join("in"));
        let store = scratch.0.join("store");
        let path = image.to_str().unwrap();
        let cell = "struct Cell { long long whole; int low; int high; struct Cell *next; };";
        run(&store, &["types-define", path, "--c", cell]);
        for function in functions {
            let shown = run(&store, &["decompile", path, function]);
            let address = shown["address"].as_str().unwrap();
            let plain = shown["pseudocode"].as_str().unwrap();
            let variables: std::collections::BTreeSet<&str> = plain
                .lines()
                .filter(|line| !line.starts_with("//"))
                .flat_map(|line| line.split(|c: char| !c.is_ascii_alphanumeric() && c != '_'))
                .filter(|word| {
                    word.starts_with("local_")
                        || word.strip_prefix('v').is_some_and(|digits| {
                            !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
                        })
                })
                .collect();
            assert!(!variables.is_empty(), "{file} {function}: {plain}");
            for variable in variables {
                for ty in [
                    "struct Cell *",
                    "unsigned char *",
                    "int *",
                    "long long *",
                    "struct Cell **",
                ] {
                    let state = |name: &[&str]| {
                        let mut arguments = vec!["types-apply", path, "--address", address];
                        arguments.extend(["--variable", variable, "--type", ty]);
                        arguments.extend(name);
                        let answer = run(&store, &arguments);
                        assert_eq!(answer["status"], "applied", "{answer}");
                        text(&store, path, address, &[])
                    };
                    let unnamed = state(&[]);
                    let named = state(&["--name", "zz_named"]);
                    assert_eq!(
                        named.replace("zz_named", variable),
                        unnamed,
                        "{file} {function} {variable} {ty}"
                    );
                    converted += usize::from(unnamed.contains(&format!("(({ty}){variable})")));
                }
                run(
                    &store,
                    &[
                        "types-remove",
                        path,
                        "--kind",
                        "variable",
                        "--address",
                        address,
                        "--variable",
                        variable,
                    ],
                );
            }
        }
    }
    // Where the declaration stays, the casts are what makes it right.
    assert!(converted > 0);
}

/// `typed_pointers`: a call through a parameter, a global, a table behind one
/// or a local copy is one of the type the debug information gives the
/// pointer, with what that lists, in its order.
#[test]
fn a_call_through_a_typed_pointer_passes_what_its_type_lists() {
    let scratch = fixtures::Scratch::new("types-pointers");
    for (at, text) in both_images(&scratch.0, "pointers").into_iter().enumerate() {
        let elf = at == 1;
        for (function, call) in [
            ("by_parameter", "search(item, (uint32_t)item->count)"),
            ("by_table", "g_table->find(item, 3)"),
            ("by_local", "v1(item, (uint32_t)key + 1)"),
            ("any_number", ", (uint32_t)item->id, (uint32_t)item->count"),
            // System V lists numbers after the integers: `by` is in XMM0,
            // where the caller received it. No integer of the caller goes on.
            ("handed_number", "scale(0xe, "),
            ("number_alone", "curve(/*double*/ (double)item->low"),
        ] {
            let shown = text(function);
            assert!(shown.contains(call), "{function}: {shown}");
            assert!(!shown.contains("(*(uint64_t)"), "{function}: {shown}");
        }
        let number = text("handed_number");
        let handed = if elf {
            "scale(0xe, by)"
        } else {
            "scale(0xe, /*xmm1*/ by)"
        };
        assert!(number.contains(handed), "{number}");
        assert!(!text("number_alone").contains("curve(item"), "{elf}");
        // An `int` may not overflow, where the machine's number wraps.
        let product = text("wrapped");
        assert!(product.contains("search(item, (uint32_t)key)"), "{product}");
        for call in ["search(item", "g_table->find(item, 1)"] {
            for (at, _) in product.match_indices(call) {
                let whole = product[..at].ends_with(" = ");
                assert!(whole || product[..at].ends_with("(uint32_t)"), "{product}");
            }
        }
        // What converts an argument stays with it.
        let converted = text("converted");
        let blend = if elf {
            "blend((uint8_t)((uint32_t)part != 0), by, "
        } else {
            "blend(((uint32_t)part != 0), /*xmm1*/ by, (uint8_t)part)"
        };
        assert!(converted.contains(blend), "{converted}");
        // The copy is declared as what it is.
        let local = text("by_local");
        let convention = if elf { "" } else { "__cdecl " };
        let copy = format!("int ({convention}*v1)(struct Item *, int) = g_table->find;");
        assert!(local.contains(&copy), "{local}");
        // Which member of the union it calls is not known, and an integer has
        // no type to call it by.
        assert!(
            text("either").contains("(*one->find)("),
            "{}",
            text("either")
        );
        let integer = text("no_pointer");
        assert!(integer.contains("(*(uint64_t)address)("), "{integer}");
        // Nor of a copy, which calls with the number its member takes; where
        // all the members are of one type, the copy is.
        let copied = text("either_copied");
        assert!(
            copied.contains("(*v1)((uint32_t)item->id, /*float*/ by + by)"),
            "{copied}"
        );
        assert!(
            !copied.contains("v1)(struct Item *, int)") && !copied.contains("v1)(int, float)"),
            "{copied}"
        );
        let same = text("same_copied");
        assert!(
            same.contains(&format!(
                "int ({convention}*v1)(struct Item *, int) = one->"
            )),
            "{same}"
        );
        // The number is the first argument. A list that has it last is no
        // call by the pointer's type, nor is one without the object.
        let many = text("many_arguments");
        let list = if elf {
            "(*(uint64_t)many)(1, 2, 3, 4, 5, "
        } else {
            "many(/*float*/ by + by, 1, 2, 3, 4, 5, "
        };
        assert!(many.contains(list), "{many}");
        assert!(!elf || text("by_value").contains("(*(uint64_t)take)("));
        // Nor one that has the members of an object as arguments.
        for (function, member) in [("member_point", "move"), ("member_span", "cut")] {
            let shown = text(function);
            let typed = shown.contains(&format!("places->{member}("));
            assert_eq!(typed, !elf, "{function}: {shown}");
            let raw = shown.contains(&format!("(*(uint64_t)places->{member})("));
            assert_eq!(raw, elf, "{function}: {shown}");
            let said = shown.contains("the arguments shown could not be checked");
            assert!(said || !elf, "{function}: {shown}");
        }
        // A variable that holds the member's value stays what is called.
        let fill = text("member_fill");
        let callee = if elf { "(*v1)(" } else { " = places->fill;" };
        assert!(
            fill.contains(callee) && !fill.contains("(uint64_t)fill"),
            "{fill}"
        );
        // It does not list the object on the stack.
        let said = fill.contains("the arguments shown could not be checked");
        assert_eq!(said, elf, "{fill}");
        // A number on the stack is that number, not its bits as an integer.
        let late = text("late_numbers");
        assert!(late.contains("late((uint32_t)key, 1, 2, 3, "), "{late}");
        assert!(late.contains(" 2.5f") && late.contains(" 1.5"), "{late}");
        assert!(!late.contains("_bits("), "{late}");
        // Arguments the declared type does not list stay in the call, which
        // under System V is none by that type.
        let other = text("other_type");
        let any = if elf { "(*(uint64_t)any)" } else { "any" };
        assert!(
            other.contains(&format!(
                "{any}((uint32_t)((uint64_t)key + 1), /*float*/ by + by)"
            )),
            "{other}"
        );
        if !elf {
            let global = text("by_global");
            assert!(
                global.contains("(__cdecl *v1)(struct Item *, int) = g_hook;")
                    && global.contains("v1(item, 7)"),
                "{global}"
            );
        }
    }
}

/// `typed_copied`: an address the source writes as an element's is one in
/// the calls that copy memory, and stays a number of bytes where the callee
/// may not have such a pointer or no whole element is at that place.
#[test]
fn an_address_a_copy_is_given_is_of_the_element_the_source_names() {
    let scratch = fixtures::Scratch::new("types-copied");
    for text in both_images_as(&scratch.0, "copied", true) {
        // The first argument of the call of `callee` in `function`.
        let given = |function: &str, callee: &str| {
            let text = text(function);
            let (_, rest) = (text.lines())
                .find_map(|line| line.trim().split_once(&format!("{callee}(")))
                .unwrap_or_else(|| panic!("no {callee} in\n{text}"));
            rest.split(", ").next().unwrap().to_owned()
        };
        for (function, callee, element) in [
            ("clear_items", "memset", "&l->items[at]"),
            ("copy_fixed", "memcpy", "&l->marks[at]"),
        ] {
            assert_eq!(given(function, callee), element, "{function}");
        }
        // `l->marks + l->top`, `l->marks + at`: the variable is the member.
        let moved = text("move_top");
        let call = moved
            .lines()
            .find(|line| line.contains("memmove("))
            .unwrap();
        assert_eq!(call.matches("(&v1[").count(), 1, "{moved}");
        assert!(call.contains(", &v1[at], "), "{moved}");
        // To what is `const` or `volatile`, half an element, an element
        // counted in 32 bits, and in memory nothing says anything of.
        for function in [
            "break_fixed",
            "copy_ports",
            "copy_halves",
            "copy_short",
            "copy_any",
        ] {
            let to = given(function, "memcpy");
            assert!(!to.contains('['), "{function}: {to}");
            assert!(to.contains("at * 4"), "{function}: {to}");
        }
    }
}

/// `typed_overlap`: the run-time library's `memcpy` is its `memmove`, and the
/// source gives it ranges that overlap. The text names the function that may
/// have them, whichever record says which name.
#[test]
fn the_body_memcpy_shares_with_memmove_may_be_given_ranges_that_overlap() {
    let scratch = fixtures::Scratch::new("types-overlap");
    let file = |ending: &str| {
        let name = format!("../typed_overlap/overlap.{ending}");
        fixture(&name, &scratch.0.join("in"))
    };
    let (dll, pdb) = (file("dll"), file("pdb"));
    let store = scratch.0.join("store");
    let loaded = run(
        &store,
        &["types-load", dll.to_str().unwrap(), pdb.to_str().unwrap()],
    );
    assert_eq!(loaded["status"], "applied", "{loaded}");
    let id = loaded["binary_id"].as_str().unwrap();
    for arguments in [vec![], vec!["--readable"]] {
        for (function, given) in [("shift_up", "memmove("), ("fill_from", "memmove(p, q, ")] {
            let mut all = vec!["decompile", id, function];
            all.extend(&arguments);
            let shown = run(&store, &all);
            let text = shown["pseudocode"].as_str().unwrap();
            assert!(text.contains(given), "{text}");
            assert!(!text.contains("memcpy"), "{text}");
        }
    }
}

/// `typed_strides`: the member that points at the first of an array of
/// `Whole` is declared as a pointer to its base `First`. What lies behind the
/// base in an element is no member of `First`, however many of those fit.
#[test]
fn a_member_behind_the_base_class_is_not_named_as_one_of_the_base() {
    let scratch = fixtures::Scratch::new("types-strides");
    for readable in [false, true] {
        let scratch = scratch.0.join(if readable { "a" } else { "b" });
        for text in both_images_as(&scratch, "strides", readable) {
            let shown = text("fill_whole");
            // `f->f1` and `f->f0` are read from the first base itself.
            assert_eq!(shown.matches("f1").count(), 1, "{shown}");
            assert_eq!(shown.matches("f0").count(), 1, "{shown}");
            assert!(shown.contains("field_10 = "), "{shown}");
            assert!(shown.contains("field_1c = "), "{shown}");
            let shown = text("walk_whole");
            assert!(!shown.contains(".f") && !shown.contains("->f0"), "{shown}");
        }
    }
}

/// `typed_strides`: `sqrtss` changes the lowest lane of what the call
/// returned, and `movmskps` reads all four of the changed value. The text
/// reads it once for each lane, so it has to be given its value before.
#[test]
fn a_value_whose_lanes_are_read_one_by_one_is_assigned_before() {
    let scratch = fixtures::Scratch::new("types-lanes");
    for text in both_images_as(&scratch.0, "strides", true) {
        let shown = text("root_lanes");
        let line = |of: &str| {
            let found = shown.lines().find(|line| line.contains(of));
            found.unwrap_or_else(|| panic!("no {of}\n{shown}")).trim()
        };
        let (value, given) = line("sqrtf(").split_once(" = ").unwrap();
        let value = value.rsplit(' ').next().unwrap();
        assert!(given.starts_with("__insert32_into128_at0("), "{shown}");
        let lanes = line("return ");
        for shift in [31, 63, 95, 127] {
            assert!(lanes.contains(&format!("({value} >> {shift})")), "{shown}");
        }
    }
}

/// `typed_strides`: the source passes 18 and 20 numbers, and the text lists
/// each. Of 24 it lists the first ones, and says that it stops there.
#[test]
fn a_call_lists_every_argument_or_says_where_it_stops() {
    let scratch = fixtures::Scratch::new("types-many-arguments");
    let input = scratch.0.join("in");
    let store = scratch.0.join("store");
    let file = |ending: &str| fixture(&format!("../typed_strides/strides.{ending}"), &input);
    let (dll, pdb, so) = (file("dll"), file("pdb"), file("so"));
    for (files, registers) in [(vec![dll, pdb], 4), (vec![so], 6)] {
        let mut load = vec!["types-load"];
        load.extend(files.iter().map(|file| file.to_str().unwrap()));
        let loaded = run(&store, &load);
        let id = loaded["binary_id"].as_str().unwrap();
        for (function, count, last) in [
            ("pass_many", 18, Some("0x76")),
            ("pass_most", 20, Some("0x78")),
            ("pass_more", 24, None),
        ] {
            let shown = run(&store, &["decompile", id, function]);
            let text = shown["pseudocode"].as_str().unwrap();
            let text = &text.replace("/*low 32*/ ", "");
            let call = text.split("return").last().unwrap();
            let start = call.find("e(0x65").or(call.find("y(0x65"));
            let start = start.or(call.find("t(0x65")).expect(text) + 2;
            let list = call[start..]
                .split_once(") ")
                .or(call[start..].split_once(");"));
            let mut given: Vec<&str> = list.expect(text).0.split(", ").collect();
            let known = |at: usize| format!("{:#x}", 0x65 + at);
            let stops = given.last() == Some(&"?");
            if stops {
                given.pop();
            }
            // The last but one of all is the sum, there or in a variable.
            for (at, argument) in given.iter().enumerate() {
                if at + 2 != count {
                    assert_eq!(**argument, known(at), "{at}: {text}");
                } else {
                    let sum = format!("k + {}", known(at));
                    assert!(!argument.starts_with("0x") && text.contains(&sum), "{text}");
                }
            }
            match last {
                Some(last) => {
                    assert!(!stops && given.len() == count, "{text}");
                    assert_eq!(given.last(), Some(&last), "{text}");
                    assert_eq!(shown["status"], "complete", "{text}");
                }
                None => {
                    assert!(stops && given.len() == registers + 16, "{text}");
                    assert_eq!(shown["status"], "partial", "{text}");
                }
            }
        }
    }
}

/// `typed_handed`: a function that hands on its stack arguments with a jump
/// has all of them as parameters, and hands on each in its place. Where the
/// callee takes more than are listed, the text says that the list stops.
#[test]
fn a_jump_hands_on_parameters_and_no_variable_without_a_value() {
    let scratch = fixtures::Scratch::new("types-handed");
    let input = scratch.0.join("in");
    let store = scratch.0.join("store");
    let file = |ending: &str| fixture(&format!("../typed_handed/handed.{ending}"), &input);
    let (dll, pdb, so) = (file("dll"), file("pdb"), file("so"));
    // Without the types first, then with them.
    let views = [
        (vec![dll.clone()], 4),
        (vec![so.clone()], 6),
        (vec![dll, pdb], 4),
        (vec![so], 6),
    ];
    for (view, (files, registers)) in views.into_iter().enumerate() {
        let store = store.join(view.to_string());
        let command = if view < 2 { "import" } else { "types-load" };
        let mut load = vec![command];
        load.extend(files.iter().map(|file| file.to_str().unwrap()));
        let loaded = run(&store, &load);
        let id = loaded["binary_id"].as_str().unwrap();
        for (function, count) in [
            ("hand_twenty", 20),
            ("hand_more", 24),
            ("hand_changed", 20),
            ("hand_few_changed", 8),
            ("hand_replaced", 20),
        ] {
            for readable in [false, true] {
                let mut arguments = vec!["decompile", id, function];
                arguments.extend(readable.then_some("--readable"));
                let shown = run(&store, &arguments);
                let text = shown["pseudocode"].as_str().unwrap();
                let text = &text
                    .replace("/*low 32*/ ", "")
                    .replace("(uint64_t)", "")
                    .replace("(uint32_t)", "")
                    .replace("(int)", "");
                let (header, body) = text.split_once(") {").expect(text);
                let parameters: Vec<&str> = header
                    .split_once(&format!("{function}("))
                    .expect(text)
                    .1
                    .split(", ")
                    .map(|parameter| parameter.rsplit([' ', '*']).next().unwrap())
                    .collect();
                // A stack slot named in the text is a parameter, or something
                // is assigned to it.
                for word in body.split(|c: char| !c.is_alphanumeric() && c != '_') {
                    if word.starts_with("stack_") || word.starts_with("home_") {
                        assert!(
                            parameters.contains(&word) || body.contains(&format!("{word} = ")),
                            "{word}: {text}"
                        );
                    }
                }
                let call = body.split("take_").nth(1).expect(text);
                let list = call.split_once('(').unwrap().1;
                let end = [");", ") /*"].iter().filter_map(|end| list.find(end)).min();
                let list = &list[..end.expect(text)];
                let mut given: Vec<&str> = list.split(", ").collect();
                let stops = given.last() == Some(&"?");
                if stops {
                    given.pop();
                }
                let whole = count <= registers + 16;
                assert_eq!(stops, !whole, "{text}");
                assert_eq!(given.len(), count.min(registers + 16), "{text}");
                if !whole {
                    assert_eq!(shown["status"], "partial", "{text}");
                }
                if function == "hand_twenty" || function == "hand_more" {
                    // The first is handed on plus one, the rest as they came;
                    // where `cl` pushes them anew, through a variable each.
                    assert!(given.len() <= parameters.len(), "{text}");
                    for (at, argument) in given.iter().enumerate().skip(1) {
                        let set = format!(" {argument} = {};", parameters[at]);
                        assert!(
                            *argument == parameters[at] || body.contains(&set),
                            "{at}: {text}"
                        );
                    }
                }
            }
        }
    }
}

/// `typed_handed`: the names of the 24 parameters come from the debug
/// information. One the header does not list is no local of its name, which
/// nothing would assign.
#[test]
fn a_parameter_past_the_header_is_no_local_without_a_value() {
    let scratch = fixtures::Scratch::new("types-handed-received");
    for readable in [false, true] {
        let scratch = scratch.0.join(if readable { "a" } else { "b" });
        for text in both_images_as(&scratch, "handed", readable) {
            for (function, whole) in [("take_twenty", true), ("take_more", false)] {
                let shown = text(function);
                let start = shown.find(&format!("{function}(")).expect(&shown);
                let (header, body) = shown[start..].split_once(") {").expect(&shown);
                let mut last = 0;
                for name in (0..24).map(|at| format!("{}{}", ["a", "b", "c"][at / 10], at % 10)) {
                    let listed = header.split([' ', ',', '*']).any(|word| word == name);
                    let declared = body
                        .lines()
                        .any(|line| line.trim() == format!("int {name};"));
                    assert!(!declared, "{name}: {shown}");
                    last += usize::from(listed);
                }
                assert!(if whole { last == 20 } else { last >= 20 }, "{shown}");
            }
        }
    }
}

/// `relay` and `relay_flag` (`tests/fixtures/passed_arguments/handed.cpp`)
/// end in a jump through a virtual function, which may read more of a stack
/// slot than the caller wrote. Their prototypes declare an `int` in the 32
/// bits written and a `bool` in the 8: no bit above belongs to them, and the
/// callers are complete under the types. Declared wider than what was
/// written, or not at all, they stay partial.
#[test]
fn a_prototype_no_wider_than_the_store_settles_a_stack_argument() {
    // The image, `passes_a_number`, `passes_a_flag`, and what they call.
    for (image, callers, relay, relay_flag) in [
        (
            "handed_o1",
            ["passes_a_number", "passes_a_flag"],
            "0x180001024",
            "0x180001040",
        ),
        (
            "handed_o2",
            ["passes_a_number", "passes_a_flag"],
            "0x180001030",
            "0x180001050",
        ),
    ] {
        let scratch = fixtures::Scratch::new(&format!("types-settled-{image}"));
        let input = scratch.0.join("in");
        let dll = fixture(&format!("../passed_arguments/{image}.dll"), &input);
        let pdb = fixture(&format!("../passed_arguments/{image}.pdb"), &input);
        let dll = dll.to_str().unwrap();
        let check = |store: &Path, function: &str, call: &str, partial: bool| {
            let status = if partial { "partial" } else { "complete" };
            let shown = run(store, &["decompile", dll, function]);
            let at = format!("{image} {function}: {shown}");
            assert_eq!(shown["status"], status, "{at}");
            assert_eq!(shown["decompilation"]["status"], status, "{at}");
            let end = shown["decompilation"]["line_count"].to_string();
            // A page of the text and one past its last line say the same.
            for offset in ["2", &end] {
                let page = run(store, &["decompile", dll, function, "--offset", offset]);
                assert_eq!(page["status"], status, "{at}: {page}");
            }
            for view in [&[][..], &["--readable"]] {
                let text = text(store, dll, function, view);
                assert_eq!(text.contains("// partial: "), partial, "{text}");
                // The plain view converts a wider variable, as C does.
                let plain = text.replace("(int)", "");
                assert!(plain.contains(call), "{call}: {text}");
            }
            // Without the types nothing says how wide the parameters are.
            let untyped = text(store, dll, function, &["--no-types"]);
            assert!(untyped.contains("// partial: "), "{untyped}");
            assert!(untyped.contains(", ?)"), "{untyped}");
        };
        let store = scratch.0.join("pdb");
        run(&store, &["types-load", dll, pdb.to_str().unwrap()]);
        check(&store, callers[0], "relay(row, k, 2, 3, ", false);
        check(&store, callers[1], "relay_flag(row, k, 2, 3, ", false);
        let rows = scratch.0.join("rows.tsv");
        for (name, view) in [("readable.tsv", &["--readable"][..]), ("rows.tsv", &[])] {
            let output = scratch.0.join(name);
            let args = ["sweep-export", dll, "--output", output.to_str().unwrap()];
            let summary = run(&store, &[&args[..], view].concat());
            assert_eq!(summary["complete_under_types"], 2, "{summary}");
            assert_eq!(summary["partial_under_types"], 0, "{summary}");
        }
        let rows = std::fs::read_to_string(&rows).unwrap();
        let settled: Vec<&str> = rows
            .lines()
            .filter(|row| row.contains("\"complete_under_types\":true"))
            .collect();
        assert_eq!(settled.len(), 2, "{rows}");
        for row in settled {
            assert_eq!(row.split('\t').nth(1), Some("complete"), "{row}");
        }

        // A 64-bit parameter over 32 bits written, an `int` over 8.
        let store = scratch.0.join("wide");
        for (callee, signature) in [
            (
                relay,
                "int relay(void *row, int a, int b, int c, long long d)",
            ),
            (
                relay_flag,
                "int relay_flag(void *row, int a, int b, int c, int d, int e)",
            ),
        ] {
            let args = ["types-apply", dll, "--address", callee, "--signature"];
            let applied = run(&store, &[&args[..], &[signature]].concat());
            assert_eq!(applied["status"], "applied", "{applied}");
        }
        check(&store, callers[0], "/*low 32*/ ", true);
        check(&store, callers[1], "/*low 8*/ ", true);
        // One parameter too few says nothing of the last slot.
        let store = scratch.0.join("short");
        let signature = "int relay_flag(void *row, int a, int b, int c, int d)";
        let args = ["types-apply", dll, "--address", relay_flag, "--signature"];
        run(&store, &[&args[..], &[signature]].concat());
        check(&store, callers[1], "/*low 8*/ ", true);
    }
}

/// Names that begin, end and consist of letters outside ASCII: every function
/// is printed, and each name is one C name, spelled alike in the header, in
/// the body and where it is called. The lines are the source's.
#[test]
fn a_name_outside_ascii_is_one_name_of_the_text() {
    // The letters of `text` by their numbers, as C can name them.
    let spelled = |text: &str| -> String {
        text.chars()
            .map(|c| match c.is_ascii() {
                true => c.to_string(),
                false => format!("_u{:04x}", u32::from(c)),
            })
            .collect()
    };
    let scratch = fixtures::Scratch::new("types-accents");
    for (image, debug) in [("accents.so", None), ("accents.dll", Some("accents.pdb"))] {
        let input = scratch.0.join("input");
        let file = |name: &str| fixture(&format!("../typed_accents/{name}"), &input);
        let binary = file(image);
        let binary = binary.to_str().unwrap();
        let debug = debug.map(|name| file(name).to_str().unwrap().to_owned());
        let store = scratch.0.join(image);
        let mut load = vec!["types-load", binary];
        load.extend(debug.as_deref());
        run(&store, &load);
        for (number, view) in [&["--readable"][..], &[], &["--no-types"]]
            .iter()
            .enumerate()
        {
            let output = scratch.0.join(format!("{image}.{number}.tsv"));
            let args = ["sweep-export", binary, "--output", output.to_str().unwrap()];
            run(&store, &[&args[..], view].concat());
        }
        for (function, wanted) in [
            ("f0", &["(struct Ä *ä) {", "ä->ü * 3", "ä->ñ[2]"][..]),
            (
                "f1",
                &[
                    "(struct Größé *ß, int é) {",
                    "ß->ßa <= é || ß->aß == 0",
                    "ß->名 != 0",
                ],
            ),
            (
                "f2",
                &["int kß) {", "struct Größé *v2 = é;", "v2 = v2->nächsté;"],
            ),
            ("f3", &["int éa) {", "zähle(ä, éa)", "é(ß)"]),
            ("f4", &["(struct Größé *aé) {", "aé->aß", "aé->é", "aé->ßa"]),
            ("f5", &["é->ö == éA) return é->ä.ü;", "!é->ê", "é->ä.ñ[1]"]),
            (
                "f6",
                &["struct Ä ä;", "ä.ü = é;", "ä.ñ[0] = é * 3", "zähle(&ä, 1)"],
            ),
            ("f7", &["(int ß) {", "holé(ß)"]),
        ] {
            let text = text(&store, binary, function, &["--readable"]);
            // The debug information's own spelling stays in no line of code.
            let code: Vec<&str> = (text.lines())
                .filter(|line| !line.trim_start().starts_with("//"))
                .collect();
            let code = code.join("\n").replace("(uint32_t)", "");
            assert!(code.is_ascii() && !code.contains('\\'), "{image}: {code}");
            for part in wanted {
                let part = spelled(part);
                assert!(code.contains(&part), "{image} {function} {part}: {code}");
            }
        }
    }
}

/// `é` is printed as `_u00e9`, but not where another name of the image reads
/// so already: that one stays, and `é` gets a spelling no name has. Two names
/// of the source never become one, or `m->é - m->_u00e9` would be 0.
#[test]
fn a_letter_outside_ascii_never_makes_the_name_of_another() {
    let spelled = |text: &str| text.replace('é', "_uu00e9").replace('ä', "_uu00e4");
    let spelled = |text: &str| spelled(text).replace('É', "_uu00c9");
    let scratch = fixtures::Scratch::new("types-spelled");
    for (image, debug) in [("spelled.so", None), ("spelled.dll", Some("spelled.pdb"))] {
        let input = scratch.0.join("input");
        let file = |name: &str| fixture(&format!("../typed_spelled/{name}"), &input);
        let binary = file(image);
        let binary = binary.to_str().unwrap();
        let debug = debug.map(|name| file(name).to_str().unwrap().to_owned());
        let store = scratch.0.join(image);
        let mut load = vec!["types-load", binary];
        load.extend(debug.as_deref());
        run(&store, &load);
        for (function, wanted) in [
            ("m0", &["m->cé1 - m->c_u00e91 * 2"][..]),
            ("m1", &["m->cé1 = k;", "m->c_u00e91;"]),
            ("e0", &["] = mäx;", " + 2] = m_u00e4x;"]),
            (
                "t0",
                &["(struct TÉ *p, struct T_u00c9 *q)", "p->b + q->z * 2"],
            ),
            ("v0", &["(struct TÉ *p)", "->é(p, 3"]),
            ("v1", &["(struct TÉ *p)", "->_u00e9(p, 4"]),
            ("v2", &["(struct T_u00c9 *q)", "->dos(q, 5"]),
            ("p0", &["(int aéb, int a_u00e9b)"]),
        ] {
            let text = text(&store, binary, function, &["--readable"]);
            for part in wanted {
                let part = spelled(part);
                assert!(text.contains(&part), "{image} {function} {part}: {text}");
            }
        }
        // g++ reads the globals through its table of addresses.
        if image == "spelled.dll" {
            let text = text(&store, binary, "g0", &["--readable"]);
            assert!(text.contains(&spelled("return gé - g_u00e9 * 3")), "{text}");
        }
    }
}
