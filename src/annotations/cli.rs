//! Arguments and handlers of the CLI's annotation commands: `annotate`,
//! `annotations`, `annotations-export`, `annotations-import`,
//! `annotations-carry` and `annotations-review`. The target (binary ID or path, store) is the CLI's
//! one-call target; `annotations-carry` takes two.

use std::{fs, io::Read, path::PathBuf};

#[cfg(any(target_os = "macos", windows))]
use std::{
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

#[cfg(target_os = "macos")]
use std::{
    io::ErrorKind,
    os::fd::AsRawFd,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
};

#[cfg(windows)]
use anyhow::bail;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use super::{
    MAX_REVISION_BYTES, Source, carry, review,
    tools::{self, Listing, Writer},
};
use crate::onecall::{Detail, Session};
#[cfg(windows)]
use crate::windows_path_trust::windows_profile;
#[cfg(target_os = "macos")]
use crate::{
    macos_path_trust::{self, ObjectKind},
    store,
};

/// Who writes, shared by `annotate` and `annotations-import`.
#[derive(clap::Args, Debug, Clone)]
pub struct WriterArgs {
    /// user (default for the CLI) or agent: who states these annotations.
    #[arg(long, default_value = "user", value_parser = ["user", "agent"])]
    pub by: String,
    /// Optional label of the writer, kept with each entry.
    #[arg(long)]
    pub author: Option<String>,
    /// Apply only if the set is still at this revision.
    #[arg(long)]
    pub expected_revision: Option<u64>,
}

impl WriterArgs {
    fn writer(&self) -> Result<Writer> {
        Ok(Writer {
            by: self.by.parse::<Source>()?,
            author: self.author.clone(),
            expected_revision: self.expected_revision,
        })
    }
}

/// One edit from flags, or a batch from `--edits`.
#[derive(clap::Args, Debug, Clone)]
pub struct AnnotateArgs {
    /// A JSON array of edits (or one edit object), or @FILE to read it from a
    /// file. Each edit: {"kind": ..., "address": ..., "variable": ...,
    /// "key": ..., "value": ..., "op": "set" | "remove"}.
    #[arg(long, conflicts_with_all = ["kind", "address", "variable", "key", "value", "remove"])]
    pub edits: Option<String>,
    /// function_name, function_comment, address_comment, global_name,
    /// variable_name, call_target (--address of an indirect call, --value
    /// address of the function it calls; `decompile --evidence` lists the
    /// address of each call under call_sites), note, tag, or vtable_size
    /// (value {"name": "_ZTV...", "size": bytes}, with --edits).
    #[arg(long)]
    pub kind: Option<String>,
    /// The address (hex); for variable_name, the function.
    #[arg(long)]
    pub address: Option<String>,
    /// variable_name: the identifier the pseudocode prints, as v3.
    #[arg(long)]
    pub variable: Option<String>,
    /// note and tag: the key.
    #[arg(long)]
    pub key: Option<String>,
    /// The name or text.
    #[arg(long)]
    pub value: Option<String>,
    /// Remove the entry instead of setting it.
    #[arg(long)]
    pub remove: bool,
    #[command(flatten)]
    pub writer: WriterArgs,
}

fn read_bounded(path: &str) -> Result<Vec<u8>> {
    let file = fs::File::open(path).with_context(|| format!("opening {path}"))?;
    let mut bytes = Vec::new();
    file.take(MAX_REVISION_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_REVISION_BYTES,
        "{path} exceeds {MAX_REVISION_BYTES} bytes"
    );
    Ok(bytes)
}

pub fn annotate(session: &Session<'_>, args: &AnnotateArgs) -> Result<Value> {
    let items = match &args.edits {
        Some(text) => {
            let bytes = match text.strip_prefix('@') {
                Some(path) => read_bounded(path)?,
                None => text.as_bytes().to_vec(),
            };
            match serde_json::from_slice::<Value>(&bytes).context("--edits is not JSON")? {
                Value::Array(items) => items,
                item @ Value::Object(_) => vec![item],
                _ => anyhow::bail!("--edits is a JSON array of edit objects"),
            }
        }
        None => {
            let mut item = json!({
                "op": if args.remove { "remove" } else { "set" },
                "kind": args.kind.clone().context("give --kind, or --edits")?,
            });
            for (name, value) in [
                ("address", &args.address),
                ("variable", &args.variable),
                ("key", &args.key),
                ("value", &args.value),
            ] {
                if let Some(value) = value {
                    item[name] = json!(value);
                }
            }
            vec![item]
        }
    };
    tools::annotate(session, &items, &args.writer.writer()?)
}

#[derive(clap::Args, Debug, Clone)]
pub struct ListArgs {
    /// Only this kind.
    #[arg(long)]
    pub kind: Option<String>,
    /// Text the key or value must contain, in any case.
    #[arg(long)]
    pub query: Option<String>,
    /// Only the entries of this address (hex).
    #[arg(long)]
    pub address: Option<String>,
    /// Only the entry with this key.
    #[arg(long)]
    pub key: Option<String>,
    /// The history of one entry (with --kind and --address or --key).
    #[arg(long)]
    pub history: bool,
    /// History: continue below this revision.
    #[arg(long)]
    pub before: Option<u64>,
    #[arg(long, default_value_t = 0)]
    pub offset: usize,
    /// Entries per page, from 1 to 256.
    #[arg(long, default_value_t = tools::DEFAULT_LIST)]
    pub limit: usize,
    /// Return long values whole.
    #[arg(long)]
    pub full: bool,
}

pub fn list(session: &Session<'_>, args: &ListArgs) -> Result<Value> {
    tools::list_checked(
        session,
        &Listing {
            kind: args.kind.clone(),
            query: args.query.clone(),
            address: args.address.clone(),
            key: args.key.clone(),
            history: args.history,
            before: args.before,
            offset: args.offset,
            limit: args.limit,
            detail: if args.full {
                Detail::Full
            } else {
                Detail::Brief
            },
        },
    )
}

#[derive(clap::Args, Debug, Clone)]
pub struct ExportArgs {
    /// Write the document to this file instead of printing it.
    #[arg(long)]
    pub out: Option<PathBuf>,
}

pub fn export(session: &Session<'_>, args: &ExportArgs) -> Result<Value> {
    let Some(path) = &args.out else {
        return tools::export(session.root, session.binary_id, 0, usize::MAX, None);
    };
    #[cfg(target_os = "macos")]
    let (revision, entry_count, bytes) = export_private_macos(session, path)?;
    #[cfg(windows)]
    let (revision, entry_count, bytes) = export_private_windows(session, path)?;
    #[cfg(all(not(target_os = "macos"), not(windows)))]
    let (revision, entry_count, bytes) = {
        let file = fs::File::create(path).with_context(|| format!("writing {}", path.display()))?;
        tools::export_to(session.root, session.binary_id, file)
            .with_context(|| format!("writing {}", path.display()))?
    };
    Ok(json!({
        "status": "complete",
        "binary_id": session.binary_id,
        "revision": revision,
        "entry_count": entry_count,
        "path": path,
        "bytes": bytes,
    }))
}

#[cfg(windows)]
fn export_private_windows(session: &Session<'_>, path: &Path) -> Result<(u64, usize, u64)> {
    let file_name = path
        .file_name()
        .context("annotation export path names no file")?;
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() && parent != Path::new(".") => {
            parent.to_path_buf()
        }
        _ => std::env::current_dir()?,
    };
    let (original_parent, original_pin) = windows_profile::preflight_output_directory(&parent)
        .context("annotation export directory is not trusted before canonicalization")?;
    let canonical_parent = original_parent.canonicalize()?;
    let parent_pin = windows_profile::OutputDirectoryPin::new(&canonical_parent)
        .context("annotation export directory is not owner-controlled")?;
    let output = parent_pin.path().join(file_name);
    match fs::symlink_metadata(&output) {
        Ok(_) => bail!(
            "{} already exists; choose a new annotation export path",
            path.display()
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).context("inspecting annotation export path"),
    }
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let staged = parent_pin.path().join(format!(
        ".zword-annotations-export-{}-{nanos}-{}.tmp",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    original_pin.verify()?;
    parent_pin.verify()?;
    let mut file = windows_profile::create_private_generated_file(&staged)
        .with_context(|| format!("staging annotation export {}", path.display()))?;
    let result = (|| -> Result<(u64, usize, u64)> {
        let exported = tools::export_to(session.root, session.binary_id, &mut file)?;
        file.sync_all()?;
        windows_profile::verify_private_file(&file)?;
        ensure!(
            file.metadata()?.len() == exported.2,
            "annotation export staging length changed"
        );
        original_pin.verify()?;
        parent_pin.verify()?;
        fs::hard_link(&staged, &output)?;
        original_pin.verify()?;
        parent_pin.verify()?;
        let published = fs::File::open(&output)?;
        windows_profile::verify_private_file(&published)?;
        ensure!(
            published.metadata()?.len() == exported.2,
            "published annotation export length changed"
        );
        Ok(exported)
    })();
    drop(file);
    let _ = fs::remove_file(&staged);
    result.with_context(|| format!("writing {}", path.display()))
}

#[cfg(target_os = "macos")]
fn export_private_macos(session: &Session<'_>, path: &Path) -> Result<(u64, usize, u64)> {
    macos_path_trust::admit_original_path(path, ObjectKind::ConfidentialFile, true)?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    macos_path_trust::admit_original_path(parent, ObjectKind::ContainerForConfidentialFile, false)?;
    let held = macos_path_trust::admit_open_path(parent, ObjectKind::ContainerForConfidentialFile)?;
    let parent_metadata = held.metadata()?;
    ensure!(
        parent_metadata.uid() == super::annotation_euid() && parent_metadata.mode() & 0o022 == 0,
        "annotation export directory is writable by another user"
    );
    match macos_path_trust::admit_open_path(path, ObjectKind::ConfidentialFile) {
        Ok(existing) => super::private_annotation_file(&existing)?,
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error).context("admitting existing annotation export"),
    }
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let staged = parent.join(format!(
        ".zword-annotations-export-{}-{nanos}-{}.tmp",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let mut options = store::private_file_options();
    options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    let mut file = options
        .open(&staged)
        .with_context(|| format!("staging annotation export {}", path.display()))?;
    let result = (|| -> Result<(u64, usize, u64)> {
        super::private_annotation_file(&file)?;
        let output = tools::export_to(session.root, session.binary_id, &mut file)?;
        file.sync_all()?;
        super::private_annotation_file(&file)?;
        let written = file.metadata()?;
        let named = fs::symlink_metadata(&staged)?;
        ensure!(
            named.is_file()
                && !named.file_type().is_symlink()
                && named.dev() == written.dev()
                && named.ino() == written.ino()
                && written.len() == output.2,
            "annotation export staging file changed"
        );
        macos_path_trust::admit_fd(held.as_raw_fd(), ObjectKind::ContainerForConfidentialFile)?;
        let current_parent = fs::symlink_metadata(parent)?;
        ensure!(
            current_parent.is_dir()
                && !current_parent.file_type().is_symlink()
                && current_parent.dev() == parent_metadata.dev()
                && current_parent.ino() == parent_metadata.ino(),
            "annotation export directory changed before publication"
        );
        fs::rename(&staged, path)?;
        let published = macos_path_trust::admit_open_path(path, ObjectKind::ConfidentialFile)?;
        super::private_annotation_file(&published)?;
        let final_metadata = published.metadata()?;
        ensure!(
            final_metadata.dev() == written.dev()
                && final_metadata.ino() == written.ino()
                && final_metadata.len() == output.2,
            "published annotation export is not the staged file"
        );
        store::sync_directory(parent)?;
        Ok(output)
    })();
    drop(file);
    let _ = fs::remove_file(&staged);
    result.with_context(|| format!("writing {}", path.display()))
}

#[cfg(all(test, windows))]
mod private_windows_export_tests {
    use super::*;
    use crate::strings::{fixtures, import_fixture};

    fn grant(path: &Path, rights: &str) -> Result<()> {
        let output = std::process::Command::new("icacls")
            .arg(path)
            .arg("/grant")
            .arg(format!("*S-1-1-0:(OI)(CI)({rights})"))
            .output()?;
        ensure!(
            output.status.success(),
            "icacls failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(())
    }

    #[test]
    fn export_protects_file_before_payload_and_refuses_unsafe_parent() -> Result<()> {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let parent = PathBuf::from(std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA")?).join(
            format!("zword-annotations-export-{}-{nanos}", std::process::id()),
        );
        fs::create_dir(&parent)?;
        grant(&parent, "R")?;
        let store = parent.join("store");
        fs::create_dir(&store)?;
        windows_profile::admit_or_protect_empty_confidential_directory(&store)?;
        let binary_id = import_fixture(&store, &fixtures::elf64());
        let open = || unreachable!();
        let session = Session::new(&store, &binary_id, &open);

        let output_dir = parent.join("output");
        fs::create_dir(&output_dir)?;
        let output = output_dir.join("annotations.json");
        let exported = export_private_windows(&session, &output)?;
        assert!(exported.2 > 0);
        {
            let written = fs::File::open(&output)?;
            windows_profile::verify_private_file(&written)?;
            assert_eq!(written.metadata()?.len(), exported.2);
        }
        assert!(export_private_windows(&session, &output).is_err());
        assert_eq!(fs::metadata(&output)?.len(), exported.2);

        let unsafe_dir = parent.join("unsafe-output");
        fs::create_dir(&unsafe_dir)?;
        grant(&unsafe_dir, "M")?;
        let refused = unsafe_dir.join("annotations.json");
        assert!(export_private_windows(&session, &refused).is_err());
        assert!(!refused.exists());
        fs::remove_dir_all(parent)?;
        Ok(())
    }
}

#[derive(clap::Args, Debug, Clone)]
pub struct ImportArgs {
    /// The document written by annotations-export.
    pub file: PathBuf,
    /// Also remove the entries the document does not hold.
    #[arg(long)]
    pub replace: bool,
    /// Apply a document exported from another binary.
    #[arg(long)]
    pub allow_other_binary: bool,
    #[command(flatten)]
    pub writer: WriterArgs,
}

pub fn import(session: &Session<'_>, args: &ImportArgs) -> Result<Value> {
    let path = args.file.to_string_lossy();
    // Read straight into the import's own form, without a JSON tree of the
    // whole document; any other JSON falls back to the general reader for
    // its exact answer.
    let file = fs::File::open(&*path).with_context(|| format!("opening {path}"))?;
    ensure!(
        file.metadata()?.len() <= MAX_REVISION_BYTES,
        "{path} exceeds {MAX_REVISION_BYTES} bytes"
    );
    let reader = std::io::BufReader::with_capacity(1 << 16, file.take(MAX_REVISION_BYTES + 1));
    if let Ok(document) = serde_json::from_reader::<_, tools::ImportDocument>(reader) {
        return tools::import_document(
            session.root,
            session.binary_id,
            document,
            args.replace,
            args.allow_other_binary,
            &args.writer.writer()?,
        );
    }
    let bytes = read_bounded(&path)?;
    let document: Value = serde_json::from_slice(&bytes).context("the file is not JSON")?;
    tools::import(
        session.root,
        session.binary_id,
        &document,
        args.replace,
        args.allow_other_binary,
        &args.writer.writer()?,
    )
}

#[derive(clap::Args, Debug, Clone)]
pub struct CarryArgs {
    /// Say what would be carried and write nothing.
    #[arg(long)]
    pub dry_run: bool,
    /// Match the builds without the names both observe, as diff --no-names
    /// does.
    #[arg(long)]
    pub no_names: bool,
    /// The entries to list: carried, check (carried, needs a check),
    /// not_carried or already_there. By default check and not_carried.
    #[arg(long)]
    pub list: Option<carry::Outcome>,
    /// List only the entries with this reason.
    #[arg(long)]
    pub reason: Option<String>,
    /// List only the entries of this kind.
    #[arg(long)]
    pub kind: Option<String>,
    #[arg(long, default_value_t = 0)]
    pub offset: usize,
    /// Entries per page, from 1 to 256.
    #[arg(long, default_value_t = carry::DEFAULT_LIMIT)]
    pub limit: usize,
}

pub fn carry(old: &Session<'_>, new: &Session<'_>, args: &CarryArgs) -> Result<Value> {
    carry::carry(
        old,
        new,
        &carry::Request {
            dry_run: args.dry_run,
            use_names: !args.no_names,
            list: args.list,
            reason: args.reason.clone(),
            kind: args.kind.clone(),
            offset: args.offset,
            limit: args.limit,
        },
    )
}

#[derive(clap::Args, Debug, Clone)]
pub struct ReviewArgs {
    /// Only the entries of this level. likely: carried, the code is the same,
    /// and what the function refers to, its callers or its place tell it from
    /// all others, or it has the same name in both builds, but one another
    /// function can have; so functions that differ only by numbers, lambdas
    /// and static functions can be mistaken. check: all others. A name that a
    /// macro or a code generator numbers is not recognised, and is carried
    /// without an entry here: look at the names of generated code yourself.
    #[arg(long, value_parser = ["likely", "check"])]
    pub level: Option<String>,
    /// Only the entries with this reason.
    #[arg(long)]
    pub reason: Option<String>,
    /// Only those of annotations of this kind (function_name, ...).
    #[arg(long)]
    pub kind: Option<String>,
    /// Only those about this address (hex) of the old or the new build.
    #[arg(long)]
    pub address: Option<String>,
    /// open, closed or all.
    #[arg(long, default_value = "open", value_parser = ["open", "closed", "all"])]
    pub state: String,
    #[arg(long, default_value_t = 0)]
    pub offset: usize,
    /// Entries per page, from 1 to 256.
    #[arg(long, default_value_t = carry::DEFAULT_LIMIT)]
    pub limit: usize,
    /// Close the entry with this key: it was looked at.
    #[arg(long, conflicts_with = "reopen")]
    pub close: Option<String>,
    /// Open the entry with this key again.
    #[arg(long)]
    pub reopen: Option<String>,
    /// Close, as one revision and without a look at each, all open entries of
    /// level likely carried from this old build (its binary ID or the first
    /// 16 digits). Entries of level check stay open.
    #[arg(long, value_name = "OLD_ID", conflicts_with_all = ["close", "reopen", "level", "reason", "kind", "address"])]
    pub close_likely: Option<String>,
    /// Open the entries again that --close-likely closed as this revision.
    #[arg(long, value_name = "REVISION", conflicts_with_all = ["close", "reopen", "close_likely", "level", "reason", "kind", "address"])]
    pub reopen_likely: Option<u64>,
    #[command(flatten)]
    pub writer: WriterArgs,
}

pub fn review(session: &Session<'_>, args: &ReviewArgs) -> Result<Value> {
    if let Some(key) = args.close.as_ref().or(args.reopen.as_ref()) {
        return review::set_state(session, key, args.reopen.is_some(), &args.writer.writer()?);
    }
    if let Some(old) = &args.close_likely {
        return review::close_likely(session, old, &args.writer.writer()?);
    }
    if let Some(revision) = args.reopen_likely {
        return review::reopen_likely(session, revision, &args.writer.writer()?);
    }
    review::list(
        session,
        &review::Request {
            level: args.level.clone(),
            reason: args.reason.clone(),
            kind: args.kind.clone(),
            address: args.address.clone(),
            state: args.state.clone(),
            offset: args.offset,
            limit: args.limit,
        },
    )
}

#[cfg(all(test, target_os = "macos"))]
mod private_export_tests {
    use super::*;
    use crate::strings::{fixtures, import_fixture};
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn export_keeps_private_file_and_rejects_shared_writable_parent() -> Result<()> {
        let scratch = fixtures::Scratch::new("annotation-private-export");
        let binary_id = import_fixture(&scratch.0, &fixtures::elf64());
        let open = || unreachable!();
        let session = Session::new(&scratch.0, &binary_id, &open);
        let output = scratch.0.join("annotations-export.json");
        let first = export_private_macos(&session, &output)?;
        let second = export_private_macos(&session, &output)?;
        assert_eq!(first, second);
        let file = fs::File::open(&output)?;
        super::super::private_annotation_file(&file)?;
        assert_eq!(file.metadata()?.mode() & 0o077, 0);
        let shared = scratch.0.join("shared-export");
        store::private_directory_builder(false).create(&shared)?;
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o777))?;
        let refused = shared.join("annotations-export.json");
        assert!(export_private_macos(&session, &refused).is_err());
        assert!(!refused.exists());
        Ok(())
    }
}
