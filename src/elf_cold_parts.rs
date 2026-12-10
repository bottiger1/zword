//! The function each cold part of an x86-64 ELF image belongs to.
//!
//! A compiler that moves the unlikely blocks of a function (error paths and
//! the cleanups that run while an exception unwinds through it) into a part
//! of their own gives that part a frame description entry of its own whose
//! first rules, or whose CIE's initial instructions, already describe the
//! function's frame ([`crate::unwind_fragments`]: `fragments`,
//! `cold_parts`). The part is entered
//! only from its function, by direct jumps: from the function's body or
//! from one of its landing pads.
//!
//! The owner of a part is the one other row of the unwind table that
//! enters it: by a direct jump found by its bytes (`jmp rel32` and `jcc
//! rel32`) inside the row, or by a landing pad of the row's call-site table
//! ([`crate::lsda`]) that lies in the part or jumps into it within its first
//! instructions. A part that two rows enter has no owner here. Whether the
//! owner's own graph reaches the part is for the caller to check
//! ([`crate::decompile::callee_reads`]); a part it does not reach is
//! attributed only by a landing pad, which states an instruction boundary.

use std::collections::{BTreeMap, BTreeSet};

use crate::image::Image;

/// Bytes of one row scanned for jumps. A longer row is scanned up to here.
const MAX_ROW_BYTES: usize = 64 * 1024;
/// Bytes of one LSDA read: a longer call-site table is not read.
const MAX_LSDA_BYTES: usize = 1 << 20;
/// Instructions decoded from one landing pad.
const MAX_PAD_INSTRUCTIONS: usize = 16;

/// The function a cold part belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ColdOwner {
    /// The owner's start (its unwind row).
    pub owner: u64,
    /// One of the owner's landing pads jumps into the part.
    pub from_landing_pad: bool,
}

/// Every cold part of `image` whose owner is known, by part start.
pub(crate) fn owners(image: &Image) -> BTreeMap<u64, ColdOwner> {
    let facts = image.unwind_facts();
    // Rows whose FDE or whose CIE starts in the frame of another function.
    let mut parts = facts.cold_parts.clone();
    parts.extend(&facts.fragments);
    let parts = &parts;
    let mut found = BTreeMap::new();
    if parts.is_empty() {
        return found;
    }
    let part_of = |target: u64| {
        let (&start, &end) = parts.range(..=target).next_back()?;
        (target < end).then_some(start)
    };
    // Rows that jump into each part.
    let mut sources: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
    for (&start, &end) in &facts.ranges {
        if parts.contains_key(&start) {
            continue;
        }
        let length = usize::try_from(end - start)
            .unwrap_or(usize::MAX)
            .min(MAX_ROW_BYTES);
        let Ok(bytes) = image.read_code(start, length) else {
            continue;
        };
        for at in 0..bytes.len() {
            let (size, field) = match bytes[at] {
                0xe9 => (5, at + 1),
                0x0f if bytes.get(at + 1).is_some_and(|byte| byte & 0xf0 == 0x80) => (6, at + 2),
                _ => continue,
            };
            let Some(raw) = bytes.get(field..field + 4) else {
                continue;
            };
            let displacement = i32::from_le_bytes(raw.try_into().expect("four bytes"));
            let target = (start + (at + size) as u64).wrapping_add_signed(i64::from(displacement));
            if let Some(part) = part_of(target) {
                sources.entry(part).or_default().insert(start);
            }
        }
    }
    // Rows whose landing pads are in a part, or jump into one: the
    // owner's call-site table states the pad, at an instruction boundary.
    let mut padded: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
    for (&owner, table) in image.elf_x64_call_site_tables() {
        if parts.contains_key(&owner) {
            continue;
        }
        let Some(&(end, _)) = facts.lsda.get(&owner) else {
            continue;
        };
        for (pad, _) in table.landing_pads() {
            let targets = if (owner..end).contains(&pad) {
                pad_jumps(image, pad)
            } else {
                vec![pad]
            };
            for target in targets {
                if let Some(part) = part_of(target) {
                    padded.entry(part).or_default().insert(owner);
                }
            }
        }
    }
    let entered: BTreeSet<u64> = sources.keys().chain(padded.keys()).copied().collect();
    for part in entered {
        let pads = padded.get(&part);
        let all: BTreeSet<u64> = sources
            .get(&part)
            .into_iter()
            .chain(pads)
            .flatten()
            .copied()
            .collect();
        let [owner] = all.into_iter().collect::<Vec<_>>()[..] else {
            continue;
        };
        found.insert(
            part,
            ColdOwner {
                owner,
                from_landing_pad: pads.is_some(),
            },
        );
    }
    found
}

/// The reads [`call_site_tables`] makes for the unwind rows' LSDAs
/// (`owner -> (_, lsda)`): each distinct LSDA once, in address order, with
/// the next distinct LSDA (where its bytes end at the latest) and the rows
/// that name it.
fn lsda_reads(lsda: &BTreeMap<u64, (u64, u64)>) -> Vec<(u64, Option<u64>, Vec<u64>)> {
    let mut by_lsda: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for (&owner, &(_, at)) in lsda {
        by_lsda.entry(at).or_default().push(owner);
    }
    let starts: Vec<u64> = by_lsda.keys().copied().collect();
    by_lsda
        .into_iter()
        .zip(starts.iter().skip(1).map(|&next| Some(next)).chain([None]))
        .map(|((at, owners), next)| (at, next, owners))
        .collect()
}

/// The call-site table of every unwind row that names a language-specific
/// data area, by the row's start. A table that does not parse, or whose
/// bytes cannot be read, is left out. Each LSDA is read once, however many
/// rows name it, so the bytes read are those of the distinct tables: at
/// most the span up to the last one, and [`MAX_LSDA_BYTES`] past it. Each
/// owner keeps only the rows over its own code (the unwinder looks a row up
/// by an address the unwind row covers), so the rows kept are bounded by
/// the code and the number of unwind rows, however many rows share a table.
pub(crate) fn call_site_tables(image: &Image) -> BTreeMap<u64, crate::lsda::CallSiteTable> {
    let facts = image.unwind_facts();
    let mut tables = BTreeMap::new();
    for (lsda, next, owners) in lsda_reads(&facts.lsda) {
        let Some((bytes, file_offset)) = lsda_bytes(image, lsda, next) else {
            continue;
        };
        // Read once: each owner takes the rows over its own code.
        let Some(shared) = crate::lsda::parse_shared(&bytes, lsda, next) else {
            continue;
        };
        for owner in owners {
            let end = facts.lsda.get(&owner).map(|&(end, _)| end);
            if let Some(mut table) = shared.of(owner, end) {
                table.file_offset = file_offset;
                tables.insert(owner, table);
            }
        }
    }
    tables
}

/// The bytes of the LSDA at `lsda` up to `next`, the next table another
/// row names (which a call-site table never runs past), or up to
/// [`MAX_LSDA_BYTES`]; read in the pieces the image allows, as long as
/// they lie in one stretch of the file. With the file offset of the first.
fn lsda_bytes(image: &Image, lsda: u64, next: Option<u64>) -> Option<(Vec<u8>, u64)> {
    const PIECE: usize = crate::image::MAX_MAPPED_BYTE_READ;
    let want = next
        .and_then(|next| next.checked_sub(lsda))
        .and_then(|span| usize::try_from(span).ok())
        .map_or(MAX_LSDA_BYTES, |span| span.min(MAX_LSDA_BYTES))
        .max(1);
    let first = image.read_mapped_prefix(lsda, want.min(PIECE)).ok()?;
    let file_offset = first.file_offset;
    let mut bytes = first.bytes;
    while bytes.len() < want {
        let Ok(more) = image.read_mapped_prefix(
            lsda.checked_add(bytes.len() as u64)?,
            (want - bytes.len()).min(PIECE),
        ) else {
            break;
        };
        if more.bytes.is_empty() || more.file_offset != file_offset + bytes.len() as u64 {
            break;
        }
        bytes.extend(more.bytes);
    }
    Some((bytes, file_offset))
}

/// The parts of `owner` whose owner is known, each with the exclusive end
/// of its unwind row, ascending.
pub(crate) fn parts_of(image: &Image, owner: u64) -> Vec<(u64, u64)> {
    let facts = image.unwind_facts();
    image
        .elf_x64_cold_owners()
        .iter()
        .filter(|(_, cold)| cold.owner == owner)
        .filter_map(|(&start, _)| Some((start, *facts.ranges.get(&start)?)))
        .collect()
}

/// The targets of the direct jumps among the first instructions of the
/// landing pad at `pad`, decoded straight on (a call returns to the next
/// instruction) up to the first unconditional transfer.
fn pad_jumps(image: &Image, pad: u64) -> Vec<u64> {
    use iced_x86::{Decoder, DecoderOptions, FlowControl};
    let Ok(bytes) = image.read_code(pad, MAX_PAD_INSTRUCTIONS * 15) else {
        return Vec::new();
    };
    let mut decoder = Decoder::with_ip(64, &bytes, pad, DecoderOptions::NONE);
    let mut targets = Vec::new();
    for _ in 0..MAX_PAD_INSTRUCTIONS {
        if !decoder.can_decode() {
            break;
        }
        let instruction = decoder.decode();
        if instruction.is_invalid() {
            break;
        }
        match instruction.flow_control() {
            FlowControl::ConditionalBranch => targets.push(instruction.near_branch_target()),
            FlowControl::UnconditionalBranch => {
                if instruction.is_jmp_short_or_near() {
                    targets.push(instruction.near_branch_target());
                }
                break;
            }
            FlowControl::Next | FlowControl::Call | FlowControl::IndirectCall => {}
            _ => break,
        }
    }
    targets
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `tests/fixtures/elf_cold/cold.so` (see its README): three
    /// functions whose landing pads are in parts of their own, and one that
    /// jumps into its unlikely part.
    #[test]
    fn each_part_of_the_fixture_has_the_function_that_enters_it() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/elf_cold/cold.so");
        let image = Image::open(&path).unwrap();
        let owner = |owner, from_landing_pad| ColdOwner {
            owner,
            from_landing_pad,
        };
        assert_eq!(
            owners(&image),
            BTreeMap::from([
                (0x1a8b, owner(0x1a50, true)),
                (0x1ac3, owner(0x1aa0, true)),
                (0x1b58, owner(0x1b00, true)),
                (0x1bc5, owner(0x1bb4, false)),
            ])
        );
        assert_eq!(
            image.elf_x64_cold_part_owner(0x1bc5),
            Some(owner(0x1bb4, false))
        );
        assert_eq!(image.elf_x64_cold_part_owner(0x1bb4), None);
    }

    /// `tests/fixtures/elf_big_lsda/big.so` (see its README): a call-site
    /// table longer than one mapped read is read whole.
    #[test]
    fn a_call_site_table_over_4_kib_is_read_whole() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/elf_big_lsda/big.so");
        let image = Image::open(&path).unwrap();
        let tables = call_site_tables(&image);
        let table = tables
            .values()
            .max_by_key(|table| table.rows.len())
            .unwrap();
        let pads = table.landing_pads().len();
        assert!(pads >= 1200, "{pads}");
        let (offset, length) = *table.row_bytes.last().unwrap();
        assert!(offset + length > crate::image::MAX_MAPPED_BYTE_READ);
    }

    /// `tests/fixtures/r3fix/shared_lsda.so`: 64 one-byte functions whose
    /// unwind rows all name one table of 4,095 one-byte call-site rows.
    /// Each function keeps the one row over its own byte, not all 4,095:
    /// the rows kept grow with the code, not with functions times rows.
    #[test]
    fn functions_sharing_one_table_keep_only_the_rows_over_their_code() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/r3fix/shared_lsda.so");
        let image = Image::open(&path).unwrap();
        let tables = call_site_tables(&image);
        assert_eq!(tables.len(), 64);
        for (&owner, table) in &tables {
            assert_eq!(table.rows.len(), 1, "{owner:#x}");
            assert_eq!(table.row_bytes.len(), 1, "{owner:#x}");
            assert_eq!((table.rows[0].start, table.rows[0].end), (owner, owner + 1));
            // After the header: two omitted encodings, the call-site
            // encoding and the table length (three bytes, as the assembler
            // wrote it).
            assert_eq!(table.row_bytes[0], (6, 4));
        }
    }

    /// Many rows naming one LSDA read it once, bounded by the next distinct
    /// LSDA, not once per row up to the read limit.
    #[test]
    fn each_lsda_is_read_once_however_many_rows_name_it() {
        let mut rows = BTreeMap::new();
        for owner in 0..1000u64 {
            rows.insert(0x1000 + 0x10 * owner, (0, 0x9000));
        }
        rows.insert(0x8000, (0, 0x9100));
        rows.insert(0x8010, (0, 0x9040));
        let reads = lsda_reads(&rows);
        let starts: Vec<(u64, Option<u64>, usize)> = reads
            .iter()
            .map(|(at, next, owners)| (*at, *next, owners.len()))
            .collect();
        assert_eq!(
            starts,
            [
                (0x9000, Some(0x9040), 1000),
                (0x9040, Some(0x9100), 1),
                (0x9100, None, 1),
            ]
        );
        // Every row is parsed from its LSDA's one read.
        assert_eq!(
            reads.iter().map(|read| read.2.len()).sum::<usize>(),
            rows.len()
        );
        assert!(reads[1].2 == [0x8010] && reads[2].2 == [0x8000]);
    }
}
