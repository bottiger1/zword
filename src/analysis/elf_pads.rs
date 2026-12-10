//! Landing pads of an x86-64 ELF function: code of the function that only
//! the unwinder enters, while an exception passes through one of its calls.
//!
//! The call-site tables of the function's unwind rows (its own and those of
//! its cold parts, [`crate::elf_cold_parts`]) state every landing pad and
//! the calls it covers ([`crate::lsda`]). No ordinary edge reaches a pad, so
//! the ordinary traversal never decodes one. Each pad is decoded here as a
//! detached entry, as the continuations of a PE function are
//! (`pe_seh`): its blocks follow the ordinary ones in the graph and do not
//! feed the ordinary control flow. The decompiler renders each pad as a
//! routine of its own after the function's body
//! (`decompile::pe_catch::elf_sections`).
//!
//! The function's own status is that of its ordinary traversal: the pads
//! add code that was not shown before and take nothing from the body. The
//! warnings of the detached traversal carry [`LANDING_PAD_WARNING_PREFIX`].

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU64;

use anyhow::Result;

use super::{
    AnalysisProfile, AnalysisStatus, CodeSource, ExceptionCallSite, ExceptionClause,
    ExceptionCleanup, ExceptionCleanupEvidence, FunctionGraph, Image, InstructionSet, Limits,
    NoReturnRules, StackArguments, analyze_seeded, hex, noreturn_calls, push_warning, resume_calls,
};

/// Starts a warning of the detached traversal of a function's landing
/// pads: the rest is the warning the traversal gave.
pub(crate) const LANDING_PAD_WARNING_PREFIX: &str = "landing pad: ";

/// The warning, after [`LANDING_PAD_WARNING_PREFIX`], that call-site rows
/// past the first [`MAX_PAD_ROWS`] were left out: their landing pads are
/// not in the graph.
pub(crate) const ROWS_LEFT_OUT_WARNING: &str = "call-site rows past the first ";

/// Call-site rows with a landing pad kept for one function. The pads of
/// the rows past this bound are not decoded, and the evidence says so.
pub(crate) const MAX_PAD_ROWS: usize = 1024;

/// The code a function's landing pads may run in: its own unwind row and
/// those of its cold parts, outside every instruction the ordinary
/// traversal decoded.
struct PadSource<'a> {
    image: &'a Image,
    /// Ranges by start, with their exclusive ends.
    ranges: BTreeMap<u64, u64>,
    ordinary: BTreeMap<u64, u64>,
}

impl PadSource<'_> {
    fn range_end(&self, address: u64) -> Option<u64> {
        let (_, &end) = self.ranges.range(..=address).next_back()?;
        (address < end).then_some(end)
    }
}

impl CodeSource for PadSource<'_> {
    fn is_executable_address(&self, address: u64) -> bool {
        self.range_end(address).is_some()
            && !self
                .ordinary
                .range(..=address)
                .next_back()
                .is_some_and(|(_, end)| address < *end)
            && self.image.is_executable_address(address)
    }

    fn read_code(&self, address: u64, max_len: usize) -> Result<Vec<u8>> {
        let end = self
            .decode_window_end(address)
            .ok_or_else(|| anyhow::anyhow!("landing pad read leaves its function"))?;
        let available = end.saturating_sub(address);
        anyhow::ensure!(available > 0, "landing pad read leaves its function");
        self.image
            .read_code(address, available.min(max_len as u64) as usize)
    }

    fn already_decoded(&self, address: u64) -> bool {
        self.ordinary.contains_key(&address)
    }

    fn decode_window_end(&self, address: u64) -> Option<u64> {
        let end = self.range_end(address)?;
        Some(
            self.ordinary
                .range(address..)
                .next()
                .map_or(end, |(&start, _)| start.min(end)),
        )
    }
}

/// Bytes of one prefixed warning, within the store's bound on a warning.
const MAX_WARNING_BYTES: usize = 500;

/// A warning of the detached traversal under [`LANDING_PAD_WARNING_PREFIX`].
fn prefixed(warning: &str) -> String {
    let mut text = format!("{LANDING_PAD_WARNING_PREFIX}{warning}");
    if text.len() > MAX_WARNING_BYTES {
        let mut end = MAX_WARNING_BYTES;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

/// The action chain of a row's action in `table`, with the type each catch
/// names; empty for a cleanup row or a chain that cannot be read. Rows
/// that share a table and action share the chain, decoded once in `seen`.
fn clauses(
    image: &Image,
    table: &crate::lsda::CallSiteTable,
    action: u64,
    seen: &mut BTreeMap<(u64, u64), Vec<ExceptionClause>>,
) -> Vec<ExceptionClause> {
    if action == 0 {
        return Vec::new();
    }
    seen.entry((table.address, action))
        .or_insert_with(|| {
            let read = |address: u64, length: usize| {
                image
                    .read_mapped_prefix(address, length)
                    .ok()
                    .map(|mapped| mapped.bytes)
            };
            let Some(chain) = crate::lsda::clauses(table, action, &read) else {
                return Vec::new();
            };
            chain
                .into_iter()
                .map(|clause| match clause {
                    crate::lsda::Clause::Cleanup => ExceptionClause {
                        filter: 0,
                        catch_all: false,
                        type_info: None,
                        type_name: None,
                    },
                    crate::lsda::Clause::Specification { filter } => ExceptionClause {
                        filter,
                        catch_all: false,
                        type_info: None,
                        type_name: None,
                    },
                    crate::lsda::Clause::Catch { filter, entry } => {
                        let (type_info, type_name) = match entry {
                            Some(crate::lsda::Entry::Any) | None => (None, None),
                            Some(entry) => image.elf_x64_type_info(entry),
                        };
                        ExceptionClause {
                            filter,
                            catch_all: entry == Some(crate::lsda::Entry::Any),
                            type_info,
                            type_name: type_name
                                .filter(|name| name.len() <= crate::lsda::MAX_TYPE_NAME_BYTES),
                        }
                    }
                })
                .collect()
        })
        .clone()
}

/// Add the landing pads of the x86-64 ELF function `graph` as detached
/// blocks with their evidence. A function that is itself a cold part, or
/// that has no landing pad, is left as it is.
pub(super) fn append(image: &Image, graph: &mut FunctionGraph, profile: AnalysisProfile) {
    if graph.exception_cleanup.is_some() {
        return;
    }
    let entry = graph.entry;
    let facts = image.unwind_facts();
    if facts.cold_parts.contains_key(&entry) || facts.fragments.contains_key(&entry) {
        return;
    }
    let Some(&code_end) = facts.ranges.get(&entry) else {
        return;
    };
    let tables = image.elf_x64_call_site_tables();
    // A part attributed by a jump found in the bytes is the function's
    // only when its ordinary graph enters the part: such a jump may lie
    // inside another instruction. A landing pad states its boundary.
    let entered: Vec<u64> = graph
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .flat_map(|record| std::iter::once(record.address).chain(record.successors.iter().copied()))
        .collect();
    let owners = image.elf_x64_cold_owners();
    let parts: Vec<(u64, u64)> = crate::elf_cold_parts::parts_of(image, entry)
        .into_iter()
        .filter(|&(start, end)| {
            owners.get(&start).is_some_and(|cold| cold.from_landing_pad)
                || entered.iter().any(|address| (start..end).contains(address))
        })
        .collect();
    let owned: Vec<&crate::lsda::CallSiteTable> = std::iter::once(entry)
        .chain(parts.iter().map(|&(start, _)| start))
        .filter_map(|start| tables.get(&start))
        .collect();
    let Some(first) = owned.first() else {
        return;
    };
    let mut status = AnalysisStatus::Complete;
    let mut call_sites = Vec::new();
    let mut chains = BTreeMap::new();
    'tables: for table in &owned {
        for (row, &(offset, length)) in table.rows.iter().zip(&table.row_bytes) {
            if row.landing_pad.is_none() {
                continue;
            }
            if call_sites.len() == MAX_PAD_ROWS {
                status = AnalysisStatus::Partial;
                push_warning(
                    &mut graph.warnings,
                    format!(
                        "{LANDING_PAD_WARNING_PREFIX}{ROWS_LEFT_OUT_WARNING}{MAX_PAD_ROWS} with a landing pad are not decoded"
                    ),
                );
                break 'tables;
            }
            let address = table.address.saturating_add(offset as u64);
            let bytes = image
                .read_mapped_prefix(address, length.max(1))
                .map(|mapped| hex(&mapped.bytes))
                .unwrap_or_default();
            call_sites.push(ExceptionCallSite {
                protected_start: row.start,
                protected_end: row.end,
                landing_pad: row.landing_pad,
                action: NonZeroU64::new(row.action),
                file_offset: table.file_offset.saturating_add(offset as u64),
                bytes,
                clauses: clauses(image, table, row.action, &mut chains),
                table: (table.address != first.address).then_some(table.address),
            });
        }
    }
    if call_sites.is_empty() {
        return;
    }
    let descriptor_bytes = image
        .read_mapped_prefix(first.address, 8)
        .ok()
        .filter(|mapped| mapped.bytes.len() == 8)
        .map(|mapped| hex(&mapped.bytes))
        .unwrap_or_else(|| "0".repeat(16));
    let mut evidence = ExceptionCleanupEvidence {
        ordinary_block_count: graph.blocks.len(),
        code_end,
        descriptor_file_offset: first.file_offset,
        descriptor_bytes,
        lsda_address: Some(first.address),
        lsda_file_offset: Some(first.file_offset),
        macho_lsda_type_table: None,
        pe_scope_table: None,
        go_recovery: None,
        call_sites,
        status,
        call_targets: Vec::new(),
        stack_arguments: Vec::new(),
    };

    let mut ranges: BTreeMap<u64, u64> = parts.into_iter().collect();
    ranges.insert(entry, code_end);
    let source = PadSource {
        image,
        ranges,
        ordinary: graph
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .map(|record| {
                (
                    record.address,
                    record.address.saturating_add(u64::from(record.size)),
                )
            })
            .collect(),
    };
    let pending: Vec<u64> = evidence
        .call_sites
        .iter()
        .filter_map(|row| row.landing_pad)
        .filter(|&pad| !source.already_decoded(pad))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut blocks = Vec::new();
    if let Some((&first, extra)) = pending.split_first() {
        let budget = Limits {
            max_instructions: graph
                .limits
                .max_instructions
                .saturating_sub(graph.instruction_count),
            max_blocks: graph.limits.max_blocks.saturating_sub(graph.blocks.len()),
        };
        if budget.max_instructions == 0 || budget.max_blocks < pending.len() {
            evidence.status = AnalysisStatus::Partial;
            push_warning(
                &mut graph.warnings,
                format!(
                    "{LANDING_PAD_WARNING_PREFIX}the landing pads exceed the remaining graph limits"
                ),
            );
        } else {
            let decode = |stops: &BTreeMap<u64, String>| {
                analyze_seeded(
                    &source,
                    first,
                    extra,
                    budget,
                    InstructionSet::X86,
                    &[],
                    stops,
                    None,
                    profile,
                )
            };
            match decode(&BTreeMap::new()) {
                Ok(initial) => {
                    let stops: BTreeMap<u64, String> =
                        resume_calls(image, &initial, InstructionSet::X86)
                            .into_iter()
                            .chain(noreturn_calls(
                                image,
                                &initial,
                                InstructionSet::X86,
                                NoReturnRules::shallow(1),
                            ))
                            .collect();
                    let detached = if stops.is_empty() {
                        initial
                    } else {
                        decode(&stops).unwrap_or(initial)
                    };
                    if detached.status == AnalysisStatus::Partial {
                        evidence.status = AnalysisStatus::Partial;
                    }
                    evidence.call_targets = detached.call_targets;
                    if evidence.call_targets.len() > crate::store::MAX_CALL_TARGETS {
                        evidence.status = AnalysisStatus::Partial;
                        evidence
                            .call_targets
                            .truncate(crate::store::MAX_CALL_TARGETS);
                    }
                    for warning in detached.warnings {
                        push_warning(&mut graph.warnings, prefixed(&warning));
                    }
                    graph.instruction_count += detached.instruction_count;
                    blocks = detached.blocks;
                }
                Err(error) => {
                    evidence.status = AnalysisStatus::Partial;
                    push_warning(
                        &mut graph.warnings,
                        format!("{LANDING_PAD_WARNING_PREFIX}traversal failed: {error}"),
                    );
                }
            }
        }
    }
    // What the unwinder adds to the stack pointer at each protected call
    // before it enters the call's landing pad.
    let protected: Vec<(u64, u64)> = evidence
        .call_sites
        .iter()
        .filter(|row| row.landing_pad.is_some())
        .map(|row| (row.protected_start, row.protected_end))
        .collect();
    let calls: BTreeMap<u64, u64> = graph
        .blocks
        .iter()
        .chain(&blocks)
        .flat_map(|block| &block.instructions)
        .filter(|record| {
            matches!(record.flow.as_str(), "call" | "indirect_call")
                && protected
                    .iter()
                    .any(|&(start, end)| (start..end).contains(&record.address))
        })
        .map(|record| (record.address, u64::from(record.size)))
        .collect();
    evidence.stack_arguments = calls
        .into_iter()
        .filter_map(|(call, size)| {
            let bytes = facts.args_size_at(call, size);
            (bytes != Some(0)).then_some(StackArguments { call, bytes })
        })
        .collect();
    graph.exception_cleanup = Some(Box::new(ExceptionCleanup { evidence, blocks }));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Image {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/elf_resume/resume.so");
        Image::open(&path).unwrap()
    }

    /// Each function of `tests/fixtures/elf_resume` with a cleanup has its
    /// landing pad decoded after its ordinary blocks, up to the call to the
    /// routine that resumes unwinding, which does not return.
    #[test]
    fn landing_pads_are_detached_entries_of_their_function() {
        let image = fixture();
        let tables = image.elf_x64_call_site_tables();
        assert!(tables.len() >= 10, "{}", tables.len());
        let limits = Limits {
            max_instructions: 512,
            max_blocks: 64,
        };
        for (&owner, table) in tables {
            let pads: BTreeSet<u64> = table
                .rows
                .iter()
                .filter_map(|row| row.landing_pad)
                .collect();
            if pads.is_empty() {
                continue;
            }
            let graph = super::super::analyze_function(&image, owner, limits).unwrap();
            let cleanup = graph.exception_cleanup.as_deref().unwrap();
            let evidence = &cleanup.evidence;
            assert_eq!(evidence.ordinary_block_count, graph.blocks.len());
            assert_eq!(evidence.lsda_address, Some(table.address));
            assert_eq!(
                evidence.status,
                AnalysisStatus::Complete,
                "{:?}",
                graph.warnings
            );
            for pad in pads {
                let block = cleanup
                    .blocks
                    .iter()
                    .find(|block| block.start == pad)
                    .unwrap_or_else(|| panic!("no detached block at 0x{pad:x}"));
                assert!(!block.instructions.is_empty());
            }
            // Every pad path ends: no detached block falls into the next.
            for record in cleanup.blocks.iter().flat_map(|block| &block.instructions) {
                if record.flow == "call" && record.successors.is_empty() {
                    assert!(
                        graph
                            .warnings
                            .iter()
                            .any(|warning| warning.starts_with(&format!(
                                "{LANDING_PAD_WARNING_PREFIX}noreturn: call at 0x{:x}",
                                record.address
                            ))),
                        "{:?}",
                        graph.warnings
                    );
                }
            }
            assert_eq!(
                graph.instruction_count,
                graph
                    .blocks
                    .iter()
                    .chain(&cleanup.blocks)
                    .map(|block| block.instructions.len())
                    .sum::<usize>()
            );
        }
    }

    /// `tests/fixtures/elf_big_lsda/big.so`: a function with more call-site
    /// rows than are kept has the rest left out, and says so.
    #[test]
    fn rows_past_the_bound_are_left_out_and_reported() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/elf_big_lsda/big.so");
        let image = Image::open(&path).unwrap();
        let (&owner, _) = image
            .elf_x64_call_site_tables()
            .iter()
            .max_by_key(|(_, table)| table.rows.len())
            .unwrap();
        let graph = super::super::analyze_function(
            &image,
            owner,
            Limits {
                max_instructions: 65536,
                max_blocks: 16384,
            },
        )
        .unwrap();
        let cleanup = graph.exception_cleanup.as_deref().unwrap();
        assert_eq!(cleanup.evidence.call_sites.len(), MAX_PAD_ROWS);
        assert_eq!(cleanup.evidence.status, AnalysisStatus::Partial);
        assert!(
            graph
                .warnings
                .iter()
                .any(|warning| warning.contains("call-site rows past the first")),
            "{:?}",
            graph.warnings
        );
    }

    /// A catch's pad has its action recorded.
    #[test]
    fn a_catch_pad_keeps_its_action() {
        let image = fixture();
        let found = image
            .elf_x64_call_site_tables()
            .keys()
            .filter_map(|&owner| {
                let graph = super::super::analyze_function(
                    &image,
                    owner,
                    Limits {
                        max_instructions: 512,
                        max_blocks: 64,
                    },
                )
                .ok()?;
                let cleanup = graph.exception_cleanup?;
                Some(
                    cleanup
                        .evidence
                        .call_sites
                        .iter()
                        .any(|row| row.action.is_some()),
                )
            })
            .filter(|&catches| catches)
            .count();
        assert_eq!(found, 1);
    }
}
