//! Mach-O arm64 landing pads with catch actions are decoded with the
//! cleanup-only ones, and the calls of their handlers are indexed.
//!
//! The fixture is linked by a real toolchain from
//! `tests/fixtures/macho_catch/lld-arm64-catch.cpp`:
//!
//! ```text
//! _only_from_catch   0x100000518   called at 0x10000055c (catch of _guarded)
//!                                  and 0x100000614 (catch of _both)
//! _guarded           0x100000530   landing pad 0x100000554, action: catch
//! _cleaned           0x10000056c   landing pad 0x1000005a4, no action
//! __ZN5GuardD1Ev     0x1000005b8   called at 0x1000005ac (cleanup of _cleaned)
//!                                  and 0x100000628 (cleanup path of _both's pad)
//! _both              0x1000005bc   landing pad 0x1000005f8, action: catch, cleanup
//! ```

use std::collections::BTreeMap;

use super::*;
use crate::references::{self, ReferenceKind, ReferenceStatus};
use crate::store::{read_function_page_artifact, snapshot_input};

const FIXTURE: &[u8] = include_bytes!("../../tests/fixtures/macho_catch/lld-arm64-catch");
const ONLY_FROM_CATCH: u64 = 0x1_0000_0518;
const GUARDED: u64 = 0x1_0000_0530;
const GUARDED_PAD: u64 = 0x1_0000_0554;
const GUARDED_CATCH_CALL: u64 = 0x1_0000_055c;
const CLEANED: u64 = 0x1_0000_056c;
const GUARD_DESTRUCTOR: u64 = 0x1_0000_05b8;
const BOTH: u64 = 0x1_0000_05bc;
const BOTH_PAD: u64 = 0x1_0000_05f8;
const BOTH_CATCH_CALL: u64 = 0x1_0000_0614;
const BOTH_CLEANUP_CALL: u64 = 0x1_0000_0628;

struct Store {
    root: PathBuf,
    binary_id: String,
    snapshot: PathBuf,
}

impl Store {
    fn import(bytes: &[u8]) -> Self {
        let serial = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        #[cfg(windows)]
        let base = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
        #[cfg(not(windows))]
        let base = std::env::temp_dir();
        let root = base.join(format!(
            "zword-action-pads-{}-{now}-{serial}",
            std::process::id()
        ));
        #[cfg(windows)]
        crate::windows_path_trust::windows_profile::preflight_confidential_directory(&root)
            .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        }
        #[cfg(not(unix))]
        fs::create_dir(&root).unwrap();
        #[cfg(windows)]
        crate::windows_path_trust::windows_profile::admit_or_protect_empty_confidential_directory(
            &root,
        )
        .unwrap();
        let source = root.join("fixture");
        fs::write(&source, bytes).unwrap();
        let snapshot = snapshot_input(&source, &root, 1 << 20).unwrap();
        Self {
            root,
            binary_id: snapshot.binary_id,
            snapshot: snapshot.path,
        }
    }

    fn prepare_as(&self, name: &str) -> Result<SweepProgress> {
        prepare_sweep_profile(
            &self.root,
            &self.binary_id,
            DiscoveryLimits::default(),
            profile(name),
            Some(&self.snapshot),
            || {
                ImageSource::resolve_in_store(&self.root, &self.snapshot)
                    .map(SweepPlanImage::Stored)
            },
        )
    }

    fn finish(&self, sweep: &str) -> Result<SweepProgress> {
        loop {
            let progress = run_sweep_slice(&self.root, &self.binary_id, sweep, 32)?;
            if progress.pending == 0 {
                return Ok(progress);
            }
        }
    }

    fn rows(&self, sweep: &str) -> Result<BTreeMap<u64, SweepResult>> {
        Ok(read_sweep_page(&self.root, &self.binary_id, sweep, 0, 64)?
            .entries
            .into_iter()
            .filter_map(|row| Some((row.candidate.address, row.result?)))
            .collect())
    }

    fn graph(&self, row: &SweepResult) -> Result<crate::store::FunctionPage> {
        read_function_page_artifact(
            &self.root,
            &self.binary_id,
            row.address,
            0,
            64,
            row.graph_artifact_id.as_deref(),
        )
    }

    fn references(&self, index: &str, target: u64) -> Result<references::ReferencePage> {
        references::page(&self.root, &self.binary_id, index, target, 0, 16)
    }

    fn make_writable(&self) {
        if let Ok(metadata) = self.snapshot.metadata() {
            let mut permissions = metadata.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            permissions.set_readonly(false);
            let _ = fs::set_permissions(&self.snapshot, permissions);
        }
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        self.make_writable();
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// The fixture with its `LC_BUILD_VERSION` platform changed from macOS to
/// iOS: not a desktop executable, so it takes another sweep profile.
fn mobile_fixture() -> Vec<u8> {
    let mut bytes = FIXTURE.to_vec();
    let commands = u32::from_le_bytes(bytes[16..20].try_into().unwrap());
    let mut at = 32;
    for _ in 0..commands {
        let command = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        if command == object::macho::LC_BUILD_VERSION.0 {
            assert_eq!(bytes[at + 8..at + 12], 1_u32.to_le_bytes());
            bytes[at + 8..at + 12].copy_from_slice(&2_u32.to_le_bytes());
            return bytes;
        }
        at += size;
    }
    panic!("the fixture has no LC_BUILD_VERSION");
}

fn sources(page: &references::ReferencePage) -> Vec<(u64, u64)> {
    page.references
        .iter()
        .map(|row| {
            assert_eq!(row.kind, ReferenceKind::Call);
            (row.source, row.function_address)
        })
        .collect()
}

/// One class of Mach-O arm64 input, swept under its default profile.
fn check_class(bytes: &[u8]) -> Result<()> {
    let store = Store::import(bytes);
    let limits = DiscoveryLimits::default();
    let (root, binary) = (&store.root, &store.binary_id);
    let sweep = prepare_sweep(root, binary, limits)?;
    let finished = store.finish(&sweep.sweep_id)?;
    assert_eq!(finished.failed, 0);
    let rows = store.rows(&sweep.sweep_id)?;

    // The graph of `guarded`: the observed rows as evidence, and the handler
    // as detached blocks after the ordinary ones.
    let guarded = store.graph(&rows[&GUARDED])?;
    let evidence = guarded.exception_cleanup.as_ref().unwrap();
    let personality = &evidence.macho_lsda_type_table.as_ref().unwrap().personality;
    assert_eq!(personality.name, "___gxx_personality_v0");
    let catch_row = evidence
        .call_sites
        .iter()
        .find(|row| row.landing_pad == Some(GUARDED_PAD))
        .context("the catch row of guarded")?;
    assert!(catch_row.action.is_some());
    // The row's bytes are the file's, at the offset the evidence names.
    let at = catch_row.file_offset as usize;
    let raw = &bytes[at..at + catch_row.bytes.len() / 2];
    let hex: String = raw.iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(hex, catch_row.bytes);
    assert_eq!(evidence.status, AnalysisStatus::Complete);
    assert!(evidence.call_targets.contains(&ONLY_FROM_CATCH));
    let detached = &guarded.blocks[evidence.ordinary_block_count..];
    assert_eq!(detached[0].start, GUARDED_PAD);
    assert!(detached.iter().any(|block| {
        block
            .instructions
            .iter()
            .any(|record| record.address == GUARDED_CATCH_CALL && record.flow == "call")
    }));
    // The function is partial: the actions are not modeled.
    assert_eq!(guarded.status, "partial");
    assert_eq!(
        guarded.warnings,
        ["Mach-O exception catch and filter actions are unmodeled"]
    );

    // The index has both handler calls, each pinned to the graph that holds
    // the handler and its LSDA rows.
    let index = references::build(root, binary, &sweep.sweep_id)?;
    let callers = store.references(&index.index_id, ONLY_FROM_CATCH)?;
    assert_eq!(
        sources(&callers),
        [(GUARDED_CATCH_CALL, GUARDED), (BOTH_CATCH_CALL, BOTH)]
    );
    assert_eq!(
        callers.references[0].graph_artifact_id,
        rows[&GUARDED].graph_artifact_id.clone().unwrap()
    );
    assert_eq!(callers.references[0].bytes, "efffff97");
    let both = store.graph(&rows[&BOTH])?;
    let both_evidence = both.exception_cleanup.as_ref().unwrap();
    assert!(
        both_evidence
            .call_sites
            .iter()
            .any(|row| row.landing_pad == Some(BOTH_PAD) && row.action.is_some())
    );
    // The cleanup path behind the same pad is indexed with it.
    assert_eq!(
        sources(&store.references(&index.index_id, GUARD_DESTRUCTOR)?),
        [
            (0x1_0000_058c, CLEANED),
            (0x1_0000_05ac, CLEANED),
            (0x1_0000_05e0, BOTH),
            (BOTH_CLEANUP_CALL, BOTH)
        ]
    );
    // Still partial, and the answer says why even when it has rows.
    assert!(matches!(callers.status, ReferenceStatus::Partial));
    assert!(!callers.incomplete.is_empty());
    assert!(callers.note.unwrap().contains("there may be more"));

    // With the input withdrawn, the store reopens the plan and its graphs.
    store.make_writable();
    fs::remove_file(&store.snapshot)?;
    assert!(open_snapshot(root, binary).is_err());
    assert_eq!(
        prepare_sweep(root, binary, limits)?.sweep_id,
        sweep.sweep_id
    );
    assert_eq!(store.rows(&sweep.sweep_id)?.len(), rows.len());
    assert_eq!(
        serde_json::to_value(&store.graph(&rows[&GUARDED])?.exception_cleanup)?,
        serde_json::to_value(&guarded.exception_cleanup)?
    );
    Ok(())
}

#[test]
fn desktop_macho_action_pads_are_decoded() -> Result<()> {
    assert!(thin_macho_aes_sweep_header(FIXTURE));
    check_class(FIXTURE)
}

#[test]
fn v99_keeps_the_key_of_v94_but_its_semantics() {
    let v94 = profile(MACHO_AARCH64_AES_ACTION_PAD_SWEEP_PROFILE);
    let v99 = profile(MACHO_READABLE_SWEEP_PROFILE);
    assert!(MACHO_READABLE_SWEEP_PROFILE.contains("+image-sweep-v99+"));
    assert!(is_sealed_profile(MACHO_READABLE_SWEEP_PROFILE));
    let readable = semantic_profiles::profile(v99.semantic_profile).unwrap();
    assert!(readable.is_readable());
    assert_eq!(
        semantic_profiles::without_readable(readable).id,
        v94.semantic_profile
    );
    let mut expected = v94;
    expected.name = v99.name.clone();
    expected.semantic_profile = v99.semantic_profile;
    assert_eq!(v99, expected);
}

#[test]
fn other_macho_action_pads_are_decoded() -> Result<()> {
    let bytes = mobile_fixture();
    assert!(!thin_macho_aes_sweep_header(&bytes));
    check_class(&bytes)
}

#[test]
fn action_pad_profiles_keep_the_keys_of_the_profiles_they_follow() {
    for (earlier, action_pads) in [
        (
            MACHO_DARWIN_STACK_CHECK_X12_SWEEP_PROFILE,
            MACHO_ACTION_PAD_SWEEP_PROFILE,
        ),
        (
            MACHO_AARCH64_AES_SWEEP_PROFILE,
            MACHO_AARCH64_AES_ACTION_PAD_SWEEP_PROFILE,
        ),
    ] {
        let mut expected = profile(earlier);
        expected.name = action_pads.to_owned();
        assert_eq!(profile(action_pads), expected);
        assert!(is_sealed_profile(action_pads));
    }
    assert!(MACHO_ACTION_PAD_SWEEP_PROFILE.contains("+image-sweep-v93+"));
    assert!(MACHO_AARCH64_AES_ACTION_PAD_SWEEP_PROFILE.contains("+image-sweep-v94+"));
}

#[test]
fn current_profiles_keep_system_semantics() -> Result<()> {
    let limits = DiscoveryLimits::default();
    for (bytes, action_pads, system, current) in [
        (
            FIXTURE.to_vec(),
            MACHO_AARCH64_AES_ACTION_PAD_SWEEP_PROFILE,
            THIN_MACHO_AARCH64_SYSTEM_SWEEP_PROFILE,
            THIN_MACHO_AARCH64_CALLEE_WRITES_SWEEP_PROFILE,
        ),
        (
            mobile_fixture(),
            MACHO_ACTION_PAD_SWEEP_PROFILE,
            MACHO_AARCH64_SYSTEM_SWEEP_PROFILE,
            MACHO_AARCH64_CALLEE_WRITES_SWEEP_PROFILE,
        ),
    ] {
        let earlier = profile(action_pads);
        let system_key = profile(system);
        let current_key = profile(current);
        assert_eq!(
            system_key.ir_schema_version,
            crate::ir::AARCH64_SYSTEM_IR_SCHEMA_VERSION
        );
        assert_ne!(system_key.semantic_profile, earlier.semantic_profile);
        assert_eq!(system_key.function_limits, earlier.function_limits);
        assert_eq!(system_key.ssa_schema_version, earlier.ssa_schema_version);
        let mut expected_current = system_key.clone();
        expected_current.name = current.to_owned();
        assert_eq!(current_key, expected_current);
        assert!(is_sealed_profile(system) && is_sealed_profile(current));

        let store = Store::import(&bytes);
        let old = store.prepare_as(system)?;
        let default = prepare_sweep(&store.root, &store.binary_id, limits)?;
        // Both plan v117 now (v111 and v110 before); those keep their ids.
        assert_eq!(
            default.sweep_id,
            profile_id_for(
                limits,
                &latest_semantic_key(profile(MACHO_AARCH64_OBJC_MESSAGES_SWEEP_PROFILE))
            )?
        );
        assert_ne!(
            default.sweep_id,
            profile_id_for(limits, &latest_semantic_key(current_key))?
        );
        let interrupted = run_sweep_slice(&store.root, &store.binary_id, &old.sweep_id, 2)?;
        assert!(interrupted.pending > 0);
        assert_eq!(store.finish(&default.sweep_id)?.failed, 0);
        assert_eq!(store.finish(&old.sweep_id)?.failed, 0);

        store.make_writable();
        fs::remove_file(&store.snapshot)?;
        batch_pack::clear_caches();
        let offline = prepare_sweep(&store.root, &store.binary_id, limits)?;
        assert_eq!(offline.sweep_id, default.sweep_id);
    }
    assert!(MACHO_AARCH64_SYSTEM_SWEEP_PROFILE.contains("+image-sweep-v96+"));
    assert!(THIN_MACHO_AARCH64_SYSTEM_SWEEP_PROFILE.contains("+image-sweep-v97+"));
    Ok(())
}
