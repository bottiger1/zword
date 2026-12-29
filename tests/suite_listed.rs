//! Cargo does not look for test files by itself here (`autotests = false`):
//! `Cargo.toml` lists them, and most are modules of a `suite_*.rs`. These
//! tests fail when a file of tests/ is in neither place, so that no test is
//! left out unseen.

use std::{collections::BTreeMap, fs, path::Path};

/// The name and the `test` flag of each line in the `test = [` list.
fn listed(manifest: &str) -> BTreeMap<String, bool> {
    let list = manifest.split_once("\ntest = [\n").unwrap().1;
    let mut out = BTreeMap::new();
    for line in list.split_once("\n]\n").unwrap().0.lines() {
        let entry = line.strip_prefix("    { name = \"").unwrap();
        let (name, rest) = entry.split_once('"').unwrap();
        let runs = match rest {
            " }," => true,
            ", test = false }," => false,
            _ => panic!("not understood: {line}"),
        };
        assert!(out.insert(name.to_owned(), runs).is_none(), "twice: {line}");
    }
    out
}

/// The files a suite takes in. It has comments, one `allow` and modules.
fn modules(suite: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut lines = suite.lines();
    while let Some(line) = lines.next() {
        if let Some(path) = line.strip_prefix("#[path = \"") {
            let name = path.strip_suffix(".rs\"]").unwrap();
            assert_eq!(lines.next(), Some(format!("mod {name};").as_str()));
            out.push(name.to_owned());
        } else {
            let known = line.is_empty()
                || line.starts_with("//")
                || line == "#![allow(clippy::duplicate_mod)]";
            assert!(known, "not understood: {line}");
        }
    }
    out
}

/// What is wrong with the lists, given the text of every tests/NAME.rs.
fn faults(manifest: &str, files: &BTreeMap<String, String>) -> Vec<String> {
    let listed = listed(manifest);
    let mut taken = BTreeMap::<String, usize>::new();
    let mut out = Vec::new();
    for (name, text) in files {
        if name.starts_with("suite_") && name != "suite_listed" {
            for module in modules(text) {
                *taken.entry(module).or_default() += 1;
            }
        }
    }
    for (name, text) in files {
        let suites = taken.remove(name).unwrap_or(0);
        match listed.get(name) {
            // A helper that test files take in as a module.
            None if !text.contains("test]") && !name.starts_with("suite_") && suites == 0 => {}
            None => out.push(format!("tests/{name}.rs is not in Cargo.toml's list")),
            Some(true) if suites == 0 => {}
            Some(false) if suites == 1 => {}
            Some(true) => out.push(format!("{name} runs by itself and in a suite")),
            Some(false) => out.push(format!("{name} is in {suites} suites, not in one")),
        }
    }
    let gone = listed.keys().filter(|name| !files.contains_key(*name));
    out.extend(gone.map(|name| format!("tests/{name}.rs is listed and not there")));
    out
}

#[test]
fn every_test_file_runs_in_one_program() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(root.join("tests")).unwrap() {
        let path = entry.unwrap().path();
        // Cargo would have taken this for a test program too.
        assert!(!path.join("main.rs").exists(), "{path:?} has a main.rs");
        if path.extension().is_some_and(|end| end == "rs") {
            let name = path.file_stem().unwrap().to_str().unwrap().to_owned();
            files.insert(name, fs::read_to_string(&path).unwrap());
        }
    }
    let manifest = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    let manifest = manifest.replace("\r\n", "\n");
    assert!(manifest.contains("\nautotests = false\n"));
    let faults = faults(&manifest, &files);
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[test]
fn a_file_that_would_not_run_is_told() {
    let manifest = "[x]\ntest = [\n    { name = \"suite_a\" },\n    { name = \"own\" },\n    { name = \"part\", test = false },\n]\n";
    let test = "#[test]\nfn f() {}\n";
    let suite = "//! A.\n\n#[path = \"part.rs\"]\nmod part;\n";
    let files = |changed: &[(&str, &str)]| {
        let mut files = BTreeMap::new();
        for (name, text) in [
            ("suite_a", suite),
            ("own", test),
            ("part", test),
            ("helper", "pub fn f() {}\n"),
        ]
        .iter()
        .chain(changed)
        {
            files.insert(name.to_string(), text.to_string());
        }
        files
    };
    let none: [String; 0] = [];
    assert_eq!(faults(manifest, &files(&[])), none);
    assert_eq!(
        faults(manifest, &files(&[("new", test)])),
        ["tests/new.rs is not in Cargo.toml's list"]
    );
    assert_eq!(
        faults(
            manifest,
            &files(&[("new", "#[tokio::test]\nasync fn f() {}\n")])
        ),
        ["tests/new.rs is not in Cargo.toml's list"]
    );
    assert_eq!(
        faults(manifest, &files(&[("suite_a", "//! A.\n")])),
        ["part is in 0 suites, not in one"]
    );
    assert_eq!(
        faults(manifest, &files(&[("suite_b", suite)])),
        [
            "part is in 2 suites, not in one",
            "tests/suite_b.rs is not in Cargo.toml's list"
        ]
    );
    let mut fewer = files(&[]);
    fewer.remove("own");
    assert_eq!(
        faults(manifest, &fewer),
        ["tests/own.rs is listed and not there"]
    );
}
