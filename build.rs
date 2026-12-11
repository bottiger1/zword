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

/// Files and directories whose contents a build reads: the manifest, the
/// build script and everything the sources include.
pub const SOURCE_ROOTS: &[&str] = &[
    "Cargo.toml",
    "Cargo.lock",
    "build.rs",
    "src",
    "signatures",
    "docs",
    "scripts",
    "LICENSE",
    "README.md",
];

/// `unknown, fork/N, source <digest>` for a tree that names no commit.
fn untracked_identity() -> String {
    let Ok(manifest) = std::env::var("CARGO_MANIFEST_DIR") else {
        return "unknown".to_owned();
    };
    let root = Path::new(&manifest);
    for entry in SOURCE_ROOTS {
        if root.join(entry).exists() {
            println!("cargo:rerun-if-changed={entry}");
        }
    }
    let revision = std::fs::read_to_string(root.join("src").join("revision.rs"))
        .ok()
        .and_then(|text| fork_revision(&text))
        .unwrap_or_else(|| "fork/?".to_owned());
    format!(
        "unknown, {revision}, source {:016x}",
        source_digest(root, SOURCE_ROOTS)
    )
}

/// The first `"fork/N"` literal of `src/revision.rs`.
pub fn fork_revision(text: &str) -> Option<String> {
    let start = text.find("\"fork/")? + 1;
    let length = text[start..].find('"')?;
    Some(text[start..start + length].to_owned())
}

/// FNV-1a over every regular file under `entries` of `root`, in order of
/// path: each file adds its path relative to `root` (with `/`), a zero byte,
/// its length as 8 little-endian bytes and its bytes. Missing entries add
/// nothing; modification times do not count.
pub fn source_digest(root: &Path, entries: &[&str]) -> u64 {
    fn collect(path: &Path, files: &mut Vec<PathBuf>) {
        let Ok(meta) = std::fs::symlink_metadata(path) else {
            return;
        };
        if meta.is_file() {
            files.push(path.to_path_buf());
        } else if meta.is_dir()
            && let Ok(read) = std::fs::read_dir(path)
        {
            for entry in read.flatten() {
                collect(&entry.path(), files);
            }
        }
    }
    let mut files = Vec::new();
    for entry in entries {
        collect(&root.join(entry), &mut files);
    }
    let mut named: Vec<(String, PathBuf)> = files
        .into_iter()
        .filter_map(|path| {
            let relative = path.strip_prefix(root).ok()?;
            let name = relative
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            Some((name, path))
        })
        .collect();
    named.sort();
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
