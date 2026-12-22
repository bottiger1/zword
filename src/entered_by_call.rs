//! Whether an x86-64 function is shown to be entered by a call, so that the
//! stack pointer at its entry is at the return address.
//!
//! What a graph is built for need not be such a function. A compiler moves
//! the unlikely blocks of a function to a part of their own that runs in the
//! function's frame: a chained unwind record of MSVC, `f.cold` of GCC. The
//! bytes above the stack pointer such a part starts with are that frame, not
//! the home space and the stack arguments of a caller, and the function may
//! have handed a pointer to any of them on before it jumped there.
//!
//! What shows the entry of a function, per format:
//!
//! - ELF: an unwind row that starts there with the rules of a called
//!   function (the canonical frame address at `rsp+8`). The part of a
//!   function that keeps no frame has the same rules, so where other code
//!   may jump there ([`Transfers::jumped`]) a function symbol or a direct
//!   call is needed as well. The image's own entry has no return address (the
//!   System V ABI starts a process with the argument count there).
//! - PE: an exception-directory row that starts there, continues no other
//!   and whose record is made by the code of the row
//!   ([`crate::register_saves::pe_entered_by_call`]). Funclets and exception
//!   filters are left out: they work on the frame of their function.
//! - Code no unwind row covers: a function symbol, an export, or a direct
//!   call from the code of an unwind row.
//!
//! Everything else, and every other image, is not shown to be one.

use std::collections::{BTreeMap, BTreeSet};

use iced_x86::{Decoder, DecoderOptions, FlowControl, Instruction, OpKind};

use crate::elf_cold_parts::{reached_calls, read_range};
use crate::image::Image;

/// The largest unwind row read.
const MAX_ROW: u64 = 1 << 24;
/// Rows kept for one address, any of which may show that it is called.
const MAX_CALLERS: usize = 16;
/// The bytes of a jump table read.
const MAX_TABLE: u64 = 1 << 17;

/// Whether the image shows that `entry` is entered by a call. Without
/// `above`, for a text that names no byte above the return address, a
/// funclet passes too: it is called by the runtime and has a frame of its
/// own below.
pub(crate) fn shown(image: &Image, entry: u64, above: bool) -> bool {
    if image.info.architecture != "x86_64" {
        return false;
    }
    let row = match image.info.format.as_str() {
        "elf" => {
            if image.info.entry == Some(entry) {
                return false;
            }
            elf_row(image, entry)
        }
        "pe" => {
            let row = image.pe_x64_row_entered_by_call(entry);
            if row != Some(false) && above && image.pe_x64_is_funclet(entry) != Some(false) {
                return false;
            }
            row
        }
        _ => return false,
    };
    row.unwrap_or_else(|| {
        image.function_start_proof(entry).is_some() || image.x64_transfers().is_called(image, entry)
    })
}

/// What the unwind row that covers `entry` says; none when no row does.
fn elf_row(image: &Image, entry: u64) -> Option<bool> {
    let facts = image.unwind_facts();
    let (&start, _) = facts
        .ranges
        .range(..=entry)
        .next_back()
        .filter(|(_, end)| entry < **end)?;
    Some(
        start == entry
            && facts.standard.contains(&entry)
            && (image.function_start_proof(entry).is_some() || {
                let transfers = image.x64_transfers();
                !transfers.may_be_jumped_to(entry) || transfers.is_called(image, entry)
            }),
    )
}

/// The calls and jumps between the unwind rows of an x86-64 image.
#[derive(Debug, Default)]
pub(crate) struct Transfers {
    /// The unwind rows, start to end.
    rows: Vec<(u64, u64)>,
    /// The starts of ELF rows that the code of another row may jump to,
    /// directly or through a jump table; `None` when some row was not read.
    jumped: Option<BTreeSet<u64>>,
    /// The rows with bytes that could encode a direct call of a row's start,
    /// or of code outside every row, by that address: any byte may start one
    /// here, and [`Self::is_called`] asks whether an instruction does.
    callers: BTreeMap<u64, Vec<(u64, u64)>>,
}

impl Transfers {
    pub(crate) fn read(image: &Image) -> Self {
        let elf = image.info.format == "elf";
        let mut rows: Vec<(u64, u64)> = if elf {
            let ranges = &image.unwind_facts().ranges;
            ranges.iter().map(|(start, end)| (*start, *end)).collect()
        } else {
            let rows = image.x64_function_rows().unwrap_or_default();
            rows.into_iter()
                .map(|(start, end, _)| (start, end))
                .collect()
        };
        rows.sort_unstable();
        let mut found = Self {
            rows,
            jumped: elf.then(BTreeSet::new),
            callers: BTreeMap::new(),
        };
        let mut tables = BTreeSet::new();
        for index in 0..found.rows.len() {
            let (start, end) = found.rows[index];
            let code = (end.saturating_sub(start) <= MAX_ROW)
                .then(|| read_range(image, start, end))
                .flatten();
            let Some(code) = code else {
                found.jumped = None;
                continue;
            };
            found.add_calls(image, (start, end), &code);
            if let Some(mut jumped) = found.jumped.take() {
                for target in jumps(start, &code, &mut tables) {
                    if !(start..end).contains(&target) && found.starts_row(target) {
                        jumped.insert(target);
                    }
                }
                found.jumped = Some(jumped);
            }
        }
        if let Some(mut jumped) = found.jumped.take() {
            for table in tables {
                let entries = table_entries(image, table).into_iter();
                jumped.extend(entries.filter(|&target| found.starts_row(target)));
            }
            found.jumped = Some(jumped);
        }
        found
    }

    fn row_of(&self, address: u64) -> Option<(u64, u64)> {
        let at = self.rows.partition_point(|(start, _)| *start <= address);
        let row = *self.rows.get(at.checked_sub(1)?)?;
        (address < row.1).then_some(row)
    }

    fn starts_row(&self, address: u64) -> bool {
        self.row_of(address)
            .is_some_and(|(start, _)| start == address)
    }

    fn add_calls(&mut self, image: &Image, row: (u64, u64), code: &[u8]) {
        for (at, window) in code.windows(5).enumerate() {
            if window[0] != 0xe8 {
                continue;
            }
            let distance = i32::from_le_bytes(window[1..].try_into().expect("four bytes"));
            let target = (row.0 + at as u64 + 5).wrapping_add_signed(i64::from(distance));
            let entry = match self.row_of(target) {
                Some((start, _)) => start == target,
                None => image.is_executable_address(target),
            };
            if !entry {
                continue;
            }
            let callers = self.callers.entry(target).or_default();
            if callers.len() < MAX_CALLERS && callers.last() != Some(&row) {
                callers.push(row);
            }
        }
    }

    fn may_be_jumped_to(&self, entry: u64) -> bool {
        self.jumped
            .as_ref()
            .is_none_or(|jumped| jumped.contains(&entry))
    }

    /// Whether an instruction that the code of an unwind row reaches calls
    /// `entry`.
    fn is_called(&self, image: &Image, entry: u64) -> bool {
        self.callers.get(&entry).is_some_and(|rows| {
            rows.iter().any(|&(start, end)| {
                read_range(image, start, end)
                    .is_some_and(|code| reached_calls(&code, start).contains(&entry))
            })
        })
    }
}

/// Where the code of the row at `start` may jump directly: every byte of
/// code that does not decode is taken for a jump. `tables` receives every
/// constant of a row with an indirect jump, any of which may be the address
/// of its jump table.
fn jumps(start: u64, code: &[u8], tables: &mut BTreeSet<u64>) -> Vec<u64> {
    let mut found = Vec::new();
    let mut constants = Vec::new();
    let mut indirect = false;
    let mut decoder = Decoder::with_ip(64, code, start, DecoderOptions::NONE);
    let mut instruction = Instruction::default();
    while decoder.can_decode() {
        decoder.decode_out(&mut instruction);
        if instruction.is_invalid() {
            tables.extend(constants);
            return any_jumps(start, code);
        }
        match instruction.flow_control() {
            FlowControl::UnconditionalBranch | FlowControl::ConditionalBranch
                if instruction.op0_kind() == OpKind::NearBranch64 =>
            {
                found.push(instruction.near_branch_target());
            }
            FlowControl::IndirectBranch => indirect = true,
            _ => {}
        }
        for operand in 0..instruction.op_count() {
            match instruction.op_kind(operand) {
                OpKind::Memory => constants.push(instruction.memory_displacement64()),
                OpKind::Immediate32 | OpKind::Immediate32to64 | OpKind::Immediate64 => {
                    constants.push(instruction.immediate(operand));
                }
                _ => {}
            }
        }
    }
    if indirect {
        tables.extend(constants);
    }
    found
}

/// The code a jump table at `table` would lead to: distances of 4 bytes from
/// the table, or addresses, up to the first entry that leads to no code.
fn table_entries(image: &Image, table: u64) -> Vec<u64> {
    const PIECE: usize = 512;
    let mut found = Vec::new();
    for size in [4_usize, 8] {
        let mut at = table;
        'table: while at - table < MAX_TABLE {
            let Ok(piece) = image.read_mapped_prefix(at, PIECE) else {
                break;
            };
            for entry in piece.bytes.chunks_exact(size) {
                let target = match <[u8; 4]>::try_from(entry) {
                    Ok(distance) => {
                        table.wrapping_add_signed(i64::from(i32::from_le_bytes(distance)))
                    }
                    Err(_) => u64::from_le_bytes(entry.try_into().expect("8 bytes")),
                };
                if target == table || !image.is_executable_address(target) {
                    break 'table;
                }
                found.push(target);
            }
            let Some(next) = at
                .checked_add(PIECE as u64)
                .filter(|_| piece.bytes.len() == PIECE)
            else {
                break;
            };
            at = next;
        }
    }
    found
}

/// The targets of the direct jumps any byte of `code` could start.
fn any_jumps(start: u64, code: &[u8]) -> Vec<u64> {
    (0..code.len())
        .filter_map(|at| {
            let ip = start + at as u64;
            let instruction = Decoder::with_ip(64, &code[at..], ip, DecoderOptions::NONE).decode();
            (!instruction.is_invalid() && instruction.op0_kind() == OpKind::NearBranch64)
                .then(|| instruction.near_branch_target())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `tests/fixtures/stack_locals/parts.c` as GCC and MSVC compile it:
    /// what each address is, from the source and the unwind tables.
    #[test]
    fn a_part_and_code_nothing_calls_are_not_shown_to_be_entered_by_a_call() {
        let elf: &[(u64, bool, &str)] = &[
            (0x1000, false, "the linker's lazy binding stub"),
            (0x1050, false, "the cold part of `cold`"),
            (0x1094, false, "the cold part of `cold_without_frame`"),
            (0x10e0, false, "`jumped`, which `jumps` ends in"),
            (0x1120, true, "`called`, which `calls` calls"),
            (0x1160, true, "`chained`, exported"),
            (0x1161, false, "its second byte"),
            (0x1230, true, "`cold`, exported"),
            (0x1270, true, "`cold_without_frame`, exported"),
            (0x12a0, true, "`jumps`, exported"),
        ];
        let pe: &[(u64, bool, &str)] = &[
            (0x1_8000_1000, true, "`called`"),
            (0x1_8000_10e0, true, "`chained`"),
            (0x1_8000_113f, false, "its loop, a chained record"),
            (0x1_8000_1192, false, "its end, a chained record"),
            (0x1_8000_11f3, false, "the `__except` body of `filter`"),
            (0x1_8000_1260, true, "`jumped`, with a record of its own"),
            (0x1_8000_12a0, true, "`jumps`, a leaf the image exports"),
            (0x1_8000_12b0, true, "`leaf_called`"),
            (0x1_8000_12d0, false, "`leaf_taken`, only an address"),
            (0x1_8000_1e60, false, "the filter of `filter`"),
            (0x1_8000_1e90, false, "the `__finally` body of `finally`"),
        ];
        for (file, expected) in [("parts_gcc.so", elf), ("parts.dll", pe)] {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/stack_locals")
                .join(file);
            let image = Image::open(&path).unwrap();
            for &(address, function, what) in expected {
                assert_eq!(
                    shown(&image, address, true),
                    function,
                    "{file} 0x{address:x}: {what}"
                );
            }
        }
    }

    /// A row the code jumps to is no part when an instruction calls it too.
    #[test]
    fn a_call_shows_a_function_that_others_jump_to() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/stack_locals/parts_gcc.so");
        let image = Image::open(&path).unwrap();
        let transfers = Transfers::read(&image);
        // `jumped` and the cold parts, which are no functions' ends.
        let jumped = transfers.jumped.as_ref().unwrap();
        assert_eq!(*jumped, BTreeSet::from([0x1050, 0x1094, 0x10e0]));
        assert!(!transfers.is_called(&image, 0x10e0));
        assert!(transfers.is_called(&image, 0x1120));
    }
}
