//! What a sweep stores can be read again: the documents a sweep keeps as
//! digests only are derived on demand, and `diff --view pair` and the lines of
//! `decompile --evidence` are from a swept store what they are without a
//! sweep. On
//! `tests/fixtures/swept_documents`, whose functions read constants, strings
//! and data of their image.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;
use zword::decomp_store::{SemanticDocument, read_semantic_document_page};

/// The functions of the source; the new build changes the first two.
const CHANGED: [&str; 2] = ["scale", "score"];
const SAME: [&str; 10] = [
    "say",
    "size",
    "widen",
    "name_item",
    "first",
    "report",
    "label",
    "is_third",
    "find",
    "all",
];

fn image(side: &str, end: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/swept_documents")
        .join(format!("{side}.{end}"))
}

/// A folder of its own, gone with it.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = (std::env::temp_dir().canonicalize().unwrap())
            .join(format!("zword-swept-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn run(&self, store: &str, arguments: &[&str]) -> Value {
        let output = Command::new(env!("CARGO_BIN_EXE_zword"))
            .env("ZWORD_SYMBOL_PATH", "")
            .args(arguments)
            .arg("--store")
            .arg(self.0.join(store))
            .output()
            .unwrap();
        serde_json::from_slice(&output.stdout).unwrap_or_else(|_| {
            panic!("{arguments:?}: {}", String::from_utf8_lossy(&output.stderr))
        })
    }

    /// Sweep `image` into `store`: its binary ID, and the address and the
    /// artifact of each function.
    fn sweep(&self, store: &str, image: &Path, more: &[&str]) -> (String, Vec<(u64, String)>) {
        let name = format!(
            "{store}-{}.tsv",
            image.file_name().unwrap().to_string_lossy()
        );
        let list = self.0.join(name);
        let mut arguments = vec!["sweep-export", image.to_str().unwrap()];
        arguments.extend(["--output", list.to_str().unwrap(), "--quiet"]);
        arguments.extend(more);
        let binary = self.run(store, &arguments)["binary_id"].clone();
        let rows = std::fs::read_to_string(&list).unwrap();
        let functions = (rows.lines())
            .map(|row| {
                let columns: Vec<_> = row.split('\t').collect();
                let address = u64::from_str_radix(&columns[0][2..], 16).unwrap();
                let stored: Value = serde_json::from_str(columns[3]).unwrap();
                let artifact = stored["decompilation_artifact_id"].as_str().unwrap();
                (address, artifact.to_owned())
            })
            .collect();
        (binary.as_str().unwrap().to_owned(), functions)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn check(end: &str) {
    let folder = Folder::new(end);
    for (store, more) in [("plain", &[][..]), ("readable", &["--readable"][..])] {
        for side in ["old", "new"] {
            let (binary, functions) = folder.sweep(store, &image(side, end), more);
            assert!(functions.len() >= 12, "{end} {side}: {functions:?}");
            for (address, artifact) in functions {
                for document in [SemanticDocument::Ir, SemanticDocument::Ssa] {
                    let page = read_semantic_document_page(
                        &folder.0.join(store),
                        &binary,
                        address,
                        &artifact,
                        document,
                        0,
                        64,
                    );
                    assert!(page.is_ok(), "{end} {store} {side} {address:#x}: {page:?}");
                }
            }
        }
    }
    let (old, new) = (image("old", end), image("new", end));
    let pair = |store: &str, function: &str| {
        let mut answer = folder.run(
            store,
            &[
                "diff",
                old.to_str().unwrap(),
                new.to_str().unwrap(),
                "--view",
                "pair",
                "--function",
                function,
            ],
        );
        // Says only how the images came into the store.
        answer.as_object_mut().unwrap().remove("input");
        answer
    };
    // `all` calls each of the other ten functions but `say` once.
    let calls = |store: &str, function: &str| {
        let arguments = ["decompile", old.to_str().unwrap(), function, "--evidence"];
        folder.run(store, &arguments)["lines"].clone()
    };
    for function in CHANGED.into_iter().chain(SAME) {
        let lines = calls("readable", function);
        if function == "all" {
            let sites: std::collections::BTreeSet<_> = (lines.as_array().unwrap().iter())
                .filter_map(|line| line["call_sites"].as_array())
                .flatten()
                .map(|site| site["address"].as_str().unwrap())
                .collect();
            assert_eq!(sites.len(), 10, "{end}: {lines:#}");
        }
        assert_eq!(lines, calls("never", function), "{end} {function}");
        let swept = pair("readable", function);
        // Without a change in the source: "identical", or "same_code" where
        // the code names data that may hold other values.
        let changed = swept["pair"]["class"] == "changed";
        assert_eq!(
            changed,
            CHANGED.contains(&function),
            "{end} {function}: {swept}"
        );
        assert_eq!(
            swept["pseudocode_diff"]["status"], "complete",
            "{end} {function}: {swept}"
        );
        assert_eq!(swept, pair("fresh", function), "{end} {function}");
    }
}

#[test]
fn a_swept_elf_library_reads_as_one_never_swept() {
    check("so");
}

/// At a fixed address, where any number may be an address.
#[test]
fn a_swept_elf_program_reads_as_one_never_swept() {
    check("elf");
}

#[test]
fn a_swept_dll_reads_as_one_never_swept() {
    check("dll");
}
