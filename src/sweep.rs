use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

use crate::analysis::{AnalysisProfile, AnalysisStatus, Limits, analyze_function_with_profile};
use crate::arm32::ArmMode;
use crate::batch_pack::{self, PublicationStep};
#[cfg(test)]
use crate::decomp_store::cached_decompilation_for_schema;
use crate::decomp_store::{
    cached_decompilation_for_profile, save_output_for_sweep, stage_output_for_sweep,
    stage_output_in_batch,
};
use crate::decompile::callees::{self, SweepCalleeNames};
use crate::decompile::profile::{self as semantic_profiles, SemanticProfile};
use crate::decompile::{DecompilationStatus, pipeline};
#[cfg(test)]
use crate::discovery::discover;
use crate::discovery::{
    Discovery, DiscoveryLimits, DiscoveryPolicy, DiscoveryScope, DiscoveryStatus, ExecutableRange,
    FunctionCandidate, MAX_MACHO_INLINE_DATA_ENTRIES, MachoInlineDataEntry, discover_with_policy,
};
use crate::image::{ArmModeCache, GoCallIndex, Image, PeImportCache};
use crate::io_stats::{self, Op};
use crate::native_view::ImageSource;
use crate::store::{
    CapturedDraftSnapshot, cached_graph, cached_graph_with_exact_limits, function_dir,
    open_snapshot, stage_function_in_batch, stage_function_unflushed, sync_directory,
    sync_function_names, sync_store_path, sync_store_root_parent,
};
use crate::sweep_results;

pub use crate::sweep_results::{
    ABORTED_DIAGNOSTIC_PREFIX, DEADLINE_DIAGNOSTIC_PREFIX, IntegrityEntry,
    IntegrityPage as SweepIntegrityPage, MAX_TRANSIENT_ATTEMPTS, PANIC_DIAGNOSTIC_PREFIX,
    RETRIES_EXHAUSTED_DIAGNOSTIC_PREFIX, ResultIntegrity,
};

#[cfg(test)]
mod action_pad_tests;
mod complete;
mod export;
mod in_flight;
mod inventory;
mod parts;
mod view;

pub use in_flight::{MAX_SWEEP_RESTARTS, SWEEP_CHILD_ENV, Supervised, crashed, supervise};

use inventory::InventoryIndex;

pub use complete::{
    MAX_SWEEP_WORKERS, SweepRunInput, SweepRunOptions, SweepRunReport, SweepRunUpdate,
    SweepStopReason, default_sweep_workers, run_sweep_to_completion,
    run_sweep_to_completion_with_snapshot,
};
pub use export::{
    ExportText, ExportedRows, ReadLayers, StagedPseudocodeExport, export_pseudocode,
    export_pseudocode_as,
};
pub use parts::stand_in;

pub const MAX_SWEEP_SLICE_CANDIDATES: usize = sweep_results::MAX_BATCH_ROWS;
/// Maximum number of result batches that can share a pack and directory barrier.
const MAX_PACK_GROUP_BATCHES: usize = 4;
pub const MAX_SWEEP_PAGE_ENTRIES: usize = 128;
const MAX_MANIFEST_BYTES: u64 = 32 * 1024 * 1024;
const MAX_ERROR_CHARS: usize = 512;
const MAX_CANDIDATES: usize = crate::discovery::MAX_DISCOVERY_CANDIDATES;
/// The name of a sweep profile. It carries the fork revision
/// ([`crate::revision`]), so a plan another build made is never current.
macro_rules! sweep_profile {
    ($version:literal) => {
        concat!(
            env!("CARGO_PKG_VERSION"),
            "+image-sweep-v",
            $version,
            "+",
            crate::fork_revision!()
        )
    };
}

/// Every image no other profile names.
const SWEEP_PROFILE: &str = sweep_profile!(70);
/// Original Xbox executables: kernel import slot witnesses and
/// export-backed discovery candidates.
const XBE_SWEEP_PROFILE: &str = sweep_profile!(72);
/// Raw Orbis ELF images: relocation-bound PLT candidates.
const ORBIS_SWEEP_PROFILE: &str = sweep_profile!(74);
/// Cell PPU ELF images.
const PPU_SWEEP_PROFILE: &str = sweep_profile!(76);
/// Cell SPU ELF images.
const SPU_SWEEP_PROFILE: &str = sweep_profile!(77);
/// Little-endian ELF32 R5900 executables: frame discovery and the quadword
/// memory IR.
const R5900_SWEEP_PROFILE: &str = sweep_profile!(81);
/// Big-endian ELF AArch64 images.
const ELF_AARCH64_BE_SWEEP_PROFILE: &str = sweep_profile!(84);
/// Thin Intel Mach-O executables whose loader evidence verifies their
/// stack-failure stubs.
const MACHO_EARLY_STACK_FAILURE_SWEEP_PROFILE: &str = sweep_profile!(88);
/// Little-endian RISC-V ELF images (RV64 and RV32).
const RISCV_SWEEP_PROFILE: &str = sweep_profile!(95);
/// ELF x86-64 images.
const ELF_X86_64_SWEEP_PROFILE: &str = sweep_profile!(98);
/// PowerPC ELF images (`ppc`, `ppc64`, `ppc64le`; not Cell OS).
const POWER_SWEEP_PROFILE: &str = sweep_profile!(104);
/// MIPS32/MIPS64 ELF images (`mips32`, `mips32le`, `mipsn32`, `mipsn32le`,
/// `mips64`, `mips64le`).
const MIPS_SWEEP_PROFILE: &str = sweep_profile!(105);
/// Little-endian ELF AArch64 images.
const ELF_AARCH64_SWEEP_PROFILE: &str = sweep_profile!(106);
/// SPARC ELF images (`sparc`, `sparcv9`).
const SPARC_SWEEP_PROFILE: &str = sweep_profile!(107);
/// AVR ELF images (`avr`).
const AVR_SWEEP_PROFILE: &str = sweep_profile!(108);
/// Xtensa ELF images (`xtensa`, `xtensa_call0`).
const XTENSA_SWEEP_PROFILE: &str = sweep_profile!(109);
/// Mach-O arm64 images, slices, and fileset and dyld cache views of arm64
/// code.
const MACHO_AARCH64_SWEEP_PROFILE: &str = sweep_profile!(117);
/// PE32 i386 images.
const PE_I386_SWEEP_PROFILE: &str = sweep_profile!(120);
/// PE32+ ARM64 images, ARM64X hybrids included. The x64 ranges of an
/// ARM64X image are analysed as PE x64 code is, reading unwind records
/// that lie in read-only executable sections too; plans of this name made
/// before the analysis profiles were folded into one did not.
const PE_AARCH64_SWEEP_PROFILE: &str = sweep_profile!(121);
/// PE32+ x64 images.
const PE_X64_SWEEP_PROFILE: &str = sweep_profile!(124);

/// The profiles of this build, in the order the plans of a binary whose
/// input is no longer stored are looked up. A plan under any other name was
/// made by another build.
const PROFILES: [&str; 20] = [
    MACHO_AARCH64_SWEEP_PROFILE,
    PE_X64_SWEEP_PROFILE,
    PE_AARCH64_SWEEP_PROFILE,
    PE_I386_SWEEP_PROFILE,
    ELF_AARCH64_SWEEP_PROFILE,
    ELF_X86_64_SWEEP_PROFILE,
    MACHO_EARLY_STACK_FAILURE_SWEEP_PROFILE,
    ELF_AARCH64_BE_SWEEP_PROFILE,
    SPU_SWEEP_PROFILE,
    PPU_SWEEP_PROFILE,
    RISCV_SWEEP_PROFILE,
    POWER_SWEEP_PROFILE,
    MIPS_SWEEP_PROFILE,
    SPARC_SWEEP_PROFILE,
    AVR_SWEEP_PROFILE,
    XTENSA_SWEEP_PROFILE,
    ORBIS_SWEEP_PROFILE,
    XBE_SWEEP_PROFILE,
    R5900_SWEEP_PROFILE,
    SWEEP_PROFILE,
];

fn is_current_profile(name: &str) -> bool {
    PROFILES.contains(&name)
}

/// Refusal of a plan this build did not make.
const OTHER_BUILD_PLAN: &str = "this sweep was planned by another build; prepare the sweep again";

const FUNCTION_LIMITS: Limits = Limits {
    max_instructions: 8192,
    max_blocks: 2048,
};
const CELL_FUNCTION_LIMITS: Limits = Limits {
    max_blocks: 4096,
    max_instructions: 32_768,
};
const LARGE_PE_X64_FUNCTION_LIMITS: Limits = Limits {
    max_instructions: 16384,
    max_blocks: FUNCTION_LIMITS.max_blocks,
};
static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

// Bound retained encoded and decoded allocations. Cap the number of entries
// as well so lookups and recency updates stay cheap for many small manifests.
const MAX_CACHED_PAGE_MANIFEST_BYTES: usize = 12 * 1024 * 1024;
const MAX_CACHED_PAGE_MANIFESTS: usize = 8;
static PAGE_MANIFESTS: OnceLock<Mutex<PageManifestCache>> = OnceLock::new();

struct CachedPageManifest {
    bytes: Vec<u8>,
    manifest: Arc<Manifest>,
    weight: usize,
}

struct PageManifestCache {
    entries: Vec<Arc<CachedPageManifest>>, // Least recent first.
    weight: usize,
}

impl PageManifestCache {
    fn new() -> Self {
        let entries = Vec::with_capacity(MAX_CACHED_PAGE_MANIFESTS);
        let weight = entries.capacity() * size_of::<Arc<CachedPageManifest>>();
        Self { entries, weight }
    }

    fn position(&self, binary_id: &str, sweep_id: &str) -> Option<usize> {
        self.entries.iter().position(|entry| {
            entry.manifest.binary_id == binary_id && entry.manifest.sweep_id == sweep_id
        })
    }

    fn touch(&mut self, hit: &Arc<CachedPageManifest>) {
        if let Some(index) = self
            .entries
            .iter()
            .position(|entry| Arc::ptr_eq(entry, hit))
        {
            self.entries[index..].rotate_left(1);
        }
    }

    fn insert(&mut self, entry: Arc<CachedPageManifest>) -> Vec<Arc<CachedPageManifest>> {
        let slots_weight = self.entries.capacity() * size_of::<Arc<CachedPageManifest>>();
        if slots_weight + entry.weight > MAX_CACHED_PAGE_MANIFEST_BYTES {
            return vec![entry];
        }

        let mut evicted = Vec::new();
        if let Some(index) = self.position(&entry.manifest.binary_id, &entry.manifest.sweep_id) {
            let old = self.entries.remove(index);
            self.weight -= old.weight;
            evicted.push(old);
        }
        while self.entries.len() == MAX_CACHED_PAGE_MANIFESTS
            || self.weight + entry.weight > MAX_CACHED_PAGE_MANIFEST_BYTES
        {
            let oldest = self.entries.remove(0);
            self.weight -= oldest.weight;
            evicted.push(oldest);
        }
        self.weight += entry.weight;
        self.entries.push(entry);
        evicted
    }
}

/// An opened plan. Its candidates and unexplored ranges are in its
/// inventory, not in `discovery`.
#[derive(Debug, Clone)]
struct Manifest {
    binary_id: String,
    sweep_id: String,
    profile: ProfileKey,
    discovery: Discovery,
    inventory: InventoryIndex,
}

/// The stored body of a plan manifest. The file is the lowercase SHA-256 of
/// this body, a newline, and the body.
#[derive(Serialize, Deserialize)]
struct SealedPlan {
    binary_id: String,
    sweep_id: String,
    profile_version: String,
    profile: ProfileKey,
    /// Carries no candidates or unexplored ranges; the inventory does.
    discovery: Discovery,
    inventory: InventoryIndex,
}

const SEAL_BYTES: usize = 65;

impl Manifest {
    fn candidate_count(&self) -> usize {
        self.inventory.candidate_count
    }

    fn range_count(&self) -> usize {
        self.inventory.range_count
    }

    fn unexplored_bytes(&self) -> u64 {
        self.inventory.unexplored_bytes
    }

    /// Entry addresses and instruction modes of a run of candidates.
    fn addresses(
        &self,
        root: &Path,
        directory: &Path,
        range: std::ops::Range<usize>,
    ) -> Result<Vec<(u64, Option<ArmMode>)>> {
        self.inventory.addresses(root, directory, range)
    }

    fn candidates(
        &self,
        root: &Path,
        directory: &Path,
        range: std::ops::Range<usize>,
    ) -> Result<Vec<FunctionCandidate>> {
        self.inventory.candidates(root, directory, range)
    }

    fn ranges(
        &self,
        root: &Path,
        directory: &Path,
        range: std::ops::Range<usize>,
    ) -> Result<Vec<ExecutableRange>> {
        self.inventory.ranges(root, directory, range)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ProfileKey {
    name: String,
    function_limits: Limits,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    large_pe_x64_function_limits: Option<Limits>,
    semantic_profile: semantic_profiles::ProfileId,
    ir_schema_version: u32,
    ssa_schema_version: u32,
    decompilation_schema_version: u32,
    /// Digest of the callee name sources and the prototype database the
    /// pseudocode depends on.
    callee_sources: String,
    /// [`STUB_PADDING_DISCOVERY`] for the formats whose discovery seeds
    /// x86-64 ELF PLT import stubs from their sections and relocations and
    /// never starts a PE x86-64 function at alignment padding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    discovery: Option<String>,
    /// The digest of the binary's applied library signatures, when they
    /// name call targets (`callees::library_signature_digest`): a plan of
    /// a binary whose signatures name starts gets its own sweep id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    library_signatures: Option<String>,
    /// The digest of the `float` and `double` results the binary's prototypes
    /// state (`crate::types::stated`): a plan made under others has its own
    /// sweep id, and its functions with another result are derived again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stated_results: Option<String>,
}

/// The discovery marker of the ELF x86-64 and PE32+ x64 keys.
const STUB_PADDING_DISCOVERY: &str = sweep_profile!(125);

/// The key of a new plan of one of [`PROFILES`]: the profile's IR schema
/// and semantic profile with every presentation layer.
fn profile(name: &str) -> ProfileKey {
    use semantic_profiles as profiles;
    fn layer(
        key: &mut ProfileKey,
        add: impl FnOnce(&'static SemanticProfile) -> &'static SemanticProfile,
    ) {
        key.semantic_profile = add(semantic_profile_of(key)).id;
    }
    let (ir_schema_version, semantic) = match name {
        MACHO_AARCH64_SWEEP_PROFILE | ELF_AARCH64_SWEEP_PROFILE => (
            crate::ir::AARCH64_SYSTEM_IR_SCHEMA_VERSION,
            profiles::with_readable(profiles::aarch64_system_dispatch()),
        ),
        ELF_X86_64_SWEEP_PROFILE => (
            crate::ir::X86_MXCSR_IR_SCHEMA_VERSION,
            profiles::with_readable(profiles::x86_vex_extract()),
        ),
        PE_X64_SWEEP_PROFILE => (
            crate::ir::X86_MXCSR_IR_SCHEMA_VERSION,
            profiles::with_readable(profiles::pe_resource_calls()),
        ),
        PE_AARCH64_SWEEP_PROFILE => (
            crate::ir::AARCH64_PE_GAPS_IR_SCHEMA_VERSION,
            profiles::with_readable(profiles::aarch64_pe_gaps()),
        ),
        PE_I386_SWEEP_PROFILE => (
            crate::ir::I386_ABI_IR_SCHEMA_VERSION,
            profiles::with_readable(profiles::i386_abi()),
        ),
        ELF_AARCH64_BE_SWEEP_PROFILE => (
            crate::ir::AARCH64_VECTOR_COMPARE_ADD_IR_SCHEMA_VERSION,
            profiles::aarch64_vector_compare_add(),
        ),
        PPU_SWEEP_PROFILE => (
            crate::ir::PPU_CONDITION_IR_SCHEMA_VERSION,
            profiles::ppu_condition(),
        ),
        SPU_SWEEP_PROFILE => (
            crate::ir::SPU_LOCAL_STORE_IR_SCHEMA_VERSION,
            profiles::spu_local_store(),
        ),
        R5900_SWEEP_PROFILE => (
            crate::ir::R5900_QUADWORD_MEMORY_IR_SCHEMA_VERSION,
            profiles::r5900_quadword_memory(),
        ),
        _ => (
            crate::ir::NATIVE_IR_SCHEMA_VERSION,
            profiles::pre_ppu_condition(),
        ),
    };
    let mut key = ProfileKey {
        name: name.to_owned(),
        function_limits: if matches!(name, PPU_SWEEP_PROFILE | SPU_SWEEP_PROFILE) {
            CELL_FUNCTION_LIMITS
        } else {
            FUNCTION_LIMITS
        },
        large_pe_x64_function_limits: matches!(
            name,
            SWEEP_PROFILE
                | MACHO_EARLY_STACK_FAILURE_SWEEP_PROFILE
                | PE_X64_SWEEP_PROFILE
                | PE_AARCH64_SWEEP_PROFILE
                | PE_I386_SWEEP_PROFILE
                | ELF_X86_64_SWEEP_PROFILE
                | ELF_AARCH64_SWEEP_PROFILE
                | ELF_AARCH64_BE_SWEEP_PROFILE
                | MACHO_AARCH64_SWEEP_PROFILE
        )
        .then_some(LARGE_PE_X64_FUNCTION_LIMITS),
        semantic_profile: semantic.id,
        ir_schema_version,
        ssa_schema_version: semantic.ssa_schema,
        decompilation_schema_version: semantic.decompilation_schema,
        callee_sources: String::new(),
        discovery: matches!(name, ELF_X86_64_SWEEP_PROFILE | PE_X64_SWEEP_PROFILE)
            .then(|| STUB_PADDING_DISCOVERY.to_owned()),
        library_signatures: None,
        stated_results: None,
    };
    layer(&mut key, profiles::with_explicit_call_arguments);
    if matches!(
        name,
        MACHO_AARCH64_SWEEP_PROFILE | ELF_AARCH64_SWEEP_PROFILE | PE_AARCH64_SWEEP_PROFILE
    ) {
        layer(&mut key, profiles::with_aarch64_signed_add);
    }
    layer(&mut key, |semantic| {
        profiles::with_terminal_noreturn_abi(profiles::with_objc_arc_contracts(
            profiles::with_precise_noreturn(semantic),
        ))
    });
    layer(&mut key, |semantic| {
        let semantic = profiles::with_qualified_abi_header(semantic);
        if name == MACHO_AARCH64_SWEEP_PROFILE {
            profiles::with_objc_messages(semantic)
        } else {
            semantic
        }
    });
    let layers: [fn(&'static SemanticProfile) -> &'static SemanticProfile; 16] = [
        profiles::with_constant_literals,
        profiles::with_library_types,
        profiles::with_readable_text,
        profiles::with_inferred_types,
        profiles::with_readable_structure,
        profiles::with_readable_declarations,
        profiles::with_named_types,
        profiles::with_exact_casts,
        profiles::with_struct_types,
        profiles::with_propagated_types,
        profiles::with_callee_types,
        profiles::with_array_types,
        profiles::with_cast_types,
        profiles::with_names,
        profiles::with_return_types,
        profiles::with_reloaded_selector,
    ];
    for add in layers {
        layer(&mut key, add);
    }
    key.callee_sources =
        crate::decompile::callees::source_digest_for_profile(key.semantic_profile).to_owned();
    key
}

/// The semantic profile a plan's key selects.
fn semantic_profile_of(profile: &ProfileKey) -> &'static SemanticProfile {
    semantic_profiles::profile(profile.semantic_profile)
        .filter(|semantic| !semantic.is_legacy() && semantic.ir_schema == profile.ir_schema_version)
        .unwrap_or_else(|| semantic_profiles::legacy_for_ir(profile.ir_schema_version))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SweepStatus {
    Pending,
    InProgress,
    Complete,
    Partial,
    Unsupported,
    Failed,
}

#[derive(Debug, Clone, Serialize)]
pub struct SweepProgress {
    pub binary_id: String,
    pub sweep_id: String,
    pub status: SweepStatus,
    pub discovery_status: DiscoveryStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discovery_scope: Option<DiscoveryScope>,
    pub discovery_limits: DiscoveryLimits,
    pub function_limits: Limits,
    /// Budget for an exact PE x64 unwind owner whose extent exceeds the base
    /// instruction count in bytes. Each graph records the budget it used.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub large_pe_x64_function_limits: Option<Limits>,
    pub decoded_bytes: usize,
    pub decoded_instructions: usize,
    pub scanned_bytes: usize,
    pub unexplored_range_count: usize,
    pub unexplored_bytes: u64,
    /// Number of starts classified as inline data by this sweep's discovery.
    #[serde(skip_serializing_if = "is_zero")]
    pub inferred_macho_data_count: usize,
    pub candidate_count: usize,
    pub pending: usize,
    /// Count of results published by this call to run a sweep slice.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub processed_this_call: Option<usize>,
    pub complete: usize,
    /// Of `complete`, the rows whose pseudocode assumes nothing about any
    /// callee, and the rows that are complete only under the assumptions
    /// their artifacts list. Reported by `sweep_progress` for a sweep of a
    /// native semantic profile; the two add up to `complete`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub complete_zero_assumptions: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub complete_under_assumptions: Option<usize>,
    pub partial: usize,
    pub unsupported: usize,
    pub failed: usize,
    pub discovery_warnings: Vec<String>,
    /// Notes about the input that the native sweep does not cover (managed
    /// .NET code, for example), read from its headers for this response.
    /// They are not part of the persisted sweep plan.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub input_notes: Vec<String>,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

#[derive(Debug, Serialize)]
pub struct SweepPage {
    pub binary_id: String,
    pub sweep_id: String,
    pub offset: usize,
    pub entries: Vec<SweepEntry>,
    pub next_offset: Option<usize>,
}

#[derive(Debug, Serialize)]
pub struct SweepRangePage {
    pub binary_id: String,
    pub sweep_id: String,
    pub offset: usize,
    pub ranges: Vec<ExecutableRange>,
    pub next_offset: Option<usize>,
}

#[derive(Debug, Serialize)]
pub struct SweepInlineDataPage {
    pub binary_id: String,
    pub sweep_id: String,
    pub offset: usize,
    pub entries: Vec<MachoInlineDataEntry>,
    pub next_offset: Option<usize>,
}

#[derive(Debug, Serialize)]
pub struct SweepEntry {
    pub candidate: FunctionCandidate,
    pub result: Option<SweepResult>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SweepResultStatus {
    Complete,
    Partial,
    Unsupported,
    Failed,
}

impl SweepResultStatus {
    fn suffix(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Partial => "partial",
            Self::Unsupported => "unsupported",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SweepResult {
    pub address: u64,
    pub status: SweepResultStatus,
    pub graph_status: Option<AnalysisStatus>,
    pub graph_artifact_id: Option<String>,
    pub decompilation_status: Option<DecompilationStatus>,
    pub decompilation_artifact_id: Option<String>,
    pub error: Option<String>,
    /// What the pseudocode assumes, for a row of a native semantic
    /// profile: calls under an assumed convention plus register saves it
    /// leaves out. Zero means the status holds without assumptions.
    /// Absent from rows of legacy profiles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assumptions: Option<u32>,
}

/// Why a failed row was recorded. Rows keep the four stored statuses of
/// their sweep profile; the cause is carried by a stable diagnostic prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SweepFailureKind {
    /// A deterministic analysis, lifting, or validation failure.
    Analysis,
    /// The analysis of this candidate panicked and was isolated.
    Panic,
    /// Every bounded attempt ended in a transient store or I/O error.
    RetriesExhausted,
    /// The candidate ran past the caller's per-candidate deadline.
    Deadline,
    /// The sweep process ended while the candidate was being analyzed (see
    /// `in_flight`): it is recorded instead of being analyzed again.
    Aborted,
}

impl SweepFailureKind {
    /// Classify the bounded diagnostic of a failed sweep row.
    pub fn of_diagnostic(diagnostic: &str) -> Self {
        if diagnostic.starts_with(PANIC_DIAGNOSTIC_PREFIX) {
            Self::Panic
        } else if diagnostic.starts_with(RETRIES_EXHAUSTED_DIAGNOSTIC_PREFIX) {
            Self::RetriesExhausted
        } else if diagnostic.starts_with(DEADLINE_DIAGNOSTIC_PREFIX) {
            Self::Deadline
        } else if diagnostic.starts_with(ABORTED_DIAGNOSTIC_PREFIX) {
            Self::Aborted
        } else {
            Self::Analysis
        }
    }
}

impl SweepResult {
    /// The cause of a failed row, or `None` for any other status.
    pub fn failure_kind(&self) -> Option<SweepFailureKind> {
        (self.status == SweepResultStatus::Failed)
            .then(|| SweepFailureKind::of_diagnostic(self.error.as_deref().unwrap_or_default()))
    }

    /// A failed row that pins no artifact and carries one bounded diagnostic.
    fn failed(address: u64, diagnostic: String) -> Self {
        Self {
            address,
            status: SweepResultStatus::Failed,
            graph_status: None,
            graph_artifact_id: None,
            decompilation_status: None,
            decompilation_artifact_id: None,
            assumptions: None,
            error: Some(diagnostic),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct SweepGraphPin {
    pub address: u64,
    pub artifact_id: String,
}

/// Capture the graph pins published at the time of one directory scan.
pub(crate) fn pinned_graphs(
    root: &Path,
    binary_id: &str,
    sweep_id: &str,
) -> Result<(SweepProgress, Vec<SweepGraphPin>)> {
    let (directory, manifest) = open_plan(root, binary_id, sweep_id)?;
    let results = directory.join("results");
    let count = manifest.candidate_count();
    let addresses = manifest.addresses(root, &directory, 0..count)?;
    let mut pins = Vec::new();
    let pin = |index: usize, record: SweepResult| {
        ensure!(
            record.address == addresses[index].0,
            "invalid sweep result for candidate {index}"
        );
        if let Some(artifact_id) = record.graph_artifact_id {
            crate::store::validate_binary_id(&artifact_id)?;
            pins.push((
                index,
                SweepGraphPin {
                    address: record.address,
                    artifact_id,
                },
            ));
        }
        Ok(())
    };
    let index = sweep_results::scan_for_store(root, &results, count)?;
    index.visit(&results, 0..count, pin)?;
    let completed = index.statuses;
    pins.sort_unstable_by_key(|(index, _)| *index);
    Ok((
        progress(&manifest, &completed),
        pins.into_iter().map(|(_, pin)| pin).collect(),
    ))
}

/// Discover candidates once for this input and discovery profile. Preparing the
/// same profile again returns its current progress.
pub fn prepare_sweep(
    root: &Path,
    binary_id: &str,
    limits: DiscoveryLimits,
) -> Result<SweepProgress> {
    match open_snapshot(root, binary_id) {
        Ok(snapshot) => prepare_sweep_with_snapshot(root, binary_id, limits, &snapshot),
        Err(error) => prepare_sweep_without_snapshot(root, binary_id, limits, || Err(error)),
    }
}

/// Discover from a process-local path verified for this binary ID.
pub fn prepare_sweep_with_snapshot(
    root: &Path,
    binary_id: &str,
    limits: DiscoveryLimits,
    snapshot_path: &Path,
) -> Result<SweepProgress> {
    prepare_sweep_with_verified_source(root, binary_id, limits, snapshot_path, || {
        ImageSource::resolve_in_store(root, snapshot_path)
    })
}

/// Discover using an already verified snapshot path to choose the analysis profile.
/// The image resolver is called only for a new plan.
pub fn prepare_sweep_with_verified_source(
    root: &Path,
    binary_id: &str,
    limits: DiscoveryLimits,
    snapshot_path: &Path,
    resolve_image: impl FnOnce() -> Result<ImageSource>,
) -> Result<SweepProgress> {
    let (profile_name, verified_image) = verified_snapshot_sweep_profile(snapshot_path, binary_id)?;
    prepare_sweep_profile(
        root,
        binary_id,
        limits,
        profile(profile_name),
        Some(snapshot_path),
        || match verified_image {
            Some(image) => Ok(SweepPlanImage::Verified(image)),
            None => resolve_image().map(SweepPlanImage::Stored),
        },
    )
}

/// Discover from a caller's verified image resolver. With an already verified
/// snapshot path, use [`prepare_sweep_with_verified_source`] to skip resolving
/// image dependencies when reusing a prepared plan.
pub fn prepare_sweep_with_source(
    root: &Path,
    binary_id: &str,
    limits: DiscoveryLimits,
    resolve_image: impl FnOnce() -> Result<ImageSource>,
) -> Result<SweepProgress> {
    if let Ok(snapshot_path) = open_snapshot(root, binary_id) {
        return prepare_sweep_with_verified_source(
            root,
            binary_id,
            limits,
            &snapshot_path,
            resolve_image,
        );
    }
    prepare_sweep_without_snapshot(root, binary_id, limits, resolve_image)
}

/// Reuse a prepared plan of a binary whose input is no longer in the store:
/// the plan of the first of [`PROFILES`] that has one under its current key.
fn prepare_sweep_without_snapshot(
    root: &Path,
    binary_id: &str,
    limits: DiscoveryLimits,
    resolve_image: impl FnOnce() -> Result<ImageSource>,
) -> Result<SweepProgress> {
    for name in PROFILES {
        let existing_profile = profile(name);
        let sweep_id = profile_id_for(
            limits,
            &with_library_signatures(root, binary_id, existing_profile.clone()),
        )?;
        if sweep_dir(root, binary_id, &sweep_id)?
            .join("manifest.json")
            .try_exists()?
        {
            return prepare_sweep_profile(root, binary_id, limits, existing_profile, None, || {
                resolve_image().map(SweepPlanImage::Stored)
            });
        }
    }
    let resolved = resolve_image();
    let profile_name = match &resolved {
        Ok(ImageSource::Native(path)) => snapshot_sweep_profile(path).0,
        Ok(ImageSource::MachoSlice { .. }) => MACHO_AARCH64_SWEEP_PROFILE,
        Ok(ImageSource::Fileset { parent, .. } | ImageSource::Dyld { parent, .. })
            if arm64_view_parent(parent) =>
        {
            MACHO_AARCH64_SWEEP_PROFILE
        }
        _ => SWEEP_PROFILE,
    };
    prepare_sweep_profile(root, binary_id, limits, profile(profile_name), None, || {
        resolved.map(SweepPlanImage::Stored)
    })
}

/// Whether the parent of a fileset or dyld cache view holds arm64 code: a
/// 64-bit little-endian Mach-O for ARM64, or a dyld cache whose magic names
/// an arm64 architecture. Only the first 16 bytes are read.
fn arm64_view_parent(parent: &Path) -> bool {
    let mut header = [0u8; 16];
    let Ok(mut file) = File::open(parent) else {
        return false;
    };
    if file.read_exact(&mut header).is_err() {
        return false;
    }
    if header[..4] == 0xfeed_facf_u32.to_le_bytes() {
        return header[4..8] == 0x0100_000c_u32.to_le_bytes(); // CPU_TYPE_ARM64
    }
    header.starts_with(b"dyld_v1") && {
        let architecture = header[7..].trim_ascii_start();
        architecture.starts_with(b"arm64") && !architecture.starts_with(b"arm64_32")
    }
}

/// A stored fileset or dyld cache view (`objects/<xx>/<id>/input.bin`, the
/// eight-byte magic then the parent's binary ID) whose parent input in the
/// same store holds arm64 code. Only the view's first 72 bytes and the
/// parent's first 16 are read.
fn arm64_view_reference(path: &Path, file: &mut File) -> bool {
    let mut id = [0u8; 64];
    if file.read_exact(&mut id).is_err() || !id.iter().all(u8::is_ascii_hexdigit) {
        return false;
    }
    let Ok(id) = std::str::from_utf8(&id) else {
        return false;
    };
    let Some(objects) = path.parent().and_then(Path::parent).and_then(Path::parent) else {
        return false;
    };
    let stored = objects.join(&id[..2]).join(id).join("input.bin");
    if stored.is_file() {
        return arm64_view_parent(&stored);
    }
    // A dyld view selected in place names an original cache file; it is
    // re-verified before its header picks the profile.
    crate::dyld_inplace::resolve_member(path, id)
        .ok()
        .flatten()
        .is_some_and(|original| arm64_view_parent(&original))
}

/// Whether the file is a PE32 image for i386 (machine 0x14c, optional
/// header magic 0x10b). The image parser validates the rest.
fn snapshot_is_pe32_i386(file: &mut File) -> bool {
    let mut offset = [0; 4];
    if file.seek(SeekFrom::Start(0x3c)).is_err() || file.read_exact(&mut offset).is_err() {
        return false;
    }
    let offset = u64::from(u32::from_le_bytes(offset));
    let mut header = [0; 26];
    offset >= 64
        && file.seek(SeekFrom::Start(offset)).is_ok()
        && file.read_exact(&mut header).is_ok()
        && &header[..6] == b"PE\0\0\x4c\x01"
        && u16::from_le_bytes([header[20], header[21]]) >= 2
        && header[24..] == [0x0b, 0x01]
}

/// The machine of a PE32+ image header (`0x8664` x64, `0xaa64` ARM64).
fn snapshot_pe32_plus_machine(file: &mut File) -> Option<u16> {
    let mut offset = [0; 4];
    if file.seek(SeekFrom::Start(0x3c)).is_err() || file.read_exact(&mut offset).is_err() {
        return None;
    }
    let offset = u64::from(u32::from_le_bytes(offset));
    let mut header = [0; 26];
    // The image parser still validates the rest of the header and mappings.
    (offset >= 64
        && file.seek(SeekFrom::Start(offset)).is_ok()
        && file.read_exact(&mut header).is_ok()
        && &header[..4] == b"PE\0\0"
        && u16::from_le_bytes([header[20], header[21]]) >= 2
        && header[24..] == [0x0b, 0x02])
    .then(|| u16::from_le_bytes([header[4], header[5]]))
}

fn snapshot_sweep_profile(path: &Path) -> (&'static str, bool) {
    use object::macho::{CPU_TYPE_X86_64, MH_EXECUTE, MH_MAGIC_64};
    let Ok(mut file) = File::open(path) else {
        return (SWEEP_PROFILE, false);
    };
    let mut header = [0; 40];
    let Ok(()) = file.read_exact(&mut header[..4]) else {
        return (SWEEP_PROFILE, false);
    };
    if &header[..4] == crate::xbe::MAGIC {
        return (XBE_SWEEP_PROFILE, false);
    }
    if header.starts_with(b"MZ") {
        return (
            match snapshot_pe32_plus_machine(&mut file) {
                Some(0x8664) => PE_X64_SWEEP_PROFILE,
                Some(0xaa64) => PE_AARCH64_SWEEP_PROFILE,
                _ if snapshot_is_pe32_i386(&mut file) => PE_I386_SWEEP_PROFILE,
                _ => SWEEP_PROFILE,
            },
            false,
        );
    }
    if file.read_exact(&mut header[4..8]).is_err() {
        return (SWEEP_PROFILE, false);
    }
    if crate::image::is_thin_arm64_macho(&header) {
        return (MACHO_AARCH64_SWEEP_PROFILE, false);
    }
    if crate::macho_slice_view::has_magic(&header) {
        return (MACHO_AARCH64_SWEEP_PROFILE, false);
    }
    if (crate::fileset_view::has_magic(&header) || crate::dyld_view::has_magic(&header))
        && arm64_view_reference(path, &mut file)
    {
        return (MACHO_AARCH64_SWEEP_PROFILE, false);
    }
    if header.starts_with(b"\x7fELF") && file.read_exact(&mut header[8..]).is_ok() {
        if let Some(isa) = crate::cell_decode::CellIsa::for_elf_header(&header) {
            let profile = match isa {
                crate::cell_decode::CellIsa::Ppu => PPU_SWEEP_PROFILE,
                crate::cell_decode::CellIsa::Spu => SPU_SWEEP_PROFILE,
            };
            return (profile, false);
        }
        if crate::mips::is_r5900_elf_header(&header) {
            return (R5900_SWEEP_PROFILE, false);
        }
        if header[5] == 1 && header[18..20] == crate::riscv::EM_RISCV.to_le_bytes() {
            return (RISCV_SWEEP_PROFILE, false);
        }
        if crate::power::Variant::for_elf_header(&header).is_some() {
            return (POWER_SWEEP_PROFILE, false);
        }
        if crate::mips64::Variant::for_elf_file(path).is_some() {
            return (MIPS_SWEEP_PROFILE, false);
        }
        if crate::sparc::Variant::for_elf_header(&header).is_some() {
            return (SPARC_SWEEP_PROFILE, false);
        }
        if crate::avr::is_avr_elf_header(&header) {
            return (AVR_SWEEP_PROFILE, false);
        }
        if crate::xtensa::is_xtensa_elf_header(&header) {
            return (XTENSA_SWEEP_PROFILE, false);
        }
        match (header[4], header[5], header[6], &header[18..20]) {
            (2, 1, 1, [183, 0]) => return (ELF_AARCH64_SWEEP_PROFILE, false),
            (2, 2, 1, [0, 183]) => return (ELF_AARCH64_BE_SWEEP_PROFILE, false),
            _ => {}
        }
        if header[4..7] == [2, 1, 1]
            && header[18..20] == [62, 0]
            && crate::discovery::is_orbis_elf_file(path)
        {
            return (ORBIS_SWEEP_PROFILE, false);
        }
        if header[4..7] == [2, 1, 1] && header[18..20] == [62, 0] {
            return (ELF_X86_64_SWEEP_PROFILE, false);
        }
    }
    let thin_intel_executable = header[..4] == MH_MAGIC_64.to_le_bytes()
        && header[4..8] == CPU_TYPE_X86_64.0.to_le_bytes()
        && file.read_exact(&mut header[8..16]).is_ok()
        && header[12..16] == MH_EXECUTE.0.to_le_bytes();
    (SWEEP_PROFILE, thin_intel_executable)
}

fn verified_snapshot_sweep_profile(
    path: &Path,
    binary_id: &str,
) -> Result<(&'static str, Option<Box<Image>>)> {
    let (ordinary, thin_intel_executable) = snapshot_sweep_profile(path);
    if !thin_intel_executable {
        return Ok((ordinary, None));
    }
    let Some(bytes) = crate::native_view::capture_sweep_input(path, binary_id)? else {
        return Ok((ordinary, None));
    };
    if let Ok(image) = Image::open_snapshot_bytes(path, bytes)
        && !image.macho_early_stack_failure_slots().is_empty()
    {
        // Plan discovery and evidence select the key using the same
        // immutable bytes, even if the store path is replaced later.
        return Ok((
            MACHO_EARLY_STACK_FAILURE_SWEEP_PROFILE,
            Some(Box::new(image)),
        ));
    }
    Ok((ordinary, None))
}

fn prepare_sweep_profile<'a>(
    root: &Path,
    binary_id: &str,
    limits: DiscoveryLimits,
    profile: ProfileKey,
    snapshot_path: Option<&Path>,
    resolve_image: impl FnOnce() -> Result<SweepPlanImage<'a>>,
) -> Result<SweepProgress> {
    prepare_sweep_plan(
        root,
        binary_id,
        limits,
        profile,
        resolve_image,
        |sweep_id, _| {
            with_input_notes(
                root,
                snapshot_path,
                sweep_progress(root, binary_id, sweep_id)?,
            )
        },
    )
}

enum SweepPlanImage<'a> {
    Stored(ImageSource),
    Verified(Box<Image>),
    Compact(&'a CapturedDraftSnapshot),
}

impl SweepPlanImage<'_> {
    fn open(self) -> Result<Image> {
        match self {
            Self::Stored(source) => source.open(),
            Self::Verified(image) => Ok(*image),
            Self::Compact(capture) => capture.open_image(),
        }
    }
}

/// The key for one stored binary: with the digest of the binary's applied
/// library signatures, which name and type call targets, and of the results
/// its prototypes state. A binary without them keeps the key.
fn with_library_signatures(root: &Path, binary_id: &str, mut key: ProfileKey) -> ProfileKey {
    key.library_signatures = crate::decompile::callees::library_signature_digest(root, binary_id);
    key.stated_results = crate::types::stated::digest(root, binary_id);
    key
}

fn prepare_sweep_plan<'a, T>(
    root: &Path,
    binary_id: &str,
    limits: DiscoveryLimits,
    profile: ProfileKey,
    resolve_image: impl FnOnce() -> Result<SweepPlanImage<'a>>,
    ready: impl FnOnce(&str, bool) -> Result<T>,
) -> Result<T> {
    let profile = with_library_signatures(root, binary_id, profile);
    let sweep_id = profile_id_for(limits, &profile)?;
    let directory = sweep_dir(root, binary_id, &sweep_id)?;
    // Created through the store's checked path, so a planted link below
    // the store root is refused rather than followed (STO-M1).
    for leaf in ["results", "claims"] {
        crate::store::store_directory(root, &["sweeps", binary_id, &sweep_id, leaf], true)?;
    }
    let path = directory.join("manifest.json");
    if path.try_exists()? {
        sync_sweep_plan(root, &directory)?;
        return ready(&sweep_id, false);
    }

    let lock = open_lock(&directory.join("prepare.lock"))?;
    lock.lock()?;
    let fresh = !path.try_exists()?;
    if fresh {
        // A store or I/O failure while resolving the input is returned, not
        // sealed into the plan: only properties of the input (an image that
        // does not open, an object that cannot be laid out) become a
        // persisted failed or unsupported state.
        let resolved = match resolve_image() {
            Err(error)
                if !crate::image::is_object_layout_failure(&error)
                    && crate::image::unsupported_object(&error).is_none() =>
            {
                return Err(error);
            }
            resolved => resolved,
        };
        let discovery = match resolved.and_then(SweepPlanImage::open) {
            Ok(image) => discover_with_policy(
                &image,
                limits,
                DiscoveryPolicy {
                    xbe_exports: profile.name == XBE_SWEEP_PROFILE,
                    elf_plt: profile.name == ORBIS_SWEEP_PROFILE,
                    pe_hybrid_code_map: profile.name == PE_AARCH64_SWEEP_PROFILE,
                    stub_sections_and_padding: profile.discovery.as_deref()
                        == Some(STUB_PADDING_DISCOVERY),
                    objc_tail_stubs: profile.name == MACHO_AARCH64_SWEEP_PROFILE,
                    r5900_frames: profile.name == R5900_SWEEP_PROFILE,
                    // Saved sweep plans keep the seeds their profile had.
                    pe_exception_handlers: false,
                },
            ),
            Err(error) => {
                // An input of another kind is an unsupported state that
                // names the tool for it; a damaged native image failed.
                let routed = crate::image::unsupported_object(&error)
                    .map(str::to_owned)
                    .or_else(|| {
                        crate::image::unsupported_native_layout(&error)
                            .then(|| bounded_error(&error))
                    })
                    .or_else(|| {
                        open_snapshot(root, binary_id)
                            .ok()
                            .and_then(|snapshot| unsupported_input(&snapshot))
                    });
                Discovery {
                    status: if routed.is_some() {
                        DiscoveryStatus::Unsupported
                    } else {
                        DiscoveryStatus::Failed
                    },
                    scope: None,
                    limits,
                    candidates: Vec::new(),
                    unexplored_ranges: Vec::new(),
                    inferred_macho_data: Vec::new(),
                    decoded_instructions: 0,
                    decoded_bytes: 0,
                    scanned_bytes: 0,
                    warnings: vec![routed.unwrap_or_else(|| bounded_error(&error))],
                    limits_reached: Vec::new(),
                }
            }
        };
        link_sealed_plan(
            &directory,
            &path,
            binary_id,
            &sweep_id,
            profile,
            discovery,
            inline_draft_barriers(root),
        )?;
    }
    sync_sweep_plan(root, &directory)?;
    ready(&sweep_id, fresh)
}

/// Add the notes [`input_notes`] reads from the stored input's headers.
fn with_input_notes(
    root: &Path,
    snapshot_path: Option<&Path>,
    mut progress: SweepProgress,
) -> Result<SweepProgress> {
    if let Some(snapshot) = snapshot_path {
        progress.input_notes = input_notes(snapshot);
    } else if let Ok(snapshot) = open_snapshot(root, &progress.binary_id) {
        progress.input_notes = input_notes(&snapshot);
    }
    Ok(progress)
}

/// Notes about code the native sweep does not cover, read from the input's
/// headers: a PE with a CLI header holds managed (CIL) code, which the CIL
/// tools analyze. Bounded: at most 4 KiB of headers are read.
pub fn input_notes(path: &Path) -> Vec<String> {
    let mut notes = Vec::new();
    if pe_has_cli_header(path).unwrap_or(false) {
        notes.push(
            "this PE holds managed .NET (CIL) code: the native sweep analyzes only its native \
             code (often a single CLR entry stub). Analyze the CIL methods with the CIL tools: \
             CLI cil-sweep-prepare, cil-sweep-run and cil-decompile; MCP prepare_cil_sweep, \
             run_cil_sweep_slice, read_cil_sweep and decompile_cil_method"
                .to_owned(),
        );
    }
    notes
}

fn pe_has_cli_header(path: &Path) -> Result<bool> {
    let mut head = Vec::with_capacity(4096);
    File::open(path)?.take(4096).read_to_end(&mut head)?;
    let u16_at = |at: usize| {
        head.get(at..at + 2)
            .map(|raw| u16::from_le_bytes([raw[0], raw[1]]))
    };
    let u32_at = |at: usize| {
        head.get(at..at + 4)
            .map(|raw| u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
    };
    if head.get(..2) != Some(b"MZ") {
        return Ok(false);
    }
    let Some(pe) = u32_at(0x3c).map(|at| at as usize) else {
        return Ok(false);
    };
    if head.get(pe..pe + 4) != Some(b"PE\0\0") {
        return Ok(false);
    }
    let optional = pe + 24;
    let (count_at, directories) = match u16_at(optional) {
        Some(0x10b) => (optional + 92, optional + 96),
        Some(0x20b) => (optional + 108, optional + 112),
        _ => return Ok(false),
    };
    // Data directory 14: the CLI (COM descriptor) header.
    if u32_at(count_at).is_none_or(|count| count < 15) {
        return Ok(false);
    }
    Ok(u32_at(directories + 14 * 8).is_some_and(|rva| rva != 0)
        && u32_at(directories + 14 * 8 + 4).is_some_and(|size| size != 0))
}

/// For an input the native sweep cannot open because it is another kind of
/// artifact, an explicit unsupported state naming what it is and which
/// zword command and MCP tool analyze it. `None` for an input that looks
/// like a native image (whose open failure is a failure) and on I/O errors.
pub fn unsupported_input(path: &Path) -> Option<String> {
    use crate::artifact::ArtifactKind;
    let mut head = [0_u8; 64];
    let mut file = File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    let read = file.read(&mut head).ok()?;
    let head = &head[..read];
    if length == 0 {
        return Some("the input is empty (0 bytes): there is nothing to analyze".to_owned());
    }
    // The JDK runtime image (lib/modules) starts with 0xCAFEDADA.
    if head.starts_with(&[0xda, 0xda, 0xfe, 0xca]) || head.starts_with(&[0xca, 0xfe, 0xda, 0xda]) {
        return Some(
            "this is a JDK runtime image (jimage, lib/modules): zword does not read the jimage \
             container. Analyze Java classes from .class files, JAR or JMOD archives with the \
             JVM tools: CLI jvm-sweep-prepare and jvm-decompile; MCP prepare_jvm_sweep and \
             read_jvm_sweep"
                .to_owned(),
        );
    }
    let kind = crate::artifact::kind(path).ok()?;
    let message = match kind {
        ArtifactKind::Wasm => {
            "this is a WebAssembly module: the native sweep reads ELF, PE and Mach-O machine \
             code. Use the WebAssembly tools: CLI wasm-sweep-prepare, wasm-sweep-run and \
             wasm-decompile; MCP prepare_wasm_sweep, run_wasm_sweep_slice, read_wasm_sweep and \
             decompile_wasm_function"
        }
        ArtifactKind::JavaClass => {
            "this is a Java class file: use the JVM tools: CLI jvm-sweep-prepare and \
             jvm-decompile; MCP prepare_jvm_sweep, read_jvm_sweep and read_jvm_method_instructions"
        }
        ArtifactKind::Zip => {
            "this is a ZIP archive (JAR, APK, IPA, IPSW or plain ZIP): inspect it to list its \
             members (CLI inspect, MCP inspect_artifact), materialize one (CLI materialize, MCP \
             materialize_member) and analyze that member. Java classes of a JAR or JMOD are \
             analyzed in place by the JVM tools: CLI jvm-sweep-prepare, MCP prepare_jvm_sweep"
        }
        ArtifactKind::Dex => {
            "this is Android DEX bytecode: use the DEX tools: CLI dex-sweep-prepare and \
             dex-decompile; MCP run_dex_sweep_slice, read_dex_sweep and decompile_dex_method"
        }
        ArtifactKind::DyldCache => {
            "this is a dyld shared cache: the main file holds hundreds of images. List them \
             with CLI dyld-cache <cache> images (MCP dyld_cache), pin one with CLI dyld-select \
             or dyld-cache <cache> select --image <index> (MCP select_dyld_image), then sweep \
             the returned view binary_id"
        }
        ArtifactKind::MachOFileset => {
            "this is a Mach-O fileset (MH_FILESET, such as a kernelcache): it holds many \
             images. List them with CLI inspect (MCP inspect_artifact), pin one with CLI \
             fileset-select <binary_id> <ordinal> or the kernelcache tools (MCP \
             select_fileset_image, kernelcache_select_kext), then sweep the returned view"
        }
        ArtifactKind::Img4 => {
            "this is an IMG4/IM4P container: extract its payload with CLI \
             materialize-img4-payload or decode-img4-payload (MCP materialize_img4_payload, \
             decode_img4_payload) and analyze the payload"
        }
        ArtifactKind::Dmg | ArtifactKind::EncryptedDmg => {
            "this is a disk image (UDIF DMG): materialize a volume with CLI \
             materialize-dmg-volume (MCP materialize_dmg_volume), then read its file system \
             with the HFS or APFS tools and analyze a file from it"
        }
        ArtifactKind::HfsVolume | ArtifactKind::Apfs => {
            "this is a file system volume (HFS Plus or APFS): list it with CLI hfs-catalog or \
             apple ... list (MCP read_hfs_catalog, read_apfs_directory, apple_platform), \
             materialize a file and analyze that"
        }
        ArtifactKind::Iso9660 => {
            "this is an ISO 9660 optical image: list its files with CLI inspect or MCP \
             inspect_artifact, materialize a file by its observed index with CLI materialize \
             or MCP materialize_member, then sweep the extracted executable"
        }
        ArtifactKind::Xdvdfs => {
            "this is an Xbox XDVDFS image: use CLI inspect or MCP inspect_artifact to list \
             files, then CLI materialize or MCP materialize_member to select the XBE by \
             observed index and sweep the executable child"
        }
        ArtifactKind::Slb2 => {
            "this is an SLB2 firmware package: use CLI inspect or MCP inspect_artifact to list \
             its outer entries and file offsets. Opening inner payloads is unsupported. \
             Import a standalone native executable for code analysis"
        }
        ArtifactKind::OrbisPkg => {
            "this is a PS4 CNT package. Inspect its outer table with CLI inspect or MCP inspect_artifact, then materialize supported visible metadata by index"
        }
        ArtifactKind::PlayStationPkg => {
            "this is a PlayStation PKG container. Use CLI inspect or MCP inspect_artifact to read its outer metadata. Sweeping the package payload is unsupported"
        }
        ArtifactKind::PlayStationSfo => {
            "this is a PlayStation SFO metadata file. Use CLI inspect or MCP inspect_artifact to read and page its entries"
        }
        ArtifactKind::PsTim => {
            "this is a PlayStation TIM texture. Use CLI decode-ps-tim or MCP decode_ps_tim to save an RGBA8 PNG"
        }
        ArtifactKind::PsVag => {
            "this is PlayStation VAG audio. Use CLI decode-ps-vag or MCP decode_ps_vag to save a PCM WAV"
        }
        ArtifactKind::ArArchive => {
            "this is a static archive (ar: .a or .lib): inspect it to list its members (CLI \
             inspect, MCP inspect_artifact), materialize one (CLI materialize <archive> \
             <index>, MCP materialize_member) and analyze that object; an import library's \
             members are listed as the imports they declare"
        }
        ArtifactKind::CoffObject => {
            return crate::coff_obj::probe(head, length)
                .and_then(crate::coff_obj::unsupported_reason);
        }
        ArtifactKind::Ne => crate::pe_header::legacy::LegacyFormat::Ne.reason(),
        ArtifactKind::Le => crate::pe_header::legacy::LegacyFormat::Le.reason(),
        ArtifactKind::Lx => crate::pe_header::legacy::LegacyFormat::Lx.reason(),
        // MH_PRELOAD (filetype 5): firmware whose segments describe a
        // preloaded memory image rather than a file the Mach-O loader maps.
        ArtifactKind::MachO
            if matches!(head.get(..4), Some([0xcf | 0xce, 0xfa, 0xed, 0xfe]))
                && head.get(12..16) == Some(&5u32.to_le_bytes()) =>
        {
            let arch = match head.get(4..8) {
                Some([0x0c, 0, 0, 0x01]) => "aarch64",
                Some([0x0c, 0, 0, 0]) => "arm",
                _ => "aarch64 or arm",
            };
            return Some(format!(
                "this is a Mach-O MH_PRELOAD firmware image whose segments do not map as an \
                 ordinary Mach-O file. Map it as raw firmware: CLI firmware select <file> --arch \
                 {arch} [--base <load address>] (MCP apple_firmware with operation select), then \
                 sweep the returned view; CLI firmware inspect reports its header"
            ));
        }
        ArtifactKind::Elf
        | ArtifactKind::Pe
        | ArtifactKind::PsxExe
        | ArtifactKind::Xbe
        | ArtifactKind::MachO
        | ArtifactKind::MachOFilesetView
        | ArtifactKind::MachOSliceView
        | ArtifactKind::DyldCacheView
        | ArtifactKind::RawFirmwareView => return None,
        ArtifactKind::Unknown => {
            "unrecognized input format: it has no ELF, PE, Mach-O, COFF, WebAssembly, JVM, DEX \
             or container header zword reads, so there is no code layout to sweep. If it is raw \
             firmware, map it at a load address with CLI firmware select (MCP apple_firmware \
             with operation select); CLI firmware inspect (MCP apple_firmware inspect) \
             identifies Apple firmware payloads"
        }
    };
    Some(message.to_owned())
}

fn sync_sweep_plan(root: &Path, directory: &Path) -> Result<()> {
    sync_store_path(root, directory)?;
    sync_store_root_parent(root)
}

pub fn sweep_progress(root: &Path, binary_id: &str, sweep_id: &str) -> Result<SweepProgress> {
    let (directory, manifest) = open_plan(root, binary_id, sweep_id)?;
    progress_from_open_plan(root, &directory, &manifest, true)
}

/// Compute the counts available from published result names. Callers that
/// show assumption counts must use sweep_progress instead.
pub(crate) fn sweep_status_progress(
    root: &Path,
    binary_id: &str,
    sweep_id: &str,
) -> Result<SweepProgress> {
    let (directory, manifest) = open_plan(root, binary_id, sweep_id)?;
    progress_from_open_plan(root, &directory, &manifest, false)
}

fn progress_from_open_plan(
    root: &Path,
    directory: &Path,
    manifest: &Manifest,
    include_assumptions: bool,
) -> Result<SweepProgress> {
    let completed = result_statuses(root, directory, manifest.candidate_count())?;
    let mut progress = progress(manifest, &completed);
    if include_assumptions && !semantic_profile_of(&manifest.profile).is_legacy() {
        // The assumption axis is in the rows, not in their file names.
        let results = directory.join("results");
        let zero = assumption_free_rows(root, &results, manifest.candidate_count(), &completed)?;
        progress.complete_zero_assumptions = Some(zero);
        progress.complete_under_assumptions = Some(progress.complete - zero);
    }
    Ok(progress)
}

/// Per sweep results directory: the status each candidate had when its row
/// was last read, and whether that row was complete with no assumption.
struct AssumptionTally {
    statuses: Vec<Option<SweepResultStatus>>,
    zero: Vec<bool>,
    zero_count: usize,
}

/// Sweeps whose tallies a process keeps. Each costs two bytes a candidate.
const MAX_ASSUMPTION_TALLIES: usize = 64;
/// Bytes of tallies a process keeps, two a candidate: about four sweeps of
/// a million candidates. A larger sweep is counted again on every call.
const MAX_ASSUMPTION_TALLY_BYTES: usize = 8 * 1024 * 1024;

fn assumption_tallies() -> &'static Mutex<std::collections::HashMap<PathBuf, AssumptionTally>> {
    static TALLIES: OnceLock<Mutex<std::collections::HashMap<PathBuf, AssumptionTally>>> =
        OnceLock::new();
    TALLIES.get_or_init(Default::default)
}

/// Count the complete rows whose pseudocode assumes nothing. A published
/// row never changes while its status stays the same, so a process reads
/// only the rows whose status changed since its last count: repeated
/// progress calls during a sweep read the newly published batches, not
/// every row again.
fn assumption_free_rows(
    root: &Path,
    results: &Path,
    count: usize,
    completed: &[Option<SweepResultStatus>],
) -> Result<usize> {
    let taken = assumption_tallies()
        .lock()
        .ok()
        .and_then(|mut tallies| tallies.remove(results));
    let mut tally = match taken {
        Some(tally) if tally.statuses.len() == count => tally,
        _ => AssumptionTally {
            statuses: vec![None; count],
            zero: vec![false; count],
            zero_count: 0,
        },
    };
    let changed: Vec<usize> = (0..count.min(completed.len()))
        .filter(|&index| tally.statuses[index] != completed[index])
        .collect();
    if !changed.is_empty() {
        for &index in &changed {
            if std::mem::take(&mut tally.zero[index]) {
                tally.zero_count -= 1;
            }
            tally.statuses[index] = None;
        }
        let index = sweep_results::scan_for_store(root, results, count)?;
        // Read the changed candidates as runs of consecutive indices, so a
        // batch is read once per run that touches it.
        let mut start = 0;
        while start < changed.len() {
            let mut end = start + 1;
            while end < changed.len() && changed[end] == changed[end - 1] + 1 {
                end += 1;
            }
            let range = changed[start]..changed[end - 1] + 1;
            index.visit(results, range, |candidate, row| {
                // Count only rows the caller's status scan also saw, so the
                // count never exceeds the complete rows it reports.
                if completed[candidate] == Some(SweepResultStatus::Complete)
                    && row.status == SweepResultStatus::Complete
                    && row.assumptions == Some(0)
                    && !tally.zero[candidate]
                {
                    tally.zero[candidate] = true;
                    tally.zero_count += 1;
                }
                Ok(())
            })?;
            start = end;
        }
        // Statuses are recorded only once every changed row was read, and
        // only where both scans agree; a row published in between is read
        // again by the next call.
        for &position in &changed {
            if index.statuses.get(position).copied().flatten() == completed[position] {
                tally.statuses[position] = completed[position];
            } else if std::mem::take(&mut tally.zero[position]) {
                tally.zero_count -= 1;
            }
        }
    }
    let zero = tally.zero_count;
    if let Ok(mut tallies) = assumption_tallies().lock()
        && 2 * count <= MAX_ASSUMPTION_TALLY_BYTES
    {
        let held: usize = tallies.values().map(|kept| 2 * kept.statuses.len()).sum();
        if tallies.len() >= MAX_ASSUMPTION_TALLIES || held + 2 * count > MAX_ASSUMPTION_TALLY_BYTES
        {
            tallies.clear();
        }
        tallies.insert(results.to_path_buf(), tally);
    }
    Ok(zero)
}

/// Claim up to the supplied candidate budget. Claims are operating-system
/// locks, released when the owning process exits. Result publication is
/// atomic and occurs after the shared graph and semantic stores are updated.
pub fn run_sweep_slice(
    root: &Path,
    binary_id: &str,
    sweep_id: &str,
    max_candidates: usize,
) -> Result<SweepProgress> {
    SweepRunner::open(root, binary_id, sweep_id)?.run(max_candidates, || {
        ImageSource::resolve_in_store(root, &open_snapshot(root, binary_id)?)?.open()
    })
}

/// Use a path previously verified for this binary ID by the process's trusted
/// snapshot resolver. Never pass an unverified path supplied by a client.
pub fn run_sweep_slice_with_snapshot(
    root: &Path,
    binary_id: &str,
    sweep_id: &str,
    max_candidates: usize,
    snapshot_path: &Path,
) -> Result<SweepProgress> {
    SweepRunner::open(root, binary_id, sweep_id)?.run_with_snapshot(max_candidates, snapshot_path)
}

/// Reuses the immutable inputs for a sweep across requests. Candidate claims
/// and results remain on disk so independent processes can share the sweep.
pub struct SweepRunner {
    root: PathBuf,
    directory: PathBuf,
    addresses: Vec<(u64, Option<ArmMode>)>,
    export_plan: export::ExportPlan,
    local_claims: Mutex<Vec<bool>>,
    context: Arc<CandidateContext>,
    synced_plan_path: OnceLock<()>,
    synced_object_path: OnceLock<()>,
    summary: SweepProgress,
    writable: bool,
    /// The digest of the library signatures the plan was made under: it
    /// runs only while they are applied.
    planned_signatures: Option<String>,
    /// The digest of the stated results of its key.
    planned_results: Option<String>,
    /// Publish packs in one container per result batch instead of files per
    /// function. See [`SweepRunner::use_function_files`].
    containers: bool,
}

/// The immutable inputs one candidate's analysis needs. Workers that may
/// outlive a run-to-completion call share it by reference count.
struct CandidateContext {
    root: PathBuf,
    binary_id: String,
    go_calls: GoCallIndex,
    pe_imports: PeImportCache,
    arm_modes: ArmModeCache,
    /// The plan is a thin Intel Mach-O executable's whose loader evidence
    /// verifies its stack-failure stubs; the analysis reads that evidence
    /// from the verified snapshot.
    early_stack_failure: bool,
    semantic_profile: &'static SemanticProfile,
    function_limits: Limits,
    large_pe_x64_function_limits: Option<Limits>,
    // Set only for the first run inside this process's owned private CLI store.
    no_published_candidates: bool,
    /// Set once building a shared index panicked. Later handles skip the
    /// sharing so the panic is not repeated for every handle.
    attach_panicked: AtomicBool,
    /// Set with the cause once a candidate ended with a failed read of the
    /// verified capture. The indexes above are shared from the handles of
    /// that capture and may hold what a failed read left, so this context
    /// records nothing afterwards, whatever handle it is given: the sweep
    /// has to be opened again.
    input_failed: OnceLock<String>,
    /// The candidates being analyzed, on disk, for a writable sweep; see
    /// [`in_flight`].
    in_flight: Option<in_flight::InFlight>,
    #[cfg(test)]
    fault: Mutex<Option<FaultHook>>,
    /// Makes [`CandidateContext::attach`] panic, as a malformed index would.
    #[cfg(test)]
    attach_fault: AtomicBool,
}

/// Packs encoded for the batch container that a result row will pin.
type StagedPacks = Vec<batch_pack::Staged>;

/// What became of one claimed candidate.
enum CandidateOutcome {
    /// A result row to publish. Deterministic failures are rows.
    Row(SweepResult),
    /// The analysis panicked. The failed row carries the diagnostic, and
    /// process-local state touched by the panic must be reopened.
    Panicked(SweepResult),
    /// A store or I/O error that may not repeat. Nothing is recorded.
    Transient(String),
    /// The verified input could not be read back as verified while this
    /// candidate, or one before it, was analyzed (see
    /// [`Image::capture_failure`]). Whatever the analysis produced is
    /// discarded, nothing is recorded, and the run ends with
    /// [`SweepInputFailed`].
    InputFailed(String),
}

/// A sweep stopped because its verified input changed or became unreadable
/// while it ran. A read that fails is answered as "nothing there" in many
/// places of the analysis (an absent table, an unnamed import), so no
/// function finished after the first failed read is recorded: those
/// candidates stay pending, and rows recorded before it were computed from
/// verified bytes alone. Running the sweep again verifies the input again.
#[derive(Debug, Clone)]
pub struct SweepInputFailed {
    /// The first failed read.
    pub cause: String,
}

impl std::fmt::Display for SweepInputFailed {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "the sweep input changed or became unreadable during the run: {}. Functions analyzed \
             after that were not recorded and stay pending; results recorded before it were \
             computed from verified bytes",
            self.cause
        )
    }
}

impl std::error::Error for SweepInputFailed {}

/// Refuse to save anything computed from `image` once a read of its verified
/// capture failed.
fn capture_intact(image: &Image) -> Result<()> {
    match image.capture_failure() {
        Some(cause) => Err(SweepInputFailed { cause }.into()),
        None => Ok(()),
    }
}

#[cfg(test)]
#[derive(Clone, Copy)]
enum Fault {
    Panic,
    /// An operating-system error kind that can succeed when repeated.
    Transient,
    /// The storage-limit error of the semantic pack writer, as the JSON
    /// serializer wraps it. It is shaped as I/O but repeats on every attempt.
    StorageLimit,
    OversizedExportText,
    /// A stack overflow, which ends the process.
    StackOverflow,
}

/// Consecutive transient errors in one slice that mean the store itself is
/// unavailable rather than one candidate. The slice then fails without
/// recording exhausted retries, so an outage cannot turn pending candidates
/// into failed rows.
const MAX_SLICE_TRANSIENT_STREAK: usize = 8;

/// Maps a candidate index to a fault injected when its analysis starts.
#[cfg(test)]
type FaultHook = Arc<dyn Fn(usize) -> Option<Fault> + Send + Sync>;

impl CandidateContext {
    /// Open an image handle and share the per-image indexes with it. The
    /// indexes are parsed from untrusted metadata when the first handle is
    /// attached. If that panics, the handle is reopened, because the panic
    /// may have poisoned a lock it owns, and is used without sharing: each
    /// candidate that needs an index then builds it under its own isolation
    /// and fails alone, and every other candidate is unaffected.
    fn open_attached(&self, open_image: &dyn Fn() -> Result<Image>) -> Result<Image> {
        let open = || {
            let mut image = open_image()?;
            if self.early_stack_failure {
                // Full sweeps already supply checked owned bytes. A slice
                // must reach the same verifier before using this key.
                if !image.has_owned_snapshot() {
                    let path = open_snapshot(&self.root, &self.binary_id)?;
                    let bytes = crate::native_view::capture_sweep_input(&path, &self.binary_id)?
                        .context("early Mach-O sweep requires a bounded verified snapshot")?;
                    image = Image::open_snapshot_bytes(&path, bytes)?;
                }
                ensure!(
                    !image.macho_early_stack_failure_slots().is_empty(),
                    "early Mach-O sweep requires its verified loader evidence"
                );
            }
            Ok(image)
        };
        let image = open()?;
        if self.attach_panicked.load(Ordering::Relaxed)
            || sweep_results::isolate(|| self.attach(&image)).is_ok()
        {
            return Ok(image);
        }
        self.attach_panicked.store(true, Ordering::Relaxed);
        drop(image);
        open()
    }

    /// Share the per-image indexes that are expensive to rebuild.
    fn attach(&self, image: &Image) {
        #[cfg(test)]
        if self.attach_fault.load(Ordering::Relaxed) {
            panic!("injected fault while sharing image indexes");
        }
        if image.is_arm32_elf() {
            image.reuse_arm32_modes(&self.arm_modes);
        }
        if crate::analysis::go_calls_for(&image.info.format, &image.info.architecture) {
            image.reuse_go_call_index(&self.go_calls);
        }
        if image.info.architecture != "i386" && image.info.format == "pe" {
            image.reuse_pe_import_index(&self.pe_imports);
        }
    }

    /// Analyze one claimed candidate so that neither a panic nor a transient
    /// error escapes into the rows of the other candidates in its batch.
    /// `abandoned` is polled between stages; once it reports true the
    /// outcome is discarded by the caller and remaining stages are skipped.
    ///
    /// With `staging`, new packs are encoded into it for the batch container
    /// of the candidate's result row instead of being published as files of
    /// their own. They belong to the row of a `Row` outcome only.
    fn analyze(
        &self,
        image: &Image,
        index: usize,
        candidate: (u64, Option<ArmMode>),
        abandoned: &dyn Fn() -> bool,
        staging: Option<&mut StagedPacks>,
        fresh_text: Option<&mut Option<export::FreshText>>,
        callee_names: Option<&SweepCalleeNames>,
    ) -> CandidateOutcome {
        if let Some(cause) = self.input_failed.get() {
            return CandidateOutcome::InputFailed(cause.clone());
        }
        // A candidate whose analysis ended an earlier process of this sweep
        // is recorded, not analyzed again.
        if self
            .in_flight
            .as_ref()
            .is_some_and(|in_flight| in_flight.aborted(index))
        {
            return CandidateOutcome::Row(SweepResult::failed(
                candidate.0,
                in_flight::aborted_diagnostic(),
            ));
        }
        // Marked before the analysis starts and cleared when it returns,
        // whatever it returns, so that only an analysis that ends the
        // process leaves its candidate marked.
        let _in_flight = self
            .in_flight
            .as_ref()
            .map(|in_flight| in_flight.begin(index));
        let outcome = sweep_results::isolate(|| {
            analyze_candidate(
                self,
                image,
                index,
                candidate,
                abandoned,
                staging,
                fresh_text,
                callee_names,
            )
        })
        .unwrap_or_else(|diagnostic| {
            CandidateOutcome::Panicked(SweepResult::failed(candidate.0, diagnostic))
        });
        // Asked after the candidate's work, whatever it returned: the mark is
        // set before a failed read returns, so an outcome that passes here
        // read verified bytes only, also through tables other handles filled.
        match image.capture_failure() {
            Some(cause) => {
                let _ = self.input_failed.set(cause.clone());
                CandidateOutcome::InputFailed(cause)
            }
            None => outcome,
        }
    }

    /// Count a transient attempt against the held claim. The returned row
    /// ends the retries; `None` leaves the candidate pending.
    fn transient_row(&self, attempts: u32, address: u64, error: &str) -> Option<SweepResult> {
        (attempts >= MAX_TRANSIENT_ATTEMPTS).then(|| {
            SweepResult::failed(
                address,
                sweep_results::retries_exhausted_diagnostic(attempts, error),
            )
        })
    }
}

/// Candidates per claim chunk: chunk `k` holds candidates
/// `k * CLAIM_CHUNK ..`. See
/// [`SweepRunner::claim_pending`].
const CLAIM_CHUNK: usize = sweep_results::MAX_BATCH_ROWS;

/// A lock file that gives its lock up when it is dropped. Closing the file
/// alone does that only when no other process has a copy of it, and a child
/// process has one from its start until it runs its own program.
struct LockFile(File);

impl Drop for LockFile {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// The lock on one claim chunk's file, shared by every claim this runner
/// took under it in one claim call.
struct ChunkLock {
    file: LockFile,
    chunk: usize,
    /// Held exclusively: this runner owns every unfinished candidate of the
    /// chunk and no per-candidate claim file is needed. Shared: each claimed
    /// candidate also holds its own claim file.
    exclusive: bool,
    /// Set when the chunk may still have an unpublished candidate once this
    /// lock is released, so its file must stay. See [`Claim`].
    unpublished: AtomicBool,
}

/// One held candidate claim.
///
/// A claimant either locks `claims/chunk-<k>.lock` exclusively and owns
/// every unfinished candidate of chunk `k` without a file per candidate, or
/// locks it shared and then each candidate's own file,
/// `claims/<index>.lock`, exclusively. A per-candidate file is still created in an exclusive chunk
/// when a transient attempt has to be recorded, because the attempt count
/// lives in it.
pub(crate) struct Claim {
    file: Option<LockFile>,
    chunk: Option<Arc<ChunkLock>>,
}

impl Drop for Claim {
    /// A claim dropped without [`SweepRunner::release_claim`] reporting its
    /// candidate published may leave that candidate unpublished.
    fn drop(&mut self) {
        if let Some(chunk) = self.chunk.take() {
            chunk.unpublished.store(true, Ordering::Relaxed);
        }
    }
}

struct ClaimReservation<'a> {
    claims: &'a Mutex<Vec<bool>>,
    index: usize,
}

impl Drop for ClaimReservation<'_> {
    fn drop(&mut self) {
        let mut claims = self
            .claims
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        claims[self.index] = false;
    }
}

impl SweepRunner {
    /// Prepare a durable plan and keep its verified state in this process.
    pub fn prepare(
        root: &Path,
        binary_id: &str,
        limits: DiscoveryLimits,
    ) -> Result<(Self, SweepProgress)> {
        let progress = prepare_sweep(root, binary_id, limits)?;
        Self::open_prepared(root, binary_id, progress)
    }

    /// Start with the snapshot path previously returned by the store for this ID.
    /// Recheck it before discovery and retry resolution if that path changed.
    pub fn prepare_with_snapshot(
        root: &Path,
        binary_id: &str,
        limits: DiscoveryLimits,
        snapshot_path: &Path,
    ) -> Result<(Self, SweepProgress)> {
        if !crate::store::snapshot_matches(snapshot_path, binary_id, None)? {
            return Self::prepare(root, binary_id, limits);
        }
        if crate::capsule::reuse_draft_plan(root) {
            return Self::prepare_draft_with_snapshot(root, binary_id, limits, snapshot_path, None);
        }
        let progress = prepare_sweep_with_snapshot(root, binary_id, limits, snapshot_path)?;
        Self::open_prepared(root, binary_id, progress)
    }

    pub(crate) fn prepare_with_compact_capture(
        root: &Path,
        limits: DiscoveryLimits,
        capture: &CapturedDraftSnapshot,
    ) -> Result<Option<(Self, SweepProgress)>> {
        let bytes = capture.bytes();
        let snapshot = capture.snapshot();
        if bytes.len() < 32
            || !crate::image::is_thin_arm64_macho(bytes)
            || !snapshot.path.starts_with(root)
            || snapshot.path.file_name() != Some(std::ffi::OsStr::new("input.bin"))
            || !crate::capsule::owns_compact_memory_store(root)
        {
            return Ok(None);
        }
        use object::macho::{MH_BUNDLE, MH_DYLIB, MH_EXECUTE};
        let file_type = &bytes[12..16];
        if ![MH_EXECUTE, MH_DYLIB, MH_BUNDLE]
            .iter()
            .any(|kind| file_type == kind.0.to_le_bytes().as_slice())
        {
            return Ok(None);
        }
        // Keep the store-path check and the old resolution path if it fails.
        if !crate::store::snapshot_matches(
            &snapshot.path,
            &snapshot.binary_id,
            Some(snapshot.size),
        )? {
            return Ok(None);
        }
        Self::prepare_draft_with_snapshot(
            root,
            &snapshot.binary_id,
            limits,
            &snapshot.path,
            Some(capture),
        )
        .map(Some)
    }

    fn prepare_draft_with_snapshot(
        root: &Path,
        binary_id: &str,
        limits: DiscoveryLimits,
        snapshot_path: &Path,
        capture: Option<&CapturedDraftSnapshot>,
    ) -> Result<(Self, SweepProgress)> {
        let (profile_name, verified_image) = if capture.is_some() {
            // A captured draft is thin Mach-O arm64.
            (MACHO_AARCH64_SWEEP_PROFILE, None)
        } else {
            verified_snapshot_sweep_profile(snapshot_path, binary_id)?
        };
        let add_input_notes = |progress| {
            if capture.is_some() {
                // The captured source is thin Mach-O, with no PE CLI header.
                Ok(progress)
            } else {
                with_input_notes(root, Some(snapshot_path), progress)
            }
        };
        prepare_sweep_plan(
            root,
            binary_id,
            limits,
            profile(profile_name),
            || match (capture, verified_image) {
                (Some(capture), _) => Ok(SweepPlanImage::Compact(capture)),
                (None, Some(image)) => Ok(SweepPlanImage::Verified(image)),
                (None, None) => {
                    ImageSource::resolve_in_store(root, snapshot_path).map(SweepPlanImage::Stored)
                }
            },
            |sweep_id, fresh| {
                if !fresh {
                    let progress = add_input_notes(sweep_progress(root, binary_id, sweep_id)?)?;
                    return Self::open_prepared(root, binary_id, progress);
                }
                let (directory, manifest, seal) = open_plan_with_seal(root, binary_id, sweep_id)?;
                let progress =
                    add_input_notes(progress_from_open_plan(root, &directory, &manifest, true)?)?;
                if progress.pending == 0
                    || progress.pending != progress.candidate_count
                    || !matches!(
                        progress.discovery_status,
                        DiscoveryStatus::Complete | DiscoveryStatus::Partial
                    )
                {
                    return Self::open_prepared(root, binary_id, progress);
                }
                // The persisted seal, profile and result namespace supplied
                // the pending progress. Read candidate address chunks as
                // usual, without reopening and decoding the same manifest.
                let runner = Self::from_open_plan(root, directory, manifest, seal)?;
                runner.synced_plan_path.get_or_init(|| ());
                Ok((runner, progress))
            },
        )
    }

    fn open_prepared(
        root: &Path,
        binary_id: &str,
        progress: SweepProgress,
    ) -> Result<(Self, SweepProgress)> {
        let runner = Self::open(root, binary_id, &progress.sweep_id)?;
        // Preparation has already synced this plan and its directory ancestry.
        runner.synced_plan_path.get_or_init(|| ());
        Ok((runner, progress))
    }

    pub fn open(root: &Path, binary_id: &str, sweep_id: &str) -> Result<Self> {
        let (directory, manifest, seal) = open_plan_with_seal(root, binary_id, sweep_id)?;
        Self::from_open_plan(root, directory, manifest, seal)
    }

    fn from_open_plan(
        root: &Path,
        directory: PathBuf,
        manifest: Manifest,
        seal: [u8; SEAL_BYTES],
    ) -> Result<Self> {
        // A previous process may have linked a reusable pack before it
        // published the result. A new runner must see that name even when
        // this process recently listed the directory.
        batch_pack::forget_binary_listing(root, &manifest.binary_id)?;
        let summary = initial_progress(&manifest);
        let addresses = manifest.addresses(root, &directory, 0..manifest.candidate_count())?;
        // The binary's library signatures give a plan its own id, not
        // another profile. Only a plan of this build's key for its profile
        // is continued.
        let planned_signatures = manifest.profile.library_signatures.clone();
        let mut planned = manifest.profile.clone();
        planned.library_signatures = None;
        let planned_results = planned.stated_results.take();
        let writable = planned == profile(&planned.name);
        let early_stack_failure = manifest.profile.name == MACHO_EARLY_STACK_FAILURE_SWEEP_PROFILE;
        let semantic_profile = semantic_profile_of(&manifest.profile);
        let no_published_candidates = crate::capsule::skip_draft_candidate_cache(root)
            && addresses.windows(2).all(|pair| pair[0].0 < pair[1].0)
            && {
                let leaf = function_dir(root, &manifest.binary_id, 0)?;
                let functions = leaf.parent().context("function directory has no parent")?;
                let packs = batch_pack::directory(root, &manifest.binary_id)?;
                [functions, packs.as_path()].into_iter().all(|path| {
                    fs::symlink_metadata(path)
                        .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
                })
            };
        let in_flight = writable.then(|| in_flight::InFlight::new(directory.join("claims")));
        Ok(Self {
            root: root.to_owned(),
            directory,
            local_claims: Mutex::new(vec![false; addresses.len()]),
            context: Arc::new(CandidateContext {
                root: root.to_owned(),
                binary_id: manifest.binary_id.clone(),
                go_calls: OnceLock::new(),
                pe_imports: OnceLock::new(),
                arm_modes: ArmModeCache::default(),
                early_stack_failure,
                semantic_profile,
                function_limits: summary.function_limits,
                large_pe_x64_function_limits: summary.large_pe_x64_function_limits,
                no_published_candidates,
                attach_panicked: AtomicBool::new(false),
                input_failed: OnceLock::new(),
                in_flight,
                #[cfg(test)]
                fault: Mutex::new(None),
                #[cfg(test)]
                attach_fault: AtomicBool::new(false),
            }),
            synced_plan_path: OnceLock::new(),
            synced_object_path: OnceLock::new(),
            addresses,
            export_plan: export::ExportPlan::new((seal, manifest.inventory)),
            summary,
            writable,
            planned_signatures,
            planned_results,
            containers: std::env::var_os("ZWORD_SWEEP_LAYOUT")
                .is_none_or(|layout| layout != "files"),
        })
    }

    /// Publish the packs of this runner's results as one file per graph and
    /// per decompilation in each function's directory, the layout of earlier
    /// releases, instead of one container per result batch. Artifact IDs and
    /// result rows are the same in both layouts, and a store may hold both.
    /// Releases that predate batch containers can read only this layout.
    /// Setting `ZWORD_SWEEP_LAYOUT=files` selects it for every runner.
    pub fn use_function_files(&mut self) {
        self.containers = false;
    }

    pub fn progress(&self) -> Result<SweepProgress> {
        let completed = result_statuses(&self.root, &self.directory, self.addresses.len())?;
        Ok(finalize_progress(self.summary.clone(), &completed))
    }

    /// The path must come from the process's trusted snapshot resolver.
    pub fn run_with_snapshot(&self, max_candidates: usize, path: &Path) -> Result<SweepProgress> {
        self.run(max_candidates, || {
            ImageSource::resolve_in_store(&self.root, path)?.open()
        })
    }

    /// Load a caller-verified image only if an unfinished candidate is claimed.
    ///
    /// Each candidate is isolated: a panic becomes a failed row whose
    /// diagnostic starts with [`PANIC_DIAGNOSTIC_PREFIX`], and the rest of
    /// the slice is published. A transient store or I/O error records no row;
    /// the candidate stays pending for a later slice until
    /// [`MAX_TRANSIENT_ATTEMPTS`] attempts, counted across processes, end
    /// that way, after which a failed row starting with
    /// [`RETRIES_EXHAUSTED_DIAGNOSTIC_PREFIX`] is recorded. Eight consecutive
    /// transient errors in one batched slice mean the store is unavailable:
    /// the slice publishes the rows analyzed before them, records no
    /// exhausted retries, and returns an error.
    /// A plan made under other library signatures than the binary's
    /// current ones would mix texts named by both.
    pub(crate) fn ensure_signatures_current(&self) -> Result<()> {
        ensure!(
            self.planned_signatures
                == crate::decompile::callees::library_signature_digest(
                    &self.root,
                    &self.summary.binary_id
                ),
            "the binary's library signatures changed after this sweep was planned; \
             prepare a new sweep"
        );
        ensure!(
            self.planned_results
                == crate::types::stated::digest(&self.root, &self.summary.binary_id),
            "a function's float or double result was declared, changed or removed after this \
             sweep was planned; prepare a new sweep"
        );
        Ok(())
    }

    pub fn run(
        &self,
        max_candidates: usize,
        open_image: impl Fn() -> Result<Image>,
    ) -> Result<SweepProgress> {
        ensure!(
            (1..=MAX_SWEEP_SLICE_CANDIDATES).contains(&max_candidates),
            "sweep slice budget must be 1..={MAX_SWEEP_SLICE_CANDIDATES}"
        );
        ensure!(
            self.writable,
            "this sweep was planned under another key; prepare the sweep again"
        );
        self.ensure_signatures_current()?;
        #[cfg(windows)]
        {
            sweep_results::admit_private_write_directory(&self.directory)?;
            sweep_results::admit_private_write_directory(&self.directory.join("claims"))?;
            sweep_results::admit_private_write_directory(&self.directory.join("results"))?;
        }
        if self.synced_plan_path.get().is_none() {
            sync_sweep_plan(&self.root, &self.directory)?;
            let _ = self.synced_plan_path.set(());
        }
        self.recover_in_flight()?;
        self.run_batch(max_candidates, open_image)
    }

    /// Find the candidates whose analysis ended an earlier process of this
    /// sweep (see [`in_flight`]), so that they are recorded as failed or
    /// analyzed alone instead of ending this one too.
    fn recover_in_flight(&self) -> Result<()> {
        let Some(in_flight) = &self.context.in_flight else {
            return Ok(());
        };
        in_flight.recover(|| result_statuses(&self.root, &self.directory, self.addresses.len()))
    }

    fn sync_function_paths(&self, address: u64) -> Result<()> {
        let leaf = function_dir(&self.root, &self.summary.binary_id, address)?;
        let functions = leaf
            .parent()
            .context("saved function has no parent directory")?;
        // Packs in batch containers are synced when their container is
        // committed. Only per-function pack files live under this directory.
        if !functions.try_exists()? {
            return Ok(());
        }
        sync_directory(functions)?;
        // New address entries require a barrier for every batch. The higher
        // directory entries are stable once verified by this live runner.
        if self.synced_object_path.get().is_none() {
            let object = functions
                .parent()
                .context("functions directory has no object")?;
            sync_store_path(&self.root, object)?;
            let _ = self.synced_object_path.set(());
        }
        Ok(())
    }

    /// Reserve in this process up to `limit` unfinished candidates of
    /// `*next..end` that this runner does not hold yet.
    fn reserve_range<'a>(
        &'a self,
        next: &mut usize,
        end: usize,
        completed: &[Option<SweepResultStatus>],
        limit: usize,
    ) -> Vec<ClaimReservation<'a>> {
        let mut reservations = Vec::with_capacity(limit.min(end.saturating_sub(*next)));
        let mut active = self
            .local_claims
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        while *next < end && reservations.len() < limit {
            let index = *next;
            *next += 1;
            if completed[index].is_some() || active[index] {
                continue;
            }
            active[index] = true;
            reservations.push(ClaimReservation {
                claims: &self.local_claims,
                index,
            });
        }
        reservations
    }

    /// Count the unfinished candidates of `start..end` this runner does not
    /// hold, and reserve all of them when there are at most `limit`.
    fn reserve_all_or_none<'a>(
        &'a self,
        start: usize,
        end: usize,
        completed: &[Option<SweepResultStatus>],
        limit: usize,
    ) -> (usize, Vec<ClaimReservation<'a>>) {
        let mut active = self
            .local_claims
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let free = (start..end)
            .filter(|&index| completed[index].is_none() && !active[index])
            .count();
        if free == 0 || free > limit {
            return (free, Vec::new());
        }
        let mut reservations = Vec::with_capacity(free);
        for index in start..end {
            if completed[index].is_none() && !active[index] {
                active[index] = true;
                reservations.push(ClaimReservation {
                    claims: &self.local_claims,
                    index,
                });
            }
        }
        (free, reservations)
    }

    fn chunk_path(&self, chunk: usize) -> PathBuf {
        self.directory
            .join("claims")
            .join(format!("chunk-{chunk}.lock"))
    }

    /// Take the operating-system claims of up to `limit` unfinished
    /// candidates, lowest index first, skipping candidates this process or
    /// another one already holds. `completed` is refreshed while the claims
    /// are held, so every returned candidate is unpublished.
    ///
    /// A `completed` of the sweep's length is taken as this runner's view
    /// from its last claim and its own publications since. It only chooses
    /// which candidates to try: rows another process published since are
    /// found by the scan after locking, which every call makes. An empty
    /// `completed` is scanned first.
    ///
    /// With `whole_chunks`, a claim chunk is claimed whole even when that
    /// takes up to `CLAIM_CHUNK - 1` candidates more than `limit`.
    fn claim_pending<'a>(
        &'a self,
        limit: usize,
        completed: &mut Vec<Option<SweepResultStatus>>,
        whole_chunks: bool,
    ) -> Result<Vec<(Claim, ClaimReservation<'a>)>> {
        let results = self.directory.join("results");
        let count = self.addresses.len();
        let mut scanned = false;
        if completed.len() != count {
            *completed = sweep_results::scan_statuses_for_store(&self.root, &results, count)?;
            scanned = true;
        }
        let mut claims = Vec::with_capacity(limit);
        let mut next = 0;
        while claims.len() < limit {
            let previous = claims.len();
            while next < count && claims.len() < limit {
                let wanted = if whole_chunks {
                    usize::MAX
                } else {
                    limit - claims.len()
                };
                self.claim_in_chunk(&mut next, completed, wanted, &mut claims)?;
            }
            if claims.len() == previous {
                break;
            }
            // A worker can commit and release its claim after our first scan.
            // Rescan while holding every selected claim before analyzing it.
            *completed = sweep_results::scan_statuses_for_store(&self.root, &results, count)?;
            scanned = true;
            claims.retain(|(_, reservation)| completed[reservation.index].is_none());
        }
        if !scanned {
            // Nothing was claimed from a carried-over view: report what is
            // published now.
            *completed = sweep_results::scan_statuses_for_store(&self.root, &results, count)?;
        }
        Ok(claims)
    }

    /// Claim unfinished candidates of the chunk that holds `*next`, from
    /// `*next` on, and advance `*next`. The chunk is locked exclusively when
    /// every candidate this runner can reserve there fits in `wanted`, and
    /// shared, with a claim file per candidate, otherwise or when the
    /// exclusive lock is refused. A chunk held exclusively elsewhere is
    /// skipped.
    fn claim_in_chunk<'a>(
        &'a self,
        next: &mut usize,
        completed: &[Option<SweepResultStatus>],
        wanted: usize,
        claims: &mut Vec<(Claim, ClaimReservation<'a>)>,
    ) -> Result<()> {
        let count = self.addresses.len();
        let chunk = *next / CLAIM_CHUNK;
        let first = chunk * CLAIM_CHUNK;
        let end = (first + CLAIM_CHUNK).min(count);
        let start = *next;
        let (free, reservations) = self.reserve_all_or_none(start, end, completed, wanted);
        if free == 0 {
            *next = end;
            return Ok(());
        }
        let file = open_lock(&self.chunk_path(chunk))?;
        if !reservations.is_empty() {
            match io_stats::timed(Op::Lock, || file.try_lock()) {
                Ok(()) => {
                    let unfinished = (first..end)
                        .filter(|&index| completed[index].is_none())
                        .count();
                    // Every unfinished candidate of the chunk is reserved
                    // here, unless another claim of this runner holds some.
                    let covers = start == first && reservations.len() == unfinished;
                    let lock = Arc::new(ChunkLock {
                        file: LockFile(file),
                        chunk,
                        exclusive: true,
                        unpublished: AtomicBool::new(!covers),
                    });
                    for reservation in reservations {
                        let claim = Claim {
                            file: None,
                            chunk: Some(Arc::clone(&lock)),
                        };
                        claims.push((claim, reservation));
                    }
                    *next = end;
                    return Ok(());
                }
                Err(TryLockError::WouldBlock) => {}
                Err(TryLockError::Error(error)) => return Err(error.into()),
            }
        }
        drop(reservations);
        match io_stats::timed(Op::Lock, || file.try_lock_shared()) {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                *next = end;
                return Ok(());
            }
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
        let lock = Arc::new(ChunkLock {
            file: LockFile(file),
            chunk,
            exclusive: false,
            unpublished: AtomicBool::new(true),
        });
        let claims_dir = self.directory.join("claims");
        for reservation in self.reserve_range(next, end, completed, wanted) {
            let index = reservation.index;
            let file = open_lock(&claims_dir.join(format!("{index}.lock")))?;
            match io_stats::timed(Op::Lock, || file.try_lock()) {
                Ok(()) => claims.push((
                    Claim {
                        file: Some(LockFile(file)),
                        chunk: Some(Arc::clone(&lock)),
                    },
                    reservation,
                )),
                Err(TryLockError::WouldBlock) => {}
                Err(TryLockError::Error(error)) => return Err(error.into()),
            }
        }
        Ok(())
    }

    /// Count one transient attempt of a held claim in its candidate's claim
    /// file, creating the file in an exclusive chunk. See
    /// [`sweep_results::record_transient_attempt`]; a record that cannot be
    /// opened reports only this attempt.
    fn record_attempt(&self, index: usize, claim: &mut Claim) -> u32 {
        if claim.file.is_none() {
            let path = self.directory.join("claims").join(format!("{index}.lock"));
            match open_lock(&path) {
                Ok(file) => claim.file = Some(LockFile(file)),
                Err(_) => return 1,
            }
        }
        claim
            .file
            .as_ref()
            .map_or(1, |file| sweep_results::record_transient_attempt(&file.0))
    }

    /// Release one held claim. The claim file of a published candidate is
    /// removed, so a finished sweep leaves no file per candidate behind. This
    /// is safe at any moment after publication: every claimant scans the
    /// results again after it locks a claim file, whichever file it locked,
    /// and drops a claim whose candidate is published. The file of an
    /// unpublished candidate stays, because it counts transient attempts,
    /// and so does a file that counted any, as the record of those attempts.
    ///
    /// A chunk file is removed by the release of the last claim under an
    /// exclusive lock of it, once every candidate of the chunk is published,
    /// by the same argument: whoever locks a removed chunk file's old copy
    /// finds every candidate of it published.
    fn release_claim(&self, index: usize, mut claim: Claim, published: bool) {
        let chunk = claim.chunk.take();
        if let Some(file) = claim.file.take() {
            let published =
                published && file.0.metadata().is_ok_and(|metadata| metadata.len() == 0);
            let path = self.directory.join("claims").join(format!("{index}.lock"));
            remove_released(file, &path, published);
        }
        let Some(chunk) = chunk else {
            return;
        };
        if !published {
            chunk.unpublished.store(true, Ordering::Relaxed);
        }
        if let Ok(lock) = Arc::try_unwrap(chunk) {
            let remove = lock.exclusive && !lock.unpublished.load(Ordering::Relaxed);
            let path = self.chunk_path(lock.chunk);
            remove_released(lock.file, &path, remove);
        }
    }

    /// Remove the claim files a finished sweep no longer needs. A process
    /// killed between publishing a batch and releasing its claims leaves
    /// their files behind. Once every candidate is published no claim is
    /// needed again, so the empty ones are removed; a file that recorded
    /// transient attempts is kept as that record.
    fn remove_idle_claims(&self) {
        let Ok(entries) = fs::read_dir(self.directory.join("claims")) else {
            return;
        };
        for entry in entries.flatten() {
            let idle = entry.file_name().to_string_lossy().ends_with(".lock")
                && entry
                    .metadata()
                    .is_ok_and(|metadata| metadata.is_file() && metadata.len() == 0);
            if idle {
                let _ = io_stats::timed(Op::Remove, || fs::remove_file(entry.path()));
            }
        }
    }

    fn make_packs_durable(
        &self,
        rows: &[(usize, SweepResult)],
        packs: Option<&mut batch_pack::BatchWriter>,
    ) -> Result<()> {
        if let Some(packs) = packs {
            packs.commit()?;
        }
        if let Some((_, pinned)) = rows.iter().find(|(_, row)| row.graph_artifact_id.is_some()) {
            self.sync_function_paths(pinned.address)?;
        }
        Ok(())
    }

    /// Publish compressed batches sharing one pack commit and one
    /// result-directory barrier. `linked_chunks` tracks successful hard
    /// links, so retries never republish an earlier batch.
    fn publish_batch_group(
        &self,
        rows: &[(usize, SweepResult)],
        packs: &mut batch_pack::BatchWriter,
        linked_chunks: &mut usize,
        archive: &mut Option<StagedPseudocodeExport>,
    ) -> Result<()> {
        let batch_count = rows.len().div_ceil(MAX_SWEEP_SLICE_CANDIDATES);
        ensure!(
            (2..=MAX_PACK_GROUP_BATCHES).contains(&batch_count) && *linked_chunks <= batch_count,
            "invalid grouped result publication"
        );
        let results = self.directory.join("results");
        if *linked_chunks < batch_count {
            let staged = rows
                .chunks(MAX_SWEEP_SLICE_CANDIDATES)
                .skip(*linked_chunks)
                .map(|batch| sweep_results::stage_compressed_batch(&results, batch))
                .collect::<Result<Vec<_>>>()?;
            let inline = inline_draft_barriers(&self.root);
            let sync_files = || sync_staged_batches(&staged, inline);
            // A failed private-file sync discards these stages. Retrying
            // sync on a file with a prior writeback error is insufficient.
            let pending_packs = packs.has_pending_commit();
            let mut commit = || self.make_packs_durable(rows, Some(packs));
            if pending_packs {
                sync_private_file_with(inline, sync_files, commit)?;
            } else {
                commit()?;
                sync_files()?;
            }
            for batch in staged {
                StagedPseudocodeExport::record_batch(archive, &batch);
                batch.link()?;
                *linked_chunks += 1;
            }
        }
        sync_directory(&results)?;
        batch_pack::fault_at(PublicationStep::BatchPublished);
        Ok(())
    }

    /// Make rows durable in increasing candidate order. The claims of these
    /// candidates must still be held. `packs` holds the packs these rows pin
    /// that are not published yet. Its container is made durable first, so
    /// no row is visible before every pack it names can be read after a
    /// crash. A failed call can be repeated with the same arguments.
    fn publish_rows(
        &self,
        rows: &[(usize, SweepResult)],
        packs: Option<&mut batch_pack::BatchWriter>,
        archive: &mut Option<StagedPseudocodeExport>,
    ) -> Result<()> {
        let results = self.directory.join("results");
        let pending_packs = packs
            .as_ref()
            .is_some_and(|packs| packs.has_pending_commit());
        let make_packs_durable = || self.make_packs_durable(rows, packs);
        // Batches are stored deflated.
        if pending_packs || archive.is_some() {
            // A private result file may be synced while its packs
            // are committed. Link the result only after both finish.
            let batch = sweep_results::stage_compressed_batch(&results, rows)?;
            if pending_packs {
                sync_private_file_with(
                    inline_draft_barriers(&self.root),
                    || batch.sync(),
                    make_packs_durable,
                )?;
            } else {
                make_packs_durable()?;
                batch.sync()?;
            }
            StagedPseudocodeExport::record_batch(archive, &batch);
            batch.publish()?;
        } else {
            make_packs_durable()?;
            sweep_results::publish_compressed_batch(&results, rows)?;
        }
        batch_pack::fault_at(PublicationStep::BatchPublished);
        Ok(())
    }

    fn run_batch(
        &self,
        max_candidates: usize,
        open_image: impl Fn() -> Result<Image>,
    ) -> Result<SweepProgress> {
        let results = self.directory.join("results");
        let count = self.addresses.len();
        let mut completed = Vec::new();
        let mut claims = self.claim_pending(max_candidates, &mut completed, false)?;
        let mut processed = 0;
        if !claims.is_empty() {
            let mut image = None;
            let mut rows = Vec::with_capacity(claims.len());
            let mut stopped = None;
            // Every pack of this slice goes to one container, which is made
            // durable once, just before the rows that pin its packs.
            let mut container = batch_pack::BatchWriter::new(&self.root, &self.summary.binary_id)?;
            // Transient errors since the last candidate that produced a row
            // of its own, and the rows those errors exhausted.
            let (mut streak, mut streak_rows) = (0, 0);
            for (claim, reservation) in &mut claims {
                let index = reservation.index;
                let opened = match &image {
                    Some(opened) => opened,
                    None => match self.context.open_attached(&open_image) {
                        Ok(opened) => image.insert(opened),
                        // Nothing was analyzed, so the claims are released
                        // without a row, as before isolation.
                        Err(error) if rows.is_empty() => return Err(error),
                        Err(error) => {
                            stopped =
                                Some(error.context("reopening the image after an isolated panic"));
                            break;
                        }
                    },
                };
                let candidate = self.addresses[index];
                let mut packs = StagedPacks::new();
                let staging = self.containers.then_some(&mut packs);
                let outcome =
                    self.context
                        .analyze(opened, index, candidate, &|| false, staging, None, None);
                match outcome {
                    CandidateOutcome::Row(row) => {
                        (streak, streak_rows) = (0, 0);
                        // A staging file that cannot be written leaves the
                        // rows before it without their packs. Nothing is
                        // published and every claim is released.
                        for pack in packs {
                            container.append(pack)?;
                        }
                        rows.push((index, row));
                    }
                    CandidateOutcome::Panicked(row) => {
                        (streak, streak_rows) = (0, 0);
                        rows.push((index, row));
                        // The panic may have poisoned a lock owned by the image.
                        image = None;
                    }
                    CandidateOutcome::Transient(error) => {
                        streak += 1;
                        let attempts = self.record_attempt(index, claim);
                        if let Some(row) = self.context.transient_row(attempts, candidate.0, &error)
                        {
                            streak_rows += 1;
                            rows.push((index, row));
                        }
                        if streak >= MAX_SLICE_TRANSIENT_STREAK {
                            // The store is unavailable. Record none of the
                            // retries this streak exhausted.
                            rows.truncate(rows.len() - streak_rows);
                            stopped = Some(anyhow::anyhow!(
                                "sweep store is unavailable: {streak} consecutive transient \
                                 errors; last: {error}"
                            ));
                            break;
                        }
                    }
                    CandidateOutcome::InputFailed(cause) => {
                        // The rows before this one were finished while every
                        // read was answered with verified bytes.
                        stopped = Some(SweepInputFailed { cause }.into());
                        break;
                    }
                }
            }
            if !rows.is_empty() {
                self.publish_rows(&rows, Some(&mut container), &mut None)?;
                processed = rows.len();
                for (index, result) in rows {
                    completed[index] = Some(result.status);
                }
            }
            if let Some(error) = stopped {
                return Err(error);
            }
        }
        for (claim, reservation) in claims {
            self.release_claim(
                reservation.index,
                claim,
                completed[reservation.index].is_some(),
            );
        }
        let mut needs_result_sync = processed == 0;
        if completed.iter().any(Option::is_none) {
            let latest = sweep_results::scan_statuses_for_store(&self.root, &results, count)?;
            needs_result_sync |= completed
                .iter()
                .zip(&latest)
                .any(|(before, after)| before.is_none() && after.is_some());
            completed = latest;
        }
        // Another writer may have linked a visible batch before its directory
        // sync failed. Cover the observed rows before reporting progress.
        if needs_result_sync && completed.iter().any(Option::is_some) {
            sync_directory(&results)?;
        }
        if completed.iter().all(Option::is_some) {
            self.remove_idle_claims();
        }
        let mut progress = finalize_progress(self.summary.clone(), &completed);
        progress.processed_this_call = Some(processed);
        io_stats::flush("sweep_slice", processed);
        Ok(progress)
    }
}

pub fn read_sweep_page(
    root: &Path,
    binary_id: &str,
    sweep_id: &str,
    offset: usize,
    limit: usize,
) -> Result<SweepPage> {
    let (directory, manifest) = open_sweep_page_manifest(root, binary_id, sweep_id)?;
    let count = manifest.candidate_count();
    let end = page_end(offset, limit, count)?;
    let results = directory.join("results");
    let index = sweep_results::scan_for_store(root, &results, count)?;
    let entries = read_sweep_entries(root, &directory, &manifest, &results, offset..end, &index)?;
    Ok(SweepPage {
        binary_id: manifest.binary_id.clone(),
        sweep_id: manifest.sweep_id.clone(),
        offset,
        entries,
        next_offset: (end < count).then_some(end),
    })
}

fn read_sweep_entries(
    root: &Path,
    directory: &Path,
    manifest: &Manifest,
    results: &Path,
    range: std::ops::Range<usize>,
    index: &sweep_results::ResultIndex,
) -> Result<Vec<SweepEntry>> {
    let offset = range.start;
    let mut entries: Vec<_> = manifest
        .candidates(root, directory, range.clone())?
        .into_iter()
        .map(|candidate| SweepEntry {
            candidate,
            result: None,
        })
        .collect();
    index.visit(results, range, |index, record| {
        let entry = &mut entries[index - offset];
        ensure!(
            record.address == entry.candidate.address,
            "invalid sweep result for candidate {index}"
        );
        entry.result = Some(record);
        Ok(())
    })?;
    Ok(entries)
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
pub enum SweepKind {
    Native,
    Cil,
    Dex,
    Jvm,
    Wasm,
}

pub fn read_sweep_integrity(
    root: &Path,
    binary_id: &str,
    sweep_id: &str,
    kind: SweepKind,
    offset: usize,
    limit: usize,
) -> Result<SweepIntegrityPage> {
    ensure!(
        (1..=MAX_SWEEP_PAGE_ENTRIES).contains(&limit),
        "sweep page limit must be 1..={MAX_SWEEP_PAGE_ENTRIES}"
    );
    let read = match kind {
        SweepKind::Native => read_native_integrity,
        SweepKind::Cil => crate::cil_sweep::read_integrity,
        SweepKind::Dex => crate::dex_sweep::read_integrity,
        SweepKind::Jvm => crate::jvm_sweep::read_integrity,
        SweepKind::Wasm => crate::wasm_sweep::read_integrity,
    };
    read(root, binary_id, sweep_id, offset, limit)
}

fn read_native_integrity(
    root: &Path,
    binary_id: &str,
    sweep_id: &str,
    offset: usize,
    limit: usize,
) -> Result<SweepIntegrityPage> {
    let (directory, manifest) = open_sweep_page_manifest(root, binary_id, sweep_id)?;
    let results = directory.join("results");
    let count = manifest.candidate_count();
    let first = offset.min(count);
    let addresses = manifest.addresses(
        root,
        &directory,
        first..offset.saturating_add(limit).min(count),
    )?;
    let index = sweep_results::scan_for_store(root, &results, count)?;
    index.integrity_page(
        &results,
        binary_id,
        sweep_id,
        0,
        offset,
        limit,
        |index, record: &SweepResult| {
            ensure!(
                index
                    .checked_sub(first)
                    .and_then(|index| addresses.get(index))
                    .is_some_and(|&(address, _)| record.address == address),
                "invalid sweep result for candidate {index}"
            );
            Ok(())
        },
    )
}

pub fn read_sweep_ranges(
    root: &Path,
    binary_id: &str,
    sweep_id: &str,
    offset: usize,
    limit: usize,
) -> Result<SweepRangePage> {
    let (directory, manifest) = open_sweep_page_manifest(root, binary_id, sweep_id)?;
    let count = manifest.range_count();
    let end = page_end(offset, limit, count)?;
    Ok(SweepRangePage {
        binary_id: manifest.binary_id.clone(),
        sweep_id: manifest.sweep_id.clone(),
        offset,
        ranges: manifest.ranges(root, &directory, offset..end)?,
        next_offset: (end < count).then_some(end),
    })
}

pub fn read_sweep_inline_data(
    root: &Path,
    binary_id: &str,
    sweep_id: &str,
    offset: usize,
    limit: usize,
) -> Result<SweepInlineDataPage> {
    let (_, manifest) = open_sweep_page_manifest(root, binary_id, sweep_id)?;
    let entries = &manifest.discovery.inferred_macho_data;
    let end = page_end(offset, limit, entries.len())?;
    Ok(SweepInlineDataPage {
        binary_id: manifest.binary_id.clone(),
        sweep_id: manifest.sweep_id.clone(),
        offset,
        entries: entries[offset..end].to_vec(),
        next_offset: (end < entries.len()).then_some(end),
    })
}

fn page_end(offset: usize, limit: usize, total: usize) -> Result<usize> {
    ensure!(
        (1..=MAX_SWEEP_PAGE_ENTRIES).contains(&limit),
        "sweep page limit must be 1..={MAX_SWEEP_PAGE_ENTRIES}"
    );
    ensure!(offset <= total, "sweep page offset exceeds total {total}");
    Ok(offset.saturating_add(limit).min(total))
}

/// The error of an analysis that stopped at a stage boundary because the
/// owner of its expired deadline has already recorded the candidate.
const ABANDONED_ANALYSIS: &str = "abandoned after its deadline expired";

/// The larger limits `large` of an AMD64 PE function whose verified unwind
/// row is longer than `normal` allows instructions (each x64 instruction
/// takes at least one byte); `None` for any other function, and for every
/// function of an image whose rows are not read.
fn large_function_limits(
    image: &Image,
    address: u64,
    large: Option<Limits>,
    normal: Limits,
) -> Option<Limits> {
    large.filter(|_| {
        image
            .pe_x64_unwind_owner_extent(address)
            .is_some_and(|extent| extent.end - extent.start > normal.max_instructions as u64)
    })
}

fn analyze_candidate(
    context: &CandidateContext,
    image: &Image,
    index: usize,
    candidate: (u64, Option<ArmMode>),
    abandoned: &dyn Fn() -> bool,
    mut staging: Option<&mut StagedPacks>,
    fresh_text: Option<&mut Option<export::FreshText>>,
    callee_names: Option<&SweepCalleeNames>,
) -> CandidateOutcome {
    let (root, binary_id) = (context.root.as_path(), context.binary_id.as_str());
    let semantic_profile = context.semantic_profile;
    let (address, arm_mode) = candidate;
    #[cfg(test)]
    let fault = {
        let hook = context
            .fault
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone();
        hook.and_then(|hook| hook(index))
    };
    #[cfg(not(test))]
    let _ = index;
    let mut result = SweepResult {
        address,
        status: SweepResultStatus::Failed,
        graph_status: None,
        graph_artifact_id: None,
        decompilation_status: None,
        decompilation_artifact_id: None,
        error: None,
        assumptions: None,
    };
    // Ciphertext is observed but never decodable: an unsupported row
    // carrying the reason, not an analysis failure.
    if image.is_encrypted_address(address) {
        let reason = image
            .info
            .encryption
            .as_ref()
            .map_or("", |encryption| encryption.reason.as_str());
        result.status = SweepResultStatus::Unsupported;
        result.error = Some(
            format!("unsupported: 0x{address:x} is in an encrypted Mach-O range; {reason}")
                .chars()
                .take(MAX_ERROR_CHARS)
                .collect(),
        );
        return CandidateOutcome::Row(result);
    }
    let mut address_synced = false;
    // Set when a result would pin a pack that an earlier writer published.
    let mut reused = false;
    let batch = staging.is_some();
    let check_published = !batch || !context.no_published_candidates;
    let operation = (|| -> Result<SweepResultStatus> {
        #[cfg(test)]
        match fault {
            Some(Fault::Panic) => panic!("injected fault for candidate {index}"),
            Some(Fault::Transient) => {
                let kind = std::io::ErrorKind::TimedOut;
                return Err(std::io::Error::new(kind, "injected transient fault").into());
            }
            Some(Fault::StorageLimit) => {
                struct Full;
                impl Write for Full {
                    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                        Err(std::io::Error::other(
                            "serialized artifact exceeds storage limit",
                        ))
                    }
                    fn flush(&mut self) -> std::io::Result<()> {
                        Ok(())
                    }
                }
                serde_json::to_writer(Full, &address)?;
            }
            Some(Fault::StackOverflow) => {
                #[allow(unconditional_recursion)]
                fn deeper(depth: u64) -> u64 {
                    let frame = std::hint::black_box([depth; 512]);
                    deeper(depth + 1).wrapping_add(frame[(depth % 512) as usize])
                }
                std::hint::black_box(deeper(0));
            }
            Some(Fault::OversizedExportText) | None => {}
        }
        let large_limits = large_function_limits(
            image,
            address,
            context.large_pe_x64_function_limits,
            context.function_limits,
        );
        let limits = large_limits.unwrap_or(context.function_limits);
        let saved = if !check_published {
            None
        } else if large_limits.is_some() {
            // Reuse the same graph ID whether the store is fresh or contains
            // a complete graph pinned to some other instruction limit.
            cached_graph_with_exact_limits(root, binary_id, address, limits)?
        } else {
            cached_graph(root, binary_id, address, limits)?
        };
        let (graph, artifact_id, staged_graph) = match saved
            .filter(|saved| arm_mode.is_none_or(|mode| saved.arm_mode() == Some(mode)))
        {
            Some(saved) => {
                reused = true;
                result.graph_artifact_id = Some(saved.artifact_id()?);
                let (graph, artifact_id) =
                    saved.load(limits.max_instructions, limits.max_blocks)?;
                (graph, artifact_id, None)
            }
            None => {
                let graph = analyze_function_with_profile(
                    image,
                    address,
                    limits,
                    AnalysisProfile::Current,
                    arm_mode,
                )?;
                result.graph_status = Some(graph.status);
                if let Some(packs) = staging.as_deref_mut() {
                    let (artifact_id, staged) =
                        stage_function_in_batch(root, binary_id, &graph, check_published)?;
                    reused |= staged.is_none();
                    packs.extend(staged);
                    // The graph commits with its batch even when the
                    // semantic stages that follow fail.
                    result.graph_artifact_id = Some(artifact_id.clone());
                    (graph, artifact_id, None)
                } else {
                    let staged = stage_function_unflushed(root, binary_id, &graph)?;
                    (graph, staged.artifact_id().to_owned(), Some(staged))
                }
            }
        };
        let graph_status = graph.status;
        result.graph_status = Some(graph_status);
        // The owner of an expired deadline has already recorded this
        // candidate. Skip the lifting and rendering it will discard.
        ensure!(!abandoned(), ABANDONED_ANALYSIS);
        // Names and prototypes of callees: a function of the pinned binary,
        // named by the profile key's callee digest.
        let callees = (!semantic_profile.is_legacy()).then(|| match callee_names {
            Some(cache) => callees::for_sweep(root, binary_id, image, cache),
            None => callees::for_binary(root, binary_id, Some(image)),
        });
        // What this candidate stores is filed under the digest of the
        // library signatures its names were read from, even if others are
        // applied while it runs.
        let _signatures = callees.as_deref().map(callees::SignatureScope::enter);
        let semantic_profile = match callees.as_deref() {
            Some(callees) => {
                semantic_profiles::for_graph_with_callees(semantic_profile, &graph, callees)
            }
            None => semantic_profiles::for_graph(semantic_profile, &graph),
        };
        let cached = if check_published {
            cached_decompilation_for_profile(
                root,
                binary_id,
                address,
                &artifact_id,
                semantic_profile,
            )
        } else {
            Ok(None)
        };
        // The answers it gave are stored with the documents derived later.
        let graph_id = artifact_id.clone();
        let render_graph = move || {
            let context = pipeline::Context::for_profile(semantic_profile);
            let (mut output, answers) = match callees {
                Some(callees) => {
                    let recording = crate::decomp_store::Recording::new(callees.as_ref());
                    // An export of this process reads the function's
                    // virtual calls from the output in hand, whose lines
                    // record the calls they print for it (the text is the
                    // same; a profile that does not store them gets its
                    // lines without them).
                    let output = match crate::classes::sweep_time::active(binary_id) {
                        Some(classes) => {
                            let mut output = crate::decompile::emit_text::with_call_sites(|| {
                                pipeline::run_owned_with(graph, &context, &recording)
                            });
                            crate::classes::virtual_calls::sweep_observe(
                                &classes,
                                address,
                                &graph_id,
                                &output,
                                callees.as_ref(),
                                image,
                            );
                            if !semantic_profile.has_call_site_evidence() {
                                for line in &mut output.decompilation.lines {
                                    line.call_sites = Vec::new();
                                }
                            }
                            output
                        }
                        None => pipeline::run_owned_with(graph, &context, &recording),
                    };
                    (output, Some(recording.into_log()))
                }
                None => (pipeline::run_owned(graph, &context), None),
            };
            // The sweep only stores the output: what no stored document
            // reads is not held while the documents are encoded.
            output.release_working_state();
            (output, answers)
        };
        let saved = match (staged_graph, cached) {
            (Some(graph), Ok(None)) => {
                let (graph, semantics) = graph.sync_with(|_| {
                    let (output, answers) = render_graph();
                    // Lifting and rendering have no cancellation points. Do
                    // not add a semantic pack no result row will pin.
                    ensure!(!abandoned(), ABANDONED_ANALYSIS);
                    stage_output_for_sweep(root, binary_id, &artifact_id, &output, answers.as_ref())
                })?;
                // These packs are published here, before the caller sees the
                // outcome, and a later run would find them as cached work.
                capture_intact(image)?;
                let (saved_graph, linked) = graph.publish_with(|| semantics?.publish_pack(root))?;
                address_synced = true;
                result.graph_artifact_id = Some(saved_graph.artifact_id);
                linked?.finish()?
            }
            (graph, cached) => {
                if let Some(graph) = graph {
                    capture_intact(image)?;
                    result.graph_artifact_id = Some(graph.sync()?.publish()?.artifact_id);
                    address_synced = true;
                }
                if let Some(saved) = cached? {
                    reused = true;
                    saved
                } else {
                    let (output, answers) = render_graph();
                    ensure!(!abandoned(), ABANDONED_ANALYSIS);
                    let answers = answers.as_ref();
                    if let Some(packs) = staging.as_deref_mut() {
                        let (saved, staged) = stage_output_in_batch(
                            root,
                            binary_id,
                            &artifact_id,
                            &output,
                            answers,
                            check_published,
                        )?;
                        if let Some(fresh) = fresh_text.filter(|_| !reused && staged.is_some()) {
                            *fresh = export::FreshText::capture(
                                &saved,
                                &output.decompilation.lines,
                                &output.decompilation.unknowns,
                            );
                            #[cfg(test)]
                            if matches!(fault, Some(Fault::OversizedExportText))
                                && let Some(text) = fresh
                            {
                                text.defer_text();
                            }
                        }
                        reused |= staged.is_none();
                        packs.extend(staged);
                        saved
                    } else {
                        capture_intact(image)?;
                        let saved =
                            save_output_for_sweep(root, binary_id, &artifact_id, &output, answers)?;
                        address_synced = true;
                        saved
                    }
                }
            }
        };
        result.decompilation_status = Some(saved.status);
        result.decompilation_artifact_id = Some(saved.artifact_id);
        result.assumptions = saved
            .confidence
            .map(|confidence| confidence.abi_assumed_calls + confidence.alias_assumptions);
        Ok(match saved.status {
            // A native profile's own status already reflects every gap of
            // the graph that is not accounted for where it occurs.
            DecompilationStatus::Complete
                if graph_status == AnalysisStatus::Complete || !semantic_profile.is_legacy() =>
            {
                SweepResultStatus::Complete
            }
            DecompilationStatus::Complete | DecompilationStatus::Partial => {
                SweepResultStatus::Partial
            }
            DecompilationStatus::Unsupported => SweepResultStatus::Unsupported,
            DecompilationStatus::Failed => SweepResultStatus::Failed,
        })
    })();
    match operation {
        Ok(status) => result.status = status,
        // Repeating the candidate can succeed, so no row is recorded.
        Err(error) if sweep_results::is_transient(&error) => {
            return CandidateOutcome::Transient(bounded_error(&error));
        }
        Err(error) => result.error = Some(bounded_error(&error)),
    }
    // A readable cached pack may have been linked by an earlier writer that
    // exited before syncing its directory. Verify this barrier before pinning it.
    // Packs staged for this candidate's batch are synced with their container.
    // Publishing a pack file syncs its function directory only: a reused pack
    // may be held by a batch container, whose directory that sync does not
    // cover, so a reused pack is checked even when a pack file was published.
    let unsynced = reused || (!batch && !address_synced);
    if unsynced
        && result.graph_artifact_id.is_some()
        && let Err(error) = sync_function_names(root, binary_id, address)
    {
        return CandidateOutcome::Transient(bounded_error(&error));
    }
    CandidateOutcome::Row(result)
}

fn bounded_error(error: &anyhow::Error) -> String {
    format!("{error:#}").chars().take(MAX_ERROR_CHARS).collect()
}

fn progress(manifest: &Manifest, completed: &[Option<SweepResultStatus>]) -> SweepProgress {
    finalize_progress(initial_progress(manifest), completed)
}

fn initial_progress(manifest: &Manifest) -> SweepProgress {
    let discovery = &manifest.discovery;
    SweepProgress {
        binary_id: manifest.binary_id.clone(),
        sweep_id: manifest.sweep_id.clone(),
        status: SweepStatus::Pending,
        discovery_status: discovery.status,
        discovery_scope: discovery.scope,
        discovery_limits: discovery.limits,
        function_limits: manifest.profile.function_limits,
        large_pe_x64_function_limits: manifest.profile.large_pe_x64_function_limits,
        decoded_bytes: discovery.decoded_bytes,
        decoded_instructions: discovery.decoded_instructions,
        scanned_bytes: discovery.scanned_bytes,
        unexplored_range_count: manifest.range_count(),
        unexplored_bytes: manifest.unexplored_bytes(),
        inferred_macho_data_count: discovery.inferred_macho_data.len(),
        candidate_count: manifest.candidate_count(),
        pending: 0,
        processed_this_call: None,
        complete: 0,
        complete_zero_assumptions: None,
        complete_under_assumptions: None,
        partial: 0,
        unsupported: 0,
        failed: 0,
        discovery_warnings: discovery.warnings.clone(),
        input_notes: Vec::new(),
    }
}

fn finalize_progress(
    mut result: SweepProgress,
    completed: &[Option<SweepResultStatus>],
) -> SweepProgress {
    for status in completed {
        match status {
            None => result.pending += 1,
            Some(SweepResultStatus::Complete) => result.complete += 1,
            Some(SweepResultStatus::Partial) => result.partial += 1,
            Some(SweepResultStatus::Unsupported) => result.unsupported += 1,
            Some(SweepResultStatus::Failed) => result.failed += 1,
        }
    }
    result.status = match result.discovery_status {
        DiscoveryStatus::Unsupported => SweepStatus::Unsupported,
        DiscoveryStatus::Failed => SweepStatus::Failed,
        _ if result.pending > 0 && result.pending == result.candidate_count => SweepStatus::Pending,
        _ if result.pending > 0 => SweepStatus::InProgress,
        _ if result.failed > 0 && result.failed == result.candidate_count => SweepStatus::Failed,
        _ if result.unsupported > 0 && result.unsupported == result.candidate_count => {
            SweepStatus::Unsupported
        }
        DiscoveryStatus::Complete
            if result.complete == result.candidate_count && result.unexplored_range_count == 0 =>
        {
            SweepStatus::Complete
        }
        _ => SweepStatus::Partial,
    };
    result
}

fn profile_id_for(limits: DiscoveryLimits, profile: &ProfileKey) -> Result<String> {
    let fields = (
        &profile.name,
        limits,
        profile.function_limits,
        profile.semantic_profile,
        profile.ir_schema_version,
        profile.ssa_schema_version,
        profile.decompilation_schema_version,
    );
    let sources = &profile.callee_sources;
    let bytes = match (profile.large_pe_x64_function_limits, &profile.discovery) {
        (None, None) => serde_json::to_vec(&(fields, sources))?,
        (Some(large_limits), None) => serde_json::to_vec(&(fields, sources, large_limits))?,
        (Some(large_limits), Some(discovery)) => {
            serde_json::to_vec(&(fields, sources, large_limits, discovery))?
        }
        (None, Some(_)) => anyhow::bail!(
            "a sweep profile with a discovery marker must have large PE x64 function limits"
        ),
    };
    let id = format!("{:x}", Sha256::digest(bytes));
    let id = match &profile.library_signatures {
        None => id,
        Some(signatures) => format!(
            "{:x}",
            Sha256::digest(format!("{id}\0library-signatures/{signatures}"))
        ),
    };
    Ok(match &profile.stated_results {
        None => id,
        Some(results) => format!(
            "{:x}",
            Sha256::digest(format!("{id}\0stated-results/{results}"))
        ),
    })
}

fn sweep_dir(root: &Path, binary_id: &str, sweep_id: &str) -> Result<PathBuf> {
    for id in [binary_id, sweep_id] {
        ensure!(
            id.len() == 64
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
            "invalid sweep or binary digest"
        );
    }
    Ok(root.join("sweeps").join(binary_id).join(sweep_id))
}

/// Whether the plan of `sweep_id` was made by this build: only such a
/// sweep's results are current.
pub(crate) fn is_current_sweep(root: &Path, binary_id: &str, sweep_id: &str) -> bool {
    open_plan(root, binary_id, sweep_id).is_ok()
}

/// Open a plan without loading its inventory. Candidates and unexplored
/// ranges are read through the manifest's accessors.
fn open_plan(root: &Path, binary_id: &str, sweep_id: &str) -> Result<(PathBuf, Manifest)> {
    let (directory, manifest, _) = open_plan_with_seal(root, binary_id, sweep_id)?;
    Ok((directory, manifest))
}

pub(crate) use export::{RetainedExport, sweep_pins, write_capsule_row};

pub(crate) struct CapsulePlan {
    inventory: InventoryIndex,
}

impl CapsulePlan {
    pub(crate) fn open(
        bytes: &[u8],
        binary_id: &str,
        sweep_id: &str,
        max_candidates: usize,
    ) -> Result<Self> {
        ensure!(
            sealed_body(bytes)?.is_some(),
            "capsule requires a sealed sweep plan"
        );
        let manifest =
            decode_sweep_manifest(bytes, Path::new("capsule:manifest"), binary_id, sweep_id)?;
        ensure!(
            matches!(
                manifest.discovery.status,
                DiscoveryStatus::Complete | DiscoveryStatus::Partial
            ),
            "capsule requires a supported sweep plan"
        );
        let inventory = manifest.inventory;
        inventory.validate(max_candidates)?;
        Ok(Self { inventory })
    }

    pub(crate) fn inventory_name(&self) -> &str {
        self.inventory.capsule_name()
    }

    pub(crate) fn addresses(&self, inventory: &[u8]) -> Result<Vec<u64>> {
        self.inventory.capsule_addresses(inventory)
    }
}

fn open_plan_with_seal(
    root: &Path,
    binary_id: &str,
    sweep_id: &str,
) -> Result<(PathBuf, Manifest, [u8; SEAL_BYTES])> {
    let directory = sweep_dir(root, binary_id, sweep_id)?;
    let path = directory.join("manifest.json");
    let bytes = read_record_for_store(root, &path, MAX_MANIFEST_BYTES)?;
    let manifest = decode_sweep_manifest(&bytes, &path, binary_id, sweep_id)?;
    let seal = bytes[..SEAL_BYTES]
        .try_into()
        .expect("validated plan has a SHA-256 header");
    Ok((directory, manifest, seal))
}

fn read_plan_record(root: &Path, path: &Path) -> Result<Vec<u8>> {
    let file = crate::source_index::open_checked(path, false)
        .with_context(|| format!("opening {}", path.display()))?;
    crate::store::trust::admit_local_cached_file(root, path, &file)?;
    read_opened_record(file, MAX_MANIFEST_BYTES)
}

/// Open a plan with every candidate and unexplored range of its inventory
/// also in `discovery`.
#[cfg(test)]
fn open_sweep(root: &Path, binary_id: &str, sweep_id: &str) -> Result<(PathBuf, Manifest)> {
    let (directory, mut manifest) = open_plan(root, binary_id, sweep_id)?;
    manifest.discovery.candidates =
        manifest.candidates(root, &directory, 0..manifest.candidate_count())?;
    manifest.discovery.unexplored_ranges =
        manifest.ranges(root, &directory, 0..manifest.range_count())?;
    Ok((directory, manifest))
}

/// Publish a prepared plan: the inventory under its content
/// name, then the sealed manifest that lists the inventory's chunk digests.
fn link_sealed_plan(
    directory: &Path,
    path: &Path,
    binary_id: &str,
    sweep_id: &str,
    profile: ProfileKey,
    mut discovery: Discovery,
    inline: bool,
) -> Result<()> {
    ensure!(
        valid_macho_data(&discovery.inferred_macho_data),
        "invalid inferred Mach-O data entries"
    );
    let candidates = std::mem::take(&mut discovery.candidates);
    let ranges = std::mem::take(&mut discovery.unexplored_ranges);
    let inventory = inventory::stage(&candidates, &ranges, temporary_path(directory)?)?;
    drop((candidates, ranges));
    let body = serde_json::to_vec(&SealedPlan {
        binary_id: binary_id.to_owned(),
        sweep_id: sweep_id.to_owned(),
        profile_version: profile.name.clone(),
        profile,
        discovery,
        inventory: inventory.index().clone(),
    })?;
    let mut bytes = format!("{:x}\n", Sha256::digest(&body)).into_bytes();
    bytes.extend(body);
    let manifest = stage_record(path, &bytes, MAX_MANIFEST_BYTES)?;
    sync_private_file_with(inline, || inventory.sync(), || manifest.sync())?;
    inventory.publish(directory)?;
    manifest.publish()
}

fn inline_draft_barriers(root: &Path) -> bool {
    crate::capsule::inline_draft_barriers(root)
}

/// All private files are synced before any one of them can be linked.
fn sync_staged_batches(batches: &[sweep_results::StagedBatch], inline: bool) -> Result<()> {
    if inline {
        return batches
            .iter()
            .try_for_each(sweep_results::StagedBatch::sync);
    }
    match batches {
        [] => Ok(()),
        [batch] => batch.sync(),
        [batch, remaining @ ..] => sync_private_file_with(
            false,
            || sync_staged_batches(remaining, false),
            || batch.sync(),
        ),
    }
}

/// A private file can be synced alongside independent work. Always join the
/// helper before returning so callers can safely discard or publish it.
fn sync_private_file_with(
    inline: bool,
    sync: impl Fn() -> Result<()> + Sync,
    other: impl FnOnce() -> Result<()>,
) -> Result<()> {
    // In the authorized private draft the methods still validate and advance
    // their writer states, but their filesystem barriers are deferred.
    if inline {
        other()?;
        return sync();
    }
    std::thread::scope(|scope| {
        match io_stats::timed(Op::Spawn, || {
            std::thread::Builder::new().spawn_scoped(scope, &sync)
        }) {
            Ok(worker) => {
                let result = other();
                let synced = worker
                    .join()
                    .map_err(|_| anyhow::anyhow!("sweep file sync worker panicked"));
                result?;
                synced?
            }
            Err(_) => {
                other()?;
                sync()
            }
        }
    })
}

/// Verify the seal of a manifest that starts with one, and return its body.
fn sealed_body(bytes: &[u8]) -> Result<Option<&[u8]>> {
    if bytes.first() == Some(&b'{') {
        return Ok(None);
    }
    ensure!(
        bytes.len() > SEAL_BYTES && bytes[SEAL_BYTES - 1] == b'\n',
        "invalid sweep manifest seal"
    );
    let (seal, body) = bytes.split_at(SEAL_BYTES);
    ensure!(
        format!("{:x}", Sha256::digest(body)).as_bytes() == &seal[..SEAL_BYTES - 1],
        "sweep manifest digest mismatch"
    );
    Ok(Some(body))
}

fn open_sweep_page_manifest(
    root: &Path,
    binary_id: &str,
    sweep_id: &str,
) -> Result<(PathBuf, Arc<Manifest>)> {
    let directory = sweep_dir(root, binary_id, sweep_id)?;
    let path = directory.join("manifest.json");
    let bytes = read_record_for_store(root, &path, MAX_MANIFEST_BYTES)?;
    let cache = PAGE_MANIFESTS.get_or_init(|| Mutex::new(PageManifestCache::new()));
    let hit = cache.lock().ok().and_then(|cached| {
        cached
            .position(binary_id, sweep_id)
            .map(|index| Arc::clone(&cached.entries[index]))
    });
    if let Some(hit) = hit
        && hit.bytes == bytes
    {
        if let Ok(mut cached) = cache.lock() {
            cached.touch(&hit);
        }
        return Ok((directory, Arc::clone(&hit.manifest)));
    }

    let manifest = Arc::new(decode_sweep_manifest(&bytes, &path, binary_id, sweep_id)?);
    let weight = cached_page_manifest_size(&bytes, &manifest);
    let entry = Arc::new(CachedPageManifest {
        bytes,
        manifest: Arc::clone(&manifest),
        weight,
    });
    if let Ok(mut cached) = cache.lock() {
        let evicted = cached.insert(entry);
        drop(cached);
        drop(evicted);
    }
    Ok((directory, manifest))
}

fn cached_page_manifest_size(bytes: &Vec<u8>, manifest: &Manifest) -> usize {
    fn allocation<T>(vector: &Vec<T>) -> usize {
        vector.capacity() * size_of::<T>()
    }
    let discovery = &manifest.discovery;
    size_of::<CachedPageManifest>() + size_of::<Manifest>()
        + 4 * size_of::<usize>() // The two Arc reference-count headers.
        + bytes.capacity()
        + manifest.binary_id.capacity()
        + manifest.sweep_id.capacity()
        + manifest.profile.name.capacity()
        + manifest.inventory.weight()
        + allocation(&discovery.candidates)
        + discovery.candidates.iter().map(|row| {
            row.name.as_ref().map_or(0, String::capacity) + allocation(&row.evidence)
        }).sum::<usize>()
        + allocation(&discovery.unexplored_ranges)
        + allocation(&discovery.inferred_macho_data)
        + discovery.inferred_macho_data.iter()
            .map(|entry| entry.witness_bytes.capacity())
            .sum::<usize>()
        + allocation(&discovery.warnings)
        + discovery.warnings.iter().map(String::capacity).sum::<usize>()
}

fn valid_macho_data(entries: &[MachoInlineDataEntry]) -> bool {
    entries.len() <= MAX_MACHO_INLINE_DATA_ENTRIES
        && entries
            .windows(2)
            .all(|pair| pair[0].address < pair[1].address)
        && entries.iter().all(|entry| {
            let bytes = &entry.witness_bytes;
            (8..=96).contains(&bytes.len())
                && bytes.len() % 8 == 0
                && entry.address.is_multiple_of(4)
                && entry.witness_address.is_multiple_of(4)
                && entry.entry_file_offset.checked_add(4).is_some()
                && entry
                    .witness_file_offset
                    .checked_add((bytes.len() / 2) as u64)
                    .is_some()
                && entry.address >= entry.data_address
                && entry
                    .data_address
                    .checked_add(u64::from(entry.data_bytes))
                    .is_some_and(|end| {
                        entry
                            .address
                            .checked_add(4)
                            .is_some_and(|word_end| word_end <= end)
                    })
                && match entry.kind {
                    crate::discovery::MachoInlineDataKind::SignedRelativeDispatchSlot => {
                        bytes.len() == 64
                            && (4..=1024).contains(&entry.data_bytes)
                            && entry.data_bytes.is_multiple_of(4)
                    }
                    crate::discovery::MachoInlineDataKind::FixedSizeLiteralRead => {
                        (8..=64).contains(&entry.data_bytes) && entry.data_bytes.is_multiple_of(8)
                    }
                }
                && bytes
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
}

fn decode_sweep_manifest(
    bytes: &[u8],
    path: &Path,
    binary_id: &str,
    sweep_id: &str,
) -> Result<Manifest> {
    // A plan of another build has another profile name, or is unsealed or
    // keyed in a way this build does not read.
    let plan = sealed_body(bytes)?
        .and_then(|body| serde_json::from_slice::<SealedPlan>(body).ok())
        .filter(|plan| is_current_profile(&plan.profile_version))
        .with_context(|| format!("reading {}: {OTHER_BUILD_PLAN}", path.display()))?;
    ensure!(
        plan.binary_id == binary_id
            && plan.sweep_id == sweep_id
            && plan.profile.name == plan.profile_version
            && profile_id_for(plan.discovery.limits, &plan.profile)? == sweep_id
            && plan.discovery.candidates.is_empty()
            && plan.discovery.unexplored_ranges.is_empty()
            && valid_macho_data(&plan.discovery.inferred_macho_data),
        "invalid sweep manifest"
    );
    plan.inventory.validate(MAX_CANDIDATES)?;
    Ok(Manifest {
        binary_id: plan.binary_id,
        sweep_id: plan.sweep_id,
        profile: plan.profile,
        discovery: plan.discovery,
        inventory: plan.inventory,
    })
}

fn result_statuses(
    root: &Path,
    directory: &Path,
    count: usize,
) -> Result<Vec<Option<SweepResultStatus>>> {
    sweep_results::scan_statuses_for_store(root, &directory.join("results"), count)
}

/// Close a released claim file and remove its name when `remove` is set.
fn remove_released(file: LockFile, path: &Path, remove: bool) {
    // Windows cannot reopen a name whose deletion is pending on an open
    // handle, so the handle is closed first there.
    if cfg!(unix) && remove {
        let _ = io_stats::timed(Op::Remove, || fs::remove_file(path));
    }
    drop(file);
    if !cfg!(unix) && remove {
        let _ = io_stats::timed(Op::Remove, || fs::remove_file(path));
    }
}

pub(crate) fn open_lock(path: &Path) -> Result<File> {
    let open = || {
        io_stats::timed(Op::Create, || {
            OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(path)
        })
    };
    // The claim file of a published candidate is removed by its publisher.
    // On Windows a name whose file is being deleted cannot be opened until
    // the deletion completes, which takes a moment. Wait up to 100 ms for
    // the name before reporting that it cannot be opened.
    let mut attempts = 0;
    loop {
        match open() {
            Err(error)
                if cfg!(windows)
                    && error.kind() == std::io::ErrorKind::PermissionDenied
                    && attempts < 50 =>
            {
                attempts += 1;
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            result => {
                let file = result?;
                #[cfg(windows)]
                crate::windows_path_trust::windows_profile::verify_private_file(&file)?;
                return Ok(file);
            }
        }
    }
}

pub(crate) fn read_json_for_store<T: DeserializeOwned>(
    root: &Path,
    path: &Path,
    limit: u64,
) -> Result<T> {
    let bytes = read_record_for_store(root, path, limit)?;
    serde_json::from_slice(&bytes).with_context(|| format!("reading {}", path.display()))
}

fn read_record_for_store(root: &Path, path: &Path, limit: u64) -> Result<Vec<u8>> {
    let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    crate::store::trust::admit_local_cached_file(root, path, &file)?;
    read_opened_record(file, limit)
}

fn read_opened_record(file: File, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= limit,
        "sweep record exceeds {limit} bytes"
    );
    Ok(bytes)
}

pub(crate) fn publish_json(path: &Path, value: &impl Serialize, limit: u64) -> Result<()> {
    link_json_record(path, value, limit)?;
    if let Some(directory) = path.parent()
        && let Ok(directory) = File::open(directory)
    {
        let _ = directory.sync_all();
    }
    Ok(())
}

fn link_json_record(path: &Path, value: &impl Serialize, limit: u64) -> Result<()> {
    link_record(path, &serde_json::to_vec(value)?, limit)
}

fn temporary_path(directory: &Path) -> Result<PathBuf> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let serial = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
    Ok(directory.join(format!(".sweep-{}-{now}-{serial}.tmp", std::process::id())))
}

fn link_record(path: &Path, bytes: &[u8], limit: u64) -> Result<()> {
    let record = stage_record(path, bytes, limit)?;
    record.sync()?;
    record.publish()
}

struct StagedRecord<'a> {
    file: Option<File>,
    temporary: PathBuf,
    destination: &'a Path,
    synced: AtomicBool,
}

impl StagedRecord<'_> {
    fn sync(&self) -> Result<()> {
        if !crate::capsule::omit_draft_sync(&self.temporary) {
            let file = self.file.as_ref().expect("staged sweep record is open");
            io_stats::timed(Op::FileSync, || file.sync_all())?;
        }
        self.synced.store(true, Ordering::Relaxed);
        Ok(())
    }

    fn publish(mut self) -> Result<()> {
        ensure!(
            self.synced.load(Ordering::Relaxed),
            "staged sweep record must be synced before publication"
        );
        drop(self.file.take());
        io_stats::timed(Op::Link, || {
            fs::hard_link(&self.temporary, self.destination)
        })?;
        Ok(())
    }
}

impl Drop for StagedRecord<'_> {
    fn drop(&mut self) {
        drop(self.file.take());
        let _ = io_stats::timed(Op::Remove, || fs::remove_file(&self.temporary));
    }
}

fn stage_record<'a>(path: &'a Path, bytes: &[u8], limit: u64) -> Result<StagedRecord<'a>> {
    ensure!(
        bytes.len() as u64 <= limit,
        "sweep record exceeds {limit} bytes"
    );
    let directory = path.parent().context("sweep record has no parent")?;
    sweep_results::admit_private_write_directory(directory)?;
    let temporary = temporary_path(directory)?;
    let file = io_stats::timed(Op::Create, || {
        sweep_results::create_private_sweep_file(&temporary)
    })?;
    let mut staged = StagedRecord {
        file: Some(file),
        temporary,
        destination: path,
        synced: AtomicBool::new(false),
    };
    staged
        .file
        .as_mut()
        .expect("staged sweep record is open")
        .write_all(bytes)?;
    Ok(staged)
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::store::snapshot_input;

    #[test]
    fn a_long_function_past_many_unwind_rows_gets_the_larger_limits() -> Result<()> {
        use crate::image::test_pe::{FILLERS, long_and_short, open};
        let large = Some(LARGE_PE_X64_FUNCTION_LIMITS);
        for fillers in [0, FILLERS] {
            let (bytes, long, short) = long_and_short(fillers);
            let opened = open(&bytes, &format!("sweep-limits-{fillers}"))?;
            let image = &opened.image;
            assert_eq!(
                large_function_limits(image, long, large, FUNCTION_LIMITS),
                large
            );
            assert_eq!(
                large_function_limits(image, long, None, FUNCTION_LIMITS),
                None
            );
            assert_eq!(
                large_function_limits(image, short, large, FUNCTION_LIMITS),
                None
            );
        }
        Ok(())
    }

    struct Fixture {
        root: PathBuf,
        binary_id: String,
        #[cfg(windows)]
        snapshot: PathBuf,
    }

    impl Fixture {
        fn build(machine: u16) -> Self {
            Self::build_with_code(machine, &[0xe8, 2, 0, 0, 0, 0xc3, 0xcc, 0xc3])
        }

        fn build_with_code(machine: u16, code: &[u8]) -> Self {
            let serial = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            #[cfg(windows)]
            let base = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
            #[cfg(not(windows))]
            let base = std::env::temp_dir();
            let root = base.join(format!("zword-sweep-{}-{now}-{serial}", std::process::id()));
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
            }
            #[cfg(not(unix))]
            fs::create_dir(&root).unwrap();
            #[cfg(windows)]
            crate::store::trust::prepare_store_root(&root).unwrap();
            let source = root.join("fixture.elf");
            let mut bytes = vec![0_u8; 0x100 + code.len()];
            bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
            bytes[18..20].copy_from_slice(&machine.to_le_bytes());
            bytes[24..32].copy_from_slice(&0x1000_u64.to_le_bytes());
            bytes[32..40].copy_from_slice(&64_u64.to_le_bytes());
            bytes[54..56].copy_from_slice(&56_u16.to_le_bytes());
            bytes[56..58].copy_from_slice(&1_u16.to_le_bytes());
            bytes[64..68].copy_from_slice(&1_u32.to_le_bytes());
            bytes[68..72].copy_from_slice(&5_u32.to_le_bytes());
            bytes[72..80].copy_from_slice(&0x100_u64.to_le_bytes());
            bytes[80..88].copy_from_slice(&0x1000_u64.to_le_bytes());
            bytes[96..104].copy_from_slice(&(code.len() as u64).to_le_bytes());
            bytes[104..112].copy_from_slice(&(code.len() as u64).to_le_bytes());
            bytes[0x100..].copy_from_slice(code);
            fs::write(&source, bytes).unwrap();
            let snapshot = snapshot_input(&source, &root, 4096).unwrap();
            Self {
                root,
                binary_id: snapshot.binary_id,
                #[cfg(windows)]
                snapshot: snapshot.path,
            }
        }

        fn prepare(&self) -> SweepProgress {
            prepare_sweep(&self.root, &self.binary_id, DiscoveryLimits::default()).unwrap()
        }

        /// A plan under the named profile, which need not be the one this
        /// input selects.
        fn prepare_profile(&self, name: &str) -> SweepProgress {
            let snapshot = open_snapshot(&self.root, &self.binary_id).unwrap();
            prepare_sweep_profile(
                &self.root,
                &self.binary_id,
                DiscoveryLimits::default(),
                profile(name),
                Some(&snapshot),
                || ImageSource::resolve_in_store(&self.root, &snapshot).map(SweepPlanImage::Stored),
            )
            .unwrap()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            #[cfg(windows)]
            if let Ok(metadata) = self.snapshot.metadata() {
                let mut permissions = metadata.permissions();
                permissions.set_readonly(false);
                let _ = fs::set_permissions(&self.snapshot, permissions);
            }
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[cfg(windows)]
    fn grant_world_mutation(path: &Path) -> Result<()> {
        let rights = if path.is_dir() {
            "*S-1-1-0:(OI)(CI)(M)"
        } else {
            "*S-1-1-0:(M)"
        };
        let output = std::process::Command::new("icacls")
            .arg(path)
            .arg("/grant")
            .arg(rights)
            .output()?;
        ensure!(
            output.status.success(),
            "icacls failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(())
    }

    #[cfg(windows)]
    fn grant_world_read_directory(path: &Path) -> Result<()> {
        let output = std::process::Command::new("icacls")
            .arg(path)
            .arg("/grant")
            .arg("*S-1-1-0:(OI)(CI)(R)")
            .output()?;
        ensure!(
            output.status.success(),
            "icacls failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn local_sweep_refuses_public_manifest_before_cached_page() -> Result<()> {
        let fixture = Fixture::build(62);
        let sweep_id = fixture.prepare().sweep_id;
        assert_eq!(
            crate::store::trust::origin(&fixture.root),
            crate::store::trust::Origin::Local
        );
        let manifest =
            sweep_dir(&fixture.root, &fixture.binary_id, &sweep_id)?.join("manifest.json");
        grant_world_mutation(&manifest)?;
        let error =
            read_sweep_page(&fixture.root, &fixture.binary_id, &sweep_id, 0, 1).unwrap_err();
        assert!(
            error.is::<crate::store::trust::UnsafeLocalCache>(),
            "{error:#}"
        );
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn local_sweep_refuses_public_inventory_before_cached_page() -> Result<()> {
        let fixture = Fixture::build(62);
        let sweep_id = fixture.prepare().sweep_id;
        let (directory, manifest) = open_plan(&fixture.root, &fixture.binary_id, &sweep_id)?;
        let inventory = directory.join(manifest.inventory.capsule_name());
        grant_world_mutation(&inventory)?;
        let error =
            read_sweep_page(&fixture.root, &fixture.binary_id, &sweep_id, 0, 1).unwrap_err();
        assert!(
            error.is::<crate::store::trust::UnsafeLocalCache>(),
            "{error:#}"
        );
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn local_sweep_refuses_public_result_status_file() -> Result<()> {
        let fixture = Fixture::build(62);
        let sweep_id = fixture.prepare().sweep_id;
        let results = sweep_dir(&fixture.root, &fixture.binary_id, &sweep_id)?.join("results");
        fs::create_dir_all(&results)?;
        let result = result_path(&results, 0, SweepResultStatus::Complete);
        fs::write(&result, b"{}")?;
        grant_world_mutation(&result)?;
        let error = sweep_results::scan_for_store(&fixture.root, &results, 1)
            .err()
            .context("public result file was admitted")?;
        assert!(
            error.is::<crate::store::trust::UnsafeLocalCache>(),
            "{error:#}"
        );
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn local_sweep_refuses_public_empty_results_directory() -> Result<()> {
        let fixture = Fixture::build(62);
        let sweep_id = fixture.prepare().sweep_id;
        let results = sweep_dir(&fixture.root, &fixture.binary_id, &sweep_id)?.join("results");
        fs::create_dir_all(&results)?;
        grant_world_mutation(&results)?;
        let error = sweep_progress(&fixture.root, &fixture.binary_id, &sweep_id)
            .err()
            .context("public results directory was admitted")?;
        assert!(
            error.is::<crate::store::trust::UnsafeLocalCache>(),
            "{error:#}"
        );
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn sweep_record_write_refuses_public_nonempty_plan_directory() -> Result<()> {
        let fixture = Fixture::build(62);
        let sweep_id = fixture.prepare().sweep_id;
        let directory = sweep_dir(&fixture.root, &fixture.binary_id, &sweep_id)?;
        grant_world_read_directory(&directory)?;
        let output = directory.join("private-note.json");
        let error = publish_json(&output, &serde_json::json!({"secret": "fixture"}), 1024)
            .err()
            .context("public sweep directory accepted a record write")?;
        assert!(
            error
                .to_string()
                .contains("nonempty confidential directory"),
            "{error:#}"
        );
        assert!(!output.exists());
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn sweep_record_write_repairs_empty_directory_before_bytes() -> Result<()> {
        let fixture = Fixture::build(62);
        let directory = fixture.root.join("private-record-test");
        fs::create_dir(&directory)?;
        grant_world_read_directory(&directory)?;
        let output = directory.join("record.json");
        publish_json(&output, &serde_json::json!({"secret": "fixture"}), 1024)?;
        crate::windows_path_trust::windows_profile::verify_confidential_directory(&directory)?;
        crate::windows_path_trust::windows_profile::verify_private_file(&File::open(&output)?)?;
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn sweep_inventory_stage_refuses_public_nonempty_directory() -> Result<()> {
        let fixture = Fixture::build(62);
        let directory = fixture.root.join("private-inventory-test");
        fs::create_dir(&directory)?;
        fs::write(directory.join("existing"), b"fixture")?;
        grant_world_read_directory(&directory)?;
        let temporary = directory.join("inventory.tmp");
        let error = inventory::stage(&[], &[], temporary.clone())
            .err()
            .context("public sweep directory accepted an inventory stage")?;
        assert!(
            error
                .to_string()
                .contains("nonempty confidential directory"),
            "{error:#}"
        );
        assert!(!temporary.exists());
        Ok(())
    }

    #[test]
    fn pseudocode_export_publishes_the_finalized_pins_without_replacing_a_file() -> Result<()> {
        use base64::{Engine, engine::general_purpose::STANDARD};

        let fixture = Fixture::build(62);
        let snapshot = open_snapshot(&fixture.root, &fixture.binary_id)?;
        let (runner, plan) = SweepRunner::prepare_with_snapshot(
            &fixture.root,
            &fixture.binary_id,
            DiscoveryLimits::default(),
            &snapshot,
        )?;
        assert_eq!(fixture.prepare().sweep_id, plan.sweep_id);
        let output = fixture.root.join("functions.tsv");
        let export =
            || export_pseudocode(&fixture.root, &fixture.binary_id, &plan.sweep_id, &output);
        assert!(export().unwrap_err().to_string().contains("still pending"));
        assert!(!output.exists());
        let report = runner.run_to_completion_from_store(
            &SweepRunOptions {
                workers: Some(1),
                ..Default::default()
            },
            &mut |_| {},
        )?;
        assert_eq!(report.stop_reason, SweepStopReason::Finished);
        assert_eq!(export()?, plan.candidate_count);
        let archive = fs::read_to_string(&output)?;
        let rows = archive.lines().collect::<Vec<_>>();
        assert_eq!(rows.len(), plan.candidate_count);
        assert!(!rows.is_empty());
        for row in rows {
            let fields = row.split('\t').collect::<Vec<_>>();
            assert_eq!(fields.len(), 4);
            let details: serde_json::Value = serde_json::from_str(fields[3])?;
            let pin = details["decompilation_artifact_id"].as_str().unwrap();
            let address = u64::from_str_radix(&fields[0][2..], 16)?;
            let page = crate::decomp_store::read_decompilation_page(
                &fixture.root,
                &fixture.binary_id,
                address,
                pin,
                0,
                128,
            )?;
            assert_eq!(page.next_offset, None);
            let expected = page
                .lines
                .into_iter()
                .map(|line| line.text)
                .collect::<Vec<_>>();
            assert_eq!(STANDARD.decode(fields[2])?, expected.join("\n").as_bytes());
            assert_eq!(details["sweep_status"], fields[1]);
        }
        assert!(export().is_err());
        assert_eq!(fs::read_to_string(&output)?, archive);
        Ok(())
    }

    #[test]
    fn resumes_after_claim_release_and_preserves_coverage_and_artifacts() {
        let fixture = Fixture::build(62);
        let initial = fixture.prepare();
        let (root, binary_id, sweep_id) = (&fixture.root, &fixture.binary_id, &initial.sweep_id);
        assert_eq!(initial.pending, 2);
        assert_eq!(initial.unexplored_bytes, 1);
        let directory = sweep_dir(root, binary_id, sweep_id).unwrap();
        // Another claimant holds candidate 0 alone: its chunk shared, its
        // own claim file exclusively.
        let chunk = open_lock(&directory.join("claims/chunk-0.lock")).unwrap();
        chunk.lock_shared().unwrap();
        let claimed = open_lock(&directory.join("claims/0.lock")).unwrap();
        claimed.lock().unwrap();
        let claimed = (claimed, chunk);
        let runner = SweepRunner::open(root, binary_id, sweep_id).unwrap();
        let image = || Image::open(&open_snapshot(root, binary_id)?);

        let first_slice = runner.run(1, image).unwrap();
        assert_eq!(first_slice.status, SweepStatus::InProgress);
        assert_eq!(first_slice.pending, 1);
        assert_eq!(first_slice.processed_this_call, Some(1));
        let blocked = runner
            .run(2, || {
                panic!("a slice with only locked candidates needs no image")
            })
            .unwrap();
        assert_eq!(blocked.pending, 1);
        assert_eq!(blocked.processed_this_call, Some(0));
        assert_eq!(fixture.prepare().pending, 1);
        let first_page = read_sweep_page(root, binary_id, sweep_id, 0, 1).unwrap();
        assert_eq!(first_page.next_offset, Some(1));
        assert!(first_page.entries[0].result.is_none());
        claimed.0.unlock().unwrap();
        claimed.1.unlock().unwrap();
        drop(claimed);

        let finished = runner.run(1, image).unwrap();
        assert_eq!(finished.status, SweepStatus::Partial);
        assert_eq!(finished.pending, 0);
        assert_eq!(finished.failed, 0);
        let noop = runner
            .run(1, || {
                panic!("a finished sweep does not need to open its image")
            })
            .unwrap();
        assert_eq!(noop.pending, 0);
        assert_eq!(noop.processed_this_call, Some(0));
        assert_eq!(noop.complete, finished.complete);
        assert_eq!(noop.partial, finished.partial);
        let page = read_sweep_page(root, binary_id, sweep_id, 0, 2).unwrap();
        assert_eq!(page.next_offset, None);
        for entry in page.entries {
            let result = entry.result.unwrap();
            assert!(result.graph_artifact_id.is_some());
            assert!(result.decompilation_artifact_id.is_some());
        }
        let ranges = read_sweep_ranges(root, binary_id, sweep_id, 0, 1).unwrap();
        assert_eq!(
            ranges.ranges,
            vec![ExecutableRange {
                start: 0x1006,
                end: 0x1007
            }]
        );
    }

    #[test]
    fn page_manifest_cache_evicts_the_least_recent_entry_at_the_count_limit() {
        let fixture = Fixture::build(62);
        let sweep_id = fixture.prepare().sweep_id;
        let (_, manifest) = open_sweep(&fixture.root, &fixture.binary_id, &sweep_id).unwrap();
        let mut cache = PageManifestCache::new();
        let entry = |serial| cache_test_entry(&manifest, serial, 0);

        let first = entry(0);
        assert!(cache.insert(Arc::clone(&first)).is_empty());
        for serial in 1..MAX_CACHED_PAGE_MANIFESTS {
            assert!(cache.insert(entry(serial)).is_empty());
        }
        cache.touch(&first);

        let evicted = cache.insert(entry(MAX_CACHED_PAGE_MANIFESTS));
        assert_eq!(evicted.len(), 1);
        assert_eq!(evicted[0].manifest.binary_id, format!("{:064x}", 1));
        assert!(
            cache
                .position(&first.manifest.binary_id, &sweep_id)
                .is_some()
        );
        assert_eq!(cache.entries.len(), MAX_CACHED_PAGE_MANIFESTS);
    }

    #[test]
    fn page_manifest_cache_accounts_for_replacements_and_total_weight() {
        let fixture = Fixture::build(62);
        let sweep_id = fixture.prepare().sweep_id;
        let (_, manifest) = open_sweep(&fixture.root, &fixture.binary_id, &sweep_id).unwrap();
        let mut cache = PageManifestCache::new();
        let entry = |serial, bytes| cache_test_entry(&manifest, serial, bytes);
        let slots_weight = cache.weight;
        let size = MAX_CACHED_PAGE_MANIFEST_BYTES / 3;

        let first = entry(0, size);
        let second = entry(1, size);
        assert!(cache.insert(Arc::clone(&first)).is_empty());
        assert!(cache.insert(Arc::clone(&second)).is_empty());
        let evicted = cache.insert(entry(2, size));
        assert_eq!(evicted.len(), 1);
        assert!(Arc::ptr_eq(&evicted[0], &first));

        let replacement = entry(1, size / 2);
        let evicted = cache.insert(Arc::clone(&replacement));
        assert_eq!(evicted.len(), 1);
        assert!(Arc::ptr_eq(&evicted[0], &second));
        assert_eq!(cache.entries.len(), 2);
        assert_eq!(
            cache.weight,
            slots_weight + cache.entries[0].weight + replacement.weight
        );

        let oversized = entry(3, MAX_CACHED_PAGE_MANIFEST_BYTES);
        let evicted = cache.insert(Arc::clone(&oversized));
        assert_eq!(evicted.len(), 1);
        assert!(Arc::ptr_eq(&evicted[0], &oversized));
        assert_eq!(cache.entries.len(), 2);
        assert!(cache.weight <= MAX_CACHED_PAGE_MANIFEST_BYTES);
    }

    fn cache_test_entry(
        manifest: &Manifest,
        serial: usize,
        capacity: usize,
    ) -> Arc<CachedPageManifest> {
        let mut manifest = manifest.clone();
        manifest.binary_id = format!("{serial:064x}");
        let bytes = Vec::with_capacity(capacity);
        let weight = cached_page_manifest_size(&bytes, &manifest);
        Arc::new(CachedPageManifest {
            bytes,
            manifest: Arc::new(manifest),
            weight,
        })
    }

    /// `ZWORD_SWEEP_DUMP=<file>` writes, for the generic and XBE profiles
    /// and the fixture's default, the profile key, the sweep ID and every
    /// row and artifact of a finished sweep of the fixture, for
    /// `scripts/prototypes/compare_artifacts.py`.
    #[test]
    fn dump_pinned_sweep_profiles() -> Result<()> {
        let Some(dump) = std::env::var_os("ZWORD_SWEEP_DUMP") else {
            return Ok(());
        };
        let fixture = Fixture::build(62);
        let limits = DiscoveryLimits::default();
        let (root, binary_id) = (&fixture.root, &fixture.binary_id);
        let ordinary = fixture.prepare_profile(SWEEP_PROFILE);
        let (_, plan) = open_sweep(root, binary_id, &ordinary.sweep_id)?;
        let default_id = fixture.prepare().sweep_id;
        let mut sweeps = serde_json::Map::new();
        for name in [SWEEP_PROFILE, XBE_SWEEP_PROFILE, "default"] {
            let (key, id) = if name == "default" {
                (None, default_id.clone())
            } else {
                let key = profile(name);
                let id = profile_id_for(limits, &key)?;
                let directory = sweep_dir(root, binary_id, &id)?;
                if !directory.join("manifest.json").exists() {
                    crate::store::private_directory_builder(true)
                        .create(directory.join("results"))?;
                    crate::store::private_directory_builder(true)
                        .create(directory.join("claims"))?;
                    link_sealed_plan(
                        &directory,
                        &directory.join("manifest.json"),
                        binary_id,
                        &id,
                        key.clone(),
                        plan.discovery.clone(),
                        false,
                    )?;
                }
                (Some(key), id)
            };
            while run_sweep_slice(root, binary_id, &id, 32)?.pending > 0 {}
            let page = read_sweep_page(root, binary_id, &id, 0, 128)?;
            assert!(
                page.next_offset.is_none(),
                "the fixture sweep fits one page"
            );
            let mut artifacts = Vec::new();
            for entry in &page.entries {
                if let Some(result) = &entry.result
                    && let Some(artifact) = &result.decompilation_artifact_id
                {
                    artifacts.push(crate::decomp_store::artifact_contents(
                        root,
                        binary_id,
                        result.address,
                        artifact,
                    )?);
                }
            }
            sweeps.insert(
                name.to_owned(),
                serde_json::json!({
                    "sweep_id": id,
                    "profile": key,
                    "page": page,
                    "artifacts": artifacts,
                }),
            );
        }
        let report = serde_json::json!({
            "proto_db_digest": crate::decompile::protos::PROTO_DB_DIGEST,
            "sweeps": sweeps,
        });
        fs::write(dump, serde_json::to_vec_pretty(&report)?)?;
        Ok(())
    }

    #[test]
    fn a_sweep_key_with_an_id_above_32_bits_persists_and_reloads() {
        let limits = DiscoveryLimits::default();
        let key = profile(SWEEP_PROFILE);
        assert!(key.semantic_profile > u64::from(u32::MAX));
        let json = serde_json::to_string(&key).unwrap();
        assert!(
            json.contains(&format!("\"semantic_profile\":{},", key.semantic_profile)),
            "{json}"
        );
        let reloaded: ProfileKey = serde_json::from_str(&json).unwrap();
        assert_eq!(reloaded, key);
        assert_eq!(semantic_profile_of(&reloaded).id, key.semantic_profile);
        assert_eq!(
            profile_id_for(limits, &reloaded).unwrap(),
            profile_id_for(limits, &key).unwrap()
        );
    }

    /// The key of a new plan prints every presentation layer, and only the
    /// ELF x86-64 and PE32+ x64 keys carry the discovery marker.
    #[test]
    fn new_plans_print_every_layer_and_mark_their_discovery() -> Result<()> {
        let limits = DiscoveryLimits::default();
        let mut ids = std::collections::HashSet::new();
        for name in PROFILES {
            let key = profile(name);
            let semantic = semantic_profile_of(&key);
            assert_eq!(semantic.id, key.semantic_profile, "{name}");
            assert!(
                semantic.has_explicit_call_arguments()
                    && semantic.has_qualified_abi_header()
                    && semantic.has_library_types()
                    && semantic.has_readable_text()
                    && semantic.has_inferred_types()
                    && semantic.has_readable_structure()
                    && semantic.has_readable_declarations()
                    && semantic.has_named_types()
                    && semantic.has_exact_casts()
                    && semantic.has_struct_types()
                    && semantic.has_propagated_types()
                    && semantic.has_callee_types()
                    && semantic.has_array_types()
                    && semantic.has_cast_types()
                    && semantic.has_names()
                    && semantic.has_return_types()
                    && semantic.has_reloaded_selector(),
                "{name}"
            );
            assert_eq!(
                semantic.renders_objc_messages(),
                name == MACHO_AARCH64_SWEEP_PROFILE,
                "{name}"
            );
            assert_eq!(
                key.callee_sources,
                callees::source_digest_for_profile(key.semantic_profile)
            );
            let marked = matches!(name, ELF_X86_64_SWEEP_PROFILE | PE_X64_SWEEP_PROFILE);
            assert_eq!(
                key.discovery.as_deref(),
                marked.then_some(STUB_PADDING_DISCOVERY),
                "{name}"
            );
            // The key round-trips through a sealed plan's JSON.
            let json = serde_json::to_vec(&key)?;
            assert_eq!(serde_json::from_slice::<ProfileKey>(&json)?, key);
            assert!(ids.insert(profile_id_for(limits, &key)?), "{name}");
        }
        Ok(())
    }

    #[test]
    fn elf_aarch64_inputs_plan_their_profile() -> Result<()> {
        let code: Vec<u8> = [
            0xd538_d081_u32, // mrs x1, tpidr_el1
            0xd503_3bbf,     // dmb ish
            0xd65f_03c0,     // ret
        ]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
        let fixture = Fixture::build_with_code(183, &code);
        let key = profile(ELF_AARCH64_SWEEP_PROFILE);
        let default = fixture.prepare();
        assert_eq!(
            default.sweep_id,
            profile_id_for(DiscoveryLimits::default(), &key)?
        );
        assert!(semantic_profile_of(&key).is_readable());
        assert_eq!(
            key.ir_schema_version,
            crate::ir::AARCH64_SYSTEM_IR_SCHEMA_VERSION
        );
        let runner = SweepRunner::open(&fixture.root, &fixture.binary_id, &default.sweep_id)?;
        assert!(runner.writable);
        assert_eq!(
            run_sweep_slice(&fixture.root, &fixture.binary_id, &default.sweep_id, 8)?.pending,
            0
        );
        Ok(())
    }

    #[test]
    fn elf_x86_64_inputs_plan_their_profile() -> Result<()> {
        let fixture = Fixture::build(62);
        let key = profile(ELF_X86_64_SWEEP_PROFILE);
        let default = fixture.prepare();
        assert_eq!(
            default.sweep_id,
            profile_id_for(DiscoveryLimits::default(), &key)?
        );
        assert!(semantic_profile_of(&key).is_readable());
        assert_eq!(
            key.ir_schema_version,
            crate::ir::X86_MXCSR_IR_SCHEMA_VERSION
        );
        let runner = SweepRunner::open(&fixture.root, &fixture.binary_id, &default.sweep_id)?;
        assert!(runner.writable);
        Ok(())
    }

    /// The profile `snapshot_sweep_profile` picks for a PE header with
    /// `machine` and optional header `magic`.
    fn pe_sweep_profile(machine: u16, magic: u16) -> &'static str {
        let root = std::env::temp_dir().join(format!(
            "zword-sweep-pe-{}-{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("pe.bin");
        let mut bytes = vec![0_u8; 0x200];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[0x3c..0x40].copy_from_slice(&0x80_u32.to_le_bytes());
        bytes[0x80..0x84].copy_from_slice(b"PE\0\0");
        bytes[0x84..0x86].copy_from_slice(&machine.to_le_bytes());
        let optional: u16 = if magic == 0x20b { 240 } else { 224 };
        bytes[0x94..0x96].copy_from_slice(&optional.to_le_bytes());
        bytes[0x98..0x9a].copy_from_slice(&magic.to_le_bytes());
        fs::write(&path, &bytes).unwrap();
        let picked = snapshot_sweep_profile(&path).0;
        let _ = fs::remove_dir_all(&root);
        picked
    }

    #[test]
    fn pe_inputs_plan_the_profile_of_their_machine() {
        assert_eq!(pe_sweep_profile(0x8664, 0x20b), PE_X64_SWEEP_PROFILE);
        assert_eq!(pe_sweep_profile(0xaa64, 0x20b), PE_AARCH64_SWEEP_PROFILE);
        assert_eq!(pe_sweep_profile(0x014c, 0x10b), PE_I386_SWEEP_PROFILE);
        // A PE32 header on x64 and a PE32+ header on i386 are not selected,
        // nor is another machine.
        assert_eq!(pe_sweep_profile(0x8664, 0x10b), SWEEP_PROFILE);
        assert_eq!(pe_sweep_profile(0x014c, 0x20b), SWEEP_PROFILE);
        assert_eq!(pe_sweep_profile(0x01c4, 0x20b), SWEEP_PROFILE);
        for (name, ir_schema_version) in [
            (PE_X64_SWEEP_PROFILE, crate::ir::X86_MXCSR_IR_SCHEMA_VERSION),
            (
                PE_AARCH64_SWEEP_PROFILE,
                crate::ir::AARCH64_PE_GAPS_IR_SCHEMA_VERSION,
            ),
            (PE_I386_SWEEP_PROFILE, crate::ir::I386_ABI_IR_SCHEMA_VERSION),
            (SWEEP_PROFILE, crate::ir::NATIVE_IR_SCHEMA_VERSION),
        ] {
            let key = profile(name);
            assert_eq!(key.ir_schema_version, ir_schema_version, "{name}");
            assert_eq!(
                semantic_profile_of(&key).is_readable(),
                name != SWEEP_PROFILE,
                "{name}"
            );
        }
    }

    #[test]
    fn macho_arm64_plans_annotate_objc_messages_over_the_system_dispatcher() {
        let macho = semantic_profile_of(&profile(MACHO_AARCH64_SWEEP_PROFILE));
        let elf = semantic_profile_of(&profile(ELF_AARCH64_SWEEP_PROFILE));
        assert!(macho.renders_objc_messages() && !elf.renders_objc_messages());
        for semantic in [macho, elf] {
            assert_eq!(
                semantic_profiles::base_profile_id(semantic.id),
                semantic_profiles::AARCH64_SYSTEM_DISPATCH_PROFILE
            );
        }
    }

    #[test]
    fn new_plans_print_explicit_call_arguments() -> Result<()> {
        let fixture = Fixture::build(62);
        let current = fixture.prepare();
        let (root, binary) = (&fixture.root, &fixture.binary_id);
        assert_eq!(
            run_sweep_slice(root, binary, &current.sweep_id, 8)?.pending,
            0
        );
        let row = read_sweep_page(root, binary, &current.sweep_id, 0, 8)?
            .entries
            .into_iter()
            .find(|row| row.candidate.address == 0x1000)
            .and_then(|row| row.result)
            .context("missing sweep entry")?;
        let page = crate::decomp_store::read_decompilation_page(
            root,
            binary,
            row.address,
            row.decompilation_artifact_id
                .as_deref()
                .context("missing pseudocode")?,
            0,
            128,
        )?;
        let text = page
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("sub_1007(?)"), "{text}");
        Ok(())
    }

    /// A plan another build made is refused by name, an unsealed one
    /// too; a plan of this build's profile under another key is read but
    /// never continued.
    #[test]
    fn plans_of_another_build_are_refused_and_other_keys_are_read_only() -> Result<()> {
        let fixture = Fixture::build(62);
        let (root, binary_id) = (&fixture.root, &fixture.binary_id);
        let limits = DiscoveryLimits::default();
        let snapshot = open_snapshot(root, binary_id)?;
        let discovery = discover(&Image::open(&snapshot)?, limits);
        let plan = |key: ProfileKey| -> Result<String> {
            let id = profile_id_for(limits, &key)?;
            let directory = sweep_dir(root, binary_id, &id)?;
            for leaf in ["results", "claims"] {
                crate::store::private_directory_builder(true).create(directory.join(leaf))?;
            }
            link_sealed_plan(
                &directory,
                &directory.join("manifest.json"),
                binary_id,
                &id,
                key,
                discovery.clone(),
                false,
            )?;
            Ok(id)
        };
        let refused = |sweep_id: &str| {
            let error = sweep_progress(root, binary_id, sweep_id).unwrap_err();
            assert!(format!("{error:#}").contains(OTHER_BUILD_PLAN), "{error:#}");
            assert!(!is_current_sweep(root, binary_id, sweep_id));
        };

        let mut other_build = profile(ELF_X86_64_SWEEP_PROFILE);
        other_build.name = other_build.name.replace("+fork/", "+fork/0");
        refused(&plan(other_build)?);

        let unsealed = format!("{:064x}", 1);
        let directory = sweep_dir(root, binary_id, &unsealed)?;
        crate::store::private_directory_builder(true).create(&directory)?;
        publish_json(
            &directory.join("manifest.json"),
            &serde_json::json!({ "binary_id": binary_id, "sweep_id": unsealed }),
            MAX_MANIFEST_BYTES,
        )?;
        refused(&unsealed);

        let mut other_key = profile(ELF_X86_64_SWEEP_PROFILE);
        other_key.semantic_profile =
            semantic_profiles::without_reloaded_selector(semantic_profile_of(&other_key)).id;
        let other_key = plan(other_key)?;
        assert_eq!(sweep_progress(root, binary_id, &other_key)?.pending, 2);
        let error = run_sweep_slice(root, binary_id, &other_key, 1).unwrap_err();
        assert!(error.to_string().contains("planned under another key"));

        let current = fixture.prepare();
        assert_ne!(current.sweep_id, other_key);
        assert_eq!(
            run_sweep_slice(root, binary_id, &current.sweep_id, 2)?.pending,
            0
        );
        Ok(())
    }

    /// Every file of a sealed plan is covered by a digest. The fixture's
    /// plan is small enough to flip one bit in every byte of both files.
    #[test]
    fn sealed_plan_detects_every_single_bit_change() {
        let fixture = Fixture::build(62);
        let initial = fixture.prepare();
        let (root, binary_id, sweep_id) = (&fixture.root, &fixture.binary_id, &initial.sweep_id);
        let directory = sweep_dir(root, binary_id, sweep_id).unwrap();
        let read = || -> Result<String> {
            let page = read_sweep_page(root, binary_id, sweep_id, 0, 2)?;
            let ranges = read_sweep_ranges(root, binary_id, sweep_id, 0, 2)?;
            let progress = sweep_progress(root, binary_id, sweep_id)?;
            let addresses = SweepRunner::open(root, binary_id, sweep_id)?.addresses;
            Ok(serde_json::to_string(&(page, ranges, progress, addresses))?)
        };
        let intact = read().unwrap();
        // The entry at 0x1000 calls 0x1007; 0x1006 is one INT3 of padding.
        assert!(intact.contains("\"address\":4096") && intact.contains("\"address\":4103"));
        assert!(intact.contains("\"start\":4102,\"end\":4103"));

        let mut files = Vec::new();
        for entry in fs::read_dir(&directory).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if name == "manifest.json" || name.starts_with("inventory-") {
                files.push(path);
            }
        }
        assert_eq!(
            files.len(),
            2,
            "a sealed plan is a manifest and an inventory"
        );
        let mut flips = 0;
        for path in &files {
            let original = fs::read(path).unwrap();
            assert!(!original.is_empty());
            for offset in 0..original.len() {
                let mut damaged = original.clone();
                damaged[offset] ^= 1 << (offset % 8);
                fs::write(path, &damaged).unwrap();
                assert!(
                    read().is_err(),
                    "bit {} of byte {offset} of {} was not verified",
                    offset % 8,
                    path.display()
                );
                flips += 1;
            }
            // A longer or shorter file is not the sealed one either.
            for length in [original.len() - 1, original.len() + 1] {
                let mut damaged = original.clone();
                damaged.resize(length, b'0');
                fs::write(path, &damaged).unwrap();
                assert!(read().is_err(), "length {length} of {}", path.display());
            }
            fs::write(path, &original).unwrap();
            assert_eq!(read().unwrap(), intact);
        }
        assert!(flips > 500, "only {flips} bytes were covered");
    }

    #[test]
    fn sealed_plan_pages_a_chunked_inventory() {
        // 1,300 candidates span three candidate chunks of 512, and 5,000
        // ranges span two range chunks of 4,096. Every page boundary case
        // is compared with the vectors the inventory was written from.
        let fixture = Fixture::build(62);
        let directory = fixture.root.join("inventory");
        fs::create_dir(&directory).unwrap();
        let candidates: Vec<_> = (0..1300_u64)
            .map(|index| FunctionCandidate {
                address: 0x1000 + index * 16,
                arm_mode: (index % 3 == 1).then_some(ArmMode::Thumb),
                code_architecture: None,
                name: (index % 7 == 0).then(|| format!("function_{index}")),
                confidence: crate::discovery::CandidateConfidence::Inferred,
                evidence: vec![crate::discovery::CandidateEvidence::DirectCall { source: index }],
                extent: None,
            })
            .collect();
        let ranges: Vec<_> = (0..5000_u64)
            .map(|index| ExecutableRange {
                start: index * 32,
                end: index * 32 + 1 + index % 5,
            })
            .collect();
        let index = inventory::write(
            &directory,
            &candidates,
            &ranges,
            &directory.join("staging.tmp"),
        )
        .unwrap();
        index.validate(MAX_CANDIDATES).unwrap();
        assert_eq!(index.candidate_count, 1300);
        assert_eq!(index.range_count, 5000);
        // Ranges are 1, 2, 3, 4, 5 bytes long in turn: 1,000 of each.
        assert_eq!(index.unexplored_bytes, 1000 * (1 + 2 + 3 + 4 + 5));
        for range in [0..0, 0..1, 511..513, 1023..1025, 1299..1300, 0..1300] {
            assert_eq!(
                index
                    .candidates(&fixture.root, &directory, range.clone())
                    .unwrap(),
                candidates[range.clone()]
            );
            let expected: Vec<_> = candidates[range.clone()]
                .iter()
                .map(|row| (row.address, row.arm_mode))
                .collect();
            assert_eq!(
                index.addresses(&fixture.root, &directory, range).unwrap(),
                expected
            );
        }
        for range in [0..0, 4095..4097, 4999..5000, 0..5000] {
            assert_eq!(
                index
                    .ranges(&fixture.root, &directory, range.clone())
                    .unwrap(),
                ranges[range]
            );
        }
        assert!(
            index
                .candidates(&fixture.root, &directory, 1299..1301)
                .is_err()
        );
        assert!(index.ranges(&fixture.root, &directory, 5000..5001).is_err());
        assert!(index.validate(1299).is_err());
    }

    #[test]
    fn concurrent_slices_publish_one_result_per_candidate() {
        let fixture = Fixture::build(62);
        let initial = fixture.prepare();
        let (root, binary_id, sweep_id) = (&fixture.root, &fixture.binary_id, &initial.sweep_id);
        let runner = SweepRunner::open(root, binary_id, sweep_id).unwrap();
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let run = || {
                barrier.wait();
                runner
                    .run(1, || Image::open(&open_snapshot(root, binary_id)?))
                    .unwrap()
            };
            let first = scope.spawn(run);
            assert_eq!(run().processed_this_call, Some(1));
            assert_eq!(first.join().unwrap().processed_this_call, Some(1));
        });
        let progress = sweep_progress(root, binary_id, sweep_id).unwrap();
        assert_eq!(progress.pending, 0);
        assert_eq!(progress.complete + progress.partial, 2);
    }

    #[test]
    fn a_claim_chunk_held_exclusively_elsewhere_blocks_its_candidates() {
        let fixture = Fixture::build(62);
        let initial = fixture.prepare();
        let (root, binary_id, sweep_id) = (&fixture.root, &fixture.binary_id, &initial.sweep_id);
        let directory = sweep_dir(root, binary_id, sweep_id).unwrap();
        let chunk = open_lock(&directory.join("claims/chunk-0.lock")).unwrap();
        chunk.lock().unwrap();
        let runner = SweepRunner::open(root, binary_id, sweep_id).unwrap();
        let blocked = runner
            .run(2, || panic!("no candidate of a held chunk is claimed"))
            .unwrap();
        assert_eq!(blocked.processed_this_call, Some(0));
        assert_eq!(blocked.pending, 2);
        // A claim file of its own does not make a candidate claimable.
        assert!(!directory.join("claims/0.lock").exists());
        // Closed alone, a child another test starts could still hold it.
        chunk.unlock().unwrap();
        drop(chunk);
        let done = runner
            .run(2, || Image::open(&open_snapshot(root, binary_id)?))
            .unwrap();
        assert_eq!(done.processed_this_call, Some(2));
        assert_eq!(done.pending, 0);
        assert!(!directory.join("claims/chunk-0.lock").exists());
    }

    #[test]
    fn local_reservations_skip_disk_claims_and_release_on_failed_work() -> Result<()> {
        let fixture = Fixture::build(62);
        let initial = fixture.prepare();
        let runner = SweepRunner::open(&fixture.root, &fixture.binary_id, &initial.sweep_id)?;
        let snapshot = open_snapshot(&fixture.root, &fixture.binary_id)?;
        let claims = runner.directory.join("claims");
        let reservation = runner.reserve_range(&mut 0, 2, &[None, None], 1);
        assert_eq!(reservation[0].index, 0);

        let progress = runner.run_with_snapshot(1, &snapshot)?;
        assert_eq!(progress.processed_this_call, Some(1));
        assert_eq!(progress.pending, 1);
        assert!(!claims.join("0.lock").exists());
        // The disk claim of the published candidate is removed with its row.
        assert!(!claims.join("1.lock").exists());
        assert!(
            read_sweep_page(&fixture.root, &fixture.binary_id, &initial.sweep_id, 1, 1)?.entries[0]
                .result
                .is_some()
        );
        drop(reservation);

        assert!(
            runner
                .run(1, || anyhow::bail!("fixture image open failed"))
                .is_err()
        );
        // The failed slice held candidate 0 in an exclusive chunk, without
        // a file of its own, and released the chunk with it unpublished.
        assert!(!claims.join("0.lock").exists());
        assert!(claims.join("chunk-0.lock").is_file());
        let chunk = open_lock(&claims.join("chunk-0.lock"))?;
        assert!(chunk.try_lock().is_ok());
        chunk.unlock()?;
        drop(chunk);
        let progress = runner.run_with_snapshot(1, &snapshot)?;
        assert_eq!(progress.processed_this_call, Some(1));
        assert_eq!(progress.pending, 0);
        // Every candidate of the chunk is published: no claim file is left.
        assert!(!claims.join("chunk-0.lock").exists());
        assert!(!claims.join("0.lock").exists());
        Ok(())
    }

    #[test]
    fn publishes_multiple_claims_as_one_batch_and_releases_failed_attempts() {
        let fixture = Fixture::build(62);
        let prepared = fixture.prepare();
        let (root, binary_id, sweep_id) = (&fixture.root, &fixture.binary_id, &prepared.sweep_id);
        let runner = SweepRunner::open(root, binary_id, sweep_id).unwrap();
        let directory = sweep_dir(root, binary_id, sweep_id)
            .unwrap()
            .join("results");
        assert!(
            runner
                .run(2, || anyhow::bail!("fixture image open failed"))
                .is_err()
        );
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 0);
        assert_eq!(runner.progress().unwrap().pending, 2);
        let progress = runner
            .run(2, || Image::open(&open_snapshot(root, binary_id)?))
            .unwrap();
        assert_eq!(progress.processed_this_call, Some(2));
        assert_eq!(progress.pending, 0);
        let files = fs::read_dir(&directory)
            .unwrap()
            .collect::<std::io::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(files.len(), 1);
        // A sealed-plan sweep stores its batch as compact rows, deflated.
        assert_eq!(files[0].path().extension().unwrap(), "cbatch");
        for offset in 0..2 {
            let page = read_sweep_page(root, binary_id, sweep_id, offset, 1).unwrap();
            assert!(
                page.entries[0]
                    .result
                    .as_ref()
                    .unwrap()
                    .decompilation_artifact_id
                    .is_some()
            );
        }
        let (progress, pins) = pinned_graphs(root, binary_id, sweep_id).unwrap();
        assert_eq!(pins.len(), 2);
        assert!(pins[0].address < pins[1].address);
        assert_eq!(progress.pending, 0);
    }

    #[test]
    fn failed_semantic_publication_preserves_the_graph_pin() -> Result<()> {
        let reference = Fixture::build(62);
        let initial = reference.prepare();
        run_sweep_slice(&reference.root, &reference.binary_id, &initial.sweep_id, 1)?;
        let reference_page = read_sweep_page(
            &reference.root,
            &reference.binary_id,
            &initial.sweep_id,
            0,
            1,
        )?;
        let expected = reference_page.entries[0].result.as_ref().unwrap();
        let graph_id = expected.graph_artifact_id.as_deref().unwrap();
        let semantic_id = expected.decompilation_artifact_id.as_deref().unwrap();

        let fixture = Fixture::build(62);
        let plan = fixture.prepare();
        let directory =
            crate::store::function_dir(&fixture.root, &fixture.binary_id, expected.address)?;
        crate::store::private_directory_builder(true).create(&directory)?;
        let collision = directory.join(format!("decompilation-{semantic_id}.pack"));
        let mut collision_file = crate::store::private_file_options().open(&collision)?;
        collision_file.write_all(b"damaged pack")?;
        drop(collision_file);

        let progress = run_sweep_slice(&fixture.root, &fixture.binary_id, &plan.sweep_id, 1)?;
        assert_eq!(progress.failed, 1);
        let page = read_sweep_page(&fixture.root, &fixture.binary_id, &plan.sweep_id, 0, 1)?;
        let failed = page.entries[0].result.as_ref().unwrap();
        assert_eq!(failed.status, SweepResultStatus::Failed);
        assert_eq!(failed.graph_status, expected.graph_status);
        assert_eq!(failed.graph_artifact_id.as_deref(), Some(graph_id));
        assert!(failed.decompilation_artifact_id.is_none());
        let first_error = failed.error.as_deref().context("failed row has no error")?;
        assert!(
            first_error.contains("semantic pack footer is truncated"),
            "unexpected semantic publication failure: {first_error}"
        );
        let graph = crate::store::read_function_page_artifact(
            &fixture.root,
            &fixture.binary_id,
            failed.address,
            0,
            1,
            Some(graph_id),
        )?;
        assert_eq!(graph.artifact_id, graph_id);
        assert!(
            cached_decompilation_for_schema(
                &fixture.root,
                &fixture.binary_id,
                failed.address,
                graph_id,
                crate::ir::IR_SCHEMA_VERSION,
            )?
            .is_none()
        );

        fs::remove_file(collision)?;
        let image = Image::open(&open_snapshot(&fixture.root, &fixture.binary_id)?)?;
        let runner = SweepRunner::open(&fixture.root, &fixture.binary_id, &plan.sweep_id)?;
        let outcome = analyze_candidate(
            &runner.context,
            &image,
            0,
            (failed.address, None),
            &|| false,
            None,
            None,
            None,
        );
        let CandidateOutcome::Row(retried) = outcome else {
            anyhow::bail!("the repaired candidate must produce a result row");
        };
        assert_eq!(
            retried.status, expected.status,
            "initial error: {:?}; retry error: {:?}",
            failed.error, retried.error
        );
        assert_eq!(
            retried.decompilation_artifact_id.as_deref(),
            Some(semantic_id)
        );
        Ok(())
    }

    /// A result must not pin a pack whose name may not be durable. A batch
    /// container's writer syncs the container before linking its name, and
    /// may be killed before it syncs the directory. Publishing a pack file
    /// syncs the function directory only, so a result that pairs a new pack
    /// file with a graph reused from a container must sync the container
    /// directory as well.
    #[test]
    fn a_pack_file_result_syncs_the_container_of_a_graph_it_reuses() -> Result<()> {
        let fixture = Fixture::build(62);
        let plan = fixture.prepare();
        let image = Image::open(&open_snapshot(&fixture.root, &fixture.binary_id)?)?;
        let runner = SweepRunner::open(&fixture.root, &fixture.binary_id, &plan.sweep_id)?;
        let candidate = runner.addresses[0];

        // A container that holds the candidate's graph and no decompilation.
        let mut packs = StagedPacks::new();
        let staged = analyze_candidate(
            &runner.context,
            &image,
            0,
            candidate,
            &|| false,
            Some(&mut packs),
            None,
            None,
        );
        let CandidateOutcome::Row(staged) = staged else {
            anyhow::bail!("the candidate must produce a result row");
        };
        assert_eq!(packs.len(), 2);
        let mut container = batch_pack::BatchWriter::new(&fixture.root, &fixture.binary_id)?;
        for pack in packs {
            if pack.kind() == batch_pack::Kind::Graph {
                container.append(pack)?;
            }
        }
        container.commit()?.context("the graph container")?;
        drop(container);
        let containers = batch_pack::directory(&fixture.root, &fixture.binary_id)?;

        // The same candidate in the pack-file layout: the graph is reused
        // from the container and the decompilation becomes a pack file.
        crate::store::SYNCED_DIRECTORIES.with(|recorded| *recorded.borrow_mut() = Some(Vec::new()));
        let outcome = analyze_candidate(
            &runner.context,
            &image,
            0,
            candidate,
            &|| false,
            None,
            None,
            None,
        );
        let synced = crate::store::SYNCED_DIRECTORIES
            .with(|recorded| recorded.borrow_mut().take())
            .context("recorded directory syncs")?;
        let CandidateOutcome::Row(row) = outcome else {
            anyhow::bail!("the candidate must produce a result row");
        };
        assert_eq!(row.graph_artifact_id, staged.graph_artifact_id);
        assert_eq!(
            row.decompilation_artifact_id,
            staged.decompilation_artifact_id
        );
        let function = function_dir(&fixture.root, &fixture.binary_id, candidate.0)?;
        let graph = row.graph_artifact_id.as_deref().context("graph pin")?;
        let semantic = row
            .decompilation_artifact_id
            .as_deref()
            .context("semantic pin")?;
        assert!(!function.join(format!("manifest-{graph}.pack")).exists());
        assert!(
            function
                .join(format!("decompilation-{semantic}.pack"))
                .is_file()
        );
        assert!(
            synced.contains(&containers),
            "the container directory was not synced: {synced:?}"
        );
        Ok(())
    }

    #[test]
    fn function_lookup_does_not_read_unrequested_result_batches() -> Result<()> {
        let fixture = Fixture::build(62);
        let sweep_id = fixture.prepare().sweep_id;
        let root = &fixture.root;
        let binary_id = &fixture.binary_id;
        let results = sweep_dir(root, binary_id, &sweep_id)?.join("results");

        let first = run_sweep_slice(root, binary_id, &sweep_id, 1)?;
        assert_eq!(first.pending, 1);
        let first_batch = fs::read_dir(&results)?.next().unwrap()?.path();
        let done = run_sweep_slice(root, binary_id, &sweep_id, 1)?;
        assert_eq!(done.pending, 0);
        let batches = fs::read_dir(&results)?.collect::<std::io::Result<Vec<_>>>()?;
        assert_eq!(batches.len(), 2);
        let second_batch = batches
            .into_iter()
            .map(|entry| entry.path())
            .find(|path| *path != first_batch)
            .unwrap();
        fs::write(second_batch, b"damaged result batch")?;

        let page = |offset| {
            crate::lookup::find_functions(
                root,
                binary_id,
                &sweep_id,
                &crate::lookup::FunctionQuery::default(),
                offset,
                1,
                1,
            )
        };
        let first_page = page(0)?;
        assert_eq!(first_page.total, 2);
        assert_eq!(first_page.sweep.pending, 0);
        assert_eq!(first_page.functions[0].address, 0x1000);
        assert!(first_page.functions[0].graph_artifact_id.is_some());
        assert_eq!(
            crate::catalog::best_native_sweep(root, binary_id)?.as_deref(),
            Some(sweep_id.as_str()),
        );
        assert!(page(1).is_err());
        assert!(sweep_progress(root, binary_id, &sweep_id).is_err());
        Ok(())
    }

    #[test]
    fn preserves_unsupported_coverage_and_checks_bounds() {
        // EM_S390: an architecture zword does not decode.
        let fixture = Fixture::build(22);
        let initial = fixture.prepare();
        let (root, binary_id, sweep_id) = (&fixture.root, &fixture.binary_id, &initial.sweep_id);
        assert_eq!(initial.status, SweepStatus::Unsupported);
        assert_eq!(initial.unexplored_bytes, 8);
        assert_eq!(
            run_sweep_slice(root, binary_id, sweep_id, 1)
                .unwrap()
                .status,
            SweepStatus::Unsupported
        );
        assert!(run_sweep_slice(root, binary_id, sweep_id, 0).is_err());
        assert!(read_sweep_page(root, binary_id, sweep_id, 1, 1).is_err());
        assert!(sweep_progress(root, "../invalid", sweep_id).is_err());
    }
}
