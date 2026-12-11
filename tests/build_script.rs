//! Tests for the helpers in `build.rs` that record the build commit.
//!
//! Cargo reruns a build script, and so rebuilds the whole package, on every
//! build while any `rerun-if-changed` path is missing. The watch list must
//! therefore name only existing paths, whatever state the git directory is in.

#[allow(dead_code)]
#[path = "../build.rs"]
mod build_script;

use std::fs;
use std::path::{Path, PathBuf};

use build_script::{
    SOURCE_ROOTS, clean_commit, commit_watch_paths, embedded_files, fork_revision,
    included_literals, source_digest, source_entries,
};

/// A fresh directory laid out like a `.git` directory.
fn git_dir(name: &str) -> PathBuf {
    let root =
        std::env::temp_dir().join(format!("zword-build-script-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("refs").join("heads")).unwrap();
    fs::write(root.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    root
}

fn all_exist(paths: &[PathBuf]) -> bool {
    paths.iter().all(|path| path.exists())
}

#[test]
fn loose_ref_and_packed_refs_are_watched_as_files() {
    let git = git_dir("loose");
    let head = git.join("HEAD");
    let packed = git.join("packed-refs");
    let branch = git.join("refs").join("heads").join("main");
    fs::write(&packed, "# pack-refs with: peeled\n").unwrap();
    fs::write(&branch, "0123456789abcdef0123456789abcdef01234567\n").unwrap();
    let paths = commit_watch_paths(Some(&head), Some(&packed), Some(&branch));
    assert_eq!(paths, vec![head, packed, branch]);
    fs::remove_dir_all(git).unwrap();
}

#[test]
fn missing_packed_refs_is_not_watched() {
    // A new repository has no packed-refs file until `git pack-refs` runs.
    let git = git_dir("nopacked");
    let head = git.join("HEAD");
    let packed = git.join("packed-refs");
    let branch = git.join("refs").join("heads").join("main");
    fs::write(&branch, "0123456789abcdef0123456789abcdef01234567\n").unwrap();
    let paths = commit_watch_paths(Some(&head), Some(&packed), Some(&branch));
    assert_eq!(paths, vec![head, branch]);
    assert!(all_exist(&paths));
    fs::remove_dir_all(git).unwrap();
}

#[test]
fn packed_branch_ref_is_watched_through_its_directory() {
    // After `git gc` the branch lives only in packed-refs; the next commit
    // writes refs/heads/<branch> again, which changes refs/heads.
    let git = git_dir("packedref");
    let head = git.join("HEAD");
    let packed = git.join("packed-refs");
    fs::write(&packed, "0123 refs/heads/feature/x\n").unwrap();
    let branch = git.join("refs").join("heads").join("feature").join("x");
    let paths = commit_watch_paths(Some(&head), Some(&packed), Some(&branch));
    assert_eq!(paths, vec![head, packed, git.join("refs").join("heads")]);
    assert!(all_exist(&paths));
    fs::remove_dir_all(git).unwrap();
}

#[test]
fn walk_stops_at_refs_and_never_watches_the_git_directory() {
    let git = git_dir("norefs");
    fs::remove_dir_all(git.join("refs")).unwrap();
    let head = git.join("HEAD");
    let branch = git.join("refs").join("heads").join("main");
    let paths = commit_watch_paths(Some(&head), None, Some(&branch));
    assert_eq!(paths, vec![head]);
    fs::remove_dir_all(git).unwrap();
}

#[test]
fn detached_head_watches_head_only() {
    let git = git_dir("detached");
    let head = git.join("HEAD");
    let paths = commit_watch_paths(Some(&head), Some(&git.join("packed-refs")), None);
    assert_eq!(paths, vec![head]);
    fs::remove_dir_all(git).unwrap();
}

#[test]
fn nothing_missing_is_ever_returned() {
    let git = git_dir("gone");
    fs::remove_dir_all(&git).unwrap();
    let branch = git.join("refs").join("heads").join("main");
    let paths = commit_watch_paths(
        Some(&git.join("HEAD")),
        Some(Path::new(&git.join("packed-refs"))),
        Some(&branch),
    );
    assert!(paths.is_empty(), "{paths:?}");
}

#[test]
fn commit_ids_are_validated_and_shortened() {
    // A SHA-1 object name is 40 hex digits, SHA-256 is 64 (gitformat-hash).
    assert_eq!(
        clean_commit("0123456789ABCDEF0123456789abcdef01234567\n").as_deref(),
        Some("0123456789ab")
    );
    assert_eq!(clean_commit("abcdef1").as_deref(), Some("abcdef1"));
    assert_eq!(
        clean_commit(&"a".repeat(64)).as_deref(),
        Some("aaaaaaaaaaaa")
    );
    // The unexpanded `git archive` placeholder, short or long values, non-hex.
    assert_eq!(clean_commit("$Format:%H$"), None);
    assert_eq!(clean_commit("abcdef"), None);
    assert_eq!(clean_commit(&"a".repeat(65)), None);
    assert_eq!(clean_commit("0123456789abcdeg"), None);
    assert_eq!(clean_commit(""), None);
}

#[test]
fn the_fork_revision_is_read_from_its_macro() {
    let text = "macro_rules! fork_revision {\n    () => {\n        \"fork/151\"\n    };\n}\n";
    assert_eq!(fork_revision(text).as_deref(), Some("fork/151"));
    assert_eq!(fork_revision("no revision here"), None);
    let source =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/revision.rs")).unwrap();
    assert!(fork_revision(&source).unwrap().starts_with("fork/"));
}

#[test]
fn the_source_digest_follows_contents_and_names_not_times() {
    let root =
        std::env::temp_dir().join(format!("zword-build-script-digest-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src").join("inner")).unwrap();
    fs::write(root.join("Cargo.toml"), "[package]\n").unwrap();
    fs::write(root.join("src").join("lib.rs"), "fn a() {}\n").unwrap();
    fs::write(root.join("src").join("inner").join("b.rs"), "fn b() {}\n").unwrap();
    let first = source_digest(&root, SOURCE_ROOTS);
    // Rewriting the same bytes changes only the modification time.
    fs::write(root.join("src").join("lib.rs"), "fn a() {}\n").unwrap();
    assert_eq!(source_digest(&root, SOURCE_ROOTS), first);
    fs::write(root.join("src").join("lib.rs"), "fn a() { }\n").unwrap();
    let edited = source_digest(&root, SOURCE_ROOTS);
    assert_ne!(edited, first);
    fs::rename(
        root.join("src").join("inner").join("b.rs"),
        root.join("src").join("inner").join("c.rs"),
    )
    .unwrap();
    assert_ne!(source_digest(&root, SOURCE_ROOTS), edited);
    // A file outside the roots does not count.
    let before = source_digest(&root, SOURCE_ROOTS);
    fs::write(root.join("notes.txt"), "x").unwrap();
    assert_eq!(source_digest(&root, SOURCE_ROOTS), before);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn included_literals_are_found_across_whitespace() {
    let text = "const A: &[u8] = include_bytes!(\"../a.bin\");\n\
                let b = include_str!(\n    \"b.txt\",\n);\n\
                // include_bytes! with no literal: include_bytes!(concat!(\"x\"))\n";
    assert_eq!(included_literals(text), vec!["../a.bin", "b.txt"]);
}

#[test]
fn embedded_files_and_linked_files_count_in_the_digest() {
    let root =
        std::env::temp_dir().join(format!("zword-build-script-embed-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src").join("inner")).unwrap();
    fs::create_dir_all(root.join("tests").join("fixtures")).unwrap();
    fs::write(root.join("Cargo.toml"), "[package]\n").unwrap();
    fs::write(
        root.join("src").join("inner").join("lib.rs"),
        "const F: &[u8] = include_bytes!(\"../../tests/fixtures/blob\");\n",
    )
    .unwrap();
    fs::write(root.join("tests").join("fixtures").join("blob"), "one").unwrap();
    fs::write(root.join("tests").join("fixtures").join("other"), "x").unwrap();
    assert_eq!(embedded_files(&root), vec!["tests/fixtures/blob"]);
    assert!(source_entries(&root).contains(&"tests/fixtures/blob".to_owned()));
    let digest = |root: &Path| {
        let entries = source_entries(root);
        let entries: Vec<&str> = entries.iter().map(String::as_str).collect();
        source_digest(root, &entries)
    };
    let first = digest(&root);
    fs::write(root.join("tests").join("fixtures").join("other"), "y").unwrap();
    assert_eq!(digest(&root), first);
    fs::write(root.join("tests").join("fixtures").join("blob"), "two").unwrap();
    let second = digest(&root);
    assert_ne!(second, first);
    #[cfg(unix)]
    {
        // A source reached through a symbolic link counts by its contents.
        let target = root.join("linked.rs");
        fs::write(&target, "fn linked() {}\n").unwrap();
        std::os::unix::fs::symlink(&target, root.join("src").join("linked.rs")).unwrap();
        let third = digest(&root);
        assert_ne!(third, second);
        fs::write(&target, "fn linked() { }\n").unwrap();
        assert_ne!(digest(&root), third);
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn the_tree_embeds_its_fixtures_and_signatures() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let entries = source_entries(root);
    assert!(entries.iter().any(|entry| entry.starts_with("signatures/")));
    assert!(
        entries
            .iter()
            .any(|entry| entry.starts_with("tests/fixtures/"))
    );
    assert!(entries.contains(&"src".to_owned()));
}
