use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    emit_build_commit();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    // Debug Clap parsers use larger stack frames as the command set grows.
    // Give the CLI an 8 MiB stack reservation, leaving the initial commit size alone.
    let flag = match std::env::var("CARGO_CFG_TARGET_ENV").as_deref() {
        Ok("msvc") => "/STACK:8388608",
        Ok("gnu") => "-Wl,--stack,8388608",
        _ => return,
    };
    println!("cargo:rustc-link-arg-bin=zword={flag}");
}

/// Sets `ZWORD_BUILD_COMMIT` for `--version`. Sources, in order: the
/// `ZWORD_BUILD_COMMIT` environment variable, the git checkout, the
/// `build-commit.txt` line that `git archive` fills in through
/// `export-subst`, and finally `unknown` with the fork revision and a digest
/// of the sources (a tree copied without its git directory).
fn emit_build_commit() {
    println!("cargo:rerun-if-env-changed=ZWORD_BUILD_COMMIT");
    println!("cargo:rerun-if-changed=build-commit.txt");
    let commit = std::env::var("ZWORD_BUILD_COMMIT")
        .ok()
        .and_then(|value| clean_commit(&value))
        .or_else(git_commit)
        .or_else(archive_commit)
        .unwrap_or_else(untracked_identity);
    println!("cargo:rustc-env=ZWORD_BUILD_COMMIT={commit}");
    let target = std::env::var("TARGET").unwrap_or_else(|_| "unknown".to_owned());
    println!("cargo:rustc-env=ZWORD_BUILD_TARGET={target}");
}

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8(output.stdout).ok()?.trim().to_owned())
}

fn git_commit() -> Option<String> {
    // Only trust git when this package is the top of the work tree, so a
    // source archive unpacked inside another repository reports its own commit.
    let top = git(&["rev-parse", "--show-toplevel"])?;
    let manifest = std::env::var("CARGO_MANIFEST_DIR").ok()?;
    let same = std::fs::canonicalize(&top).ok()? == std::fs::canonicalize(&manifest).ok()?;
    if !same {
        return None;
    }
    let head = git(&["rev-parse", "--git-path", "HEAD"]).map(PathBuf::from);
    let packed_refs = git(&["rev-parse", "--git-path", "packed-refs"]).map(PathBuf::from);
    let branch_ref = git(&["symbolic-ref", "-q", "HEAD"])
        .and_then(|name| git(&["rev-parse", "--git-path", &name]))
        .map(PathBuf::from);
    for path in commit_watch_paths(
        head.as_deref(),
        packed_refs.as_deref(),
        branch_ref.as_deref(),
    ) {
        println!("cargo:rerun-if-changed={}", path.display());
    }
    // Uncommitted edits are not detected: the script reruns only when HEAD
    // moves, so a dirty marker could go stale.
    clean_commit(&git(&["rev-parse", "HEAD"])?)
}

/// The git files whose change can move the commit HEAD names. Cargo treats a
/// `rerun-if-changed` path that does not exist as always stale and then
/// rebuilds the whole package on every build, so only existing paths are
/// returned. `packed-refs` is absent in many repositories, and `git gc` packs
/// branch refs and deletes their loose files; a missing branch ref is
/// therefore watched through its nearest existing directory up to `refs`,
/// where the next commit creates the loose file again.
pub fn commit_watch_paths(
    head: Option<&Path>,
    packed_refs: Option<&Path>,
    branch_ref: Option<&Path>,
) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = [head, packed_refs]
        .into_iter()
        .flatten()
        .filter(|path| path.is_file())
        .map(Path::to_path_buf)
        .collect();
    if let Some(branch_ref) = branch_ref {
        if branch_ref.is_file() {
            paths.push(branch_ref.to_path_buf());
        } else {
            for ancestor in branch_ref.ancestors().skip(1) {
                if ancestor.as_os_str().is_empty() {
                    break;
                }
                if ancestor.is_dir() {
                    paths.push(ancestor.to_path_buf());
                    break;
                }
                if ancestor.file_name().is_some_and(|name| name == "refs") {
                    break;
                }
            }
        }
    }
    paths
}

fn archive_commit() -> Option<String> {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").ok()?;
    let text = std::fs::read_to_string(Path::new(&manifest).join("build-commit.txt")).ok()?;
    clean_commit(text.lines().next()?)
}

/// Accepts a 7-64 digit hexadecimal commit and shortens it to 12 digits.
/// An unexpanded `$Format:%H$` placeholder is rejected.
pub fn clean_commit(value: &str) -> Option<String> {
    let value = value.trim();
    if !(7..=64).contains(&value.len()) || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    Some(value[..value.len().min(12)].to_ascii_lowercase())
}

/// Files and directories every build reads: the manifest, the lock file,
/// the build script and the sources. The files the sources embed
/// ([`embedded_files`]) are added to them.
pub const SOURCE_ROOTS: &[&str] = &["Cargo.toml", "Cargo.lock", "build.rs", "src"];

/// [`SOURCE_ROOTS`] and the files the sources under `src` embed, relative
/// to `root`, sorted and without repeats.
pub fn source_entries(root: &Path) -> Vec<String> {
    let mut entries: Vec<String> = SOURCE_ROOTS.iter().map(|&entry| entry.to_owned()).collect();
    entries.extend(embedded_files(root));
    entries.sort();
    entries.dedup();
    entries
}

/// `unknown, fork/N, source <digest>` for a tree that names no commit.
fn untracked_identity() -> String {
    let Ok(manifest) = std::env::var("CARGO_MANIFEST_DIR") else {
        return "unknown".to_owned();
    };
    let root = Path::new(&manifest);
    let entries = source_entries(root);
    for entry in &entries {
        if root.join(entry).exists() {
            println!("cargo:rerun-if-changed={entry}");
        }
    }
    let revision = std::fs::read_to_string(root.join("src").join("revision.rs"))
        .ok()
        .and_then(|text| fork_revision(&text))
        .unwrap_or_else(|| "fork/?".to_owned());
    let entries: Vec<&str> = entries.iter().map(String::as_str).collect();
    format!(
        "unknown, {revision}, source {:016x}",
        source_digest(root, &entries)
    )
}

/// The first `"fork/N"` literal of `src/revision.rs`.
pub fn fork_revision(text: &str) -> Option<String> {
    let start = text.find("\"fork/")? + 1;
    let length = text[start..].find('"')?;
    Some(text[start..start + length].to_owned())
}

/// The regular files below `path` (itself, when it is one), symbolic links
/// to files followed. Links to directories are not entered, so a cycle of
/// links cannot recur.
fn files_under(path: &Path, files: &mut Vec<PathBuf>) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    if meta.is_dir() {
        if let Ok(read) = std::fs::read_dir(path) {
            for entry in read.flatten() {
                files_under(&entry.path(), files);
            }
        }
    } else if std::fs::metadata(path).is_ok_and(|target| target.is_file()) {
        files.push(path.to_path_buf());
    }
}

/// Every file an `include_bytes!` or `include_str!` of a Rust source under
/// `root/src` names by a string literal, relative to `root` with `/`; one
/// outside `root` is named by its absolute path.
pub fn embedded_files(root: &Path) -> Vec<String> {
    let mut sources = Vec::new();
    files_under(&root.join("src"), &mut sources);
    let base = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mut found = Vec::new();
    for source in sources {
        if source.extension().is_none_or(|extension| extension != "rs") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&source) else {
            continue;
        };
        let directory = source.parent().unwrap_or(root);
        for literal in included_literals(&text) {
            let Ok(path) = std::fs::canonicalize(directory.join(&literal)) else {
                continue;
            };
            let name = match path.strip_prefix(&base) {
                Ok(relative) => slashed(relative),
                Err(_) => path.to_string_lossy().into_owned(),
            };
            found.push(name);
        }
    }
    found.sort();
    found.dedup();
    found
}

/// The string literals that `include_bytes!(` and `include_str!(` open
/// with in `text`, escapes left as written.
pub fn included_literals(text: &str) -> Vec<String> {
    let mut literals = Vec::new();
    for marker in ["include_bytes!", "include_str!"] {
        let mut rest = text;
        while let Some(at) = rest.find(marker) {
            rest = &rest[at + marker.len()..];
            let Some(open) = rest.trim_start().strip_prefix('(') else {
                continue;
            };
            let Some(quoted) = open.trim_start().strip_prefix('"') else {
                continue;
            };
            if let Some(end) = quoted.find('"') {
                literals.push(quoted[..end].to_owned());
            }
        }
    }
    literals
}

fn slashed(relative: &Path) -> String {
    relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// FNV-1a over every regular file under `entries` of `root` (symbolic
/// links to files followed), in order of path: each file adds its path
/// relative to `root` (with `/`), a zero byte, its length as 8
/// little-endian bytes and its bytes. Missing entries add nothing;
/// modification times do not count.
pub fn source_digest(root: &Path, entries: &[&str]) -> u64 {
    let mut files = Vec::new();
    for entry in entries {
        files_under(&root.join(entry), &mut files);
    }
    let mut named: Vec<(String, PathBuf)> = files
        .into_iter()
        .map(|path| {
            let name = match path.strip_prefix(root) {
                Ok(relative) => slashed(relative),
                Err(_) => path.to_string_lossy().into_owned(),
            };
            (name, path)
        })
        .collect();
    named.sort();
    named.dedup();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut add = |bytes: &[u8]| {
        for &byte in bytes {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for (name, path) in named {
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        add(name.as_bytes());
        add(&[0]);
        add(&(bytes.len() as u64).to_le_bytes());
        add(&bytes);
    }
    hash
}
