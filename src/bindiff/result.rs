//! The durable result of one diff: a [`nav_file`] container under
//! `diffs/<aa>/<diff_id>.zwd`, written once by temporary file and rename,
//! and read by every later call and every client.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    nav_file::{self, ReadOutcome, u32_at},
    store::store_directory,
};

use super::matcher::{self, MAX_GROUP_MEMBERS, Outcome, Pair};

pub(crate) const DIFF_PROFILE: &str = crate::with_fork_revision!("diff-v11");
const MAGIC: &[u8; 8] = b"ZWDIFF01";
const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;
const PAIR_BYTES: usize = 20;

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct SideHeader {
    pub binary_id: String,
    pub function_index_id: String,
    pub features_id: String,
    pub format: String,
    pub architecture: String,
    pub functions: usize,
    /// `complete` or `partial`, as the function index says.
    pub function_index_status: String,
    pub coverage: super::features::Coverage,
    /// Executable bytes discovery did not decode, and the file-backed
    /// executable bytes of the image (when the index measures them): code
    /// there that starts no function the index found is in no row.
    #[serde(default)]
    pub undecoded_executable_bytes: u64,
    #[serde(default)]
    pub executable_bytes: Option<u64>,
    /// Executable bytes the loader's own structures account for.
    #[serde(default)]
    pub loader_executable_bytes: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Counts {
    pub matched: usize,
    pub identical: usize,
    /// Pairs with the same code whose references are not all proven to
    /// correspond.
    pub same_code: usize,
    pub changed: usize,
    /// Of those, the pairs of which nothing differs but how names of the
    /// C++ runtime are bound, by the reason (a pair can have both).
    #[serde(default)]
    pub runtime_binding: usize,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub runtime_binding_by_reason: std::collections::BTreeMap<String, usize>,
    /// The changed pairs that are not of `runtime_binding` only because
    /// something else about them is not proven the same, as of `same_code`.
    #[serde(default)]
    pub runtime_binding_unproven: usize,
    /// As these two, where some name is not proven to be the runtime's.
    #[serde(default)]
    pub symbol_binding: usize,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub symbol_binding_by_reason: std::collections::BTreeMap<String, usize>,
    #[serde(default)]
    pub symbol_binding_unproven: usize,
    /// Pairs of parts of paired functions' code, shown in their owners'
    /// rows (`cold_part`) and not counted as changed, same code or
    /// identical.
    #[serde(default)]
    pub parts: usize,
    pub added: usize,
    pub removed: usize,
    pub unmatched_old: usize,
    pub unmatched_new: usize,
    pub ambiguous_groups: usize,
    pub by_basis: std::collections::BTreeMap<String, usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Header {
    pub profile: String,
    pub old: SideHeader,
    pub new: SideHeader,
    pub use_names: bool,
    pub counts: Counts,
    /// Why the result is partial; empty when complete.
    pub causes: Vec<String>,
    pub rounds: u32,
    pub scores: u64,
    pub match_ms: u64,
}

/// A loaded diff.
pub(crate) struct Diff {
    pub id: String,
    pub header: Header,
    pub pairs: Vec<Pair>,
    pub removed: Vec<u32>,
    pub added: Vec<u32>,
    pub groups: Vec<(Vec<u32>, Vec<u32>)>,
    /// Pair indexes of changed pairs, those that differ only in how a name
    /// is bound last (see [`Pair::rank`]), and least similar first.
    pub changed: Vec<u32>,
}

/// The ID of the diff of two feature files under one option set.
pub(crate) fn diff_id(old: &SideHeader, new: &SideHeader, use_names: bool) -> String {
    profiled_diff_id(DIFF_PROFILE, old, new, use_names)
}

fn profiled_diff_id(profile: &str, old: &SideHeader, new: &SideHeader, use_names: bool) -> String {
    let mut hasher = Sha256::new();
    for part in [
        profile,
        &old.binary_id,
        &new.binary_id,
        &old.features_id,
        &new.features_id,
        if use_names { "names" } else { "no_names" },
    ] {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part.as_bytes());
    }
    format!("{:x}", hasher.finalize())
}

fn path(root: &Path, id: &str, create: bool) -> Result<PathBuf> {
    anyhow::ensure!(
        id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "a diff_id is 64 hexadecimal digits"
    );
    Ok(store_directory(root, &["diffs", &id[..2]], create)?.join(format!("{id}.zwd")))
}

fn changed_order(pairs: &[Pair]) -> Vec<u32> {
    let mut changed: Vec<u32> = (0..pairs.len() as u32)
        .filter(|at| {
            let pair = &pairs[*at as usize];
            !pair.identical && !pair.same_code && !pair.part
        })
        .collect();
    changed.sort_by_key(|at| {
        let pair = &pairs[*at as usize];
        (pair.rank(), pair.similarity, pair.old)
    });
    changed
}

pub(crate) fn counts(outcome: &Outcome) -> Counts {
    let mut counts = Counts {
        matched: outcome.pairs.len(),
        identical: outcome
            .pairs
            .iter()
            .filter(|pair| pair.identical && !pair.part)
            .count(),
        same_code: outcome
            .pairs
            .iter()
            .filter(|pair| pair.same_code && !pair.part)
            .count(),
        parts: outcome.pairs.iter().filter(|pair| pair.part).count(),
        added: outcome.added.len(),
        removed: outcome.removed.len(),
        unmatched_old: outcome.groups.iter().map(|group| group.0.len()).sum(),
        unmatched_new: outcome.groups.iter().map(|group| group.1.len()).sum(),
        ambiguous_groups: outcome.groups.len(),
        ..Counts::default()
    };
    counts.changed = counts.matched - counts.parts - counts.identical - counts.same_code;
    for pair in outcome.pairs.iter().filter(|pair| !pair.part) {
        counts.runtime_binding += usize::from(pair.is_runtime_binding());
        counts.symbol_binding += usize::from(pair.is_symbol_binding());
        match pair.binding_unproven() {
            Some("runtime_binding_unproven") => counts.runtime_binding_unproven += 1,
            Some(_) => counts.symbol_binding_unproven += 1,
            None => {}
        }
        let of_reason = if pair.is_runtime_binding() {
            &mut counts.runtime_binding_by_reason
        } else if pair.is_symbol_binding() {
            &mut counts.symbol_binding_by_reason
        } else {
            continue;
        };
        for reason in matcher::change::binding_reasons(pair.changes) {
            *of_reason.entry(reason.to_owned()).or_default() += 1;
        }
    }
    for pair in &outcome.pairs {
        *counts
            .by_basis
            .entry(super::matcher::basis::name(pair.basis).to_owned())
            .or_default() += 1;
    }
    counts
}

/// Publish a diff and return it as loaded.
pub(crate) fn write(root: &Path, id: &str, header: Header, outcome: Outcome) -> Result<Diff> {
    let mut rows = Vec::with_capacity(outcome.pairs.len() * PAIR_BYTES);
    for pair in &outcome.pairs {
        rows.extend_from_slice(&pair.old.to_le_bytes());
        rows.extend_from_slice(&pair.new.to_le_bytes());
        rows.extend_from_slice(&[
            pair.basis,
            // Class: 0 changed, 1 identical, 2 same code (with the
            // unproven kinds from bit 2), bit 6 for a pair whose code may
            // enter another function's changed code, and bit 7 for a part
            // pair.
            (if pair.same_code {
                2 | (pair.unproven & 0xf) << 2
            } else {
                u8::from(pair.identical)
            }) | u8::from(pair.enters_changed) << 6
                | u8::from(pair.part) << 7,
            pair.changes as u8,
            // Sources, and bits 7 and 6 for a pair that rests on the
            // symbol size and the text terminator assumptions.
            pair.sources
                | u8::from(pair.assumes & matcher::ASSUMED != 0) << 7
                | u8::from(pair.assumes & matcher::TERMINATED != 0) << 6,
        ]);
        rows.extend_from_slice(&pair.confidence.to_le_bytes());
        rows.extend_from_slice(&pair.similarity.to_le_bytes());
        // The other kinds of change, and what is unproven of a changed pair,
        // or of same code past the four kinds above; bit 7 for a pair that
        // refers to writable data. Then whether the pair itself is unproven.
        let changed = !pair.same_code && !pair.identical;
        let unproven = if changed {
            pair.unproven
        } else {
            pair.unproven & !0xf
        } | u8::from(pair.assumes & matcher::WRITABLE != 0) << 7;
        rows.extend_from_slice(&[(pair.changes >> 8) as u8, unproven, u8::from(pair.open), 0]);
    }
    let ordinals =
        |list: &[u32]| -> Vec<u8> { list.iter().flat_map(|v| v.to_le_bytes()).collect() };
    let groups: Vec<(Vec<u32>, Vec<u32>, usize, usize)> = outcome
        .groups
        .iter()
        .map(|(olds, news)| {
            (
                olds.iter().copied().take(MAX_GROUP_MEMBERS).collect(),
                news.iter().copied().take(MAX_GROUP_MEMBERS).collect(),
                olds.len(),
                news.len(),
            )
        })
        .collect();
    nav_file::write(
        &path(root, id, true)?,
        MAGIC,
        "the diff",
        MAX_FILE_BYTES,
        &[
            &serde_json::to_vec(&header)?,
            &rows,
            &ordinals(&outcome.removed),
            &ordinals(&outcome.added),
            &serde_json::to_vec(&groups)?,
        ],
    )?;
    let changed = changed_order(&outcome.pairs);
    Ok(Diff {
        id: id.to_owned(),
        header,
        pairs: outcome.pairs,
        removed: outcome.removed,
        added: outcome.added,
        groups: outcome.groups,
        changed,
    })
}

/// Load a published diff. A damaged or foreign file reads as absent.
pub(crate) fn load(root: &Path, id: &str) -> Result<Option<Diff>> {
    let Ok(file) = path(root, id, false) else {
        return Ok(None);
    };
    let ReadOutcome::Loaded(loaded) =
        super::features::read_local_cache(root, &file, MAGIC, MAX_FILE_BYTES)?
    else {
        return Ok(None);
    };
    Ok(open(&loaded, id)
        .ok()
        .map(|(header, pairs, removed, added, groups)| {
            let changed = changed_order(&pairs);
            Diff {
                id: id.to_owned(),
                header,
                pairs,
                removed,
                added,
                groups,
                changed,
            }
        }))
}

type Opened = (
    Header,
    Vec<Pair>,
    Vec<u32>,
    Vec<u32>,
    Vec<(Vec<u32>, Vec<u32>)>,
);

fn open(loaded: &nav_file::Loaded, id: &str) -> Result<Opened> {
    let header: Header = serde_json::from_slice(loaded.section(0)).context("diff header")?;
    ensure!(header.profile == DIFF_PROFILE, "diff profile differs");
    ensure!(
        id == profiled_diff_id(&header.profile, &header.old, &header.new, header.use_names),
        "diff id differs"
    );
    let (old_count, new_count) = (header.old.functions as u32, header.new.functions as u32);
    let rows = loaded.section(1);
    ensure!(rows.len() % PAIR_BYTES == 0, "diff rows are torn");
    let pairs: Vec<Pair> = rows
        .chunks_exact(PAIR_BYTES)
        .map(|row| Pair {
            old: u32_at(row, 0),
            new: u32_at(row, 4),
            basis: row[8],
            identical: row[9] & 3 == 1,
            same_code: row[9] & 3 == 2,
            unproven: (row[9] >> 2) & 0xf | row[17] & 0x7f,
            part: row[9] & 0x80 != 0,
            enters_changed: row[9] & 0x40 != 0,
            open: row[18] & 1 != 0,
            changes: u16_at(&[row[10], row[16]], 0),
            sources: row[11] & 0x3f,
            assumes: if row[11] & 0x80 != 0 {
                matcher::ASSUMED
            } else {
                0
            } | if row[11] & 0x40 != 0 {
                matcher::TERMINATED
            } else {
                0
            } | if row[17] & 0x80 != 0 {
                matcher::WRITABLE
            } else {
                0
            },
            confidence: u16_at(row, 12),
            similarity: u16_at(row, 14),
        })
        .collect();
    ensure!(
        pairs
            .iter()
            .all(|pair| pair.old < old_count && pair.new < new_count)
            && pairs.windows(2).all(|w| w[0].old < w[1].old),
        "diff rows name functions outside their index"
    );
    let ordinals = |bytes: &[u8], bound: u32| -> Result<Vec<u32>> {
        ensure!(bytes.len() % 4 == 0, "diff ordinals are torn");
        let list: Vec<u32> = bytes.chunks_exact(4).map(|c| u32_at(c, 0)).collect();
        ensure!(list.iter().all(|v| *v < bound), "diff ordinal out of range");
        Ok(list)
    };
    let removed = ordinals(loaded.section(2), old_count)?;
    let added = ordinals(loaded.section(3), new_count)?;
    let groups: Vec<(Vec<u32>, Vec<u32>, usize, usize)> =
        serde_json::from_slice(loaded.section(4)).context("diff groups")?;
    ensure!(
        groups.iter().all(|(olds, news, _, _)| {
            olds.iter().all(|v| *v < old_count) && news.iter().all(|v| *v < new_count)
        }),
        "diff group out of range"
    );
    Ok((
        header,
        pairs,
        removed,
        added,
        groups.into_iter().map(|(o, n, _, _)| (o, n)).collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bindiff::features::Coverage;

    fn side(functions: usize) -> SideHeader {
        SideHeader {
            binary_id: "ab".repeat(32),
            function_index_id: "i".to_owned(),
            features_id: "f".to_owned(),
            format: "elf".to_owned(),
            architecture: "x86_64".to_owned(),
            functions,
            function_index_status: "complete".to_owned(),
            coverage: Coverage::default(),
            undecoded_executable_bytes: 0,
            executable_bytes: None,
            loader_executable_bytes: 0,
        }
    }

    fn header(functions: usize) -> Header {
        Header {
            profile: DIFF_PROFILE.to_owned(),
            old: side(functions),
            new: side(functions),
            use_names: true,
            counts: Counts::default(),
            causes: Vec::new(),
            rounds: 0,
            scores: 0,
            match_ms: 0,
        }
    }

    fn pair(old: u32, new: u32, similarity: u16) -> Pair {
        Pair {
            old,
            new,
            basis: 0,
            confidence: 1000,
            similarity,
            identical: similarity == 1000,
            same_code: false,
            unproven: 0,
            changes: 0,
            sources: 0,
            part: false,
            enters_changed: false,
            open: false,
            assumes: 0,
        }
    }

    /// A unique scratch root `%TEMP%/zword-test-<name>-<pid>-<n>` made with
    /// `create_dir` (never an existing directory), the work under
    /// `<root>/work`; dropping it removes that root alone.
    struct Scratch {
        root: std::path::PathBuf,
        work: std::path::PathBuf,
    }

    impl Scratch {
        fn new(name: &str) -> Self {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            #[cfg(windows)]
            let base = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
            #[cfg(not(windows))]
            let base = std::env::temp_dir();
            let root = base.join(format!(
                "zword-test-{name}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            crate::store::private_directory_builder(false)
                .create(&root)
                .expect("a fresh scratch root");
            let work = root.join("work");
            crate::store::private_directory_builder(false)
                .create(&work)
                .unwrap();
            Self { root, work }
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn a_diff_round_trips_and_damage_reads_as_absent() {
        let scratch = Scratch::new("diff-result");
        let root = scratch.work.clone();
        let header = header(6);
        let id = diff_id(&header.old, &header.new, header.use_names);
        let outcome = Outcome {
            pairs: vec![pair(0, 1, 1000), pair(1, 0, 400), pair(2, 2, 900)],
            removed: vec![3],
            added: vec![3],
            groups: vec![(vec![4], vec![4, 5])],
            ..Outcome::default()
        };
        let written = write(&root, &id, header.clone(), outcome).unwrap();
        assert_eq!(written.changed, vec![1, 2], "least similar first");
        let loaded = load(&root, &id).unwrap().unwrap();
        assert_eq!(loaded.pairs, written.pairs);
        assert_eq!(loaded.groups, vec![(vec![4], vec![4, 5])]);
        assert_eq!(loaded.changed, vec![1, 2]);
        // A row that names a function outside the index.
        let bad = Outcome {
            pairs: vec![pair(9, 0, 1000)],
            ..Outcome::default()
        };
        write(&root, &id, header, bad).unwrap();
        assert!(load(&root, &id).unwrap().is_none());
        // Bytes that are not a container.
        std::fs::write(path(&root, &id, false).unwrap(), b"torn").unwrap();
        assert!(load(&root, &id).unwrap().is_none());
        assert!(load(&root, &"ef".repeat(32)).unwrap().is_none());
        drop(scratch);
    }

    #[test]
    fn a_diff_of_another_build_is_not_loaded() {
        let scratch = Scratch::new("other-build-diff-result");
        let root = &scratch.work;
        let mut header = header(1);
        // The profile of the first diff format, and of another revision.
        for profile in ["diff-v1", "diff-v2+fork/145", "diff-v3+fork/0"] {
            header.profile = profile.to_owned();
            let id = profiled_diff_id(&header.profile, &header.old, &header.new, header.use_names);
            write(root, &id, header.clone(), Outcome::default()).unwrap();
            assert!(path(root, &id, false).unwrap().exists());
            assert!(load(root, &id).unwrap().is_none(), "{profile}");
        }
        header.profile = "diff-v1".to_owned();
        let old = profiled_diff_id(&header.profile, &header.old, &header.new, header.use_names);
        let current = diff_id(&header.old, &header.new, header.use_names);
        assert!(load(root, &current).unwrap().is_none());
        std::fs::copy(
            path(root, &old, false).unwrap(),
            path(root, &current, true).unwrap(),
        )
        .unwrap();
        assert!(load(root, &current).unwrap().is_none());
    }

    #[test]
    fn the_id_depends_on_every_input() {
        let (old, new) = (side(1), side(1));
        let base = diff_id(&old, &new, true);
        assert_ne!(base, diff_id(&old, &new, false));
        let mut other = side(1);
        other.features_id = "g".to_owned();
        assert_ne!(base, diff_id(&old, &other, true));
    }

    #[cfg(windows)]
    fn grant_world_modify(path: &Path, directory: bool) {
        let rule = if directory {
            "*S-1-1-0:(OI)(CI)(M)"
        } else {
            "*S-1-1-0:(M)"
        };
        let output = std::process::Command::new("icacls")
            .arg(path)
            .arg("/grant")
            .arg(rule)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "icacls failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[cfg(windows)]
    #[test]
    fn local_diff_result_rejects_public_leaf_or_nested_directory() {
        for directory in [false, true] {
            let scratch = Scratch::new(if directory {
                "diff-result-public-directory"
            } else {
                "diff-result-public-leaf"
            });
            let root = &scratch.work;
            let header = header(1);
            let id = diff_id(&header.old, &header.new, header.use_names);
            write(root, &id, header, Outcome::default()).unwrap();
            assert_eq!(
                crate::store::trust::origin(root),
                crate::store::trust::Origin::Local
            );
            assert!(load(root, &id).unwrap().is_some());
            let file = path(root, &id, false).unwrap();
            grant_world_modify(
                if directory {
                    file.parent().unwrap()
                } else {
                    &file
                },
                directory,
            );
            assert!(load(root, &id).unwrap().is_none());
        }
    }
}
