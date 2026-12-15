//! Signature sets and applied matches in the store.
//!
//! - Sets: `<store>/libsig-sets/v1/<sha256>.zls`, content-addressed: the
//!   file name is the SHA-256 of the file, checked on every read.
//! - Applied matches of a binary: `<store>/objects/<xx>/<id>/libsig/v1/
//!   rev-<n>.json`, each a JSON document followed by a newline and its
//!   SHA-256. A revision is staged in `tmp/`, synced and published by a
//!   hard link that fails when the name exists, so a crash leaves the
//!   previous revision current and two writers never publish one revision.
//!
//! Stored graphs, pseudocode and indexes are never touched.

use std::{
    collections::HashMap,
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

#[cfg(not(windows))]
use std::fs::OpenOptions;

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    format::{self, MAX_SET_BYTES, SigSet},
    matcher::{Counts, LoadedSet, MatchRow},
};
use crate::store::{self, DirectoryIdentity, trust};

pub const APPLIED_FORMAT: &str = "zword-libsig-applied";
/// Version 2 adds exact matches; a version 1 document, from before them,
/// is read with its shown names as tentative ones.
pub const APPLIED_VERSION: u32 = 2;
/// Bytes of one applied document read at most.
pub const MAX_APPLIED_BYTES: u64 = 512 << 20;
/// Rows of one applied document.
pub const MAX_ROWS: usize = 4_000_000;
/// Sets one store lists at most.
pub const MAX_STORED_SETS: usize = 4096;
/// Revisions kept besides the current one.
const KEPT_REVISIONS: u64 = 8;
/// Revision files looked at when finding the current one.
const MAX_REVISION_FILES: usize = 100_000;

/// What an applied document says about one set it used.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SetInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub arch: String,
    pub object_format: String,
    pub source: String,
    pub functions: usize,
}

impl SetInfo {
    pub fn of(loaded: &LoadedSet) -> Self {
        let header = &loaded.set.header;
        SetInfo {
            id: loaded.id.clone(),
            name: header.name.clone(),
            version: header.version.clone(),
            arch: header
                .arch
                .map_or("unknown", format::Arch::as_str)
                .to_owned(),
            object_format: header.object_format.clone(),
            source: header.source.clone(),
            functions: loaded.set.signatures.len(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AppliedDoc {
    pub format: String,
    pub version: u32,
    pub binary_id: String,
    pub revision: u64,
    pub time_ms: u64,
    pub sets: Vec<SetInfo>,
    /// The function index whose starts were matched.
    pub function_index: String,
    /// Whether every start was matched (false: the call's time ran out).
    pub complete: bool,
    pub counts: Counts,
    pub matches: Vec<MatchRow>,
}

/// An applied document with its lookups.
/// [`Applied::resemblance`] of one row.
pub fn resemblance(row: &MatchRow) -> Option<(Vec<&str>, usize, &MatchRow)> {
    if row.table_name.is_some() || row.shown {
        return None;
    }
    if row.tentative {
        let name = row.name.as_deref().filter(|name| !name.is_empty())?;
        return Some((vec![name], 0, row));
    }
    (row.status == "ambiguous"
        && row.solid_bytes >= super::matcher::MIN_NAMED_SOLID_BYTES
        && !row.continues
        && !row.candidates.is_empty())
    .then(|| {
        let names: Vec<&str> = row.candidates.iter().map(String::as_str).collect();
        let more = row.candidate_count.saturating_sub(names.len());
        (names, more, row)
    })
}

#[derive(Debug)]
pub struct Applied {
    pub doc: AppliedDoc,
    by_address: HashMap<u64, usize>,
    by_name: HashMap<String, Vec<u64>>,
    /// The directory it was read from: a store made again at the same
    /// path has the same revisions but another directory.
    identity: Option<DirectoryIdentity>,
}

impl Applied {
    fn new(doc: AppliedDoc) -> Self {
        let mut by_address = HashMap::with_capacity(doc.matches.len());
        let mut by_name: HashMap<String, Vec<u64>> = HashMap::new();
        for (number, row) in doc.matches.iter().enumerate() {
            by_address.insert(row.address, number);
            if row.shown {
                for name in row.name.iter().chain(&row.aliases) {
                    let list = by_name.entry(name.clone()).or_default();
                    if list.len() < 16 {
                        list.push(row.address);
                    }
                }
            }
        }
        Applied {
            doc,
            by_address,
            by_name,
            identity: None,
        }
    }

    pub fn revision(&self) -> u64 {
        self.doc.revision
    }

    /// The identity of the directory it was read from.
    pub(crate) fn identity(&self) -> Option<DirectoryIdentity> {
        self.identity
    }

    pub fn is_empty(&self) -> bool {
        self.doc.matches.is_empty()
    }

    pub fn at(&self, address: u64) -> Option<&MatchRow> {
        self.by_address
            .get(&address)
            .map(|number| &self.doc.matches[*number])
    }

    /// The row of a start whose library name other answers show.
    pub fn shown(&self, address: u64) -> Option<&MatchRow> {
        self.at(address).filter(|row| row.shown)
    }

    /// What the row at `address` suggests its start is without naming
    /// it in the default view: a tentative row's name, or the candidates
    /// an ambiguous row long enough to name lists, with the number of
    /// candidates not listed. Never for a start a table names.
    pub fn resemblance(&self, address: u64) -> Option<(Vec<&str>, usize, &MatchRow)> {
        resemblance(self.at(address)?)
    }

    /// Starts a shown library name (or alias) names.
    pub fn named(&self, name: &str) -> &[u64] {
        self.by_name.get(name).map_or(&[], Vec::as_slice)
    }

    /// Shown names matching a query, sorted by address.
    pub fn search(&self, text: &str, contains: bool, ignore_case: bool) -> Vec<(u64, &str)> {
        let fold = |value: &str| {
            if ignore_case {
                value.to_lowercase()
            } else {
                value.to_owned()
            }
        };
        let wanted = fold(text);
        let mut out: Vec<(u64, &str)> = self
            .doc
            .matches
            .iter()
            .filter(|row| row.shown)
            .filter_map(|row| {
                let name = row.name.as_deref()?;
                let hit = std::iter::once(name)
                    .chain(row.aliases.iter().map(String::as_str))
                    .any(|candidate| {
                        let candidate = fold(candidate);
                        if contains {
                            candidate.contains(&wanted)
                        } else {
                            candidate == wanted
                        }
                    });
                hit.then_some((row.address, name))
            })
            .collect();
        out.sort_unstable();
        out
    }
}

fn staging_path(directory: &Path) -> PathBuf {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    directory.join("tmp").join(format!(
        "{}-{nanos}-{}.tmp",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ))
}

/// Stage `bytes` and publish them as `target`, which must not exist.
/// `Ok(false)` when it exists.
fn publish(root: &Path, directory: &Path, target: &Path, bytes: &[u8]) -> Result<bool> {
    #[cfg(windows)]
    {
        store::ensure_store_directory(root, directory)?;
        store::ensure_store_directory(root, &directory.join("tmp"))?;
    }
    #[cfg(not(windows))]
    let _ = root;
    let staged = staging_path(directory);
    let write = || -> Result<()> {
        #[cfg(windows)]
        let mut file =
            crate::windows_path_trust::windows_profile::create_private_generated_file(&staged)?;
        #[cfg(not(windows))]
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    };
    if let Err(error) = write() {
        let _ = fs::remove_file(&staged);
        return Err(error).context("staging a library signature file");
    }
    let linked = fs::hard_link(&staged, target);
    let _ = fs::remove_file(&staged);
    match linked {
        Ok(()) => {
            #[cfg(windows)]
            crate::windows_path_trust::windows_profile::verify_private_file(&File::open(target)?)?;
            store::sync_directory(directory)?;
            Ok(true)
        }
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(error).with_context(|| {
            format!(
                "publishing {} (the store's file system must support hard links)",
                target.display()
            )
        }),
    }
}

fn read_opened_bounded(file: File, path: &Path, max: u64) -> Result<Vec<u8>> {
    let metadata = file.metadata()?;
    ensure!(metadata.is_file(), "{} is not a file", path.display());
    ensure!(
        metadata.len() <= max,
        "{} exceeds {max} bytes",
        path.display()
    );
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(max + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= max, "{} grew", path.display());
    Ok(bytes)
}

fn read_bounded(root: Option<&Path>, path: &Path, max: u64) -> Result<Option<Vec<u8>>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("opening {}", path.display())),
    };
    if let Some(root) = root {
        trust::admit_local_cached_file(root, path, &file)?;
    }
    Ok(Some(read_opened_bounded(file, path, max)?))
}

fn ensure_children(root: &Path, directory: &Path) -> Result<()> {
    #[cfg(windows)]
    return store::ensure_store_directory(root, &directory.join("tmp"));
    #[cfg(not(windows))]
    let _ = root;
    #[cfg(not(windows))]
    match fs::create_dir(directory.join("tmp")) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error).context("creating the staging directory"),
    }
}

fn admit_existing_parent(root: &Path, missing: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        let mut parent = missing.parent();
        while let Some(path) = parent {
            if !path.starts_with(root) {
                break;
            }
            match fs::symlink_metadata(path) {
                Ok(_) => return trust::admit_local_cached_directory(root, path),
                Err(error) if error.kind() == ErrorKind::NotFound => parent = path.parent(),
                Err(error) => return Err(error.into()),
            }
        }
    }
    #[cfg(not(windows))]
    let _ = (root, missing);
    Ok(())
}

// ---- sets ----

fn sets_directory(root: &Path, create: bool) -> Result<Option<PathBuf>> {
    let names = ["libsig-sets", "v1"];
    if !create {
        let path = root.join(names[0]).join(names[1]);
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == ErrorKind::NotFound => {
                admit_existing_parent(root, &path)?;
                return Ok(None);
            }
            Err(error) => return Err(error).context("opening the signature sets"),
            Ok(_) => {}
        }
        let path = store::store_directory(root, &names, false)?;
        trust::admit_local_cached_directory(root, &path)?;
        return Ok(Some(path));
    }
    let directory = store::store_directory(root, &names, true)?;
    ensure_children(root, &directory)?;
    Ok(Some(directory))
}

fn set_cache() -> &'static Mutex<HashMap<String, Arc<LoadedSet>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<LoadedSet>>>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Parse set text and give it its identity.
pub fn loaded_from_text(text: &str) -> Result<LoadedSet> {
    let id = digest(text.as_bytes());
    Ok(LoadedSet {
        id,
        set: format::parse(text)?,
    })
}

/// Read a set file anywhere (its identity is its digest).
pub fn read_set_file(path: &Path) -> Result<Arc<LoadedSet>> {
    read_set_file_from_store(None, path)
}

fn read_set_file_from_store(root: Option<&Path>, path: &Path) -> Result<Arc<LoadedSet>> {
    let bytes = read_bounded(root, path, MAX_SET_BYTES)?
        .with_context(|| format!("{} does not exist", path.display()))?;
    let id = digest(&bytes);
    if let Some(known) = set_cache()
        .lock()
        .ok()
        .and_then(|map| map.get(&id).cloned())
    {
        return Ok(known);
    }
    let text = std::str::from_utf8(&bytes).context("a signature set is UTF-8 text")?;
    let loaded = Arc::new(LoadedSet {
        id: id.clone(),
        set: format::parse(text).with_context(|| format!("reading {}", path.display()))?,
    });
    if let Ok(mut map) = set_cache().lock() {
        if map.len() >= 256 {
            map.clear();
        }
        map.insert(id, loaded.clone());
    }
    Ok(loaded)
}

/// Save a set in the store. Returns its id and whether it was new.
pub fn save_set(root: &Path, set: &SigSet) -> Result<(String, bool)> {
    let text = format::write(set);
    ensure!(
        text.len() as u64 <= MAX_SET_BYTES,
        "the set is larger than {MAX_SET_BYTES} bytes"
    );
    let id = digest(text.as_bytes());
    let directory = sets_directory(root, true)?.expect("created");
    let target = directory.join(format!("{id}.zls"));
    let new = publish(root, &directory, &target, text.as_bytes())?;
    Ok((id, new))
}

/// The sets of the store, by id. Damaged files are reported, not loaded.
pub fn stored_sets(root: &Path) -> Result<(Vec<Arc<LoadedSet>>, Vec<String>)> {
    let Some(directory) = sets_directory(root, false)? else {
        return Ok((Vec::new(), Vec::new()));
    };
    let mut names = Vec::new();
    for entry in fs::read_dir(&directory)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(id) = name.strip_suffix(".zls")
            && id.len() == 64
            && id.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            names.push(id.to_owned());
            if names.len() > MAX_STORED_SETS {
                bail!("the store holds more than {MAX_STORED_SETS} signature sets");
            }
        }
    }
    names.sort();
    let mut sets = Vec::new();
    let mut damaged = Vec::new();
    for id in names {
        match read_set_file_from_store(Some(root), &directory.join(format!("{id}.zls"))) {
            Ok(loaded) if loaded.id == id => sets.push(loaded),
            Ok(_) => damaged.push(format!("{id}.zls does not match its digest")),
            Err(error) => damaged.push(format!("{id}.zls: {error:#}")),
        }
    }
    Ok((sets, damaged))
}

// ---- applied matches ----

fn applied_directory(root: &Path, binary_id: &str, create: bool) -> Result<Option<PathBuf>> {
    store::validate_binary_id(binary_id)?;
    let binary_id = binary_id.to_ascii_lowercase();
    let names = [
        "objects",
        &binary_id[..2],
        binary_id.as_str(),
        "libsig",
        "v1",
    ];
    if !create {
        let mut path = root.to_owned();
        for name in names {
            path.push(name);
        }
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == ErrorKind::NotFound => {
                admit_existing_parent(root, &path)?;
                return Ok(None);
            }
            Err(error) => return Err(error).context("opening the applied signatures"),
            Ok(_) => {}
        }
        let path = store::store_directory(root, &names, false)?;
        trust::admit_local_cached_directory(root, &path)?;
        return Ok(Some(path));
    }
    let object = store::object_directory(root, &binary_id, false)
        .ok()
        .with_context(|| format!("binary {binary_id} is not in this store: import it first"))?;
    ensure!(object.is_dir(), "binary {binary_id} is not in this store");
    let directory = store::store_directory(root, &names, true)?;
    ensure_children(root, &directory)?;
    Ok(Some(directory))
}

fn revisions(directory: &Path) -> Result<Vec<u64>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if let Some(number) = name
            .strip_prefix("rev-")
            .and_then(|rest| rest.strip_suffix(".json"))
            .and_then(|digits| digits.parse::<u64>().ok())
        {
            out.push(number);
            ensure!(
                out.len() <= MAX_REVISION_FILES,
                "too many applied revisions"
            );
        }
    }
    out.sort_unstable();
    Ok(out)
}

fn framed(body: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(body.len() + 66);
    bytes.extend_from_slice(body);
    bytes.push(b'\n');
    bytes.extend_from_slice(digest(body).as_bytes());
    bytes.push(b'\n');
    bytes
}

fn unframed(bytes: &[u8]) -> Result<&[u8]> {
    ensure!(bytes.len() >= 66, "the file is truncated");
    let (body, trailer) = bytes.split_at(bytes.len() - 66);
    ensure!(
        trailer[0] == b'\n' && trailer[65] == b'\n',
        "the file has no digest line"
    );
    ensure!(
        digest(body).as_bytes() == &trailer[1..65],
        "the file does not match its digest"
    );
    Ok(body)
}

type AppliedCache = Mutex<HashMap<(PathBuf, String), Arc<Applied>>>;

fn applied_cache() -> &'static AppliedCache {
    static CACHE: OnceLock<AppliedCache> = OnceLock::new();
    CACHE.get_or_init(AppliedCache::default)
}

/// The current revision of a binary's applied matches: 0 when none.
pub fn revision(root: &Path, binary_id: &str) -> Result<u64> {
    let Some(directory) = applied_directory(root, binary_id, false)? else {
        return Ok(0);
    };
    Ok(revisions(&directory)?.last().copied().unwrap_or(0))
}

/// What a cache of answers that read a binary's applied matches is keyed
/// by: their revision and the identity of their directory, which a store
/// made again at the same path does not share at the same revision.
pub fn generation(root: &Path, binary_id: &str) -> String {
    match applied_directory(root, binary_id, false) {
        Ok(None) => "0".to_owned(),
        Ok(Some(directory)) => {
            let identity = DirectoryIdentity::at(&directory);
            match revisions(&directory) {
                Ok(all) => format!("{}@{identity:?}", all.last().copied().unwrap_or(0)),
                Err(_) => "unreadable".to_owned(),
            }
        }
        Err(_) => "unreadable".to_owned(),
    }
}

/// The binary's current applied matches, `None` when it has none.
pub fn load(root: &Path, binary_id: &str) -> Result<Option<Arc<Applied>>> {
    let binary_id = binary_id.to_ascii_lowercase();
    let Some(directory) = applied_directory(root, &binary_id, false)? else {
        return Ok(None);
    };
    // Taken before anything in it is read.
    let identity = DirectoryIdentity::of(&fs::symlink_metadata(&directory)?);
    let Some(&current) = revisions(&directory)?.last() else {
        return Ok(None);
    };
    let path = directory.join(format!("rev-{current}.json"));
    let file = File::open(&path).with_context(|| format!("opening {}", path.display()))?;
    trust::admit_local_cached_file(root, &path, &file)?;
    let key = (root.to_owned(), binary_id.clone());
    if let Some(known) = applied_cache()
        .lock()
        .ok()
        .and_then(|map| map.get(&key).cloned())
        && known.revision() == current
        && known.identity == Some(identity)
    {
        return Ok(Some(known));
    }
    let bytes = read_opened_bounded(file, &path, MAX_APPLIED_BYTES)?;
    let mut doc: AppliedDoc = serde_json::from_slice(unframed(&bytes)?)
        .with_context(|| format!("reading {}", path.display()))?;
    ensure!(
        doc.format == APPLIED_FORMAT && (1..=APPLIED_VERSION).contains(&doc.version),
        "unknown applied format {} version {}",
        doc.format,
        doc.version
    );
    if doc.version == 1 {
        for row in &mut doc.matches {
            row.tentative = row.shown;
            row.shown = false;
            row.exact = false;
        }
        doc.counts.tentative = doc.counts.shown;
        doc.counts.shown = 0;
        doc.counts.exact = 0;
    }
    ensure!(
        doc.binary_id.eq_ignore_ascii_case(&binary_id) && doc.revision == current,
        "{} belongs to another binary or revision",
        path.display()
    );
    ensure!(doc.matches.len() <= MAX_ROWS, "too many rows");
    let applied = Arc::new(Applied {
        identity: Some(identity),
        ..Applied::new(doc)
    });
    if let Ok(mut map) = applied_cache().lock() {
        if map.len() >= 64 && !map.contains_key(&key) {
            map.clear();
        }
        map.insert(key, applied.clone());
    }
    Ok(Some(applied))
}

/// Publish `doc` as the next revision. Its `revision` field is set here.
pub fn save(root: &Path, binary_id: &str, mut doc: AppliedDoc) -> Result<u64> {
    let binary_id = binary_id.to_ascii_lowercase();
    let directory = applied_directory(root, &binary_id, true)?.expect("created");
    for _ in 0..64 {
        let next = revisions(&directory)?.last().copied().unwrap_or(0) + 1;
        doc.revision = next;
        doc.binary_id = binary_id.clone();
        let body = serde_json::to_vec(&doc)?;
        ensure!(
            body.len() as u64 + 66 <= MAX_APPLIED_BYTES,
            "the applied matches exceed {MAX_APPLIED_BYTES} bytes"
        );
        let target = directory.join(format!("rev-{next}.json"));
        if publish(root, &directory, &target, &framed(&body))? {
            // Older revisions beyond the kept ones are removed; a reader
            // that listed one before keeps reading the current one.
            if let Ok(all) = revisions(&directory) {
                for old in all {
                    if old + KEPT_REVISIONS < next {
                        let _ = fs::remove_file(directory.join(format!("rev-{old}.json")));
                    }
                }
            }
            return Ok(next);
        }
    }
    bail!("another writer kept publishing revisions; try again")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framing_detects_damage() {
        let bytes = framed(b"{\"a\":1}");
        assert_eq!(unframed(&bytes).unwrap(), b"{\"a\":1}");
        let mut damaged = bytes.clone();
        damaged[2] ^= 1;
        assert!(unframed(&damaged).is_err());
        assert!(unframed(&bytes[..10]).is_err());
    }

    #[test]
    fn a_store_made_again_at_its_path_is_read_afresh() -> Result<()> {
        use crate::strings::{fixtures, import_fixture};
        let scratch = fixtures::Scratch::new("libsig-remade");
        let root = &scratch.0;
        let binary_id = import_fixture(root, &fixtures::elf64());
        let doc = |name: &str| -> Result<AppliedDoc> {
            let row: MatchRow = serde_json::from_value(serde_json::json!({
                "address": "0x1000", "status": "matched", "name": name,
                "confidence": "high", "score": 100, "solid_bytes": 64, "length": 64,
                "references": {"recorded": 0, "confirmed": 0, "unknown": 0},
                "set": "libc", "version": "1", "set_id": "set", "shown": true,
            }))?;
            Ok(AppliedDoc {
                format: APPLIED_FORMAT.to_owned(),
                version: APPLIED_VERSION,
                binary_id: binary_id.clone(),
                revision: 0,
                time_ms: 0,
                sets: Vec::new(),
                function_index: name.to_owned(),
                complete: true,
                counts: Counts::default(),
                matches: vec![row],
            })
        };
        // Everything in the store removed and the binary imported again.
        let remake = || -> Result<()> {
            for entry in fs::read_dir(root)? {
                let path = entry?.path();
                if path.is_dir() {
                    fs::remove_dir_all(&path)?;
                } else {
                    fs::remove_file(&path)?;
                }
            }
            ensure!(import_fixture(root, &fixtures::elf64()) == binary_id);
            Ok(())
        };
        let index = |root: &Path| -> Result<String> {
            Ok(load(root, &binary_id)?
                .context("applied")?
                .doc
                .function_index
                .clone())
        };
        let signatures =
            |root: &Path| crate::decompile::callees::library_signature_digest(root, &binary_id);
        assert_eq!(save(root, &binary_id, doc("first_store")?)?, 1);
        assert_eq!(index(root)?, "first_store");
        let first = signatures(root);
        assert!(first.is_some());
        let first_generation = generation(root, &binary_id);
        // The same path, a new store at the same revision: its own matches.
        remake()?;
        assert_eq!(save(root, &binary_id, doc("second_store")?)?, 1);
        assert_eq!(index(root)?, "second_store");
        let second = signatures(root);
        assert!(second.is_some());
        assert_ne!(second, first);
        assert_ne!(generation(root, &binary_id), first_generation);
        // A new store with none.
        remake()?;
        assert!(load(root, &binary_id)?.is_none());
        assert_eq!(signatures(root), None);
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn local_applied_match_refuses_public_revision_and_received_can_read_it() -> Result<()> {
        let root = store::trust::tests::scratch("windows-local-libsig-read");
        let binary_id = "a".repeat(64);
        store::store_directory(&root, &["objects", &binary_id[..2], &binary_id], true)?;
        let doc = AppliedDoc {
            format: APPLIED_FORMAT.to_owned(),
            version: APPLIED_VERSION,
            binary_id: binary_id.clone(),
            revision: 0,
            time_ms: 0,
            sets: Vec::new(),
            function_index: String::new(),
            complete: true,
            counts: Counts::default(),
            matches: Vec::new(),
        };
        assert_eq!(save(&root, &binary_id, doc)?, 1);
        assert!(load(&root, &binary_id)?.is_some());
        let directory = applied_directory(&root, &binary_id, false)?.expect("applied directory");
        let revision = directory.join("rev-1.json");
        crate::windows_path_trust::windows_profile::verify_private_file(&File::open(&revision)?)?;
        let grant = std::process::Command::new("icacls")
            .arg(&revision)
            .arg("/grant")
            .arg("*S-1-1-0:(M)")
            .output()?;
        ensure!(grant.status.success(), "icacls failed");
        let error = load(&root, &binary_id).unwrap_err();
        assert!(error.is::<trust::UnsafeLocalCache>(), "{error:#}");
        trust::declare_scratch(&root, trust::Origin::Received);
        assert!(load(&root, &binary_id)?.is_some());
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn local_missing_applied_revision_under_public_parent_is_not_an_absence() -> Result<()> {
        let root = store::trust::tests::scratch("windows-local-libsig-absence");
        let binary_id = "b".repeat(64);
        let object =
            store::store_directory(&root, &["objects", &binary_id[..2], &binary_id], true)?;
        let libsig = object.join("libsig");
        fs::create_dir(&libsig)?;
        let grant = std::process::Command::new("icacls")
            .arg(&libsig)
            .arg("/grant")
            .arg("*S-1-1-0:(OI)(CI)(M)")
            .output()?;
        ensure!(grant.status.success(), "icacls failed");
        let error = revision(&root, &binary_id).unwrap_err();
        assert!(error.is::<trust::UnsafeLocalCache>(), "{error:#}");
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
