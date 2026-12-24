//! Guarded x86-64 dispatch tables in the forms the fixed sequence of
//! [`super::infer_guarded`] does not cover:
//!
//! * MSVC image-relative tables: `mov ecx, [rbase + rax*4 + rva]`,
//!   `add rcx, rbase`, `jmp rcx`, where `rbase` holds the image base and
//!   each row is an unsigned 32-bit RVA;
//! * MSVC byte maps that translate the guarded selector to a slot in
//!   a second, immutable table of 32-bit image-relative rows;
//! * absolute 8-byte tables of non-PIE ELF images:
//!   `jmp qword ptr [rax*8 + table]` or a load of the row and `jmp rax`;
//! * GCC and Clang tables whose base register was loaded outside the
//!   dispatch block, whose selector is reloaded from the memory operand the
//!   guard compared, or whose index is sign-extended (`movsxd`, `cdqe`) from
//!   a value the unsigned guard bounds below 2^31.
//!
//! Register contents at the guard come from a forward data-flow pass over
//! the function graph that tracks two facts per general-purpose register:
//! an address loaded by `lea reg, [rip + disp]`, and an upper bound on the
//! register's set bits from a zero-extending write (a 32-bit destination,
//! `movzx`). A call keeps only the registers the image's calling convention
//! preserves, and a table whose recovery relies on such a register records
//! that assumption in its evidence.

use std::collections::{BTreeMap, BTreeSet};

use iced_x86::{
    Code, FlowControl, Instruction, InstructionInfoFactory, OpAccess, OpKind, Register,
};

use super::{
    CONVENTION_NOTE_END, Dispatch, IndexRemapEvidence, JumpTableEntry, JumpTableEvidence,
    PeSwitchProfile, RELOADED_SELECTOR_NOTE, SelectorProof, decode_any,
};
use crate::analysis::{FunctionGraph, InstructionRecord};
use crate::image::Image;

/// Largest table this recovery reads. The guard's bound gives the count.
const MAX_ENTRIES: u64 = 512;
/// Longest dispatch block, in instructions, between the guard and the jump.
const MAX_DISPATCH_INSTRUCTIONS: usize = 12;
/// Allows a short prologue between the bounds check and table load.
const MAX_PROSPERO_DISPATCH_INSTRUCTIONS: usize = 16;
/// The compiler schedules the code all cases share between the guard and
/// the jump: a prologue, spills, or a whole matrix inverse. Every
/// instruction of the block is followed whatever their number, so this only
/// bounds the work.
const MAX_WIDENED_DISPATCH_INSTRUCTIONS: usize = 1024;
/// Bound on data-flow block visits per block.
const MAX_VISITS_PER_BLOCK: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fact {
    Unknown,
    /// Bits at and above `bits` are zero.
    Narrow {
        bits: u8,
        assumed: bool,
    },
    /// All 64 bits are the sign extension of the low 32 bits.
    SignExtended32 {
        assumed: bool,
    },
    /// The address `lea reg, [rip + disp]` produced.
    Address {
        address: u64,
        assumed: bool,
    },
}

impl Fact {
    fn meet(self, other: Self) -> Self {
        match (self, other) {
            (a, b) if a == b => a,
            (
                Self::Narrow {
                    bits: a,
                    assumed: x,
                },
                Self::Narrow {
                    bits: b,
                    assumed: y,
                },
            ) => Self::Narrow {
                bits: a.max(b),
                assumed: x || y,
            },
            (
                Self::Address {
                    address: a,
                    assumed: x,
                },
                Self::Address {
                    address: b,
                    assumed: y,
                },
            ) if a == b => Self::Address {
                address: a,
                assumed: x || y,
            },
            (Self::SignExtended32 { assumed: a }, Self::SignExtended32 { assumed: b }) => {
                Self::SignExtended32 { assumed: a || b }
            }
            _ => Self::Unknown,
        }
    }

    fn assume(self) -> Self {
        match self {
            Self::Narrow { bits, .. } => Self::Narrow {
                bits,
                assumed: true,
            },
            Self::Address { address, .. } => Self::Address {
                address,
                assumed: true,
            },
            Self::SignExtended32 { .. } => Self::SignExtended32 { assumed: true },
            Self::Unknown => Self::Unknown,
        }
    }
}

type State = [Fact; 16];

fn gpr(register: Register) -> Option<usize> {
    let full = register.full_register();
    (Register::RAX..=Register::R15)
        .contains(&full)
        .then(|| full as usize - Register::RAX as usize)
}

/// Registers a callee preserves: RBX, RBP, RSP and R12 to R15 under the
/// System V AMD64 ABI, and RSI and RDI as well under the Microsoft x64
/// convention.
fn preserved(format: &str, index: usize) -> bool {
    matches!(index, 3 | 4 | 5 | 12..=15) || (format == "pe" && matches!(index, 6 | 7))
}

/// Register facts at the start of every block.
pub(super) struct Facts {
    entry: BTreeMap<u64, State>,
    tracks_address_copies: bool,
    pe_profile: PeSwitchProfile,
    interior_call_paths: BTreeSet<u64>,
    unknown_interior_call_path: bool,
}

impl Facts {
    pub(super) fn compute(
        image: &Image,
        graph: &FunctionGraph,
        prospero: bool,
        pe_profile: PeSwitchProfile,
    ) -> Self {
        let format = image.info.format.as_str();
        Self::compute_for(format, graph, prospero, pe_profile)
    }

    fn compute_for(
        format: &str,
        graph: &FunctionGraph,
        tracks_address_copies: bool,
        pe_profile: PeSwitchProfile,
    ) -> Self {
        let index: BTreeMap<u64, usize> = graph
            .blocks
            .iter()
            .enumerate()
            .map(|(position, block)| (block.start, position))
            .collect();
        let mut entry: BTreeMap<u64, State> = BTreeMap::new();
        entry.insert(graph.entry, [Fact::Unknown; 16]);
        let mut visits = vec![0usize; graph.blocks.len()];
        let mut work = vec![graph.entry];
        while let Some(start) = work.pop() {
            let Some(&position) = index.get(&start) else {
                continue;
            };
            visits[position] += 1;
            if visits[position] > MAX_VISITS_PER_BLOCK {
                // Give up on precision rather than iterate without bound:
                // the block starts with nothing known, and that state still
                // flows to its successors below, so no successor keeps a
                // fact computed from an earlier, more precise entry state.
                // Unknown is the bottom of the meet, so the entry cannot
                // change again and the block is not revisited.
                entry.insert(start, [Fact::Unknown; 16]);
            }
            let block = &graph.blocks[position];
            let mut state = entry[&start];
            for record in &block.instructions {
                transfer(
                    format,
                    record,
                    &mut state,
                    tracks_address_copies,
                    pe_profile,
                );
            }
            for successor in &block.successors {
                if !index.contains_key(successor) {
                    continue;
                }
                let merged = match entry.get(successor) {
                    None => state,
                    Some(previous) => {
                        let mut merged = *previous;
                        for (fact, incoming) in merged.iter_mut().zip(state) {
                            *fact = fact.meet(incoming);
                        }
                        merged
                    }
                };
                if entry.get(successor) != Some(&merged) {
                    entry.insert(*successor, merged);
                    work.push(*successor);
                }
            }
        }
        // A block reached by an edge from outside the graph, such as the
        // entry of a loop that is also the function entry, keeps the meet.
        if let Some(state) = entry.get_mut(&graph.entry)
            && graph
                .blocks
                .iter()
                .any(|block| block.successors.contains(&graph.entry))
        {
            // The entry also has unknown incoming state from the caller.
            *state = [Fact::Unknown; 16];
        }
        // An interior call can enter a block without executing instructions
        // that established its incoming register or flag facts. Only paths
        // reachable from those entries can affect a dispatch proof.
        let mut interior_call_paths = BTreeSet::new();
        let mut unknown_interior_call_path = false;
        if tracks_address_copies || pe_profile >= PeSwitchProfile::Reentry {
            let mut work = Vec::new();
            for &target in &graph.call_targets {
                if target == graph.entry {
                    continue;
                }
                let previous = graph.blocks.partition_point(|block| block.start <= target);
                if let Some(block) = previous.checked_sub(1).map(|index| &graph.blocks[index])
                    && block.instructions.last().is_some_and(|last| {
                        target < last.address.saturating_add(u64::from(last.size))
                    })
                {
                    if block
                        .instructions
                        .binary_search_by_key(&target, |record| record.address)
                        .is_err()
                    {
                        unknown_interior_call_path = true;
                    }
                    work.push(block.start);
                }
            }
            while let Some(start) = work.pop() {
                if let Some(&position) = index.get(&start)
                    && interior_call_paths.insert(start)
                {
                    let block = &graph.blocks[position];
                    unknown_interior_call_path |= block.instructions.last().is_some_and(|record| {
                        record.flow == "indirect_branch" && record.successors.is_empty()
                    });
                    work.extend(block.successors.iter().copied());
                }
            }
        }
        Self {
            entry,
            tracks_address_copies,
            pe_profile,
            interior_call_paths,
            unknown_interior_call_path,
        }
    }

    fn at(&self, format: &str, block: &crate::analysis::Block, end: usize) -> Option<State> {
        if self.tracks_address_copies
            && (self.unknown_interior_call_path || self.interior_call_paths.contains(&block.start))
        {
            return None;
        }
        let mut state = *self.entry.get(&block.start)?;
        for record in block.instructions.get(..end)? {
            transfer(
                format,
                record,
                &mut state,
                self.tracks_address_copies,
                self.pe_profile,
            );
        }
        Some(state)
    }
}

fn transfer(
    format: &str,
    record: &InstructionRecord,
    state: &mut State,
    tracks_address_copies: bool,
    pe_profile: PeSwitchProfile,
) {
    if matches!(record.flow.as_str(), "call" | "indirect_call") {
        // A call the Go runtime tables name follows Go's internal ABI, which
        // has no callee-saved general-purpose register: only the stack
        // pointer comes back as it was.
        let go = record.go_call.is_some();
        for (index, fact) in state.iter_mut().enumerate() {
            let kept = if go {
                index == 4
            } else {
                preserved(format, index)
            };
            *fact = if kept { fact.assume() } else { Fact::Unknown };
        }
        return;
    }
    let Some(instruction) = decode_any(record) else {
        *state = [Fact::Unknown; 16];
        return;
    };
    // A full-width register move can carry a RIP-relative table base
    // through a temporary register on a path that returns to the guard.
    let copy = if tracks_address_copies
        && matches!(instruction.code(), Code::Mov_r64_rm64 | Code::Mov_rm64_r64)
        && instruction.op0_kind() == OpKind::Register
        && instruction.op1_kind() == OpKind::Register
    {
        gpr(instruction.op1_register())
            .map(|index| state[index])
            .filter(|fact| matches!(fact, Fact::Address { .. }))
    } else {
        None
    };
    let mut factory = InstructionInfoFactory::new();
    let info = factory.info(&instruction);
    for used in info.used_registers() {
        if matches!(
            used.access(),
            OpAccess::Read | OpAccess::CondRead | OpAccess::None
        ) {
            continue;
        }
        let Some(index) = gpr(used.register()) else {
            continue;
        };
        state[index] = written_fact(
            &instruction,
            used.register(),
            used.access(),
            copy,
            pe_profile,
        );
    }
}

fn written_fact(
    instruction: &Instruction,
    register: Register,
    access: OpAccess,
    copy: Option<Fact>,
    pe_profile: PeSwitchProfile,
) -> Fact {
    let destination = instruction.op_count() > 0
        && instruction.op0_kind() == OpKind::Register
        && instruction.op0_register().full_register() == register.full_register()
        && matches!(access, OpAccess::Write | OpAccess::ReadWrite);
    if !destination {
        return Fact::Unknown;
    }
    if let Some(copy) = copy {
        return copy;
    }
    match instruction.code() {
        Code::Movsxd_r64_rm32 if pe_profile >= PeSwitchProfile::Reentry => {
            Fact::SignExtended32 { assumed: false }
        }
        // A sign-extended byte or word also equals a sign extension of its
        // low DWORD. The 32-bit destination forms zero the upper half.
        Code::Movsx_r64_rm8 | Code::Movsx_r64_rm16 if pe_profile == PeSwitchProfile::Bounds => {
            Fact::SignExtended32 { assumed: false }
        }
        Code::Lea_r64_m if instruction.is_ip_rel_memory_operand() => Fact::Address {
            address: instruction.ip_rel_memory_address(),
            assumed: false,
        },
        Code::Movzx_r32_rm8 => Fact::Narrow {
            bits: 8,
            assumed: false,
        },
        Code::Movzx_r32_rm16 => Fact::Narrow {
            bits: 16,
            assumed: false,
        },
        // iced reports a 32-bit destination as a write of the 64-bit
        // register it zero-extends into.
        _ if instruction.op0_register().size() == 4 => Fact::Narrow {
            bits: 32,
            assumed: false,
        },
        _ => Fact::Unknown,
    }
}

/// The bounded quantity of a guard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Selector {
    /// A register whose low `bits` were compared.
    Register { index: usize, bits: u8 },
    /// A memory operand the guard compared, reloaded by the dispatch.
    Memory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Abstract {
    Unknown,
    /// The low `bits` of the register are the guarded selector; bits above
    /// them are unknown.
    Low(u8),
    /// The whole register is the guarded selector, below the count.
    Index,
    /// The zero-extended byte read from the selector map.
    RemappedIndex(u64),
    Constant(u64),
    /// The whole register is the guarded selector times a row size, from
    /// `lea r64, [index*scale]` (unoptimised GCC).
    Scaled(u8),
    Row {
        table: u64,
        bytes: u8,
        signed: bool,
        remap_address: Option<u64>,
    },
    Target {
        table: u64,
        base: u64,
        signed: bool,
        remap_address: Option<u64>,
    },
}

pub(super) fn infer(
    image: &Image,
    graph: &FunctionGraph,
    facts: &Facts,
    block: &crate::analysis::Block,
    prospero: bool,
    pe_profile: PeSwitchProfile,
    widened: bool,
) -> Option<Dispatch> {
    let format = image.info.format.as_str();
    let branch_position = block.instructions.len().checked_sub(1)?;
    let compare_position = if widened && !prospero {
        guard_compare(block)?
    } else {
        branch_position.checked_sub(1)?
    };
    let compare_record = &block.instructions[compare_position];
    let branch_record = &block.instructions[branch_position];
    let compare = decode_any(compare_record)?;
    let branch = decode_any(branch_record)?;
    // `cmp x, n; ja default` admits 0 ..= n; with `jae` (widened) the
    // dispatch is reached for 0 ..= n - 1.
    let below = widened && matches!(branch.code(), Code::Jae_rel8_64 | Code::Jae_rel32_64);
    if !(below || matches!(branch.code(), Code::Ja_rel8_64 | Code::Ja_rel32_64))
        || (compare_position + 1 == branch_position && compare.next_ip() != branch.ip())
        || compare.mnemonic() != iced_x86::Mnemonic::Cmp
        || !plain(compare_record)
    {
        return None;
    }
    let immediate_count = if below {
        guarded_count(&compare)
            .and_then(|count| count.checked_sub(1))
            .filter(|count| *count > 0)
    } else {
        guarded_count(&compare)
    };
    if below && immediate_count.is_none() {
        return None;
    }
    if immediate_count.is_none()
        && (pe_profile != PeSwitchProfile::Bounds
            || !matches!(compare.code(), Code::Cmp_rm32_r32 | Code::Cmp_r32_rm32)
            || compare.op0_kind() != OpKind::Register
            || compare.op1_kind() != OpKind::Register)
    {
        return None;
    }
    let (selector, selector_name) = match compare.op0_kind() {
        OpKind::Register => {
            let register = compare.op0_register();
            let index = gpr(register)?;
            let bits = (register.size() * 8) as u8;
            if register_is_high_byte(register) {
                return None;
            }
            (
                Selector::Register { index, bits },
                format!("{register:?}").to_ascii_lowercase(),
            )
        }
        OpKind::Memory => (Selector::Memory, "memory".to_owned()),
        _ => return None,
    };
    // Between the comparison and its branch: nothing that writes the flags
    // (checked by `guard_compare`) or the compared register, or the
    // registers that address a compared memory operand. A store there is
    // covered by the reloaded selector's assumption, which a switch shows
    // only when the decompiler proves both loads read one memory state.
    for record in &block.instructions[compare_position + 1..branch_position] {
        let instruction = decode_any(record)?;
        let mut factory = InstructionInfoFactory::new();
        let info = factory.info(&instruction);
        let writes_selector = info.used_registers().iter().any(|used| {
            !matches!(
                used.access(),
                OpAccess::Read | OpAccess::CondRead | OpAccess::None
            ) && match selector {
                Selector::Register { index, .. } => gpr(used.register()) == Some(index),
                // The registers that address the compared operand.
                Selector::Memory => {
                    [compare.memory_base(), compare.memory_index()]
                        .iter()
                        .any(|register| {
                            gpr(*register).is_some() && gpr(*register) == gpr(used.register())
                        })
                }
            }
        });
        if writes_selector {
            return None;
        }
    }
    let default_address = branch.near_branch_target();
    let fallthrough = branch.next_ip();
    let dispatch = graph
        .blocks
        .iter()
        .find(|candidate| candidate.start == fallthrough)?;
    let max_instructions = if prospero {
        MAX_PROSPERO_DISPATCH_INSTRUCTIONS
    } else if widened {
        MAX_WIDENED_DISPATCH_INSTRUCTIONS
    } else {
        MAX_DISPATCH_INSTRUCTIONS
    };
    if dispatch.instructions.len() > max_instructions
        || dispatch
            .instructions
            .last()
            .is_none_or(|record| record.flow != "indirect_branch")
        || (facts.tracks_address_copies && facts.interior_call_paths.contains(&dispatch.start))
    {
        return None;
    }
    let (count, selector_proof) = match immediate_count {
        Some(count) => (count, None),
        None if pe_profile == PeSwitchProfile::Bounds
            && !facts.unknown_interior_call_path
            && !facts.interior_call_paths.contains(&block.start)
            && !facts.interior_call_paths.contains(&dispatch.start)
            && dispatch.instructions.last()?.flow == "indirect_branch" =>
        {
            let proof = super::constant::prove(graph, block, &compare)?;
            let count = u64::from(proof.value) + 1;
            if count > MAX_ENTRIES {
                return None;
            }
            (
                count,
                Some(SelectorProof::RegisterBound {
                    compare_address: compare.ip(),
                    bound_register: format!("{:?}", compare.op1_register()).to_ascii_lowercase(),
                    upper_bound: proof.value,
                    definition_addresses: proof.definition_addresses,
                }),
            )
        }
        None => return None,
    };
    let mut state = facts.at(format, block, branch_position)?;
    let mut assumptions = Vec::new();
    let mut alternate_guard_address = None;
    if prospero {
        // Clang can duplicate the compare, with JA leaving the dispatch and
        // JBE entering it. The two admitted paths must agree on the incoming
        // register facts used to evaluate the same table.
        for predecessor in graph.blocks.iter().filter(|candidate| {
            candidate.start != block.start && candidate.successors.contains(&fallthrough)
        }) {
            let [.., other_compare, other_branch] = predecessor.instructions.as_slice() else {
                return None;
            };
            let other_jump = decode_any(other_branch)?;
            if alternate_guard_address.is_some()
                || other_compare.bytes != compare_record.bytes
                || other_compare
                    .address
                    .checked_add(u64::from(other_compare.size))
                    != Some(other_jump.ip())
                || !matches!(other_jump.code(), Code::Jbe_rel8_64 | Code::Jbe_rel32_64)
                || other_jump.near_branch_target() != fallthrough
                || other_jump.next_ip() != default_address
            {
                return None;
            }
            let other = facts.at(format, predecessor, predecessor.instructions.len() - 2)?;
            for (fact, incoming) in state.iter_mut().zip(other) {
                *fact = fact.meet(incoming);
            }
            alternate_guard_address = Some(other_jump.ip());
        }
    }
    let mut registers = [Abstract::Unknown; 16];
    for (index, fact) in state.iter().enumerate() {
        if let Fact::Address { address, assumed } = fact {
            registers[index] = Abstract::Constant(*address);
            if *assumed {
                assumptions.push(index);
            }
        }
    }
    if let Selector::Register { index, bits } = selector {
        registers[index] = match state[index] {
            Fact::Narrow {
                bits: narrow,
                assumed,
            } if narrow <= bits => {
                if assumed {
                    assumptions.push(index);
                }
                Abstract::Index
            }
            Fact::SignExtended32 { assumed }
                if bits == 32
                    && count <= 1 << 31
                    && !facts.unknown_interior_call_path
                    && !facts.interior_call_paths.contains(&block.start)
                    && !facts.interior_call_paths.contains(&dispatch.start) =>
            {
                // The unsigned CMP/JA excludes every low DWORD with bit 31
                // set, so the earlier sign extension leaves the upper bits zero.
                if assumed {
                    assumptions.push(index);
                }
                Abstract::Index
            }
            _ if bits == 64 => Abstract::Index,
            _ => Abstract::Low(bits),
        };
    }
    let evaluated = evaluate_dispatch(
        dispatch, &compare, selector, count, registers, pe_profile, widened,
    );
    let (evaluated, count, selector_proof, selector_name) = match (evaluated, selector) {
        (Some(evaluated), _) => (evaluated, count, selector_proof, selector_name),
        // The dispatch indexes the table with the compared value shifted
        // right, computed before the guard: `mov eax, esi; shr eax, 3;
        // cmp esi, 0x2f; ja default`.
        (None, Selector::Register { index, bits: 32 }) if widened && selector_proof.is_none() => {
            shifted_index(block, compare_position, branch_position, index)
                .into_iter()
                .find_map(|(derived, shift, calculations)| {
                    let rows = ((count - 1) >> shift) + 1;
                    let mut shifted = registers;
                    shifted[index] = Abstract::Unknown;
                    shifted[derived] = Abstract::Index;
                    let derived_selector = Selector::Register {
                        index: derived,
                        bits: 32,
                    };
                    let evaluated = evaluate_dispatch(
                        dispatch,
                        &compare,
                        derived_selector,
                        rows,
                        shifted,
                        pe_profile,
                        widened,
                    )?;
                    let proof = SelectorProof::RoundedUnsigned {
                        compare_address: compare.ip(),
                        source: selector_name.clone(),
                        input_upper_bound: count - 1,
                        addend: 0,
                        mask: u64::MAX,
                        shift,
                        calculation_addresses: calculations,
                    };
                    Some((
                        evaluated,
                        rows,
                        Some(proof),
                        REGISTER_NAMES[derived].to_owned(),
                    ))
                })?
        }
        (None, _) => return None,
    };
    let EvaluatedDispatch {
        jump,
        table_address,
        row_bytes,
        signed,
        base,
        remap_address,
    } = evaluated;
    let dispatch_end = jump.next_ip();
    let guarded_start = compare.ip();
    let valid_destination = |address: u64| {
        !(guarded_start..dispatch_end).contains(&address) && image.is_executable_address(address)
    };
    if !valid_destination(default_address) || table_address % u64::from(row_bytes) != 0 {
        return None;
    }
    let width = usize::from(row_bytes);
    let len = count as usize * width;
    let remap = match remap_address {
        Some(address) => Some(super::remap::read(image, address, count, table_address)?),
        None => None,
    };
    let data_spans = match (remap_address, &remap) {
        (Some(address), Some(remap)) => Some([
            address..address.checked_add(count)?,
            table_address..table_address.checked_add(remap.target_rows.len() as u64)?,
        ]),
        _ => None,
    };
    if let Some(spans) = &data_spans
        && (facts.interior_call_paths.contains(&block.start)
            || facts.interior_call_paths.contains(&dispatch.start)
            || facts.unknown_interior_call_path
            || graph
                .blocks
                .iter()
                .flat_map(|block| &block.instructions)
                .any(|instruction| {
                    spans.iter().any(|span| {
                        instruction.address < span.end
                            && span.start
                                < instruction
                                    .address
                                    .saturating_add(u64::from(instruction.size))
                    })
                }))
    {
        return None;
    }
    let outside_data = |address| {
        data_spans
            .as_ref()
            .is_none_or(|spans| spans.iter().all(|span| !span.contains(&address)))
    };
    if !outside_data(default_address) {
        return None;
    }
    let (table_file_offset, bytes) = if let Some(remap) = &remap {
        (remap.target_file_offset, Vec::new())
    } else if prospero {
        if row_bytes != 4 || !signed || base != Some(table_address) || selector == Selector::Memory
        {
            return None;
        }
        image
            .read_prospero_dispatch_table(table_address, len)
            .ok()?
    } else {
        image.read_static_dispatch_table(table_address, len).ok()?
    };
    let mut entries = Vec::with_capacity(count as usize);
    for index in 0..count as usize {
        let mapped_row;
        let (slot, row) = if let Some(remap) = &remap {
            let (slot, raw) = remap.target_row(index)?;
            mapped_row = raw;
            (usize::from(slot), &mapped_row[..])
        } else {
            (index, bytes.get(index * width..(index + 1) * width)?)
        };
        let target_address = match (row_bytes, base) {
            (4, Some(base)) => {
                let word = u32::from_le_bytes(row.try_into().ok()?);
                if signed {
                    base.checked_add_signed(i64::from(word as i32))?
                } else {
                    base.checked_add(u64::from(word))?
                }
            }
            (8, None) => u64::from_le_bytes(row.try_into().ok()?),
            _ => return None,
        };
        if !valid_destination(target_address) || !outside_data(target_address) {
            return None;
        }
        let offset = (slot * width) as u64;
        entries.push(JumpTableEntry {
            index: index as u32,
            entry_address: table_address.checked_add(offset)?,
            file_offset: table_file_offset.checked_add(offset)?,
            bytes: row.iter().map(|byte| format!("{byte:02x}")).collect(),
            target_address,
        });
    }
    let index_remap = remap_address
        .zip(remap)
        .map(|(address, remap)| IndexRemapEvidence {
            address,
            file_offset: remap.remap_file_offset,
            bytes: remap
                .remap_bytes
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
        });
    let encoding = table_encoding(row_bytes, signed, base, table_address);
    let mut notes = Vec::new();
    assumptions.sort_unstable();
    assumptions.dedup();
    for index in assumptions {
        notes.push(format!(
            "{} keeps its value across a call, as the {} {CONVENTION_NOTE_END}",
            REGISTER_NAMES[index],
            if format == "pe" {
                "Microsoft x64"
            } else {
                "System V AMD64"
            }
        ));
    }
    if prospero {
        notes.push(
            "Prospero table bytes are invariant under the validated static fixup map".to_owned(),
        );
    }
    if selector == Selector::Memory {
        notes.push(RELOADED_SELECTOR_NOTE.to_owned());
    }
    Some(Dispatch {
        jump_address: jump.ip(),
        protected_start: guarded_start.checked_add(1)?,
        compare_address: guarded_start,
        evidence: JumpTableEvidence {
            encoding: encoding.to_owned(),
            selector: selector_name,
            guard_address: branch.ip(),
            alternate_guard_address,
            reentry_guards: Vec::new(),
            default_address: Some(default_address),
            table_address,
            table_file_offset,
            target_base: base.filter(|base| *base != table_address),
            index_remap,
            selector_proof,
            entries,
            assumptions: notes,
        },
    })
}

/// A dispatch whose index is bounded by a mask rather than a guard:
/// `and edi, 7; lea rcx, [rip + table]; movsxd rdx, [rcx + rdi*4];
/// add rdx, rcx; jmp rdx`. An AND of a 32-bit register with 2^k - 1 leaves
/// its 64-bit register at most 2^k - 1 (a 32-bit destination clears bits
/// 63:32, Intel SDM volume 1, section 3.4.1.1), so the table has exactly
/// 2^k rows and the dispatch has no out-of-range branch. The last such AND
/// in the dispatch block is the selector extraction; the instructions after
/// it are evaluated as a guarded dispatch's are, with that register as the
/// index, and no transfer may enter between it and the jump.
pub(super) fn infer_masked(
    image: &Image,
    facts: &Facts,
    block: &crate::analysis::Block,
    pe_profile: PeSwitchProfile,
) -> Option<Dispatch> {
    let format = image.info.format.as_str();
    if block.instructions.last()?.flow != "indirect_branch" {
        return None;
    }
    let (position, mask, register) =
        block
            .instructions
            .iter()
            .enumerate()
            .rev()
            .find_map(|(position, record)| {
                let instruction = decode_any(record)?;
                let masked = matches!(
                    instruction.code(),
                    Code::And_rm32_imm8 | Code::And_rm32_imm32 | Code::And_EAX_imm32
                ) && instruction.op0_kind() == OpKind::Register;
                masked.then(|| {
                    (
                        position,
                        u64::from(instruction.immediate32()),
                        instruction.op0_register(),
                    )
                })
            })?;
    let count = mask.checked_add(1)?;
    if mask == 0 || !count.is_power_of_two() || count > MAX_ENTRIES {
        return None;
    }
    let and_record = &block.instructions[position];
    if !plain(and_record) {
        return None;
    }
    let and = decode_any(and_record)?;
    let index = gpr(register)?;
    let setup = &block.instructions[position + 1..];
    if setup.len() > MAX_WIDENED_DISPATCH_INSTRUCTIONS || setup.len() < 2 {
        return None;
    }
    let dispatch = crate::analysis::Block {
        start: setup[0].address,
        instructions: setup.to_vec(),
        successors: block.successors.clone(),
    };
    let state = facts.at(format, block, position + 1)?;
    let mut registers = [Abstract::Unknown; 16];
    let mut assumptions = Vec::new();
    for (at, fact) in state.iter().enumerate() {
        if let Fact::Address { address, assumed } = fact {
            registers[at] = Abstract::Constant(*address);
            if *assumed {
                assumptions.push(at);
            }
        }
    }
    registers[index] = Abstract::Index;
    let selector = Selector::Register { index, bits: 64 };
    let EvaluatedDispatch {
        jump,
        table_address,
        row_bytes,
        signed,
        base,
        remap_address,
    } = evaluate_dispatch(
        &dispatch, &and, selector, count, registers, pe_profile, true,
    )?;
    if remap_address.is_some() || table_address % u64::from(row_bytes) != 0 {
        return None;
    }
    let protected_start = and.next_ip();
    let dispatch_end = jump.next_ip();
    let valid_destination = |address: u64| {
        !(and.ip()..dispatch_end).contains(&address) && image.is_executable_address(address)
    };
    let width = usize::from(row_bytes);
    let (table_file_offset, bytes) = image
        .read_static_dispatch_table(table_address, count as usize * width)
        .ok()?;
    let mut entries = Vec::with_capacity(count as usize);
    for row_index in 0..count as usize {
        let row = bytes.get(row_index * width..(row_index + 1) * width)?;
        let target_address = match (row_bytes, base) {
            (4, Some(base)) => {
                let word = u32::from_le_bytes(row.try_into().ok()?);
                if signed {
                    base.checked_add_signed(i64::from(word as i32))?
                } else {
                    base.checked_add(u64::from(word))?
                }
            }
            (8, None) => u64::from_le_bytes(row.try_into().ok()?),
            _ => return None,
        };
        if !valid_destination(target_address) {
            return None;
        }
        let offset = (row_index * width) as u64;
        entries.push(JumpTableEntry {
            index: row_index as u32,
            entry_address: table_address.checked_add(offset)?,
            file_offset: table_file_offset.checked_add(offset)?,
            bytes: row.iter().map(|byte| format!("{byte:02x}")).collect(),
            target_address,
        });
    }
    let mut notes = Vec::new();
    assumptions.sort_unstable();
    assumptions.dedup();
    for at in assumptions {
        notes.push(format!(
            "{} keeps its value across a call, as the {} {CONVENTION_NOTE_END}",
            REGISTER_NAMES[at],
            if format == "pe" {
                "Microsoft x64"
            } else {
                "System V AMD64"
            }
        ));
    }
    Some(Dispatch {
        jump_address: jump.ip(),
        protected_start,
        compare_address: and.ip(),
        evidence: JumpTableEvidence {
            encoding: table_encoding(row_bytes, signed, base, table_address).to_owned(),
            selector: format!("{register:?}").to_ascii_lowercase(),
            guard_address: and.ip(),
            alternate_guard_address: None,
            reentry_guards: Vec::new(),
            default_address: None,
            table_address,
            table_file_offset,
            target_base: base.filter(|base| *base != table_address),
            index_remap: None,
            selector_proof: None,
            entries,
            assumptions: notes,
        },
    })
}

/// Most instructions between a guard's comparison and its branch.
const MAX_GUARD_GAP: usize = 64;

/// The position of the comparison whose flags the block's final branch
/// tests: the last instruction before the branch that writes the flags,
/// when every instruction after it falls through, is decoded without
/// prefixes and writes no flag (Intel SDM volume 1, section 3.4.3: only
/// flag writes change what a conditional branch tests). The caller checks
/// that they leave the compared value alone.
fn guard_compare(block: &crate::analysis::Block) -> Option<usize> {
    let branch_position = block.instructions.len().checked_sub(1)?;
    let mut expected = block.instructions[branch_position].address;
    for position in (0..branch_position).rev().take(MAX_GUARD_GAP + 1) {
        let record = &block.instructions[position];
        let instruction = decode_any(record)?;
        if instruction.next_ip() != expected {
            return None;
        }
        expected = instruction.ip();
        if instruction.rflags_modified() != 0 {
            return Some(position);
        }
        if !plain(record)
            || instruction.flow_control() != FlowControl::Next
            || matches!(record.flow.as_str(), "call" | "indirect_call")
        {
            return None;
        }
    }
    None
}

/// Registers that hold the compared 32-bit register shifted right at the
/// guard's branch, from the guard block's own instructions: `mov r32, s32`
/// copies the low DWORD and zero-extends it (Intel SDM volume 1, section
/// 3.4.1.1); `shr r32, imm` shifts the low DWORD and zero-extends the
/// result. Each candidate is the register, the shift relative to the
/// compared value, and the addresses of the instructions that computed it.
fn shifted_index(
    block: &crate::analysis::Block,
    compare_position: usize,
    branch_position: usize,
    selector: usize,
) -> Vec<(usize, u8, Vec<u64>)> {
    // Per register: an origin (a value the block cannot see into) and, when
    // known, the right shift of that origin's low DWORD it holds
    // zero-extended. `None` is the whole origin.
    #[derive(Clone)]
    struct Symbol {
        origin: usize,
        shift: Option<u8>,
        addresses: Vec<u64>,
    }
    let mut symbols: Vec<Symbol> = (0..16)
        .map(|origin| Symbol {
            origin,
            shift: None,
            addresses: Vec::new(),
        })
        .collect();
    let mut fresh = 16;
    let mut compared = None;
    let mut factory = InstructionInfoFactory::new();
    for (position, record) in block.instructions[..branch_position].iter().enumerate() {
        if position == compare_position {
            let symbol = &symbols[selector];
            compared = Some((symbol.origin, symbol.shift.unwrap_or(0)));
            continue;
        }
        let Some(instruction) = decode_any(record) else {
            return Vec::new();
        };
        if matches!(record.flow.as_str(), "call" | "indirect_call") || !plain(record) {
            return Vec::new();
        }
        let register_source = instruction.op_count() == 2
            && instruction.op0_kind() == OpKind::Register
            && instruction.op1_kind() == OpKind::Register;
        let derived = match instruction.code() {
            Code::Mov_r32_rm32 | Code::Mov_rm32_r32 if register_source => {
                gpr(instruction.op1_register()).map(|source| {
                    let symbol = &symbols[source];
                    let mut addresses = symbol.addresses.clone();
                    addresses.push(instruction.ip());
                    Symbol {
                        origin: symbol.origin,
                        shift: Some(symbol.shift.unwrap_or(0)),
                        addresses,
                    }
                })
            }
            Code::Shr_rm32_imm8 | Code::Shr_rm32_1
                if instruction.op0_kind() == OpKind::Register =>
            {
                let amount = if instruction.code() == Code::Shr_rm32_1 {
                    1
                } else {
                    instruction.immediate8() & 31
                };
                gpr(instruction.op0_register()).and_then(|target| {
                    let symbol = &symbols[target];
                    let shift = symbol.shift.unwrap_or(0).checked_add(amount)?;
                    (shift < 32).then(|| {
                        let mut addresses = symbol.addresses.clone();
                        addresses.push(instruction.ip());
                        Symbol {
                            origin: symbol.origin,
                            shift: Some(shift),
                            addresses,
                        }
                    })
                })
            }
            _ => None,
        };
        let info = factory.info(&instruction);
        for used in info.used_registers() {
            if matches!(
                used.access(),
                OpAccess::Read | OpAccess::CondRead | OpAccess::None
            ) {
                continue;
            }
            if let Some(index) = gpr(used.register()) {
                symbols[index] = Symbol {
                    origin: fresh,
                    shift: None,
                    addresses: Vec::new(),
                };
                fresh += 1;
            }
        }
        if let (Some(symbol), Some(target)) = (
            derived,
            (instruction.op0_kind() == OpKind::Register)
                .then(|| gpr(instruction.op0_register()))
                .flatten(),
        ) {
            symbols[target] = symbol;
        }
    }
    let Some((origin, base)) = compared else {
        return Vec::new();
    };
    symbols
        .iter()
        .enumerate()
        .filter_map(|(index, symbol)| {
            let shift = symbol.shift?;
            (index != selector && symbol.origin == origin && shift > base)
                .then(|| (index, shift - base, symbol.addresses.clone()))
        })
        .collect()
}

fn guarded_count(compare: &Instruction) -> Option<u64> {
    let limit = match compare.op1_kind() {
        OpKind::Immediate8 => u64::from(compare.immediate8()),
        OpKind::Immediate16 => u64::from(compare.immediate16()),
        OpKind::Immediate32 => u64::from(compare.immediate32()),
        OpKind::Immediate8to16 => u64::from(compare.immediate8to16() as u16),
        OpKind::Immediate8to32 => u64::from(compare.immediate8to32() as u32),
        OpKind::Immediate8to64 => compare.immediate8to64() as u64,
        OpKind::Immediate32to64 => compare.immediate32to64() as u64,
        _ => return None,
    };
    limit.checked_add(1).filter(|count| *count <= MAX_ENTRIES)
}

struct EvaluatedDispatch {
    jump: Instruction,
    table_address: u64,
    row_bytes: u8,
    signed: bool,
    base: Option<u64>,
    remap_address: Option<u64>,
}

fn evaluate_dispatch(
    dispatch: &crate::analysis::Block,
    compare: &Instruction,
    selector: Selector,
    count: u64,
    mut registers: [Abstract; 16],
    pe_profile: PeSwitchProfile,
    widened: bool,
) -> Option<EvaluatedDispatch> {
    let mut expected = dispatch.start;
    let [setup @ .., jump_record] = dispatch.instructions.as_slice() else {
        return None;
    };
    // Instructions stepped so far, not counting NOPs.
    let mut position = 0;
    for record in setup {
        if record.address != expected {
            return None;
        }
        let instruction = decode_any(record)?;
        expected = instruction.next_ip();
        if instruction.flow_control() != FlowControl::Next {
            return None;
        }
        // A decoded multi-byte NOP has no register or memory effect even
        // when the compiler pads it with repeated operand-size prefixes.
        if pe_profile == PeSwitchProfile::Bounds
            && instruction.mnemonic() == iced_x86::Mnemonic::Nop
        {
            if !widened {
                position += 1;
            }
            continue;
        }
        if !plain(record) {
            return None;
        }
        step(
            &instruction,
            compare,
            selector,
            position,
            count,
            pe_profile,
            widened,
            &mut registers,
        )?;
        position += 1;
    }
    if jump_record.address != expected {
        return None;
    }
    let jump = super::decode_jump(jump_record)?;
    let (table_address, row_bytes, signed, base, remap_address) = match jump.code() {
        Code::Jmp_rm64 if jump.op0_kind() == OpKind::Register => {
            match registers[gpr(jump.op0_register())?] {
                Abstract::Target {
                    table: at,
                    base,
                    signed,
                    remap_address,
                } => (at, 4_u8, signed, Some(base), remap_address),
                Abstract::Row {
                    table: at,
                    bytes: 8,
                    ..
                } => (at, 8, false, None, None),
                _ => return None,
            }
        }
        Code::Jmp_rm64 if jump.op0_kind() == OpKind::Memory => {
            let (at, bytes, None) = row_address(&jump, &registers)? else {
                return None;
            };
            if bytes != 8 || jump.memory_size().size() != 8 {
                return None;
            }
            (at, 8, false, None, None)
        }
        _ => return None,
    };
    Some(EvaluatedDispatch {
        jump,
        table_address,
        row_bytes,
        signed,
        base,
        remap_address,
    })
}

fn table_encoding(
    row_bytes: u8,
    signed: bool,
    base: Option<u64>,
    table_address: u64,
) -> &'static str {
    match (row_bytes, signed, base) {
        (8, _, _) => "x86_64_absolute_u64",
        (_, true, Some(base)) if base == table_address => "x86_64_rip_relative_i32",
        (_, true, _) => "x86_64_base_relative_i32",
        (_, false, _) => "x86_64_base_relative_u32",
    }
}

/// A secondary guard bounds only the selector. Prove that the dispatch
/// still reaches the same immutable table without relying on any other
/// register values or unguarded high bits from its primary predecessor.
pub(super) fn replay_from_guard(graph: &FunctionGraph, table: &Dispatch) -> Option<()> {
    let primary = graph.blocks.iter().find(|block| {
        block
            .instructions
            .last()
            .is_some_and(|record| record.address == table.evidence.guard_address)
    })?;
    let [.., cmp, branch] = primary.instructions.as_slice() else {
        return None;
    };
    let compare = decode_any(cmp)?;
    let guard = decode_any(branch)?;
    if compare.ip() != table.compare_address
        || compare.next_ip() != guard.ip()
        || !plain(cmp)
        || compare.mnemonic() != iced_x86::Mnemonic::Cmp
        || compare.op0_kind() != OpKind::Register
        || !matches!(guard.code(), Code::Ja_rel8_64 | Code::Ja_rel32_64)
        || Some(guard.near_branch_target()) != table.evidence.default_address
    {
        return None;
    }
    let count = guarded_count(&compare)?;
    if count as usize != table.evidence.entries.len() {
        return None;
    }
    let block = graph
        .blocks
        .iter()
        .find(|block| block.start == guard.next_ip())?;
    if block.instructions.len() > MAX_DISPATCH_INSTRUCTIONS {
        return None;
    }
    let register = compare.op0_register();
    if register_is_high_byte(register) {
        return None;
    }
    let index = gpr(register)?;
    let bits = (register.size() * 8) as u8;
    let mut registers = [Abstract::Unknown; 16];
    registers[index] = if bits == 64 {
        Abstract::Index
    } else {
        Abstract::Low(bits)
    };
    let EvaluatedDispatch {
        jump,
        table_address: address,
        row_bytes: width,
        signed,
        base,
        remap_address,
    } = evaluate_dispatch(
        block,
        &compare,
        Selector::Register { index, bits },
        count,
        registers,
        if table.evidence.index_remap.is_some() {
            PeSwitchProfile::Remapped
        } else {
            PeSwitchProfile::Original
        },
        false,
    )?;
    (jump.ip() == table.jump_address
        && address == table.evidence.table_address
        && remap_address
            == table
                .evidence
                .index_remap
                .as_ref()
                .map(|evidence| evidence.address)
        && table_encoding(width, signed, base, address) == table.evidence.encoding
        && base.filter(|base| *base != address) == table.evidence.target_base)
        .then_some(())
}

const REGISTER_NAMES: [&str; 16] = [
    "rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13",
    "r14", "r15",
];

fn register_is_high_byte(register: Register) -> bool {
    matches!(
        register,
        Register::AH | Register::BH | Register::CH | Register::DH
    )
}

/// Whether the record has no prefix other than REX, the operand-size prefix
/// of a 16-bit operation (66) or a CET notrack (3E), or F2 or F3 as part of
/// a two-byte opcode (`mulss` is F3 0F 59: there the byte selects the
/// instruction and repeats nothing): segment overrides and address-size
/// prefixes change addressing, and lock and repeat prefixes change the
/// operation.
fn plain(record: &InstructionRecord) -> bool {
    let Some((bytes, size)) = super::record_bytes(record) else {
        return false;
    };
    let bytes = &bytes[..size];
    let rest = bytes
        .strip_prefix(&[0x3e])
        .or_else(|| bytes.strip_prefix(&[0x66]))
        .or_else(|| match bytes {
            [0xf2 | 0xf3, 0x0f, ..] | [0xf2 | 0xf3, 0x40..=0x4f, 0x0f, ..] => Some(&bytes[1..]),
            _ => None,
        })
        .unwrap_or(bytes);
    super::plain_prefixes(rest)
}

/// The table address and row size of a memory operand indexed by the
/// guarded selector: `[base + index*scale + disp]` with a constant base or
/// none.
fn row_address(
    instruction: &Instruction,
    registers: &[Abstract; 16],
) -> Option<(u64, u8, Option<u64>)> {
    // A DS override (the CET notrack prefix) addresses the flat segment.
    if instruction.is_ip_rel_memory_operand()
        || !matches!(instruction.segment_prefix(), Register::None | Register::DS)
    {
        return None;
    }
    let index = gpr(instruction.memory_index())?;
    if instruction.memory_index().size() != 8 {
        return None;
    }
    // `[scaled + table*1]` or `[table + scaled*1]`: one register holds the
    // selector already multiplied by the row size, the other the table.
    if instruction.memory_index_scale() == 1 && instruction.memory_base().size() == 8 {
        let base = gpr(instruction.memory_base())?;
        let displacement = instruction.memory_displacement64();
        match (registers[base], registers[index]) {
            (Abstract::Scaled(scale), Abstract::Constant(table))
            | (Abstract::Constant(table), Abstract::Scaled(scale)) => {
                return Some((table.wrapping_add(displacement), scale, None));
            }
            _ => {}
        }
    }
    let remap_address = match registers[index] {
        Abstract::Index => None,
        Abstract::RemappedIndex(address) => Some(address),
        _ => return None,
    };
    let base = match instruction.memory_base() {
        Register::None => 0,
        register => match registers[gpr(register)?] {
            Abstract::Constant(value) if register.size() == 8 => value,
            _ => return None,
        },
    };
    let displacement = instruction.memory_displacement64();
    let address = base.wrapping_add(displacement);
    let scale = instruction.memory_index_scale();
    Some((address, scale as u8, remap_address))
}

/// Apply one dispatch instruction to the abstract registers. `None` when
/// the instruction does something this recovery does not follow. With
/// `widened`, an instruction that overwrites a followed register (a
/// shrink-wrapped prologue between the guard and the table load) leaves
/// that register unknown instead.
#[allow(clippy::too_many_arguments)]
fn step(
    instruction: &Instruction,
    compare: &Instruction,
    selector: Selector,
    position: usize,
    count: u64,
    pe_profile: PeSwitchProfile,
    widened: bool,
    registers: &mut [Abstract; 16],
) -> Option<()> {
    let destination = |instruction: &Instruction| {
        (instruction.op0_kind() == OpKind::Register)
            .then(|| gpr(instruction.op0_register()))
            .flatten()
    };
    // AH, BH, CH and DH are bits 15:8 of their register, not its low byte:
    // they never carry the low bits of a tracked value.
    let source = |registers: &[Abstract; 16]| {
        (instruction.op1_kind() == OpKind::Register
            && !register_is_high_byte(instruction.op1_register()))
        .then(|| gpr(instruction.op1_register()).map(|index| registers[index]))
        .flatten()
    };
    let reload = |bits: u32| {
        // The selector reloaded from the compared operand, before
        // anything else can write it.
        selector == Selector::Memory
            && position == 0
            && instruction.op1_kind() == OpKind::Memory
            && compare.op0_kind() == OpKind::Memory
            && instruction.memory_base() == compare.memory_base()
            && instruction.memory_index() == compare.memory_index()
            && instruction.memory_index_scale() == compare.memory_index_scale()
            && instruction.memory_displacement64() == compare.memory_displacement64()
            && instruction.segment_prefix() == compare.segment_prefix()
            && compare.memory_size().size() as u32 * 8 == bits
            && (widened
                || instruction
                    .memory_base()
                    .full_register()
                    .ne(&instruction.op0_register().full_register()))
    };
    let index_of = |value: Option<Abstract>, bits: u8| match value {
        Some(Abstract::Index) => true,
        Some(Abstract::Low(low)) => low == bits,
        _ => false,
    };
    let result = match instruction.code() {
        // A store (`mov [mem], reg`) writes no register: the generic arm
        // below takes it.
        Code::Mov_r32_rm32 | Code::Mov_rm32_r32
            if instruction.op0_kind() == OpKind::Register
                && instruction.op1_kind() == OpKind::Register =>
        {
            index_of(source(registers), 32).then_some(Abstract::Index)
        }
        Code::Mov_r32_rm32 if reload(32) => Some(Abstract::Index),
        // A 64-bit register copy carries every fact of its source (MSVC
        // moves the selector aside before loading the image base into its
        // register: `mov rax, r8; lea r8, [__ImageBase]`).
        Code::Mov_r64_rm64 | Code::Mov_rm64_r64
            if instruction.op0_kind() == OpKind::Register
                && instruction.op1_kind() == OpKind::Register =>
        {
            source(registers).filter(|value| *value != Abstract::Unknown)
        }
        Code::Movzx_r32_rm8 if instruction.op1_kind() == OpKind::Register => {
            index_of(source(registers), 8).then_some(Abstract::Index)
        }
        Code::Movzx_r32_rm8 if reload(8) => Some(Abstract::Index),
        Code::Movzx_r32_rm8
            if pe_profile >= PeSwitchProfile::Remapped
                && instruction.op1_kind() == OpKind::Memory =>
        {
            row_address(instruction, registers).and_then(|(address, scale, remap)| {
                (scale == 1 && remap.is_none()).then_some(Abstract::RemappedIndex(address))
            })
        }
        Code::Movzx_r32_rm16 if reload(16) => Some(Abstract::Index),
        Code::Movzx_r32_rm16 if instruction.op1_kind() == OpKind::Register => {
            index_of(source(registers), 16).then_some(Abstract::Index)
        }
        // A sign extension of a value the unsigned guard keeps below 2^31
        // is its zero extension.
        Code::Movsxd_r64_rm32 if instruction.op1_kind() == OpKind::Register => {
            (count <= 1 << 31 && index_of(source(registers), 32)).then_some(Abstract::Index)
        }
        Code::Movsx_r64_rm16 | Code::Movsx_r32_rm16
            if instruction.op1_kind() == OpKind::Register =>
        {
            (count <= 1 << 15 && index_of(source(registers), 16)).then_some(Abstract::Index)
        }
        Code::Movsx_r64_rm8 | Code::Movsx_r32_rm8 if instruction.op1_kind() == OpKind::Register => {
            (count <= 1 << 7 && index_of(source(registers), 8)).then_some(Abstract::Index)
        }
        // CDQE after a 32-bit row load sign-extends the row, as MOVSXD
        // would have (unoptimised GCC).
        Code::Cdqe => match registers[0] {
            Abstract::Row {
                table,
                bytes: 4,
                signed: false,
                remap_address: None,
            } if widened => Some(Abstract::Row {
                table,
                bytes: 4,
                signed: true,
                remap_address: None,
            }),
            _ => (count <= 1 << 31 && index_of(Some(registers[0]), 32)).then_some(Abstract::Index),
        },
        Code::Lea_r64_m if instruction.is_ip_rel_memory_operand() => {
            Some(Abstract::Constant(instruction.ip_rel_memory_address()))
        }
        Code::Lea_r64_m
            if widened
                && instruction.memory_base() == Register::None
                && instruction.memory_displacement64() == 0
                && matches!(instruction.memory_index_scale(), 4 | 8)
                && instruction.memory_index().size() == 8
                && gpr(instruction.memory_index())
                    .is_some_and(|index| registers[index] == Abstract::Index) =>
        {
            Some(Abstract::Scaled(instruction.memory_index_scale() as u8))
        }

        // A load of a table row. Any other load (a spill reloaded between
        // the guard and the jump, `mov r10, [rbp-0x60]`) is no row: it is
        // judged below like any other instruction, by what it writes.
        Code::Movsxd_r64_rm32 | Code::Mov_r32_rm32 | Code::Mov_r64_rm64
            if instruction.op1_kind() == OpKind::Memory =>
        {
            let bytes = if instruction.code() == Code::Mov_r64_rm64 {
                8
            } else {
                4
            };
            row_address(instruction, registers)
                .filter(|&(_, scale, remap)| {
                    scale == bytes && (remap.is_none() || instruction.code() == Code::Mov_r32_rm32)
                })
                .map(|(table, _, remap_address)| Abstract::Row {
                    table,
                    bytes,
                    signed: instruction.code() == Code::Movsxd_r64_rm32,
                    remap_address,
                })
        }
        Code::Add_r64_rm64 | Code::Add_rm64_r64 if instruction.op1_kind() == OpKind::Register => {
            let target = registers[destination(instruction)?];
            let other = source(registers)?;
            match (target, other) {
                (
                    Abstract::Row {
                        table,
                        bytes: 4,
                        signed,
                        remap_address,
                    },
                    Abstract::Constant(base),
                )
                | (
                    Abstract::Constant(base),
                    Abstract::Row {
                        table,
                        bytes: 4,
                        signed,
                        remap_address,
                    },
                ) => Some(Abstract::Target {
                    table,
                    base,
                    signed,
                    remap_address,
                }),
                _ => None,
            }
        }
        _ => None,
    };
    match result {
        // CDQE names RAX implicitly.
        Some(value) if instruction.code() == Code::Cdqe => registers[0] = value,
        Some(value) => registers[destination(instruction)?] = value,
        None => {
            // Anything else may run in the dispatch block as long as it
            // writes no register this recovery follows and no flags-only
            // trick changes the path: clear what it writes.
            let mut factory = InstructionInfoFactory::new();
            let info = factory.info(instruction);
            for used in info.used_registers() {
                if matches!(
                    used.access(),
                    OpAccess::Read | OpAccess::CondRead | OpAccess::None
                ) {
                    continue;
                }
                if let Some(index) = gpr(used.register()) {
                    if widened {
                        registers[index] = Abstract::Unknown;
                    } else if !matches!(registers[index], Abstract::Unknown) {
                        return None;
                    }
                }
            }
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::{AnalysisStatus, Block, BoundaryConfidence, Limits};

    fn record(address: u64, bytes: &[u8]) -> InstructionRecord {
        InstructionRecord {
            address,
            size: bytes.len() as u32,
            bytes: bytes.iter().map(|byte| format!("{byte:02x}")).collect(),
            text: String::new(),
            flow: "next".to_owned(),
            successors: Vec::new(),
            thumb_it: None,
            jump_table: None,
            go_call: None,
            pe_import: None,
            xbe_kernel_import: None,
        }
    }

    /// `op r32/r64, ...` with register `n` as both operands: REX (with W for
    /// 64-bit), the opcode bytes and a register-direct ModRM (Intel SDM
    /// volume 2, sections 2.1.5 and 2.2.1).
    fn same_register(n: u8, wide: bool, opcode: &[u8]) -> Vec<u8> {
        let high = n >> 3;
        let mut bytes = vec![0x40 | (u8::from(wide) << 3) | (high << 2) | high];
        bytes.extend_from_slice(opcode);
        bytes.push(0xc0 | ((n & 7) << 3) | (n & 7));
        bytes
    }

    /// F2 and F3 before a two-byte opcode are part of it (`mulss`, `cvtsi2sd`;
    /// Intel SDM volume 2, section 2.1.2); before a string instruction they
    /// repeat it.
    #[test]
    fn a_mandatory_prefix_is_no_repeat_prefix() {
        for bytes in [
            &[0xf3, 0x0f, 0x59, 0xc2][..],   // mulss xmm0, xmm2
            &[0xf3, 0x44, 0x0f, 0x59, 0xd1], // mulss xmm10, xmm1
            &[0xf2, 0x48, 0x0f, 0x2a, 0xc0], // cvtsi2sd xmm0, rax
            &[0x66, 0x0f, 0x6f, 0xc1],       // movdqa xmm0, xmm1
        ] {
            assert!(plain(&record(0x1000, bytes)), "{bytes:02x?}");
        }
        for bytes in [
            &[0xf3, 0xa4][..],                           // rep movsb
            &[0xf3, 0x48, 0xa5],                         // rep movsq
            &[0xf2, 0xae],                               // repne scasb
            &[0xf0, 0x0f, 0xb1, 0x0a],                   // lock cmpxchg [rdx], ecx
            &[0x65, 0x48, 0x8b, 0x04, 0x25, 0, 0, 0, 0], // mov rax, gs:[0]
        ] {
            assert!(!plain(&record(0x1000, bytes)), "{bytes:02x?}");
        }
    }

    /// Across a call, System V AMD64 keeps RBX, RBP, RSP and R12 to R15
    /// (AMD64 psABI section 3.2.1, figure 3.4) and Microsoft x64 also RSI
    /// and RDI. Go's internal ABI (Go `abi-internal.md`, amd64 register
    /// table) keeps no general-purpose register a table base could live in,
    /// so a call the Go tables describe keeps nothing but RSP.
    #[test]
    fn calls_keep_only_what_their_convention_preserves() {
        let mut call = record(0x1000, &[0xe8, 0, 0, 0, 0]);
        call.flow = "call".to_owned();
        let start = || {
            let mut state = [Fact::Unknown; 16];
            for (index, fact) in state.iter_mut().enumerate() {
                *fact = Fact::Address {
                    address: 0x5000 + index as u64,
                    assumed: false,
                };
            }
            state
        };
        let kept = |format: &str, call: &InstructionRecord| -> Vec<usize> {
            let mut state = start();
            transfer(format, call, &mut state, false, PeSwitchProfile::Original);
            (0..16)
                .filter(|&index| {
                    state[index]
                        == Fact::Address {
                            address: 0x5000 + index as u64,
                            assumed: true,
                        }
                })
                .collect()
        };
        assert_eq!(kept("elf", &call), [3, 4, 5, 12, 13, 14, 15]);
        assert_eq!(kept("pe", &call), [3, 4, 5, 6, 7, 12, 13, 14, 15]);
        call.go_call = Some(Box::new(crate::analysis::GoCallEvidence {
            layout: crate::go_pclntab::GoPclnLayout::Go120,
            caller_entry: 0x1000,
            caller_table_entry_file_offset: 0,
            callee: None,
            stack_callee: None,
            abi: None,
        }));
        assert_eq!(kept("elf", &call), [4]);
    }

    #[test]
    fn pe_selector_sign_extension_survives_only_a_preserving_path() {
        let save = record(0x1000, &[0x48, 0x63, 0xe8]); // movsxd rbp, eax
        let volatile = record(0x1003, &[0x48, 0x63, 0xc8]); // movsxd rcx, eax
        let mut call = record(0x1006, &[0xe8, 0, 0, 0, 0]);
        call.flow = "call".to_owned();
        let clobber = record(0x100b, &[0x40, 0xb5, 1]); // mov bpl, 1
        let mut state = [Fact::Unknown; 16];
        transfer("pe", &save, &mut state, false, PeSwitchProfile::Original);
        assert_eq!(state[5], Fact::Unknown);
        transfer("pe", &save, &mut state, false, PeSwitchProfile::Reentry);
        transfer("pe", &volatile, &mut state, false, PeSwitchProfile::Reentry);
        assert_eq!(state[5], Fact::SignExtended32 { assumed: false });
        assert_eq!(state[1], Fact::SignExtended32 { assumed: false });
        transfer("pe", &call, &mut state, false, PeSwitchProfile::Reentry);
        assert_eq!(state[5], Fact::SignExtended32 { assumed: true });
        assert_eq!(state[1], Fact::Unknown);
        transfer("pe", &clobber, &mut state, false, PeSwitchProfile::Reentry);
        assert_eq!(state[5], Fact::Unknown);
    }

    #[test]
    fn verified_full_width_register_moves_keep_the_table_base() {
        let saved = record(0x1000, &[0x4d, 0x89, 0xe5]); // mov r13, r12
        let restored = record(0x1003, &[0x4d, 0x89, 0xec]); // mov r12, r13
        let truncated = record(0x1006, &[0x45, 0x89, 0xec]); // mov r12d, r13d
        let base = Fact::Address {
            address: 0x1_0000_4320,
            assumed: true,
        };
        let mut state = [Fact::Unknown; 16];
        state[12] = base;
        transfer("elf", &saved, &mut state, false, PeSwitchProfile::Original);
        assert_eq!(state[13], Fact::Unknown);
        transfer("elf", &saved, &mut state, true, PeSwitchProfile::Original);
        assert_eq!(state[13], base);
        state[12] = Fact::Unknown;
        transfer(
            "elf",
            &restored,
            &mut state,
            true,
            PeSwitchProfile::Original,
        );
        assert_eq!(state[12], base);
        transfer(
            "elf",
            &truncated,
            &mut state,
            true,
            PeSwitchProfile::Original,
        );
        assert_eq!(
            state[12],
            Fact::Narrow {
                bits: 32,
                assumed: false
            }
        );
    }

    /// GNU tar 1.35 (`elf-x64-tar` at 0x4912e) reloads a spilled register
    /// between the guard and the jump: `lea rsi, [rip+0x14b33]`,
    /// `mov eax, r11d`, `mov r10, [rbp-0x60]`, `movsxd rax, [rsi+rax*4]`,
    /// `add rax, rsi`, `notrack jmp rax`. The reload is no table row and
    /// writes no register the recovery follows, so it is stepped over;
    /// the same load into a followed register still stops the recovery.
    #[test]
    fn a_reload_into_an_unfollowed_register_does_not_stop_the_dispatch() {
        let decode = |address: u64, bytes: &[u8]| {
            decode_any(&record(address, bytes)).expect("valid instruction")
        };
        // cmp r11d, 0xa (41 83 FB 0A)
        let compare = decode(0x49124, &[0x41, 0x83, 0xfb, 0x0a]);
        let selector = Selector::Register {
            index: 11,
            bits: 32,
        };
        let mut registers = [Abstract::Unknown; 16];
        registers[11] = Abstract::Index;
        let sequence: [(u64, &[u8]); 5] = [
            (0x4912e, &[0x48, 0x8d, 0x35, 0x33, 0x4b, 0x01, 0x00]), // lea rsi, [rip+0x14b33]
            (0x49135, &[0x44, 0x89, 0xd8]),                         // mov eax, r11d
            (0x49138, &[0x4c, 0x8b, 0x55, 0xa0]),                   // mov r10, [rbp-0x60]
            (0x4913c, &[0x48, 0x63, 0x04, 0x86]),                   // movsxd rax, [rsi+rax*4]
            (0x49140, &[0x48, 0x01, 0xf0]),                         // add rax, rsi
        ];
        for (position, (address, bytes)) in sequence.iter().enumerate() {
            let instruction = decode(*address, bytes);
            step(
                &instruction,
                &compare,
                selector,
                position,
                11,
                PeSwitchProfile::Original,
                false,
                &mut registers,
            )
            .unwrap_or_else(|| panic!("stopped at {address:#x}"));
        }
        // RIP-relative: 0x49135 + 0x14b33 = 0x5dc68, the table and the base.
        assert_eq!(
            registers[0],
            Abstract::Target {
                table: 0x5dc68,
                base: 0x5dc68,
                signed: true,
                remap_address: None,
            }
        );
        assert_eq!(registers[10], Abstract::Unknown);
        // mov rsi, [rbp-0x60] (48 8B 75 A0) would overwrite the table base.
        let mut followed = [Abstract::Unknown; 16];
        followed[6] = Abstract::Constant(0x5dc68);
        let clobber = decode(0x49138, &[0x48, 0x8b, 0x75, 0xa0]);
        assert!(
            step(
                &clobber,
                &compare,
                selector,
                0,
                11,
                PeSwitchProfile::Original,
                false,
                &mut followed
            )
            .is_none()
        );
    }

    /// MSVC moves the guarded selector aside before it loads the image
    /// base into the selector's register: `cmp r8d, 8`, `ja`,
    /// `mov rax, r8`, `lea r8, [__ImageBase]`,
    /// `mov edx, [r8+rax*4+rva]`, `add rdx, r8`, `jmp rdx`.
    #[test]
    fn a_full_width_copy_of_the_selector_indexes_the_table() {
        let decode = |address: u64, bytes: &[u8]| {
            decode_any(&record(address, bytes)).expect("valid instruction")
        };
        let compare = decode(0x1_8086_b3f0, &[0x41, 0x83, 0xf8, 0x08]); // cmp r8d, 8
        let selector = Selector::Register { index: 8, bits: 32 };
        let mut registers = [Abstract::Unknown; 16];
        registers[8] = Abstract::Index;
        let sequence: [(u64, &[u8]); 4] = [
            (0x1_8086_b3fd, &[0x49, 0x8b, 0xc0]), // mov rax, r8
            (0x1_8086_b400, &[0x4c, 0x8d, 0x05, 0xf9, 0x4b, 0x79, 0xff]), // lea r8, [rip-0x86b407]
            (
                0x1_8086_b407,
                &[0x41, 0x8b, 0x94, 0x80, 0x98, 0xb5, 0x86, 0x00],
            ), // mov edx, [r8+rax*4+0x86b598]
            (0x1_8086_b40f, &[0x49, 0x03, 0xd0]), // add rdx, r8
        ];
        for (position, (address, bytes)) in sequence.iter().enumerate() {
            let instruction = decode(*address, bytes);
            step(
                &instruction,
                &compare,
                selector,
                position,
                9,
                PeSwitchProfile::Bounds,
                false,
                &mut registers,
            )
            .unwrap_or_else(|| panic!("stopped at {address:#x}"));
        }
        assert_eq!(
            registers[2],
            Abstract::Target {
                table: 0x1_8086_b598,
                base: 0x1_8000_0000,
                signed: false,
                remap_address: None,
            }
        );
        // A copy of a register nothing is known of follows nothing.
        let mut unknown = [Abstract::Unknown; 16];
        step(
            &decode(0x1_8086_b3fd, &[0x49, 0x8b, 0xc0]),
            &compare,
            selector,
            0,
            9,
            PeSwitchProfile::Bounds,
            false,
            &mut unknown,
        )
        .expect("an unfollowed write");
        assert_eq!(unknown[0], Abstract::Unknown);
    }

    #[test]
    fn pe_bounds_accept_architectural_nop_padding_without_accepting_prefixed_writes() {
        let compare = decode_any(&record(0x1000, &[0x41, 0x83, 0xf8, 0x0f])).unwrap();
        let nop = [0x66, 0x66, 0x66, 0x66, 0xf, 0x1f, 0x84, 0, 0, 0, 0, 0];
        let mut block = Block {
            start: 0x1008,
            instructions: vec![
                record(0x1008, &nop),
                record(0x1014, &[0x47, 0x8b, 0x8c, 0x82, 0x90, 0xfb, 0x14, 0]),
                record(0x101c, &[0x4d, 0x03, 0xca]),
                record(0x101f, &[0x41, 0xff, 0xe1]),
            ],
            successors: vec![],
        };
        block.instructions.last_mut().unwrap().flow = "indirect_branch".into();
        let selector = Selector::Register { index: 8, bits: 32 };
        let mut registers = [Abstract::Unknown; 16];
        registers[8] = Abstract::Index;
        registers[10] = Abstract::Constant(0x180000000);
        let evaluate = |block: &Block, profile| {
            evaluate_dispatch(block, &compare, selector, 16, registers, profile, false)
        };
        assert!(evaluate(&block, PeSwitchProfile::Remapped).is_none());
        let dispatch = evaluate(&block, PeSwitchProfile::Bounds).unwrap();
        assert_eq!(dispatch.table_address, 0x18014fb90);
        assert_eq!(dispatch.base, Some(0x180000000));
        assert_eq!(dispatch.jump.ip(), 0x101f);

        let write = [
            0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x31, 0xc0,
        ];
        block.instructions[0] = record(0x1008, &write);
        assert!(evaluate(&block, PeSwitchProfile::Bounds).is_none());
    }

    /// `mov eax, esi; shr eax, 3; cmp esi, 0x2f; ja`: EAX holds the
    /// compared value shifted right by 3. A later write of EAX, or a write
    /// of ESI between the copy and the comparison, leaves no candidate.
    #[test]
    fn a_shifted_copy_of_the_compared_register_indexes_the_table() {
        let block = |middle: &[&[u8]]| {
            let mut instructions = Vec::new();
            let mut address = 0x1000;
            for bytes in [&[0x89u8, 0xf0][..], &[0xc1, 0xe8, 0x03]]
                .into_iter()
                .chain(middle.iter().copied())
                .chain([&[0x83u8, 0xfe, 0x2f][..], &[0x77, 0x10]])
            {
                instructions.push(record(address, bytes));
                address += bytes.len() as u64;
            }
            Block {
                start: 0x1000,
                instructions,
                successors: vec![],
            }
        };
        let plain = block(&[]);
        let compare = plain.instructions.len() - 2;
        assert_eq!(guard_compare(&plain), Some(compare));
        let found = shifted_index(&plain, compare, compare + 1, 6);
        assert_eq!(found, vec![(0, 3, vec![0x1000, 0x1002])]);
        // shr eax, 1 again: the shifts add up.
        let twice = block(&[&[0xd1, 0xe8]]);
        let compare = twice.instructions.len() - 2;
        assert_eq!(shifted_index(&twice, compare, compare + 1, 6)[0].1, 4);
        // mov esi, 1 (BE 01 00 00 00) after the copy: another value.
        let rewritten = block(&[&[0xbe, 1, 0, 0, 0]]);
        let compare = rewritten.instructions.len() - 2;
        assert!(shifted_index(&rewritten, compare, compare + 1, 6).is_empty());
    }

    /// Only instructions that write no flag may separate a guard's
    /// comparison from its branch.
    #[test]
    fn the_guard_comparison_is_the_last_flag_write_before_the_branch() {
        let records = |middle: &[u8]| Block {
            start: 0x1000,
            instructions: vec![
                record(0x1000, &[0x83, 0xff, 0x07]),
                record(0x1003, middle),
                record(0x1003 + middle.len() as u64, &[0x77, 0x10]),
            ],
            successors: vec![],
        };
        // mov rbp, rsp (48 89 E5) writes no flag.
        assert_eq!(guard_compare(&records(&[0x48, 0x89, 0xe5])), Some(0));
        // test esi, esi (85 F6) does: it is what the branch tests.
        assert_eq!(guard_compare(&records(&[0x85, 0xf6])), Some(1));
    }

    #[test]
    fn pe_bounds_track_full_width_sign_extensions_from_a_byte_or_word() {
        for opcode in [0xbe, 0xbf] {
            let movsx = record(0x1000, &[0x49, 0x0f, opcode, 0xc0]);
            let mut state = [Fact::Unknown; 16];
            transfer("pe", &movsx, &mut state, false, PeSwitchProfile::Remapped);
            assert_eq!(state[0], Fact::Unknown);
            transfer("pe", &movsx, &mut state, false, PeSwitchProfile::Bounds);
            assert_eq!(state[0], Fact::SignExtended32 { assumed: false });
        }
    }

    /// A data-flow solution is sound when no block's entry state claims
    /// more than what some predecessor's exit state supplies: for every
    /// edge, meeting the entry with the predecessor's exit leaves it as it
    /// is.
    #[test]
    fn facts_stay_a_sound_solution_when_a_block_hits_the_visit_bound() {
        // Every register but RSP and RBP starts zero-extended from a byte
        // (MOVZX r32, r8: 0F B6). The loop head at 0x2000 is entered back
        // from 42 blocks, each weakening one register once: MOVZX r32, r16
        // (0F B7) to 16 bits, MOV r/m32, r32 (89) to 32 bits, MOV r/m64,
        // r64 (REX.W 89) to nothing known. The head's entry state can
        // weaken 42 times, far past the per-block visit bound.
        let registers: Vec<u8> = (0..16).filter(|n| !matches!(n, 4 | 5)).collect();
        let mut instructions = Vec::new();
        let mut address = 0x1000;
        for &n in &registers {
            let bytes = same_register(n, false, &[0x0f, 0xb6]);
            instructions.push(record(address, &bytes));
            address += bytes.len() as u64;
        }
        let mut blocks = vec![Block {
            start: 0x1000,
            instructions,
            successors: vec![0x2000],
        }];
        let mut weakening = Vec::new();
        for &n in &registers {
            // Listed strongest last: the work list visits the successors
            // of the head in reverse, so each register weakens in three
            // steps rather than at once.
            weakening.push(same_register(n, true, &[0x89]));
            weakening.push(same_register(n, false, &[0x89]));
            weakening.push(same_register(n, false, &[0x0f, 0xb7]));
        }
        let starts: Vec<u64> = (0..weakening.len() as u64)
            .map(|k| 0x3000 + k * 0x10)
            .collect();
        blocks.push(Block {
            start: 0x2000,
            instructions: vec![record(0x2000, &[0x90])],
            successors: starts.clone(),
        });
        for (start, bytes) in starts.iter().zip(&weakening) {
            blocks.push(Block {
                start: *start,
                instructions: vec![record(*start, bytes)],
                successors: vec![0x2000],
            });
        }
        let graph = FunctionGraph {
            schema_version: 2,
            exception_cleanup: None,
            stage: "reachable_disassembly".to_owned(),
            format: "elf".to_owned(),
            architecture: "x86_64".to_owned(),
            arm_mode: None,
            entry: 0x1000,
            limits: Limits {
                max_instructions: 4096,
                max_blocks: 256,
            },
            status: AnalysisStatus::Complete,
            boundary_confidence: BoundaryConfidence::Unknown,
            instruction_count: 0,
            blocks,
            call_targets: Vec::new(),
            warnings: Vec::new(),
        };
        let facts = Facts::compute_for("elf", &graph, false, PeSwitchProfile::Original);
        for block in &graph.blocks {
            let exit = facts
                .at("elf", block, block.instructions.len())
                .expect("every block is reached");
            for successor in &block.successors {
                let entry = facts.entry[successor];
                for (register, (claimed, supplied)) in entry.iter().zip(exit).enumerate() {
                    assert_eq!(
                        claimed.meet(supplied),
                        *claimed,
                        "{:#x} -> {successor:#x}: {} is {claimed:?} at entry but {supplied:?} on the edge",
                        block.start,
                        REGISTER_NAMES[register]
                    );
                }
            }
        }
        // Every weakening reaches the head, so nothing is known there.
        for &n in &registers {
            assert_eq!(facts.entry[&0x2000][usize::from(n)], Fact::Unknown);
        }
    }
}
