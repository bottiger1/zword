use std::collections::BTreeMap;
use std::fs;
#[cfg(not(target_os = "macos"))]
use std::fs::OpenOptions;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use base64::{engine::general_purpose::STANDARD, write::EncoderWriter};
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::{
    MAX_SWEEP_PAGE_ENTRIES, SEAL_BYTES, SweepResult, SweepResultStatus, inventory::InventoryIndex,
    open_sweep_page_manifest, read_plan_record, read_sweep_entries, sealed_body, sweep_results,
    sync_directory, temporary_path,
};
use crate::batch_pack::{ExportPackDigest, RetainedPack};
use crate::capsule::BoundedArchive;
use crate::decomp_store::SavedDecompilation;
use crate::decomp_store::visit_pseudocode_lines;
use crate::decompile::{Coverage, DecompilationStatus, SourceLine, Unknown};
use crate::discovery::DiscoveryStatus;

use super::parts::{Parts, ShownCode};
pub use super::view::ReadLayers;
use crate::decompile::line_trace::{LineTrace, Step};

#[cfg(target_os = "macos")]
struct MacExportParent {
    requested: PathBuf,
    path: PathBuf,
    directory: fs::File,
}

#[cfg(target_os = "macos")]
impl MacExportParent {
    #[allow(unsafe_code)]
    fn open(output: &Path) -> Result<Self> {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        output
            .file_name()
            .context("export path requires a file name")?;
        let requested = output
            .parent()
            .context("export path requires a file name")?;
        let requested = if requested.as_os_str().is_empty() || requested == Path::new(".") {
            std::env::current_dir()?
        } else if requested.is_absolute() {
            requested.to_path_buf()
        } else {
            std::env::current_dir()?.join(requested)
        };
        crate::macos_path_trust::admit_original_path(
            &requested,
            crate::macos_path_trust::ObjectKind::ContainerForConfidentialFile,
            false,
        )
        .context("export parent path is not trusted")?;
        let path = fs::canonicalize(&requested)?;
        let directory = crate::macos_path_trust::admit_open_path(
            &path,
            crate::macos_path_trust::ObjectKind::ContainerForConfidentialFile,
        )
        .context("export parent directory is not trusted")?;
        let metadata = directory.metadata()?;
        ensure!(
            metadata.uid() == unsafe { libc::geteuid() }
                && metadata.permissions().mode() & 0o022 == 0,
            "export parent directory is not owner-controlled"
        );
        Ok(Self {
            requested,
            path,
            directory,
        })
    }

    fn try_clone(&self) -> Result<Self> {
        Ok(Self {
            requested: self.requested.clone(),
            path: self.path.clone(),
            directory: self.directory.try_clone()?,
        })
    }

    #[allow(unsafe_code)]
    fn verify(&self) -> Result<()> {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        crate::macos_path_trust::admit_original_path(
            &self.requested,
            crate::macos_path_trust::ObjectKind::ContainerForConfidentialFile,
            false,
        )?;
        ensure!(
            fs::canonicalize(&self.requested)? == self.path,
            "export parent alias changed"
        );
        crate::macos_path_trust::admit_fd(
            self.directory.as_raw_fd(),
            crate::macos_path_trust::ObjectKind::ContainerForConfidentialFile,
        )?;
        let held = self.directory.metadata()?;
        let named = fs::symlink_metadata(&self.path)?;
        ensure!(
            held.is_dir()
                && named.is_dir()
                && !named.file_type().is_symlink()
                && (held.dev(), held.ino()) == (named.dev(), named.ino())
                && held.uid() == unsafe { libc::geteuid() }
                && held.permissions().mode() & 0o022 == 0,
            "export parent directory changed or is not owner-controlled"
        );
        Ok(())
    }

    fn name<'a>(&self, path: &'a Path) -> Result<&'a std::ffi::OsStr> {
        ensure!(
            path.parent() == Some(self.path.as_path()),
            "export path left its parent"
        );
        path.file_name().context("export path requires a file name")
    }

    #[allow(unsafe_code)]
    fn entry_id(&self, path: &Path) -> Result<Option<(u64, u64)>> {
        use std::os::fd::AsRawFd;
        use std::os::unix::ffi::OsStrExt;

        let name = std::ffi::CString::new(self.name(path)?.as_bytes())?;
        let mut metadata = std::mem::MaybeUninit::<libc::stat>::zeroed();
        if unsafe {
            libc::fstatat(
                self.directory.as_raw_fd(),
                name.as_ptr(),
                metadata.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        } != 0
        {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::NotFound {
                return Ok(None);
            }
            return Err(error.into());
        }
        let metadata = unsafe { metadata.assume_init() };
        ensure!(
            metadata.st_mode & libc::S_IFMT == libc::S_IFREG,
            "export entry is not a regular file"
        );
        Ok(Some((metadata.st_dev as u64, metadata.st_ino as u64)))
    }

    #[allow(unsafe_code)]
    fn create_private(&self, path: &Path) -> Result<fs::File> {
        use std::os::fd::{AsRawFd, FromRawFd};
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        self.verify()?;
        let name = std::ffi::CString::new(self.name(path)?.as_bytes())?;
        let fd = unsafe {
            libc::openat(
                self.directory.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDWR | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600,
            )
        };
        if fd < 0 {
            return Err(std::io::Error::last_os_error()).context("creating private export file");
        }
        let file = unsafe { fs::File::from_raw_fd(fd) };
        let admitted = (|| -> Result<()> {
            crate::macos_path_trust::admit_fd(
                file.as_raw_fd(),
                crate::macos_path_trust::ObjectKind::ConfidentialFile,
            )?;
            let metadata = file.metadata()?;
            ensure!(
                metadata.uid() == unsafe { libc::geteuid() }
                    && metadata.permissions().mode() & 0o077 == 0
                    && metadata.nlink() == 1,
                "private export file is not owner-only"
            );
            Ok(())
        })();
        if let Err(error) = admitted {
            let identity = Self::file_id(&file)?;
            drop(file);
            let _ = self.remove_if_identity(path, identity);
            return Err(error);
        }
        Ok(file)
    }

    fn file_id(file: &fs::File) -> Result<(u64, u64)> {
        use std::os::unix::fs::MetadataExt;
        let metadata = file.metadata()?;
        Ok((metadata.dev(), metadata.ino()))
    }

    #[allow(unsafe_code)]
    fn remove_if_identity(&self, path: &Path, identity: (u64, u64)) -> Result<()> {
        use std::os::fd::AsRawFd;
        use std::os::unix::ffi::OsStrExt;

        if self.entry_id(path)? != Some(identity) {
            return Ok(());
        }
        let name = std::ffi::CString::new(self.name(path)?.as_bytes())?;
        if unsafe { libc::unlinkat(self.directory.as_raw_fd(), name.as_ptr(), 0) } != 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() != std::io::ErrorKind::NotFound {
                return Err(error.into());
            }
        }
        Ok(())
    }

    #[allow(unsafe_code)]
    fn publish(&self, temporary: &Path, output: &Path, file: &fs::File) -> Result<()> {
        use std::os::fd::AsRawFd;
        use std::os::unix::ffi::OsStrExt;

        self.verify()?;
        crate::macos_path_trust::admit_fd(
            file.as_raw_fd(),
            crate::macos_path_trust::ObjectKind::ConfidentialFile,
        )?;
        let identity = Self::file_id(file)?;
        ensure!(
            self.entry_id(temporary)? == Some(identity),
            "private export name changed before publication"
        );
        let temporary_name = std::ffi::CString::new(self.name(temporary)?.as_bytes())?;
        let output_name = std::ffi::CString::new(self.name(output)?.as_bytes())?;
        if unsafe {
            libc::linkat(
                self.directory.as_raw_fd(),
                temporary_name.as_ptr(),
                self.directory.as_raw_fd(),
                output_name.as_ptr(),
                0,
            )
        } != 0
        {
            return Err(std::io::Error::last_os_error()).context("publishing private export");
        }
        ensure!(
            self.entry_id(output)? == Some(identity),
            "published export identity differs from private file"
        );
        Ok(())
    }
}

/// What text the rows of an export hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportText {
    /// The stored text, with every comment.
    Stored,
    /// The quiet view of the stored text (`decompile::quiet`), as `zword
    /// decompile --quiet` prints it. Display only: the row's details still pin the
    /// stored artifact and count its stored lines.
    Quiet,
    /// What `zword decompile` prints: the stored text through the read-time
    /// layers of [`ReadLayers`] (saved annotations and types, resolved
    /// virtual calls and class-typed declarations), then its quiet view
    /// when `quiet` (`--quiet` or `--readable`). Display only, like [`Self::Quiet`]. Rows are read back
    /// from the store, so a sweep that holds them exports after it ends.
    Read { quiet: bool, layers: ReadLayers },
}

impl ExportText {
    pub(super) fn quiet(self) -> bool {
        matches!(self, Self::Quiet | Self::Read { quiet: true, .. })
    }

    /// Whether the rows go through read-time layers.
    pub fn reads(self) -> bool {
        matches!(self, Self::Read { .. })
    }

    /// The text without the read-time layers: what an export route that
    /// cannot apply them (a capsule's own archive) writes.
    pub fn without_layers(self) -> Self {
        if self.quiet() {
            Self::Quiet
        } else {
            Self::Stored
        }
    }
}

/// Export one row per finalized candidate from an immutable native sweep.
/// The original input and its captured snapshot are not needed.
/// Publish the completed archive with no replacement of an existing file.
/// The rows hold the stored text ([`export_pseudocode_as`] chooses).
pub fn export_pseudocode(
    root: &Path,
    binary_id: &str,
    sweep_id: &str,
    output: &Path,
) -> Result<usize> {
    export_pseudocode_as(root, binary_id, sweep_id, output, ExportText::Stored)
        .map(|exported| exported.rows)
}

/// What an export wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportedRows {
    pub rows: usize,
    /// Rows that are partial because of the types their text prints, while
    /// the sweep counts the stored text as complete.
    pub partial_under_types: usize,
    /// Rows that are complete under those types, while the sweep counts the
    /// stored text as partial.
    pub complete_under_types: usize,
    /// Rows that hold one line in the place of the text of a part of another
    /// function, whose code that function's row prints (`--readable`).
    pub parts: usize,
}

impl ExportedRows {
    /// Rows of stored texts, which no type is applied to.
    pub fn stored(rows: usize) -> Self {
        Self {
            rows,
            partial_under_types: 0,
            complete_under_types: 0,
            parts: 0,
        }
    }
}

/// [`export_pseudocode`] with rows holding `text`.
pub fn export_pseudocode_as(
    root: &Path,
    binary_id: &str,
    sweep_id: &str,
    output: &Path,
    text: ExportText,
) -> Result<ExportedRows> {
    let mut archive = ExportFile::open(output)?;
    let (rows, header) = write_sweep(archive.writer(), root, binary_id, sweep_id, text)?;
    archive.publish(|| true)?;
    if let Some(header) = header {
        write_class_header(output, &header)?;
    }
    Ok(rows)
}

/// The path of the class header written beside the export at `output`.
pub fn class_header_path(output: &Path) -> PathBuf {
    let mut name = output.as_os_str().to_owned();
    name.push(".classes.h");
    PathBuf::from(name)
}

/// Write `lines` to [`class_header_path`] of `output`, replacing an older
/// header.
fn write_class_header(output: &Path, lines: &[String]) -> Result<()> {
    let path = class_header_path(output);
    let directory = path.parent().context("missing export directory")?;
    let temporary = temporary_path(directory)?;
    let mut text = String::new();
    for line in lines {
        text.push_str(line);
        text.push('\n');
    }
    fs::write(&temporary, text)
        .with_context(|| format!("writing class header {}", temporary.display()))?;
    fs::rename(&temporary, &path)
        .with_context(|| format!("publishing class header {}", path.display()))?;
    Ok(())
}

/// The decompilation and graph artifacts of every function of a sweep, by
/// address; `None` when a candidate's result is still pending.
pub(crate) fn sweep_pins(
    root: &Path,
    binary_id: &str,
    sweep_id: &str,
) -> Result<Option<std::collections::HashMap<u64, (String, String)>>> {
    let (directory, manifest) = open_sweep_page_manifest(root, binary_id, sweep_id)?;
    let count = manifest.candidate_count();
    let results = directory.join("results");
    let index = sweep_results::scan_for_store(root, &results, count)?;
    let mut pins = std::collections::HashMap::with_capacity(count);
    for offset in (0..count).step_by(MAX_SWEEP_PAGE_ENTRIES) {
        let end = (offset + MAX_SWEEP_PAGE_ENTRIES).min(count);
        for entry in read_sweep_entries(root, &directory, &manifest, &results, offset..end, &index)?
        {
            let Some(result) = entry.result else {
                return Ok(None);
            };
            if let (Some(decompilation), Some(graph)) =
                (result.decompilation_artifact_id, result.graph_artifact_id)
            {
                pins.insert(result.address, (decompilation, graph));
            }
        }
    }
    Ok(Some(pins))
}

struct ExportFile {
    output: PathBuf,
    temporary: Option<PathBuf>,
    writer: Option<BufWriter<fs::File>>,
    sealed: bool,
    #[cfg(target_os = "macos")]
    parent: MacExportParent,
    #[cfg(target_os = "macos")]
    temporary_identity: (u64, u64),
    #[cfg(target_os = "macos")]
    sealed_file: Option<fs::File>,
}

impl ExportFile {
    fn open(output: &Path) -> Result<Self> {
        #[cfg(target_os = "macos")]
        let parent_guard = MacExportParent::open(output)?;
        #[cfg(target_os = "macos")]
        let parent = parent_guard.path.as_path();
        #[cfg(not(target_os = "macos"))]
        let parent = output
            .parent()
            .context("export path requires a file name")?;
        let temporary = temporary_path(parent)?;
        #[cfg(not(target_os = "macos"))]
        let mut options = OpenOptions::new();
        #[cfg(not(target_os = "macos"))]
        {
            options.write(true).create_new(true);
        }
        // Owner-only, as PendingSpool: the export holds the store's analysis
        // and is renamed into place with these permissions.
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        #[cfg(target_os = "macos")]
        let file = parent_guard.create_private(&temporary)?;
        #[cfg(not(target_os = "macos"))]
        let file = options
            .open(&temporary)
            .with_context(|| format!("creating an export beside {}", output.display()))?;
        #[cfg(target_os = "macos")]
        let temporary_identity = MacExportParent::file_id(&file)?;
        #[cfg(target_os = "macos")]
        let output = parent.join(
            output
                .file_name()
                .context("export path requires a file name")?,
        );
        #[cfg(not(target_os = "macos"))]
        let output = output.to_path_buf();
        Ok(Self {
            output,
            temporary: Some(temporary),
            writer: Some(BufWriter::new(file)),
            sealed: false,
            #[cfg(target_os = "macos")]
            parent: parent_guard,
            #[cfg(target_os = "macos")]
            temporary_identity,
            #[cfg(target_os = "macos")]
            sealed_file: None,
        })
    }

    fn writer(&mut self) -> &mut BufWriter<fs::File> {
        self.writer.as_mut().expect("private export has a writer")
    }

    fn finish_writing(&mut self) -> Result<fs::File> {
        self.writer
            .take()
            .context("private export has no writer")?
            .into_inner()
            .map_err(|error| error.into_error().into())
    }

    fn detach_for_sync(&mut self) -> Result<ExportSeal> {
        #[cfg(target_os = "macos")]
        let parent = self.parent.try_clone()?;
        let file = self.finish_writing()?;
        Ok(ExportSeal {
            file: Some(file),
            temporary: self.temporary.take(),
            #[cfg(target_os = "macos")]
            parent,
            #[cfg(target_os = "macos")]
            temporary_identity: self.temporary_identity,
        })
    }

    fn publish(mut self, validate: impl FnOnce() -> bool) -> Result<bool> {
        #[cfg(target_os = "macos")]
        let held_file = if self.sealed {
            self.sealed_file
                .take()
                .context("sealed export has no held file")?
        } else {
            let file = self.finish_writing()?;
            if !self
                .temporary
                .as_deref()
                .is_some_and(crate::capsule::omit_draft_sync)
            {
                file.sync_all()?;
            }
            file
        };
        #[cfg(not(target_os = "macos"))]
        if !self.sealed {
            let file = self.finish_writing()?;
            if !self
                .temporary
                .as_deref()
                .is_some_and(crate::capsule::omit_draft_sync)
            {
                file.sync_all()?;
            }
        }
        let temporary = self
            .temporary
            .as_deref()
            .context("private export has no path")?;
        if !validate() {
            return Ok(false);
        }
        #[cfg(target_os = "macos")]
        {
            self.parent
                .publish(temporary, &self.output, &held_file)
                .with_context(|| format!("publishing export {}", self.output.display()))?;
            self.parent
                .remove_if_identity(temporary, self.temporary_identity)?;
            self.temporary = None;
        }
        #[cfg(not(target_os = "macos"))]
        {
            fs::hard_link(temporary, &self.output)
                .with_context(|| format!("publishing export {}", self.output.display()))?;
            let _ = fs::remove_file(temporary);
        }
        sync_directory(self.output.parent().expect("output parent was checked"))?;
        Ok(true)
    }
}

impl Drop for ExportFile {
    fn drop(&mut self) {
        drop(self.writer.take());
        #[cfg(target_os = "macos")]
        {
            drop(self.sealed_file.take());
        }
        if let Some(temporary) = self.temporary.take() {
            #[cfg(target_os = "macos")]
            {
                let _ = self
                    .parent
                    .remove_if_identity(&temporary, self.temporary_identity);
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = fs::remove_file(temporary);
            }
        }
    }
}

/// Owns both cleanup and the original write handle until an early sync has
/// finished. A native result retry can discard the archive during this sync.
pub(super) struct ExportSeal {
    file: Option<fs::File>,
    temporary: Option<PathBuf>,
    #[cfg(target_os = "macos")]
    parent: MacExportParent,
    #[cfg(target_os = "macos")]
    temporary_identity: (u64, u64),
}

impl ExportSeal {
    pub(super) fn sync(&self) -> Result<()> {
        let file = self
            .file
            .as_ref()
            .context("missing private export handle")?;
        if !self
            .temporary
            .as_deref()
            .is_some_and(crate::capsule::omit_draft_sync)
        {
            file.sync_all()?;
        }
        Ok(())
    }
}

impl Drop for ExportSeal {
    fn drop(&mut self) {
        drop(self.file.take());
        if let Some(temporary) = self.temporary.take() {
            #[cfg(target_os = "macos")]
            {
                let _ = self
                    .parent
                    .remove_if_identity(&temporary, self.temporary_identity);
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = fs::remove_file(temporary);
            }
        }
    }
}

pub(super) enum ExportTarget<'a> {
    /// A file whose rows hold the given text.
    File(&'a Path, ExportText),
    /// Producer evidence: rows hold the stored text.
    Retained,
}

enum ExportSink {
    File(ExportFile, ExportText),
    Retained(BoundedArchive),
}

impl ExportSink {
    /// The text the rows hold.
    fn text(&self) -> ExportText {
        match self {
            Self::File(_, text) => *text,
            Self::Retained(_) => ExportText::Stored,
        }
    }

    fn write_row(&mut self, result: &SweepResult, text: &FreshText) -> Result<()> {
        let shown = self.text();
        match self {
            Self::File(file, _) => write_fresh_row(file.writer(), result, text, shown),
            Self::Retained(archive) => write_fresh_row(archive, result, text, shown),
        }
    }

    fn write_checked(&mut self, source: Option<(&Path, &str)>, result: &SweepResult) -> Result<()> {
        let (root, binary_id) = source.context("oversized export row is not committed")?;
        let Self::File(file, text) = self else {
            anyhow::bail!("retained export requires buffered text");
        };
        write_row(file.writer(), root, binary_id, result, *text)
    }

    fn write_pending(&mut self, encoded: &[u8]) -> std::io::Result<()> {
        match self {
            Self::File(file, _) => file.writer().write_all(encoded),
            Self::Retained(archive) => archive.write_all(encoded),
        }
    }
}

struct ExportEvidence {
    root: PathBuf,
    sweep_directory: PathBuf,
    plan: ExportPlan,
    results: Vec<String>,
    pack_directory: PathBuf,
    function_directory: PathBuf,
    packs: Vec<ExportPackDigest>,
}

impl ExportEvidence {
    fn verify(&self, rows: usize) -> Result<()> {
        self.plan.verify(&self.root, &self.sweep_directory)?;
        let (results, index) = self.result_index(rows)?;
        index.verify_export_batches(&results, &self.results)?;
        ensure!(
            path_absent(&self.function_directory),
            "fresh export has loose artifacts"
        );
        ExportPackDigest::verify_set(&self.packs, &self.pack_directory)
    }

    fn result_index(&self, rows: usize) -> Result<(PathBuf, sweep_results::ResultIndex)> {
        let results = sweep_results::checked_directory(&self.sweep_directory, "results", false)?;
        let index = sweep_results::scan_for_store(&self.root, &results, rows)?;
        Ok((results, index))
    }
}

pub(crate) struct RetainedBulk {
    pub(crate) packs: Vec<RetainedPack>,
    pub(crate) batches: Vec<sweep_results::EncodedBatch>,
    pub(crate) statuses: Vec<SweepResultStatus>,
}

/// Producer evidence and the corresponding private TSV. The caller must
/// match the sealed plan and every bulk digest against the retained members.
pub(crate) struct RetainedExport {
    pub(crate) rows: usize,
    pub(crate) archive: Vec<u8>,
    pub(crate) plan_seal: [u8; SEAL_BYTES],
    pub(crate) packs: Vec<ExportPackDigest>,
    pub(crate) batches: Vec<(String, String)>,
    pub(crate) bulk: Option<RetainedBulk>,
}

enum PendingRow {
    Buffered(Vec<u8>),
    Checked(Box<SweepResult>),
    Spilled(SpilledRow),
}

struct SpilledRow {
    offset: u64,
    bytes: u64,
    sha256: [u8; 32],
}

/// One lazily opened scratch file for a run of out-of-order rows. A short
/// write, damaged row or bound discards the private tee, not the sweep.
struct PendingSpool {
    path: PathBuf,
    file: Option<fs::File>,
    bytes: u64,
    #[cfg(target_os = "macos")]
    parent: MacExportParent,
    #[cfg(target_os = "macos")]
    identity: (u64, u64),
}

impl PendingSpool {
    fn open(output: &Path) -> Result<Self> {
        #[cfg(target_os = "macos")]
        let parent = MacExportParent::open(output)?;
        #[cfg(target_os = "macos")]
        let path = temporary_path(&parent.path)?;
        #[cfg(not(target_os = "macos"))]
        let path = temporary_path(output.parent().context("missing export directory")?)?;
        #[cfg(not(target_os = "macos"))]
        let mut options = OpenOptions::new();
        #[cfg(not(target_os = "macos"))]
        {
            options.read(true).write(true).create_new(true);
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        #[cfg(target_os = "macos")]
        let file = parent.create_private(&path)?;
        #[cfg(not(target_os = "macos"))]
        let file = options.open(&path)?;
        #[cfg(target_os = "macos")]
        let identity = MacExportParent::file_id(&file)?;
        Ok(Self {
            path,
            file: Some(file),
            bytes: 0,
            #[cfg(target_os = "macos")]
            parent,
            #[cfg(target_os = "macos")]
            identity,
        })
    }

    fn append(&mut self, encoded: &[u8]) -> Result<SpilledRow> {
        const MAX_SPOOL_BYTES: u64 = 128 * 1024 * 1024;
        let bytes = encoded.len() as u64;
        let end = self
            .bytes
            .checked_add(bytes)
            .context("export spool size overflow")?;
        ensure!(end <= MAX_SPOOL_BYTES, "fresh export spool limit reached");
        let file = self.file.as_mut().expect("open export spool");
        file.seek(SeekFrom::Start(self.bytes))?;
        file.write_all(encoded)?;
        let row = SpilledRow {
            offset: self.bytes,
            bytes,
            sha256: Sha256::digest(encoded).into(),
        };
        self.bytes = end;
        Ok(row)
    }

    fn replay(&mut self, sink: &mut ExportSink, row: &SpilledRow) -> Result<()> {
        let file = self.file.as_mut().expect("open export spool");
        file.seek(SeekFrom::Start(row.offset))?;
        // Only the still-private archive receives bytes before this check
        // finishes. A mismatch discards it before it can be linked.
        let mut verified = Sha256::new();
        let mut buffer = [0; 16 * 1024];
        let mut remaining = row.bytes;
        while remaining != 0 {
            let len = remaining.min(buffer.len() as u64) as usize;
            let chunk = &mut buffer[..len];
            file.read_exact(chunk)?;
            verified.update(&*chunk);
            sink.write_pending(chunk)?;
            remaining -= len as u64;
        }
        let digest: [u8; 32] = verified.finalize().into();
        ensure!(
            digest == row.sha256,
            "fresh export spool row failed SHA-256 verification"
        );
        Ok(())
    }
}

impl Drop for PendingSpool {
    fn drop(&mut self) {
        drop(self.file.take());
        #[cfg(target_os = "macos")]
        {
            let _ = self.parent.remove_if_identity(&self.path, self.identity);
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Staged text may be discarded at any point before all the corresponding
/// results have been committed. Publication uses the regular export barrier.
pub struct StagedPseudocodeExport {
    sink: ExportSink,
    evidence: ExportEvidence,
    bulk: Option<RetainedBulk>,
    pending: BTreeMap<usize, PendingRow>,
    pending_bytes: usize,
    checked_pending: usize,
    spool: Option<PendingSpool>,
    pub(super) next_index: usize,
}

impl StagedPseudocodeExport {
    pub(super) fn open(
        target: ExportTarget<'_>,
        root: &Path,
        sweep_directory: PathBuf,
        plan: ExportPlan,
        pack_directory: PathBuf,
        function_directory: PathBuf,
    ) -> Result<Self> {
        ensure!(
            path_absent(&function_directory),
            "fresh export requires no loose artifacts"
        );
        Ok(Self {
            sink: match target {
                ExportTarget::File(output, text) => {
                    ExportSink::File(ExportFile::open(output)?, text)
                }
                ExportTarget::Retained => ExportSink::Retained(BoundedArchive::default()),
            },
            evidence: ExportEvidence {
                root: root.to_owned(),
                sweep_directory,
                plan,
                results: Vec::new(),
                pack_directory,
                function_directory,
                packs: Vec::new(),
            },
            bulk: None,
            pending: BTreeMap::new(),
            pending_bytes: 0,
            checked_pending: 0,
            spool: None,
            next_index: 0,
        })
    }

    pub(super) fn push(
        &mut self,
        index: usize,
        result: &SweepResult,
        text: FreshText,
        committed: Option<(&Path, &str)>,
    ) -> Result<()> {
        ensure!(
            index >= self.next_index
                && !self.pending.contains_key(&index)
                && matches!(
                    result.status,
                    SweepResultStatus::Complete | SweepResultStatus::Partial
                )
                && Some(text.artifact_id.as_str()) == result.decompilation_artifact_id.as_deref()
                && Some(text.graph_artifact_id.as_str()) == result.graph_artifact_id.as_deref()
                && Some(text.status) == result.decompilation_status
                && text.address == result.address,
            "fresh export row does not match a new pinned result"
        );
        let buffered = text.is_buffered();
        ensure!(
            buffered || committed.is_some() && matches!(&self.sink, ExportSink::File(..)),
            "unbuffered row requires a committed file export"
        );
        if index > self.next_index {
            // Other workers can finish later candidates before the row the
            // writer needs. Keep the existing memory budget for encoded rows.
            // Only a private file export can spill additional bodies.
            const MAX_PENDING_ROWS: usize = 256;
            const MAX_PENDING_BYTES: usize = 2 * 1024 * 1024;
            const MAX_SPOOLED_ROWS: usize = 65_536;
            let spill = committed.is_some() && matches!(&self.sink, ExportSink::File(..));
            let row_limit = if spill {
                MAX_SPOOLED_ROWS
            } else {
                MAX_PENDING_ROWS
            };
            ensure!(
                self.pending.len() < row_limit,
                "fresh export row limit reached"
            );
            let pending = if buffered {
                let mut encoded = Vec::new();
                write_fresh_row(&mut encoded, result, &text, self.sink.text())?;
                let bytes = self.pending_bytes + encoded.capacity();
                if self.pending.len() < MAX_PENDING_ROWS && bytes <= MAX_PENDING_BYTES {
                    self.pending_bytes = bytes;
                    PendingRow::Buffered(encoded)
                } else {
                    ensure!(spill, "fresh export text limit reached");
                    let ExportSink::File(file, _) = &self.sink else {
                        unreachable!("only file exports can spill");
                    };
                    if self.spool.is_none() {
                        self.spool = Some(PendingSpool::open(&file.output)?);
                    }
                    let spool = self.spool.as_mut().expect("initialized export spool");
                    PendingRow::Spilled(spool.append(&encoded)?)
                }
            } else {
                // The committed pack owns the text. Bound these heap-backed
                // descriptors separately from the offset-only spool index.
                ensure!(
                    self.checked_pending < MAX_PENDING_ROWS,
                    "fresh export checked row limit reached"
                );
                self.checked_pending += 1;
                PendingRow::Checked(Box::new(result.clone()))
            };
            self.pending.insert(index, pending);
            return Ok(());
        }
        if buffered {
            self.sink.write_row(result, &text)?;
        } else {
            self.sink.write_checked(committed, result)?;
        }
        self.next_index += 1;
        while let Some(pending) = self.pending.remove(&self.next_index) {
            match pending {
                PendingRow::Buffered(encoded) => {
                    self.pending_bytes -= encoded.capacity();
                    self.sink.write_pending(&encoded)?;
                }
                PendingRow::Checked(result) => {
                    self.checked_pending -= 1;
                    self.sink.write_checked(committed, &result)?;
                }
                PendingRow::Spilled(row) => self
                    .spool
                    .as_mut()
                    .context("missing export spool")?
                    .replay(&mut self.sink, &row)?,
            }
            self.next_index += 1;
        }
        if self.pending.is_empty() {
            self.spool = None;
        }
        Ok(())
    }

    /// The final serial group can write its exact TSV rows before the native
    /// result barrier. The private path still cannot be linked until those
    /// results are durable and all stored evidence passes normal validation.
    pub(super) fn stage_final_group(
        archive: &mut Option<Self>,
        rows: &[(usize, SweepResult)],
        fresh: &mut [Option<FreshText>],
    ) -> Option<ExportSeal> {
        let staged = archive.as_mut()?;
        if !matches!(&staged.sink, ExportSink::File(..))
            || !staged.pending.is_empty()
            || rows.len() != fresh.len()
            || staged.next_index.checked_add(rows.len())
                != Some(staged.evidence.plan.inventory.candidate_count)
            || !rows
                .iter()
                .zip(fresh.iter())
                .enumerate()
                .all(|(offset, ((index, _), text))| {
                    *index == staged.next_index + offset
                        && text.as_ref().is_some_and(FreshText::is_buffered)
                })
        {
            return None;
        }
        let buffered = (|| -> Result<ExportSeal> {
            for ((index, row), text) in rows.iter().zip(fresh) {
                staged.push(
                    *index,
                    row,
                    text.take().context("missing final export row")?,
                    None,
                )?;
            }
            let ExportSink::File(file, _) = &mut staged.sink else {
                unreachable!("early sync requires a private file")
            };
            file.detach_for_sync()
        })();
        match buffered {
            Ok(seal) => Some(seal),
            Err(_) => {
                *archive = None;
                None
            }
        }
    }

    pub(super) fn finish_early_sync(&mut self, mut seal: ExportSeal) {
        let ExportSink::File(file, _) = &mut self.sink else {
            unreachable!("early sync requires a private file")
        };
        file.temporary = seal.temporary.take();
        #[cfg(target_os = "macos")]
        {
            file.sealed_file = seal.file.take();
        }
        file.sealed = true;
    }

    #[cfg(test)]
    pub(super) fn sealed_privately(&self) -> bool {
        matches!(&self.sink, ExportSink::File(file, _) if file.sealed)
    }

    pub(super) fn wants_private_bulk(&self) -> bool {
        matches!(&self.sink, ExportSink::Retained(_))
    }

    pub(super) fn record_bulk(
        &mut self,
        packs: Vec<RetainedPack>,
        batches: Vec<sweep_results::EncodedBatch>,
        statuses: Vec<SweepResultStatus>,
    ) {
        debug_assert!(self.bulk.is_none());
        self.bulk = Some(RetainedBulk {
            packs,
            batches,
            statuses,
        });
    }

    pub(crate) fn has_private_bulk(&self) -> bool {
        self.bulk.is_some()
    }

    pub(super) fn record_pack(&mut self, pack: ExportPackDigest) -> Result<()> {
        const MAX_FRESH_PACKS: usize = 4_096;
        ensure!(
            self.evidence.packs.len() < MAX_FRESH_PACKS,
            "fresh export pack limit reached"
        );
        self.evidence.packs.push(pack);
        Ok(())
    }

    pub(super) fn record_batch(archive: &mut Option<Self>, batch: &sweep_results::StagedBatch) {
        const MAX_FRESH_BATCHES: usize = 4_096;
        if let Some(staged) = archive {
            if staged.evidence.results.len() < MAX_FRESH_BATCHES {
                staged.evidence.results.push(batch.name().to_owned());
            } else {
                *archive = None;
            }
        }
    }

    /// Authenticate the sealed plan and the durable files that supply this
    /// archive. A failed check requests the ordinary checked export.
    pub fn publish(self) -> Result<Option<usize>> {
        let ExportSink::File(file, _) = self.sink else {
            anyhow::bail!("native export requires a private file");
        };
        let published = file.publish(|| self.evidence.verify(self.next_index).is_ok())?;
        Ok(published.then_some(self.next_index))
    }

    /// Collect the same pinned filename and plan evidence used by the file
    /// tee. The capsule builder verifies the exact buffers it will encode.
    pub(crate) fn finish_retained(self) -> Option<RetainedExport> {
        let ExportSink::Retained(archive) = self.sink else {
            return None;
        };
        let batches = if self.bulk.is_some() {
            Vec::new()
        } else {
            let (_, index) = self.evidence.result_index(self.next_index).ok()?;
            index.retained_export_batches(&self.evidence.results).ok()?
        };
        Some(RetainedExport {
            rows: self.next_index,
            archive: archive.into_bytes(),
            plan_seal: self.evidence.plan.seal,
            packs: self.evidence.packs,
            batches,
            bulk: self.bulk,
        })
    }
}

fn path_absent(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
}

#[derive(Clone)]
pub(super) struct ExportPlan {
    seal: [u8; SEAL_BYTES],
    inventory: InventoryIndex,
}

impl ExportPlan {
    pub(super) fn new((seal, inventory): ([u8; SEAL_BYTES], InventoryIndex)) -> Self {
        Self { seal, inventory }
    }

    fn verify(&self, root: &Path, directory: &Path) -> Result<()> {
        let bytes = read_plan_record(root, &directory.join("manifest.json"))?;
        ensure!(
            bytes.starts_with(&self.seal) && sealed_body(&bytes)?.is_some(),
            "fresh export sweep plan has changed"
        );
        self.inventory.verify_export_candidates(root, directory)
    }
}

/// A newly produced row and its identifying summary. Only small bodies
/// are buffered. A larger body can be read from its committed semantic pin.
pub(super) struct FreshText {
    artifact_id: String,
    graph_artifact_id: String,
    address: u64,
    status: DecompilationStatus,
    coverage: Coverage,
    line_count: usize,
    body: Option<Vec<u8>>,
    /// The quiet view of `body` ([`ExportText::Quiet`]), when it is buffered.
    quiet: Option<Vec<u8>>,
    library_types: Option<crate::decompile::library_types::TypeCounts>,
    return_type: Option<crate::decompile::return_type::ReturnType>,
}

impl FreshText {
    /// `unknowns` are the decompilation's diagnostics, stored with it.
    pub(super) fn capture(
        artifact: &SavedDecompilation,
        lines: &[SourceLine],
        unknowns: &[Unknown],
    ) -> Option<Self> {
        const MAX_FRESH_TEXT_BYTES: usize = 64 * 1024;
        let bytes = lines
            .iter()
            .try_fold(lines.len().saturating_sub(1), |total, line| {
                let total = total.checked_add(line.text.len())?;
                (total <= MAX_FRESH_TEXT_BYTES).then_some(total)
            });
        if lines.len() != artifact.line_count {
            return None;
        }
        let body = bytes.map(|bytes| {
            let mut body = Vec::with_capacity(bytes);
            for (index, line) in lines.iter().enumerate() {
                if index != 0 {
                    body.push(b'\n');
                }
                body.extend_from_slice(line.text.as_bytes());
            }
            body
        });
        let quiet = body.as_ref().map(|body| {
            let mut quiet = Vec::with_capacity(body.len());
            let partial =
                crate::decomp_store::quiet_partial_line(artifact, || Ok(unknowns.to_vec()))
                    .ok()
                    .flatten();
            let shown = partial
                .map(std::borrow::Cow::Owned)
                .into_iter()
                .chain(lines.iter().filter_map(crate::decompile::quiet::stored));
            for (index, line) in shown.enumerate() {
                if index != 0 {
                    quiet.push(b'\n');
                }
                quiet.extend_from_slice(line.as_bytes());
            }
            quiet
        });
        Some(Self {
            artifact_id: artifact.artifact_id.clone(),
            graph_artifact_id: artifact.graph_artifact_id.clone(),
            address: artifact.address,
            status: artifact.status,
            coverage: artifact.coverage.clone(),
            line_count: artifact.line_count,
            body,
            quiet,
            library_types: artifact.library_types.as_ref().map(|types| types.counts),
            return_type: artifact.return_type.clone(),
        })
    }

    pub(super) fn is_buffered(&self) -> bool {
        self.body.is_some()
    }

    #[cfg(test)]
    pub(super) fn defer_text(&mut self) {
        self.body = None;
        self.quiet = None;
    }
}

fn write_sweep(
    writer: &mut impl Write,
    root: &Path,
    binary_id: &str,
    sweep_id: &str,
    text: ExportText,
) -> Result<(ExportedRows, Option<Vec<String>>)> {
    let (directory, manifest) = open_sweep_page_manifest(root, binary_id, sweep_id)?;
    ensure!(
        matches!(
            manifest.discovery.status,
            DiscoveryStatus::Complete | DiscoveryStatus::Partial
        ),
        "cannot export sweep with {:?} discovery",
        manifest.discovery.status
    );
    let count = manifest.candidate_count();
    let results = directory.join("results");
    let index = sweep_results::scan_for_store(root, &results, count)?;
    let cache = crate::onecall::IndexCache::default();
    // The class and type layers read other functions from the sweep's
    // artifacts.
    if let ExportText::Read { layers, .. } = text
        && (layers.any() || layers.readable)
    {
        let pins = sweep_pins(root, binary_id, sweep_id)?
            .with_context(|| format!("sweep {sweep_id} has pending results"))?;
        crate::classes::fields::use_sweep_pins(binary_id, sweep_id, pins);
    }
    let written =
        std::thread::scope(|scope| {
            let pool = match text {
                ExportText::Read { quiet, layers } if layers.any() || layers.readable => Some(
                    ReadPool::start(scope, root, binary_id, &cache, layers, quiet),
                ),
                _ => None,
            };
            let mut previous = None;
            let mut partial_under_types = 0;
            let mut complete_under_types = 0;
            let mut parts = 0;
            for offset in (0..count).step_by(MAX_SWEEP_PAGE_ENTRIES) {
                let end = (offset + MAX_SWEEP_PAGE_ENTRIES).min(count);
                let entries =
                    read_sweep_entries(root, &directory, &manifest, &results, offset..end, &index)?;
                let mut page = Vec::with_capacity(entries.len());
                for entry in entries {
                    let address = entry.candidate.address;
                    ensure!(
                        previous.is_none_or(|prior| prior < address),
                        "sweep addresses are not unique and ordered at {address:#x}"
                    );
                    previous = Some(address);
                    page.push(entry.result.with_context(|| {
                        format!("sweep result at {address:#x} is still pending")
                    })?);
                }
                match &pool {
                    Some(pool) => {
                        for (row, change, part) in pool.render(page)? {
                            parts += usize::from(part);
                            partial_under_types += usize::from(change == Some(false));
                            complete_under_types += usize::from(change == Some(true));
                            writer.write_all(&row)?;
                        }
                    }
                    None => {
                        for result in &page {
                            write_row(writer, root, binary_id, result, text.without_layers())
                                .with_context(|| {
                                    format!("exporting candidate {:#x}", result.address)
                                })?;
                        }
                    }
                }
            }
            Ok(ExportedRows {
                rows: count,
                partial_under_types,
                complete_under_types,
                parts,
            })
        });
    // The whole structure of every class, from the same artifacts.
    let header = match (&written, text) {
        (Ok(_), ExportText::Read { layers, .. }) if layers.classes && layers.class_header => {
            let open = super::view::opener(root, binary_id);
            let presenter = super::view::Presenter::new(root, binary_id, &open, &cache, layers);
            crate::classes::fields::class_header(&presenter.session)
        }
        _ => None,
    };
    crate::classes::fields::forget_sweep_pins(binary_id);
    Ok((written?, header))
}

/// A written row, and what [`write_read_row`] says of its status.
type RenderedRow = (Vec<u8>, Option<bool>, bool);

/// Threads that write rows through the read-time layers
/// ([`ExportText::Read`]), each with its own session.
struct ReadPool {
    jobs: Option<std::sync::mpsc::Sender<(usize, SweepResult)>>,
    done: std::sync::mpsc::Receiver<(usize, Result<RenderedRow>)>,
    /// The parts of the image, once a thread of the readable view has them.
    parts: std::sync::Arc<std::sync::OnceLock<Parts>>,
}

impl ReadPool {
    fn start<'scope, 'env: 'scope>(
        scope: &'scope std::thread::Scope<'scope, 'env>,
        root: &'env Path,
        binary_id: &'env str,
        cache: &'env crate::onecall::IndexCache,
        layers: ReadLayers,
        quiet: bool,
    ) -> Self {
        use std::sync::{Arc, Mutex, OnceLock, mpsc};
        if layers.classes {
            // The class model is built once, here, and shared.
            let open = super::view::opener(root, binary_id);
            drop(super::view::Presenter::new(
                root, binary_id, &open, cache, layers,
            ));
        }
        let (jobs, queue) = mpsc::channel::<(usize, SweepResult)>();
        let queue = Arc::new(Mutex::new(queue));
        let (finished, done) = mpsc::channel();
        let parts: Arc<OnceLock<Parts>> = Arc::default();
        for _ in 0..layers.workers.clamp(1, super::MAX_SWEEP_WORKERS) {
            let queue = queue.clone();
            let finished = finished.clone();
            let parts = parts.clone();
            scope.spawn(move || {
                let open = super::view::opener(root, binary_id);
                let presenter = super::view::Presenter::new(root, binary_id, &open, cache, layers);
                let parts = (layers.readable && quiet).then(|| {
                    parts.get_or_init(|| {
                        (presenter.session.kept_image().ok())
                            .and_then(|opened| opened.as_ref().ok())
                            .map(|(_, image)| Parts::of(image))
                            .unwrap_or_default()
                    })
                });
                loop {
                    let job = queue
                        .lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .recv();
                    let Ok((position, result)) = job else {
                        break;
                    };
                    let row = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let mut row = Vec::new();
                        write_read_row(&mut row, root, binary_id, &result, &presenter, quiet, parts)
                            .map(|(change, part)| (row, change, part))
                    }))
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("the read-time layers panicked")))
                    .with_context(|| format!("exporting candidate {:#x}", result.address));
                    if finished.send((position, row)).is_err() {
                        break;
                    }
                }
            });
        }
        Self {
            jobs: Some(jobs),
            done,
            parts,
        }
    }

    /// The rows of `page`, in its order, each with what [`write_read_row`]
    /// says of its status.
    fn render(&self, page: Vec<SweepResult>) -> Result<Vec<RenderedRow>> {
        let jobs = self.jobs.as_ref().context("export threads stopped")?;
        let count = page.len();
        // A part asks what its owner's text shows, which the owner's own row
        // has mostly found by then.
        let parts = self.parts.get();
        let (later, first): (Vec<_>, Vec<_>) = (page.into_iter().enumerate())
            .partition(|(_, row)| parts.is_some_and(|parts| parts.is_part(row.address)));
        for job in first.into_iter().chain(later) {
            jobs.send(job)
                .map_err(|_| anyhow::anyhow!("export threads stopped"))?;
        }
        let mut rows = vec![None; count];
        for _ in 0..count {
            let (position, row) = self
                .done
                .recv()
                .map_err(|_| anyhow::anyhow!("export threads stopped"))?;
            rows[position] = Some(row?);
        }
        Ok(rows.into_iter().flatten().collect())
    }
}

impl Drop for ReadPool {
    fn drop(&mut self) {
        // The threads end when the queue closes.
        self.jobs.take();
    }
}

/// [`write_row`] through the read-time layers of `presenter`. The row's
/// status is the shown text's, which the types can make partial where the
/// stored text is complete, or complete where they settle what it is
/// partial for: `Some(false)` and `Some(true)`. A part of another function
/// whose code that function's row prints gets one line that says so, and the
/// status `part`: the second value.
fn write_read_row(
    writer: &mut impl Write,
    root: &Path,
    binary_id: &str,
    result: &SweepResult,
    presenter: &super::view::Presenter<'_>,
    quiet: bool,
    parts: Option<&Parts>,
) -> Result<(Option<bool>, bool)> {
    let mut body = Vec::new();
    let mut text = None;
    let mut place = None;
    if let Some(pin) = result.decompilation_artifact_id.as_deref() {
        let row = RowSource {
            root,
            binary_id,
            address: result.address,
            graph: result.graph_artifact_id.as_deref(),
            pin,
        };
        let callers = || crate::classes::propagate::caller_index(&presenter.session);
        let parts = parts.filter(|parts| {
            (presenter.session.kept_image().ok())
                .and_then(|opened| opened.as_ref().ok())
                .is_some_and(|(_, image)| parts.concerns(image, result.address, callers))
        });
        let (details, mut texts, code) = read_row_text(&row, presenter, quiet, parts.is_some())?;
        if let Some((parts, code)) = parts.zip(code) {
            parts.note(result.address, &code);
            if let Ok((_, image)) = presenter.session.kept_image()? {
                let read = |owner| {
                    let pins = crate::classes::fields::sweep_texts(&presenter.session)?;
                    let (pin, graph) = pins.pin(owner)?;
                    let row = RowSource {
                        address: owner,
                        graph: Some(graph),
                        pin,
                        ..row
                    };
                    read_row_text(&row, presenter, quiet, true).ok()?.2
                };
                place = parts.printed_in(image, result.address, &code, read, callers);
                if place.is_none() {
                    parts.name_frame(image, result.address, &code, &mut texts, read, callers);
                }
            }
        }
        let mut encoded = EncoderWriter::new(&mut body, &STANDARD);
        match &place {
            Some(place) => encoded.write_all(place.line(&texts, presenter).as_bytes())?,
            None => write_lines(&mut encoded, &texts)?,
        }
        encoded.finish()?;
        text = Some(TextDetails {
            part_of: place.as_ref().map(super::parts::Place::json),
            readable: details.readable.filter(|_| place.is_none()),
            ..details
        });
    }
    let change = text.as_ref().and_then(|text| {
        (text.complete_under_types.then_some(true))
            .or(text.partial_under_types.is_some().then_some(false))
    });
    let status = match (result.status, change) {
        _ if place.is_some() => PART,
        (SweepResultStatus::Complete, Some(false)) => SweepResultStatus::Partial.suffix(),
        (SweepResultStatus::Partial, Some(true)) => SweepResultStatus::Complete.suffix(),
        (status, _) => status.suffix(),
    };
    write_fields(writer, result, status, |writer| {
        writer.write_all(&body)?;
        Ok(text)
    })?;
    Ok((change, place.is_some()))
}

/// The status of a row whose text is one line naming the function that prints
/// its code (`super::parts`). The sweep's own result keeps its status.
const PART: &str = "part";

fn write_lines(writer: &mut impl Write, lines: &[String]) -> Result<()> {
    for (position, line) in lines.iter().enumerate() {
        if position != 0 {
            writer.write_all(b"\n")?;
        }
        writer.write_all(line.as_bytes())?;
    }
    Ok(())
}

/// The stored text a row shows.
#[derive(Clone, Copy)]
pub(super) struct RowSource<'a> {
    pub(super) root: &'a Path,
    pub(super) binary_id: &'a str,
    pub(super) address: u64,
    pub(super) graph: Option<&'a str>,
    pub(super) pin: &'a str,
}

/// The details of a row, the lines of its text, and what the text shows of
/// the function's code.
type RowText<'a> = (
    TextDetails<'a>,
    Vec<String>,
    Option<std::sync::Arc<ShownCode>>,
);

/// The text of a row through the read-time layers; with `follow` also which
/// instructions its readable view shows.
pub(super) fn read_row_text<'a>(
    row: &RowSource<'a>,
    presenter: &super::view::Presenter<'_>,
    quiet: bool,
    follow: bool,
) -> Result<RowText<'a>> {
    let &RowSource {
        root,
        binary_id,
        address,
        graph,
        pin,
    } = row;
    let (artifact, partial, lines) =
        crate::decomp_store::read_pseudocode_source_lines(root, binary_id, address, pin, graph)?;
    let lines = std::sync::Arc::new(crate::onecall::ReturnedLines {
        entry: address,
        artifact_id: pin.to_owned(),
        offset: 0,
        lines,
    });
    let super::view::Shown {
        texts: shown,
        stored,
        definition,
        guesses: prior,
        variables,
        partial: typed,
        settled,
        stale,
    } = presenter.shown(&artifact, lines.clone());
    let lines = stored.unwrap_or(lines);
    // The stored text's own reason, or the one the types add.
    let partial = partial.filter(|_| !settled).or_else(|| {
        typed
            .as_deref()
            .map(crate::annotations::present::typed_partial_line)
    });
    let rows = super::view::row_lines(
        &lines.lines,
        shown.as_deref(),
        partial.as_deref(),
        &definition,
        quiet,
    );
    let mut readable = None;
    let mut code = None;
    let mut texts: Vec<String>;
    if presenter.readable() {
        let view = quiet.then(|| {
            super::view::readable_lines(
                &presenter.session,
                &lines.lines,
                shown.as_deref(),
                partial.as_deref(),
                &definition,
            )
        });
        let (places, private_slots, left_out);
        (texts, places, private_slots, left_out) = match view {
            Some(view) => (view.lines, view.places, view.slots, view.left_out),
            None => {
                let texts = rows.map(std::borrow::Cow::into_owned).collect();
                (texts, Vec::new(), Vec::new(), Vec::new())
            }
        };
        let before = follow.then(|| texts.clone());
        let mut trace = follow.then(|| LineTrace::new(&texts));
        if let Some(trace) = &mut trace
            && let Ok((_, image)) = presenter.session.kept_image()?
            && image.part_owner(address).is_some()
        {
            trace.keep_texts();
        }
        crate::annotations::present::declare_in(&mut texts, &variables);
        if let Some(trace) = &mut trace {
            trace.step(&texts, Step::Rewrite);
        }
        let facts = graph.and_then(|graph| {
            crate::decompile::stack_floor::stored_facts(root, binary_id, address, graph)
        });
        let facts = facts.unwrap_or_default();
        let shown_line = |at: usize| {
            let stored = || lines.lines.get(at).map(|line| line.text.clone());
            shown
                .as_ref()
                .map_or_else(stored, |shown| shown.get(at).cloned())
        };
        let calls = crate::decompile::call_pads::stored_calls(
            root,
            binary_id,
            address,
            pin,
            &facts,
            &lines.lines,
            &shown_line,
        );
        let stack = presenter
            .session
            .with_entry_shown(facts.stack, texts.iter());
        // The quiet rows' `// assumes:` line may no longer name the
        // convention of the calls with inferred arguments.
        let convention = lines
            .lines
            .iter()
            .find(|line| line.text.starts_with("// assumes: "))
            .and_then(|line| crate::decompile::guesses::header_convention(&line.text));
        let functions = crate::decompile::call_pads::functions(&lines.lines, &shown_line);
        let prior = (prior.with_locals(&presenter.session.local_names.borrow()))
            .with_calls(calls)
            .with_functions(functions);
        let guesses = crate::decompile::guesses::apply_traced(
            &mut texts,
            true,
            &prior,
            stack.as_ref(),
            convention,
            &private_slots,
            trace.as_mut(),
        );
        crate::types::register_locals::rename(
            &mut texts,
            &presenter.session.local_names.borrow(),
            guesses.joined_writes(),
        );
        code = before.zip(trace).and_then(|(before, mut trace)| {
            trace.step(&texts, Step::Rewrite);
            let mut code = ShownCode::of(
                row,
                &lines.lines,
                &before,
                &trace.fates(),
                &places,
                &left_out,
            )?;
            code.stack = stack;
            code.texts = trace.kept_texts();
            Some(code)
        });
        readable = Some(serde_json::json!({
            "guesses": guesses.total(),
            "candidates": guesses.candidates_json(),
        }));
    } else {
        texts = rows.map(std::borrow::Cow::into_owned).collect();
        crate::annotations::present::declare_in(&mut texts, &variables);
    }
    crate::annotations::one_of::mark(&presenter.session, address, &lines.lines, &mut texts, true);
    let status = if typed.is_some() {
        DecompilationStatus::Partial
    } else if settled {
        DecompilationStatus::Complete
    } else {
        artifact.status
    };
    let details = TextDetails {
        status,
        coverage: serde_json::to_value(&artifact.coverage)?,
        line_count: artifact.line_count,
        decompilation_artifact_id: pin,
        library_types: artifact.library_types.as_ref().map(|types| types.counts),
        return_type: artifact.return_type.clone(),
        readable,
        partial_under_types: typed,
        complete_under_types: settled,
        stale_variables: stale,
        part_of: None,
    };
    let code = code.map(|mut code| {
        code.status = Some(status);
        if !code.texts.is_empty() {
            code.texts.push(texts.clone());
        }
        code.frame = (code.stack.as_ref())
            .and_then(|stack| crate::decompile::owner_frame::OwnerFrame::read(&texts, stack));
        code.slots = (code.stack.as_ref())
            .and_then(|stack| crate::decompile::owner_slots::OwnerSlots::read(&texts, stack));
        std::sync::Arc::new(code)
    });
    Ok((details, texts, code))
}

#[derive(Serialize)]
struct RowDetails<'a> {
    sweep_status: &'static str,
    graph_artifact_id: Option<&'a str>,
    #[serde(flatten)]
    text: Option<TextDetails<'a>>,
}

#[derive(Serialize)]
pub(super) struct TextDetails<'a> {
    status: DecompilationStatus,
    // Match the coverage object exposed by MCP's JSON value serialization.
    coverage: serde_json::Value,
    line_count: usize,
    decompilation_artifact_id: &'a str,
    /// Counts of the library types the text prints (`decompile::library_types`).
    #[serde(skip_serializing_if = "Option::is_none")]
    library_types: Option<crate::decompile::library_types::TypeCounts>,
    /// What the return type rests on (`decompile::return_type`).
    #[serde(skip_serializing_if = "Option::is_none")]
    return_type: Option<crate::decompile::return_type::ReturnType>,
    /// The guesses of the `--readable` view (`decompile::guesses`).
    #[serde(skip_serializing_if = "Option::is_none")]
    readable: Option<serde_json::Value>,
    /// Why the text of the row is partial under the types it prints, where
    /// the stored text is complete.
    #[serde(skip_serializing_if = "Option::is_none")]
    partial_under_types: Option<String>,
    /// The types the row prints settle all the stored text is partial for.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    complete_under_types: bool,
    /// The names and types of variables saved on another decompilation and not
    /// applied, as `decompile` lists them.
    #[serde(skip_serializing_if = "Option::is_none")]
    stale_variables: Option<serde_json::Value>,
    /// The function whose text prints the code of this part of it, and the
    /// status of that text: the row holds one line naming it. `status` stays
    /// that of the part's own text, which the store has.
    #[serde(skip_serializing_if = "Option::is_none")]
    part_of: Option<serde_json::Value>,
}

fn write_row(
    writer: &mut impl Write,
    root: &Path,
    binary_id: &str,
    result: &SweepResult,
    text: ExportText,
) -> Result<()> {
    write_verified_row(writer, result, |pin, visit| {
        visit_pseudocode_lines(
            root,
            binary_id,
            result.address,
            pin,
            result.graph_artifact_id.as_deref(),
            text.quiet(),
            visit,
        )
    })
}

pub(crate) fn write_capsule_row(
    writer: &mut impl Write,
    binary_id: &str,
    result: &SweepResult,
    located: Option<&crate::batch_pack::Located>,
    text: ExportText,
) -> Result<()> {
    write_verified_row(writer, result, |pin, visit| {
        crate::decomp_store::visit_capsule_lines(
            located.context("capsule is missing a pinned semantic pack")?,
            binary_id,
            result.address,
            pin,
            result.graph_artifact_id.as_deref(),
            text.quiet(),
            visit,
        )
    })
}

fn write_verified_row<'a>(
    writer: &mut impl Write,
    result: &'a SweepResult,
    load: impl FnOnce(&'a str, &mut dyn FnMut(&str) -> Result<()>) -> Result<SavedDecompilation>,
) -> Result<()> {
    write_row_fields(writer, result, |writer, pin| {
        let mut encoded = EncoderWriter::new(writer, &STANDARD);
        let mut first = true;
        let artifact = load(pin, &mut |line| {
            if !first {
                encoded.write_all(b"\n")?;
            }
            first = false;
            encoded.write_all(line.as_bytes())?;
            Ok(())
        })?;
        encoded.finish()?;
        Ok(TextDetails {
            status: artifact.status,
            coverage: serde_json::to_value(&artifact.coverage)?,
            line_count: artifact.line_count,
            decompilation_artifact_id: pin,
            library_types: artifact.library_types.as_ref().map(|types| types.counts),
            return_type: artifact.return_type.clone(),
            readable: None,
            partial_under_types: None,
            complete_under_types: false,
            stale_variables: None,
            part_of: None,
        })
    })
}

fn write_fresh_row(
    writer: &mut impl Write,
    result: &SweepResult,
    text: &FreshText,
    shown: ExportText,
) -> Result<()> {
    write_row_fields(writer, result, |writer, pin| {
        let mut encoded = EncoderWriter::new(writer, &STANDARD);
        let body = if shown.quiet() {
            &text.quiet
        } else {
            &text.body
        };
        encoded.write_all(body.as_deref().context("missing buffered export text")?)?;
        encoded.finish()?;
        Ok(TextDetails {
            status: text.status,
            coverage: serde_json::to_value(&text.coverage)?,
            line_count: text.line_count,
            decompilation_artifact_id: pin,
            library_types: text.library_types,
            return_type: text.return_type.clone(),
            readable: None,
            partial_under_types: None,
            complete_under_types: false,
            stale_variables: None,
            part_of: None,
        })
    })
}

fn write_row_fields<'a, W: Write>(
    writer: &mut W,
    result: &'a SweepResult,
    render: impl FnOnce(&mut W, &'a str) -> Result<TextDetails<'a>>,
) -> Result<()> {
    write_fields(writer, result, result.status.suffix(), |writer| {
        result
            .decompilation_artifact_id
            .as_deref()
            .map(|pin| render(writer, pin))
            .transpose()
    })
}

/// The fields of a row whose text, which `render` writes, has `status`.
fn write_fields<'a, W: Write>(
    writer: &mut W,
    result: &'a SweepResult,
    status: &'static str,
    render: impl FnOnce(&mut W) -> Result<Option<TextDetails<'a>>>,
) -> Result<()> {
    write!(writer, "{:#x}\t{}\t", result.address, status)?;
    let text = render(writer)?;
    writer.write_all(b"\t")?;
    serde_json::to_writer(
        &mut *writer,
        &RowDetails {
            sweep_status: status,
            graph_artifact_id: result.graph_artifact_id.as_deref(),
            text,
        },
    )?;
    writeln!(writer)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strings::fixtures::Scratch;

    #[test]
    fn fresh_text_capture_keeps_a_checked_pin_over_the_body_limit() {
        let artifact = SavedDecompilation {
            binary_id: "a".repeat(64),
            address: 0x1000,
            artifact_id: "b".repeat(64),
            graph_artifact_id: "c".repeat(64),
            store_version: 1,
            analyzer_version: String::new(),
            schema_version: 1,
            ir_schema_version: 1,
            ssa_schema_version: 1,
            status: DecompilationStatus::Complete,
            ir_status: crate::analysis::AnalysisStatus::Complete,
            ssa_status: crate::ssa::SsaStatus::Complete,
            boundary_confidence: crate::analysis::BoundaryConfidence::Verified,
            coverage: Coverage::default(),
            line_count: 2,
            unknown_count: 0,
            omitted_unknowns: 0,
            confidence: None,
            go_recovery_available: false,
            macho_cleanup_available: false,
            library_types: None,
            return_type: None,
        };
        let make_line = |text| SourceLine {
            frame_store: None,
            text,
            source: None,
            call_sites: Vec::new(),
            stack_accesses: Vec::new(),
            tokens: Vec::new(),
        };
        let mut lines = [make_line("x".repeat(64 * 1024 - 2)), make_line("y".into())];
        let captured = FreshText::capture(&artifact, &lines, &[]).expect("body at the limit");
        let body = captured.body.expect("body at the limit stays buffered");
        assert_eq!(body.len(), 64 * 1024);
        assert_eq!(&body[body.len() - 2..], b"\ny");

        lines[1].text.push('z');
        let captured =
            FreshText::capture(&artifact, &lines, &[]).expect("oversized row keeps its pin");
        assert!(!captured.is_buffered());
        assert_eq!(captured.address, artifact.address);
        assert_eq!(captured.artifact_id, artifact.artifact_id);
        assert_eq!(captured.graph_artifact_id, artifact.graph_artifact_id);
        assert_eq!(captured.status, artifact.status);
        assert_eq!(captured.line_count, artifact.line_count);
    }

    #[test]
    fn spool_replays_rows_in_requested_order_and_cleans_up() -> Result<()> {
        let scratch = Scratch::new("export-spool-order");
        let output = scratch.0.join("export.tsv");
        let mut spool = PendingSpool::open(&output)?;
        let path = spool.path.clone();
        let second = spool.append(b"second\n")?;
        let first = spool.append(b"first\n")?;
        let mut sink = ExportSink::File(ExportFile::open(&output)?, ExportText::Stored);
        spool.replay(&mut sink, &first)?;
        spool.replay(&mut sink, &second)?;
        drop(spool);
        assert!(!path.try_exists()?);
        assert!(!output.try_exists()?);
        let ExportSink::File(file, _) = sink else {
            unreachable!()
        };
        assert!(file.publish(|| true)?);
        assert_eq!(fs::read(output)?, b"first\nsecond\n");
        Ok(())
    }

    /// The export's temporary file, later renamed into place, is owner-only
    /// as the spool is.
    #[cfg(unix)]
    #[test]
    fn export_temporary_is_owner_only() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let scratch = Scratch::new("export-mode");
        let output = scratch.0.join("export.tsv");
        let file = ExportFile::open(&output)?;
        let temporary = file.temporary.clone().unwrap();
        let mode = fs::metadata(&temporary)?.permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "{mode:o}");
        Ok(())
    }

    #[test]
    fn spool_rejects_changed_row_bytes() -> Result<()> {
        let scratch = Scratch::new("export-spool-integrity");
        let output = scratch.0.join("export.tsv");
        let mut spool = PendingSpool::open(&output)?;
        let row = spool.append(b"row\n")?;
        let file = spool.file.as_mut().unwrap();
        file.seek(SeekFrom::Start(row.offset))?;
        file.write_all(b"new\n")?;
        let mut sink = ExportSink::File(ExportFile::open(&output)?, ExportText::Stored);
        let error = spool.replay(&mut sink, &row).unwrap_err();
        assert!(error.to_string().contains("failed SHA-256 verification"));
        drop(sink);
        assert!(!output.try_exists()?);
        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn export_and_spool_reject_inherited_read_acl_before_writing() -> Result<()> {
        use std::process::Command;

        let scratch = Scratch::new("export-acl-inherit");
        let output = scratch.0.join("export.tsv");
        let changed = Command::new("chmod")
            .arg("+a")
            .arg("_www allow read,file_inherit")
            .arg(&scratch.0)
            .output()?;
        ensure!(
            changed.status.success(),
            "{}",
            String::from_utf8_lossy(&changed.stderr)
        );
        assert!(ExportFile::open(&output).is_err());
        assert!(PendingSpool::open(&output).is_err());
        assert_eq!(fs::read_dir(&scratch.0)?.count(), 0);
        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn export_rejects_parent_rebinding_before_publication() -> Result<()> {
        let scratch = Scratch::new("export-parent-rebinding");
        let original = scratch.0.join("original");
        let moved = scratch.0.join("moved");
        fs::create_dir(&original)?;
        let output = original.join("export.tsv");
        let mut export = ExportFile::open(&output)?;
        export.writer().write_all(b"private analysis")?;
        fs::rename(&original, &moved)?;
        fs::create_dir(&original)?;
        assert!(export.publish(|| true).is_err());
        assert_eq!(fs::read_dir(&original)?.count(), 0);
        assert_eq!(fs::read_dir(&moved)?.count(), 0);
        Ok(())
    }
}
