//! The function each cold part of an x86-64 ELF image belongs to.
//!
//! A compiler that moves the unlikely blocks of a function (error paths and
//! the cleanups that run while an exception unwinds through it) into a part
//! of their own gives that part a frame description entry of its own whose
//! first rules, or whose CIE's initial instructions, already describe the
//! function's frame ([`crate::unwind_fragments`]: `fragments`,
//! `cold_parts`). The part is entered
//! only from its function, by direct jumps: from the function's body or
//! from one of its landing pads. A part may also start a frame of its own
//! (gcc moves a rare case of a function that keeps no frame to a part that
//! pushes one): such a part is told from a function only by a proven jump
//! table of its function landing at its start (see [`owners`]).
//!
//! The owner of a part is the one function of the unwind table that
//! enters it: by a direct jump or call of the code its decoding reaches
//! from its proven entries, by a jump table of that code proven from its bytes (see
//! [`owners`]), or by a landing pad of its call-site table
//! ([`crate::lsda`]) that lies in the part or jumps into it within its first
//! instructions; a part entered from another part is entered from that
//! part's owner. A part that two functions enter, or that any byte the
//! decoding does not reach could enter from outside the bytes' own row,
//! has no owner here. Whether the
//! owner's own graph reaches the part is for the caller to check
//! ([`crate::decompile::callee_reads`]); a part it does not reach is
//! attributed only by a landing pad, which states an instruction boundary.

use std::collections::{BTreeMap, BTreeSet};

use iced_x86::{Decoder, DecoderOptions, FlowControl, Mnemonic, OpKind, Register};

use crate::image::Image;

/// Bytes of one LSDA read: a longer call-site table is not read.
const MAX_LSDA_BYTES: usize = 1 << 20;
/// Instructions decoded from one landing pad.
const MAX_PAD_INSTRUCTIONS: usize = 16;
/// The bound of the analysis that proves a row's jump tables.
const SWITCH_LIMITS: crate::analysis::Limits = crate::analysis::Limits {
    max_instructions: 100_000,
    max_blocks: 10_000,
};

/// The function a cold part belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ColdOwner {
    /// The owner's start (its unwind row).
    pub owner: u64,
    /// One of the owner's landing pads jumps into the part.
    pub from_landing_pad: bool,
}

/// The cold parts of an image and their owners (see [`owners`]).
#[derive(Debug, Default)]
pub(crate) struct Owners {
    /// Every cold part whose owner is known, by part start.
    pub cold: BTreeMap<u64, ColdOwner>,
    /// Those, and the rows entered only by direct jumps of one function's
    /// code, by start, with that function: code that runs as part of the
    /// function, whether or not its unwind row describes the function's
    /// frame (see [`owners`]). A diff compares such a row with its owner,
    /// so a change in it shows on the owner's row; a part a compiler moves
    /// apart from a function that keeps no frame (a cold path of a leaf,
    /// say) is told from a function only this way, its unwind row being a
    /// function's.
    pub with_jumps: BTreeMap<u64, ColdOwner>,
    /// The starts of the rows that only conditional direct jumps of the
    /// code found enter: no direct call names the start, no unconditional
    /// jump lands there, no reached instruction names it as an address, and
    /// the row is neither linker stub code nor a part its unwind row shows.
    /// gcc's tail call is no conditional jump, so in its code the function
    /// that jumps there runs such a row as its own whether or not the row
    /// is proven a part (a position-dependent image proves none: an
    /// absolute address in its data needs no relocation). clang does make a
    /// tail call conditional where it optimises for size, so such a row may
    /// also be a function of its own. A diff takes a change in such a row
    /// as one the function that jumps there may run; where a symbol names
    /// the row as a function, it takes neither side.
    pub branched: BTreeSet<u64>,
    /// The rows that only direct jumps of the code found enter, with the
    /// rows those jumps are in: no direct call names the start, no reached
    /// instruction names it as an address, and the loader is not known to
    /// be handed it. Not one laid out as a function is, at a multiple of 16
    /// bytes behind padding. Bytes no decoding reaches are not asked, and
    /// neither are the absolute addresses a position-dependent image holds,
    /// so this proves no part. A jump to such a row is followed where its code
    /// also goes on in the function (see
    /// `Image::elf_x64_no_sign_of_a_function`).
    pub jumped_from: BTreeMap<u64, BTreeSet<u64>>,
}

/// Every cold part of `image` whose owner is known, by part start.
///
/// That a row's rules start in a frame entered elsewhere does not by
/// itself make it a part: the CIE of a gcc interrupt handler describes such
/// a frame too, and GNU ld writes one for the lazy `.plt`. What proves a part
/// is that nothing but its function can reach it. So every direct transfer
/// of the image's code is found. A row's own are those of the instructions
/// its decoding reaches ([`row_transfers`]) from its proven entries: its
/// start, the landing pads a call-site table states in it, and the targets
/// of what the decoding of other rows reaches. Every other byte of the
/// image's code (bytes of a row that decoding does not reach, and code
/// outside every row) is taken as the start of any direct jump or call it
/// could begin, from unknown code; one that would land in its own row
/// enters nothing from outside it. A row that enters a part and
/// is a part itself stands for that part's own owner. A part whose entries
/// all come from one function, and from nowhere unknown, has that owner;
/// a part entered only through a jump table no proof covers has none.
/// A row in a section of linker stubs is never a part, and an image whose
/// section headers cannot be read has no parts proven here.
///
/// A row whose unwind rules start a frame of its own is a part too when a
/// jump table proven from another row's bytes lands at its start, no code
/// names its start as an address (by an operand relative to the
/// instruction, or bytes that could encode one, outside the sections of
/// linker stubs, which name only import slots), and the loader is never
/// handed its start ([`Image::elf_x64_loader_addresses`], so only in a
/// position-independent image): it is then entered only by code that adds
/// an offset to reach it, as a switch does, and its owner is decided as
/// any part's is.
pub(crate) fn owners(image: &Image) -> Owners {
    let facts = image.unwind_facts();
    let found = Owners::default;
    let Some(sections) = image.elf_code_sections() else {
        return found();
    };
    let in_stubs = |address: u64| {
        sections
            .iter()
            .any(|&(start, end, stub)| stub && (start..end).contains(&address))
    };
    // Rows whose FDE or whose CIE starts in the frame of another function.
    let mut parts = facts.cold_parts.clone();
    parts.extend(&facts.fragments);
    parts.retain(|start, _| !in_stubs(*start));
    // Where a row may be a part that its unwind row does not show (see
    // below), the addresses the loader can be handed: read only when some
    // row may be such a part.
    let loader_addresses = std::cell::OnceCell::new();
    let loader = || loader_addresses.get_or_init(|| image.elf_x64_loader_addresses());
    let row_of = |target: u64| {
        let (&start, &end) = facts.ranges.range(..=target).next_back()?;
        (target < end).then_some(start)
    };
    // Where each row's code is entered besides its start, each proven: the
    // landing pads a call-site table states in it (the unwinder enters
    // them, at an instruction boundary), and the targets of the
    // instructions the decoding of other rows reaches. Decoded again until
    // no row gains one.
    let mut roots: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
    for table in image.elf_x64_call_site_tables().values() {
        for (pad, _) in table.landing_pads() {
            if let Some(row) = row_of(pad) {
                roots.entry(row).or_default().insert(pad);
            }
        }
    }
    let mut switches: BTreeMap<u64, Vec<(u64, Vec<u64>)>> = BTreeMap::new();
    let mut decoded: BTreeMap<u64, (Vec<u64>, Vec<u64>)> = BTreeMap::new();
    // Row starts a proven jump table of another row lands at, row starts
    // the reached instructions name as an address, and the bytes of each
    // row that no reached instruction covers (where there are any).
    let mut landed: BTreeSet<u64> = BTreeSet::new();
    let mut taken: BTreeSet<u64> = BTreeSet::new();
    let mut loose: BTreeMap<u64, Vec<(usize, usize)>> = BTreeMap::new();
    // Row starts a direct jump of another row's code lands at, and of
    // those the starts an unconditional jump lands at; the rows whose code
    // each row jumps into the middle of; and row starts a direct call
    // names.
    let mut jumped: BTreeSet<u64> = BTreeSet::new();
    let mut jumped_always: BTreeSet<u64> = BTreeSet::new();
    let mut jumped_from: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
    let mut jumps_into: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
    let mut called: BTreeSet<u64> = BTreeSet::new();
    let mut pending: BTreeSet<u64> = facts.ranges.keys().copied().collect();
    while let Some(start) = pending.pop_first() {
        let end = facts.ranges[&start];
        let Some(bytes) = read_range(image, start, end) else {
            // A row that cannot be read could go anywhere.
            return found();
        };
        let entries: Vec<u64> = roots.get(&start).into_iter().flatten().copied().collect();
        let Transfers {
            own,
            jumps,
            branches,
            calls,
            unknown,
            landings,
            addressed,
            uncovered,
        } = row_transfers(&bytes, start, &entries, || {
            switches
                .entry(start)
                .or_insert_with(|| {
                    crate::analysis::assumption_free_switch_targets(image, start, SWITCH_LIMITS)
                })
                .clone()
        });
        landed.extend(
            landings
                .into_iter()
                .filter(|landing| *landing != start && facts.ranges.contains_key(landing)),
        );
        taken.extend(
            addressed
                .into_iter()
                .filter(|address| facts.ranges.contains_key(address)),
        );
        if uncovered.is_empty() {
            loose.remove(&start);
        } else {
            loose.insert(start, uncovered);
        }
        for (target, conditional) in jumps
            .into_iter()
            .map(|target| (target, false))
            .chain(branches.into_iter().map(|target| (target, true)))
        {
            match row_of(target) {
                Some(row) if row == target && row != start => {
                    jumped.insert(target);
                    jumped_from.entry(target).or_default().insert(start);
                    if !conditional {
                        jumped_always.insert(target);
                    }
                }
                Some(row) if row != start => {
                    jumps_into.entry(start).or_default().insert(row);
                }
                _ => {}
            }
        }
        called.extend(
            calls
                .into_iter()
                .filter(|target| facts.ranges.contains_key(target)),
        );
        for &target in &own {
            if let Some(row) = row_of(target)
                && row != start
                && roots.entry(row).or_default().insert(target)
            {
                pending.insert(row);
            }
        }
        decoded.insert(start, (own, unknown));
    }
    // The code of the executable sections that no row covers, and its
    // transfers.
    let mut outside = Vec::new();
    let mut uncovered_code = Vec::new();
    for &(section_start, section_end, stub) in &sections {
        let mut at = section_start;
        let covered = facts
            .ranges
            .range(..section_end)
            .filter(|(start, end)| **end > section_start && **start < section_end)
            .map(|(start, end)| ((*start).max(section_start), (*end).min(section_end)));
        for (start, end) in covered.chain([(section_end, section_end)]) {
            if start > at {
                let Some(bytes) = read_range(image, at, start) else {
                    return found();
                };
                outside.extend(every_transfer(&bytes, at, |_| true));
                uncovered_code.push((at, start, stub));
            }
            at = at.max(end);
        }
    }
    // A row whose start a proven jump table of another row lands at, which
    // no code takes as an address and the loader is never handed, is
    // entered through that table and what else enters it here: it is a
    // part when all of that is one function. A compiler's switch table
    // lands only in its own function's code, and gcc moves a rare case to
    // a part whose unwind row may start a frame of its own (a function
    // that keeps no frame of its own). The table's offsets are added by
    // the code that reads it, so the row is told from a function whose
    // address the data holds only where every such address is written by
    // a relocation.
    landed
        .retain(|start| !parts.contains_key(start) && !in_stubs(*start) && !taken.contains(start));
    // For a diff only (see [`Owners::with_jumps`]), the same for a row whose
    // start a direct jump of another row lands at, which no direct call
    // names: it is entered by the jumps of the code found here alone.
    jumped.retain(|start| {
        !parts.contains_key(start)
            && !in_stubs(*start)
            && !taken.contains(start)
            && !called.contains(start)
    });
    let branched: BTreeSet<u64> = jumped.difference(&jumped_always).copied().collect();
    // A function starts at a multiple of 16 bytes behind padding, which gcc
    // does not put before a cold part.
    let laid_out = |start: u64| {
        start.is_multiple_of(16)
            && facts
                .ranges
                .range(..start)
                .next_back()
                .is_some_and(|(_, &end)| end < start && start - end < 16)
    };
    jumped_from.retain(|&start, _| {
        jumped.contains(&start)
            && !laid_out(start)
            && loader()
                .as_ref()
                .is_none_or(|loader| !loader.contains(&start))
    });
    if (!landed.is_empty() || !jumped.is_empty())
        && let Some(loader) = loader()
    {
        landed.retain(|start| !loader.contains(start));
        jumped.retain(|start| !loader.contains(start));
        // Code may also take a start as an address by bytes no reached
        // instruction covers, of a row or outside every row, that could
        // encode an operand relative to the instruction. The bytes of a
        // section of linker stubs encode no address but the slots and
        // stubs they name: a lazy stub's `push $index` and `jmp` to the
        // table's start, read as such an operand, would name code a little
        // past the table, where the linker puts a library's first cold
        // parts.
        for (&start, uncovered) in &loose {
            if landed.is_empty() && jumped.is_empty() {
                break;
            }
            if in_stubs(start) {
                continue;
            }
            let Some(bytes) = read_range(image, start, facts.ranges[&start]) else {
                return found();
            };
            for &(from, to) in uncovered {
                for address in every_address(&bytes, start, from..to) {
                    landed.remove(&address);
                    jumped.remove(&address);
                }
            }
        }
        for &(start, end, stub) in &uncovered_code {
            if landed.is_empty() && jumped.is_empty() {
                break;
            }
            if stub {
                continue;
            }
            let Some(bytes) = read_range(image, start, end) else {
                return found();
            };
            for address in every_address(&bytes, start, 0..bytes.len()) {
                landed.remove(&address);
                jumped.remove(&address);
            }
        }
        for start in landed {
            parts.insert(start, facts.ranges[&start]);
        }
    } else {
        jumped.clear();
    }
    // A row the jumps of one function alone enter runs as that function's
    // code, whatever its unwind row says. A function's last act may be a
    // jump to another function (a tail call), which stays a function of
    // its own; so the row is the code of its owner only when every jump to
    // its start is conditional (gcc's tail call is a jump of the function's
    // end, never a conditional one; clang's may be) or the row
    // jumps back into the middle of that function. The owner a row would
    // have decides the second test; a row that fails it is a function, and
    // the owners are settled again without it (a part it enters is then
    // entered from a function of its own).
    let mut with_jumps = parts.clone();
    for &start in &jumped {
        with_jumps.insert(start, facts.ranges[&start]);
    }
    if !jumped.is_empty() {
        let first = settle(image, &with_jumps, &decoded, &outside);
        with_jumps.retain(|part, _| {
            !jumped.contains(part)
                || !jumped_always.contains(part)
                || first.get(part).is_some_and(|owner| {
                    jumps_into
                        .get(part)
                        .is_some_and(|rows| rows.contains(&owner.owner))
                })
        });
    }
    let cold = settle(image, &parts, &decoded, &outside);
    let with_jumps = if jumped.is_empty() {
        cold.clone()
    } else {
        settle(image, &with_jumps, &decoded, &outside)
    };
    Owners {
        cold,
        with_jumps,
        branched,
        jumped_from,
    }
}

/// The targets of the direct calls in `bytes`, the code of an unwind row at
/// `start`, that following its own flow from the start reaches; none when
/// the reached instructions do not hold together.
pub(crate) fn reached_calls(bytes: &[u8], start: u64) -> Vec<u64> {
    descend(bytes, start, &[], Vec::new).map_or_else(Vec::new, |found| found.calls)
}

/// The owner of each of `parts` (start to end) that has one, from what
/// the decoding of each row (`decoded`: its own targets and those of its
/// bytes it does not reach) and the code outside every row (`outside`)
/// enter (see [`owners`]).
fn settle(
    image: &Image,
    parts: &BTreeMap<u64, u64>,
    decoded: &BTreeMap<u64, (Vec<u64>, Vec<u64>)>,
    outside: &[u64],
) -> BTreeMap<u64, ColdOwner> {
    let facts = image.unwind_facts();
    let mut found = BTreeMap::new();
    if parts.is_empty() {
        return found;
    }
    let part_of = |target: u64| {
        let (&start, &end) = parts.range(..=target).next_back()?;
        (target < end).then_some(start)
    };
    // What enters each part: rows (parts among them), or UNKNOWN code.
    let mut sources: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
    let mut enter = |from: u64, target: u64| {
        if let Some(part) = part_of(target)
            && part != from
        {
            sources.entry(part).or_default().insert(from);
        }
    };
    for (&start, (own, unknown)) in decoded {
        let end = facts.ranges[&start];
        for &target in own {
            enter(start, target);
        }
        // Code of the row that the decoding does not reach and that jumps
        // within the row enters nothing from outside it: whatever enters
        // that code enters the row, and is counted where it does.
        for &target in unknown
            .iter()
            .filter(|target| !(start..end).contains(*target))
        {
            enter(UNKNOWN, target);
        }
    }
    for &target in outside {
        enter(UNKNOWN, target);
    }
    // Rows whose landing pads are in a part, or jump into one: the
    // owner's call-site table states the pad, at an instruction boundary.
    let mut padded: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
    for (&owner, table) in image.elf_x64_call_site_tables() {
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
                if let Some(part) = part_of(target)
                    && part != owner
                {
                    padded.entry(part).or_default().insert(owner);
                }
            }
        }
    }
    // The function behind each part: the one row outside every part from
    // which it is reached through parts alone, if there is one and no part
    // on the way is entered by unknown code. Computed to a fixed point, so
    // parts that enter each other are settled together.
    let entered: BTreeSet<u64> = sources.keys().chain(padded.keys()).copied().collect();
    let mut root: BTreeMap<u64, Root> = BTreeMap::new();
    loop {
        let mut changed = false;
        for &part in &entered {
            let mut joined = Root::None;
            for &from in sources
                .get(&part)
                .into_iter()
                .chain(padded.get(&part))
                .flatten()
            {
                let behind = if from == UNKNOWN {
                    Root::Many
                } else if parts.contains_key(&from) {
                    // A part entered by nothing found is entered by unknown
                    // code (a jump through a table, say).
                    if entered.contains(&from) {
                        root.get(&from).copied().unwrap_or(Root::None)
                    } else {
                        Root::Many
                    }
                } else {
                    Root::One(from)
                };
                joined = joined.join(behind);
            }
            let old = root.get(&part).copied().unwrap_or(Root::None);
            let new = old.join(joined);
            if new != old {
                root.insert(part, new);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    for part in entered {
        let Some(Root::One(owner)) = root.get(&part).copied() else {
            continue;
        };
        found.insert(
            part,
            ColdOwner {
                owner,
                from_landing_pad: padded.contains_key(&part),
            },
        );
    }
    found
}

/// The longest first part [`may_enter`] decodes.
const MAX_FIRST_PART: u64 = 1 << 20;

/// Whether the code of `first` may go to `second`, where the two may be a
/// function up to where gcc switched sections and its rest, the cold part. A
/// function enters its cold part, or the part never runs: by a direct
/// jump, through a jump table or a computed goto, by a landing pad, or at a
/// label whose address the code takes (the receiver of `__builtin_setjmp`).
/// So true where an instruction jumps there or names an address there,
/// where any jump goes to a computed address (also by a thunk of
/// `-mindirect-branch`, or through a slot of the program's own data, which
/// a computed goto reads too), where a landing pad lies there, and where any of
/// this cannot be read. A call is no way into a part, but one that stays in
/// `first` is such a thunk put inline.
pub(crate) fn may_enter(image: &Image, first: (u64, u64), second: (u64, u64)) -> bool {
    let within = |range: (u64, u64), address: u64| range.0 <= address && address < range.1;
    if first.1 <= first.0 || first.1 - first.0 > MAX_FIRST_PART {
        return true;
    }
    if !image.unwind_facts().without_handlers.contains(&first.0) {
        let Some(table) = image.elf_x64_call_site_tables().get(&first.0) else {
            return true;
        };
        if table
            .landing_pads()
            .iter()
            .any(|(pad, _)| within(second, *pad))
        {
            return true;
        }
    }
    let Some(bytes) = read_range(image, first.0, first.1) else {
        return true;
    };
    for instruction in Decoder::with_ip(64, &bytes, first.0, DecoderOptions::NONE) {
        if instruction.is_invalid() {
            return true;
        }
        let target = instruction.near_branch_target();
        match instruction.flow_control() {
            FlowControl::ConditionalBranch if within(second, target) => return true,
            FlowControl::UnconditionalBranch
                if within(second, target)
                    || !within(first, target) && goes_to_a_computed_address(image, target) =>
            {
                return true;
            }
            FlowControl::Call if within(first, target) && target != first.0 => return true,
            FlowControl::IndirectBranch if !through_linkers_slot(image, &instruction) => {
                return true;
            }
            _ => {}
        }
        if instruction.is_ip_rel_memory_operand()
            && within(second, instruction.ip_rel_memory_address())
        {
            return true;
        }
        if instruction.memory_base() == Register::None
            && within(second, instruction.memory_displacement64())
        {
            return true;
        }
        for operand in 0..instruction.op_count() {
            match instruction.op_kind(operand) {
                OpKind::Immediate32 | OpKind::Immediate32to64
                    if within(second, instruction.immediate(operand)) =>
                {
                    return true;
                }
                // An offset from the GOT in the large code model: a constant
                // this small takes four bytes otherwise.
                OpKind::Immediate64
                    if within(second, instruction.immediate(operand))
                        || i32::try_from(instruction.immediate(operand) as i64).is_ok() =>
                {
                    return true;
                }
                _ => {}
            }
        }
    }
    false
}

/// Whether an indirect jump is `jmp *slot(%rip)` through a slot of the
/// linker's: a tail call.
fn through_linkers_slot(image: &Image, jump: &iced_x86::Instruction) -> bool {
    jump.is_ip_rel_memory_operand() && image.elf_x64_linkers_slot(jump.ip_rel_memory_address())
}

/// Whether the code at `target` jumps to an address in a register or on
/// the stack at once: a thunk of `-mindirect-branch` starts with a call over
/// its trap, `-mindirect-branch=thunk-extern` may give it any form. An entry
/// of the import table jumps through its slot instead.
fn goes_to_a_computed_address(image: &Image, target: u64) -> bool {
    let Ok(bytes) = image.read_code(target, 32) else {
        return true;
    };
    let mut decoder = Decoder::with_ip(64, &bytes, target, DecoderOptions::NONE);
    let first = decoder
        .iter()
        .find(|instruction| instruction.mnemonic() != Mnemonic::Endbr64);
    first.is_none_or(|first| match first.flow_control() {
        FlowControl::Call => (target..target + 64).contains(&first.near_branch_target()),
        FlowControl::IndirectBranch => !through_linkers_slot(image, &first),
        FlowControl::Return => true,
        _ => first.is_invalid(),
    })
}

/// Code outside every unwind row, as the source of a transfer.
const UNKNOWN: u64 = u64::MAX;

/// The rows a part is reached from, outside every part: none found yet,
/// one, or more than one (or unknown code).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Root {
    None,
    One(u64),
    Many,
}

impl Root {
    fn join(self, other: Root) -> Root {
        match (self, other) {
            (Root::None, other) | (other, Root::None) => other,
            (Root::One(a), Root::One(b)) if a == b => Root::One(a),
            _ => Root::Many,
        }
    }
}

/// The bytes of `start..end`, read in pieces. None when any cannot be read.
pub(crate) fn read_range(image: &Image, start: u64, end: u64) -> Option<Vec<u8>> {
    const PIECE: u64 = 64 * 1024;
    let mut bytes = Vec::new();
    let mut at = start;
    while at < end {
        let want = (end - at).min(PIECE) as usize;
        let piece = image.read_code(at, want).ok()?;
        if piece.is_empty() {
            return None;
        }
        at += piece.len() as u64;
        bytes.extend(piece);
    }
    Some(bytes)
}

/// What the code of one row reaches (see [`row_transfers`]).
#[derive(Debug, Default, PartialEq, Eq)]
struct Transfers {
    /// The targets of the reached instructions' direct jumps and calls, and
    /// of the entries of their proven jump tables.
    own: Vec<u64>,
    /// Of those, the targets of the direct unconditional jumps.
    jumps: Vec<u64>,
    /// Of those, the targets of the direct conditional jumps.
    branches: Vec<u64>,
    /// Of those, the targets of the direct calls.
    calls: Vec<u64>,
    /// The targets bytes no reached instruction covers could encode.
    unknown: Vec<u64>,
    /// The targets of the entries of the proven jump tables.
    landings: Vec<u64>,
    /// The addresses the reached instructions name relative to their own
    /// (`lea` and memory operands).
    addressed: Vec<u64>,
    /// The runs of bytes no reached instruction covers, by offset, whose
    /// every four bytes could encode an address so ([`every_address`]).
    uncovered: Vec<(usize, usize)>,
}

/// The targets of the direct jumps and calls of the row whose code is
/// `bytes` at `start`: those of the instructions reached by decoding from
/// `start` and from the row's other proven entries in `entries` (see
/// [`owners`]) and following the code's own direct jumps, its fall-through
/// (a call returns), and the entries of each jump table that `switches`
/// proves from the bytes alone (asked once, when the first indirect jump is
/// reached: each table's jump and the targets of its entries). Then the targets any byte that no reached instruction covers
/// could encode as the start of a direct jump or call ([`every_transfer`]),
/// which are not the row's: data the code jumps over, or code entered some
/// way the decoding does not see. When the reached instructions do not hold
/// together (one is invalid, runs past the row, or overlaps another), none
/// is the row's and every byte's are the second kind. With them, the
/// addresses the reached instructions name relative to themselves, and the
/// runs of bytes none covers, whose addresses [`owners`] reads only when
/// some row may be a part they would rule out.
fn row_transfers(
    bytes: &[u8],
    start: u64,
    entries: &[u64],
    switches: impl FnOnce() -> Vec<(u64, Vec<u64>)>,
) -> Transfers {
    match descend(bytes, start, entries, switches) {
        Some(Descent {
            targets,
            jumps,
            branches,
            calls,
            landings,
            addressed,
            covered,
        }) => {
            let mut uncovered: Vec<(usize, usize)> = Vec::new();
            for at in (0..bytes.len()).filter(|at| !covered[*at]) {
                match uncovered.last_mut() {
                    Some((_, end)) if *end == at => *end = at + 1,
                    _ => uncovered.push((at, at + 1)),
                }
            }
            Transfers {
                own: targets,
                jumps,
                branches,
                calls,
                unknown: every_transfer(bytes, start, |at| !covered[at]),
                landings,
                addressed,
                uncovered,
            }
        }
        None => Transfers {
            unknown: every_transfer(bytes, start, |_| true),
            uncovered: vec![(0, bytes.len())],
            ..Transfers::default()
        },
    }
}

/// See [`row_transfers`]: what the reached instructions give, and per byte
/// whether a reached instruction covers it.
struct Descent {
    targets: Vec<u64>,
    jumps: Vec<u64>,
    branches: Vec<u64>,
    calls: Vec<u64>,
    landings: Vec<u64>,
    addressed: Vec<u64>,
    covered: Vec<bool>,
}

/// See [`row_transfers`]. None when the reached instructions do not hold
/// together.
fn descend(
    bytes: &[u8],
    start: u64,
    entries: &[u64],
    switches: impl FnOnce() -> Vec<(u64, Vec<u64>)>,
) -> Option<Descent> {
    let end = start + bytes.len() as u64;
    let mut switches = Some(switches);
    let mut tables: Vec<(u64, Vec<u64>)> = Vec::new();
    let mut reached: BTreeMap<u64, u64> = BTreeMap::new();
    let mut targets = Vec::new();
    let mut jumps = Vec::new();
    let mut branches = Vec::new();
    let mut calls = Vec::new();
    let mut landings = Vec::new();
    let mut addressed = Vec::new();
    let mut pending = vec![start];
    pending.extend(entries);
    while let Some(at) = pending.pop() {
        if !(start..end).contains(&at) || reached.contains_key(&at) {
            continue;
        }
        let offset = (at - start) as usize;
        let mut decoder = Decoder::with_ip(64, &bytes[offset..], at, DecoderOptions::NONE);
        let instruction = decoder.decode();
        if instruction.is_invalid() || instruction.next_ip() > end {
            return None;
        }
        reached.insert(at, instruction.next_ip());
        if instruction.is_ip_rel_memory_operand() {
            addressed.push(instruction.ip_rel_memory_address());
        }
        let next = instruction.next_ip();
        let direct = matches!(
            instruction.op0_kind(),
            iced_x86::OpKind::NearBranch16
                | iced_x86::OpKind::NearBranch32
                | iced_x86::OpKind::NearBranch64
        );
        match instruction.flow_control() {
            FlowControl::Next | FlowControl::Interrupt | FlowControl::IndirectCall => {
                pending.push(next);
            }
            FlowControl::Call => {
                pending.push(next);
                if direct {
                    targets.push(instruction.near_branch_target());
                    calls.push(instruction.near_branch_target());
                }
            }
            FlowControl::ConditionalBranch => {
                pending.push(next);
                if direct {
                    targets.push(instruction.near_branch_target());
                    branches.push(instruction.near_branch_target());
                    pending.push(instruction.near_branch_target());
                }
            }
            FlowControl::UnconditionalBranch if direct => {
                targets.push(instruction.near_branch_target());
                jumps.push(instruction.near_branch_target());
                pending.push(instruction.near_branch_target());
            }
            FlowControl::IndirectBranch => {
                if let Some(switches) = switches.take() {
                    tables = switches();
                }
                for (_, entries) in tables.iter().filter(|(jump, _)| *jump == at) {
                    targets.extend(entries);
                    landings.extend(entries);
                    pending.extend(entries);
                }
            }
            _ => {}
        }
    }
    let mut covered = vec![false; bytes.len()];
    let mut last_end = start;
    for (&at, &next) in &reached {
        if at < last_end {
            return None;
        }
        covered[(at - start) as usize..(next - start) as usize].fill(true);
        last_end = next;
    }
    Some(Descent {
        targets,
        jumps,
        branches,
        calls,
        landings,
        addressed,
        covered,
    })
}

/// See [`owners`]: every address any four bytes of `bytes` (at `start`)
/// that begin at an offset in `offsets` could name as the displacement of
/// an operand relative to the instruction's end, which lies right after
/// them or after an immediate of one, two or four bytes: more addresses
/// than there are, never fewer.
fn every_address(bytes: &[u8], start: u64, offsets: std::ops::Range<usize>) -> Vec<u64> {
    let mut addresses = Vec::new();
    for at in offsets.start..offsets.end.min(bytes.len().saturating_sub(3)) {
        let raw: [u8; 4] = bytes[at..at + 4].try_into().expect("four bytes");
        let displacement = i64::from(i32::from_le_bytes(raw));
        let after = start + (at + 4) as u64;
        for immediate in [0u64, 1, 2, 4] {
            addresses.push((after + immediate).wrapping_add_signed(displacement));
        }
    }
    addresses
}

/// See [`row_transfers`]: every target any byte of `bytes` (at `start`)
/// that `consider` admits, by its offset, could encode as the start of a
/// direct jump or call (`e8`, `e9`, `eb`, `70`-`7f`, `e0`-`e3`,
/// `0f 80`-`0f 8f`): more targets than there are, never fewer.
fn every_transfer(bytes: &[u8], start: u64, consider: impl Fn(usize) -> bool) -> Vec<u64> {
    let mut targets = Vec::new();
    for at in (0..bytes.len()).filter(|at| consider(*at)) {
        let (size, field, wide) = match bytes[at] {
            0xe8 | 0xe9 => (5, at + 1, true),
            0x0f if bytes.get(at + 1).is_some_and(|byte| byte & 0xf0 == 0x80) => (6, at + 2, true),
            0xeb | 0x70..=0x7f | 0xe0..=0xe3 => (2, at + 1, false),
            _ => continue,
        };
        let displacement = if wide {
            let Some(raw) = bytes.get(field..field + 4) else {
                continue;
            };
            i64::from(i32::from_le_bytes(raw.try_into().expect("four bytes")))
        } else {
            let Some(raw) = bytes.get(field) else {
                continue;
            };
            i64::from(*raw as i8)
        };
        targets.push((start + (at + size) as u64).wrapping_add_signed(displacement));
    }
    targets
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

    /// A row that starts with a jump over six bytes of data whose first
    /// two read as `jbe`: the jump's target is the row's, the `jbe`'s is
    /// not; nor is anything a byte the decoding never reaches could encode.
    #[test]
    fn bytes_a_row_jumps_over_enter_nothing_of_its_own() {
        let bytes = [
            0xeb, 0x06, // jmp .+8
            0x76, 0x30, // data: jbe .+0x32 read as code
            0x0f, 0x1f, 0x40, 0x00, // data: nopl read as code
            0xe9, 0x10, 0x00, 0x00, 0x00, // jmp .+0x15
            0xc3, // ret
            0xe8, 0x00, 0x01, 0x00, 0x00, // never reached: call
        ];
        let Transfers { own, unknown, .. } = row_transfers(&bytes, 0x1000, &[], Vec::new);
        assert_eq!(own, vec![0x1008, 0x101d]);
        assert_eq!(unknown, vec![0x1034, 0x1113]);
    }

    /// An indirect jump's targets are the row's only when a proven table
    /// gives them; the code they reach is decoded as the row's.
    #[test]
    fn a_jump_table_enters_only_where_its_proof_says() {
        let bytes = [
            0xff, 0xe0, // jmp *%rax
            0xeb, 0x10, // jmp .+0x12, a case
        ];
        let Transfers { own, unknown, .. } =
            row_transfers(&bytes, 0x1000, &[], || vec![(0x1000, vec![0x2000, 0x1002])]);
        assert_eq!(own, vec![0x2000, 0x1002, 0x1014]);
        assert!(unknown.is_empty());
        let Transfers { own, unknown, .. } = row_transfers(&bytes, 0x1000, &[], Vec::new);
        assert!(own.is_empty());
        assert_eq!(unknown, vec![0x1014]);
    }

    /// Code only the unwinder enters is the row's when its call-site table
    /// states it as a landing pad, and otherwise not.
    #[test]
    fn a_landing_pad_s_code_is_the_row_s() {
        let bytes = [
            0xc3, // ret
            0xe9, 0x10, 0x00, 0x00, 0x00, // landing pad: jmp .+0x15
        ];
        let Transfers { own, unknown, .. } = row_transfers(&bytes, 0x1000, &[0x1001], Vec::new);
        assert_eq!(own, vec![0x1016]);
        assert!(unknown.is_empty());
        let Transfers { own, unknown, .. } = row_transfers(&bytes, 0x1000, &[], Vec::new);
        assert!(own.is_empty());
        assert_eq!(unknown, vec![0x1016]);
    }

    /// The addresses code names relative to itself: exactly those of the
    /// reached instructions, and any some four other bytes could give.
    #[test]
    fn code_names_addresses_relative_to_itself() {
        let bytes = [
            0x48, 0x8d, 0x05, 0x10, 0x00, 0x00, 0x00, // lea 0x10(%rip),%rax
            0xc3, // ret
            0x48, 0x8d, 0x05, 0x20, 0x00, 0x00, 0x00, // never reached
        ];
        let transfers = row_transfers(&bytes, 0x1000, &[], Vec::new);
        assert_eq!(transfers.addressed, vec![0x1017]);
        assert_eq!(transfers.uncovered, vec![(8, 15)]);
        let loose = every_address(&bytes, 0x1000, 8..15);
        assert!(loose.contains(&0x102f));
        assert!(!loose.contains(&0x1027));
    }

    /// Reached instructions that overlap: nothing is the row's.
    #[test]
    fn overlapping_instructions_make_every_transfer_unknown() {
        let bytes = [0xeb, 0xff, 0xc0, 0xc3]; // jmp .+1 into itself
        let Transfers { own, unknown, .. } = row_transfers(&bytes, 0x1000, &[], Vec::new);
        assert!(own.is_empty());
        assert_eq!(unknown, vec![0x1001]);
    }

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
            owners(&image).cold,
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
