//! Original-byte proof for the bounded selector of a PE x64 vector-tail switch.
//!
//! The block that computes the index is entered either from one guard above
//! it, or by jumps from several places, each behind a comparison of its own
//! (a copy that skips its loop for few bytes: `cmp r8, 0x80; jbe tail`).

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

use iced_x86::{
    Code, FlowControl, Instruction, InstructionInfoFactory, OpAccess, OpKind, Register,
};

use crate::{
    analysis::{Block, FunctionGraph, InstructionRecord},
    image::Image,
};

use super::{Dispatch, JumpTableEntry, JumpTableEvidence, SelectorProof, decode, decode_any};

const ROW_BYTES: u64 = 4;
const MAX_INPUTS: u64 = 512;

/// `maps` holds the whole-function maps across the guard candidates of one
/// graph: they are built on the first candidate that reaches them.
pub(super) fn infer<'a>(
    image: &Image,
    graph: &'a FunctionGraph,
    guard_block: &Block,
    maps: &mut Option<Option<Maps<'a>>>,
) -> Option<Dispatch> {
    if image.info.format != "pe" || image.info.architecture != "x86_64" {
        return None;
    }
    let setup = guarded_setup(graph, guard_block)?;
    let owner = image.pe_x64_unwind_owner_extent(graph.entry)?;
    let maps = maps.get_or_insert_with(|| Maps::new(graph)).as_ref()?;
    finish(
        graph,
        maps,
        &setup,
        owner,
        |address, length| image.read_static_dispatch_table(address, length).ok(),
        |address| image.is_executable_address(address),
    )
}

/// The table of a block entered from several places. Every transfer into
/// the block follows a comparison of the same register with a constant, and
/// the largest value any of them lets in bounds the index. The switch has no
/// destination for other values.
pub(super) fn infer_joined<'a>(
    image: &Image,
    graph: &'a FunctionGraph,
    block: &'a Block,
    maps: &mut Option<Option<Maps<'a>>>,
) -> Option<Dispatch> {
    if image.info.format != "pe" || image.info.architecture != "x86_64" {
        return None;
    }
    let calculation = calculation(block)?;
    let maps = maps.get_or_insert_with(|| Maps::new(graph)).as_ref()?;
    let setup = joined_setup(maps, block, calculation)?;
    let row = image.pe_x64_unwind_owner_extent(graph.entry);
    // A function that uses no stack has no unwind row: then no other
    // function's row may cover what is read as its code.
    let owner = row.clone().unwrap_or(graph.entry..u64::MAX);
    let dispatch = finish(
        graph,
        maps,
        &setup,
        owner,
        |address, length| image.read_static_dispatch_table(address, length).ok(),
        |address| image.is_executable_address(address),
    )?;
    if row.is_none() {
        let targets = dispatch.evidence.entries.iter();
        let last = targets.map(|entry| entry.target_address).max()?;
        let end = last.max(setup.calculation.jump.ip()).checked_add(1)?;
        if image.pe_x64_overlaps_unwind_owner(graph.entry..end) {
            return None;
        }
    }
    Some(dispatch)
}

/// How control enters the block that computes the index.
enum Entry {
    /// From the comparison and guard directly above it.
    Guard {
        compare: Instruction,
        guard: Instruction,
    },
    /// By the branches after these comparisons.
    Joined { compares: Vec<u64> },
}

struct Setup<'a> {
    entry: Entry,
    /// Largest value of the source register, plus one.
    limit: u64,
    setup: &'a Block,
    calculation: Calculation,
}

impl Setup<'_> {
    /// The instruction the protected range starts behind.
    fn start(&self) -> u64 {
        match &self.entry {
            Entry::Guard { compare, .. } => compare.ip(),
            Entry::Joined { .. } => self.setup.start,
        }
    }

    fn default(&self) -> Option<u64> {
        match &self.entry {
            Entry::Guard { guard, .. } => Some(guard.near_branch_target()),
            Entry::Joined { .. } => None,
        }
    }
}

/// `lea a, [s + 2^k - 1]; and a, -2^k; mov i, a; shr i, k;
/// mov i32, [base + i*4 + table]; add i, base; jmp i`.
struct Calculation {
    source: Register,
    calculations: [u64; 4],
    jump: Instruction,
    index: Register,
    base: Register,
    addend: u64,
    mask: u64,
    shift: u8,
    table_displacement: u64,
}

fn guarded_setup<'a>(graph: &'a FunctionGraph, block: &Block) -> Option<Setup<'a>> {
    let [.., compare_record, guard_record] = block.instructions.as_slice() else {
        return None;
    };
    if guard_record.flow != "conditional_branch"
        || !(guard_record.bytes.starts_with("73") || guard_record.bytes.starts_with("0f83"))
    {
        return None;
    }
    let compare = decode(compare_record)?;
    let guard = decode(guard_record)?;
    if !matches!(compare.code(), Code::Cmp_rm64_imm8 | Code::Cmp_rm64_imm32)
        || compare.op0_kind() != OpKind::Register
        || compare.next_ip() != guard.ip()
        || compare_record.successors != [guard.ip()]
        || !matches!(guard.code(), Code::Jae_rel8_64 | Code::Jae_rel32_64)
        || guard.near_branch_target() >= compare.ip()
        || !exact_guard_edges(&guard_record.successors, &guard)
        || !exact_guard_edges(&block.successors, &guard)
    {
        return None;
    }
    let limit = compare.immediate(1);
    if !(1..=MAX_INPUTS).contains(&limit) {
        return None;
    }
    let setup = graph
        .blocks
        .iter()
        .find(|next| next.start == guard.next_ip())?;
    let calculation = calculation(setup)?;
    (calculation.source == compare.op0_register()).then_some(Setup {
        entry: Entry::Guard { compare, guard },
        limit,
        setup,
        calculation,
    })
}

/// The bound of a block that only jumps behind comparisons enter.
fn joined_setup<'a>(
    maps: &Maps<'_>,
    setup: &'a Block,
    calculation: Calculation,
) -> Option<Setup<'a>> {
    let mut limit = 0;
    let mut compares = Vec::new();
    for branch in maps.incoming.get(&setup.start)? {
        // The comparison ends where the branch starts, and is the only way
        // to it. `prove_base` refuses a call into this path.
        let &[before] = maps.incoming.get(branch)?.as_slice() else {
            return None;
        };
        let record = *maps.records.get(&before)?;
        let compare = decode(record)?;
        let jump = decode(maps.records.get(branch)?)?;
        if !matches!(compare.code(), Code::Cmp_rm64_imm8 | Code::Cmp_rm64_imm32)
            || compare.op0_kind() != OpKind::Register
            || compare.op0_register() != calculation.source
            || compare.next_ip() != jump.ip()
            || record.successors != [jump.ip()]
            || !exact_guard_edges(&maps.records.get(branch)?.successors, &jump)
            || jump.near_branch_target() == jump.next_ip()
        {
            return None;
        }
        let taken = jump.near_branch_target() == setup.start;
        let bound = compare.immediate(1);
        // The number of values, from 0, with which this edge is taken.
        let below = match (jump.code(), taken) {
            (Code::Jb_rel8_64 | Code::Jb_rel32_64, true)
            | (Code::Jae_rel8_64 | Code::Jae_rel32_64, false) => bound,
            (Code::Jbe_rel8_64 | Code::Jbe_rel32_64, true)
            | (Code::Ja_rel8_64 | Code::Ja_rel32_64, false) => bound.checked_add(1)?,
            _ => return None,
        };
        if !(1..=MAX_INPUTS).contains(&below) {
            return None;
        }
        limit = limit.max(below);
        compares.push(compare.ip());
    }
    compares.sort_unstable();
    (limit > 0).then_some(Setup {
        entry: Entry::Joined { compares },
        limit,
        setup,
        calculation,
    })
}

fn calculation(setup: &Block) -> Option<Calculation> {
    let records: &[_; 7] = setup.instructions.as_slice().try_into().ok()?;
    let [
        Some(lea),
        Some(and),
        Some(copy),
        Some(shr),
        Some(load),
        Some(add),
        Some(jump),
    ] = records.each_ref().map(decode)
    else {
        return None;
    };
    let mut expected = setup.start;
    for (record, instruction) in records.iter().zip([lea, and, copy, shr, load, add, jump]) {
        if instruction.ip() != expected {
            return None;
        }
        expected = instruction.next_ip();
        if instruction.flow_control() == FlowControl::Next && record.successors != [expected] {
            return None;
        }
    }
    if shr.code() != Code::Shr_rm64_imm8 || !(1..=7).contains(&shr.immediate8()) {
        return None;
    }
    let shift = shr.immediate8();
    let addend = (1_u64 << shift) - 1;
    let mask = !addend;
    let source = lea.memory_base();
    let rounded = lea.op0_register();
    let index = copy.op0_register();
    let base = load.memory_base();
    let mut registers = [source, rounded, index, base];
    registers.sort_unstable();
    if registers.windows(2).any(|pair| pair[0] == pair[1])
        || registers.into_iter().any(|reg| !is_gpr64(reg))
        || lea.code() != Code::Lea_r64_m
        || lea.op1_kind() != OpKind::Memory
        || lea.memory_index() != Register::None
        || lea.memory_displacement64() != addend
        || and.code() != Code::And_rm64_imm8
        || and.op0_kind() != OpKind::Register
        || and.op0_register() != rounded
        || and.immediate8to64() as u64 != mask
        || !matches!(copy.code(), Code::Mov_r64_rm64 | Code::Mov_rm64_r64)
        || !register_pair(&copy, index, rounded)
        || shr.op0_kind() != OpKind::Register
        || shr.op0_register() != index
        || load.code() != Code::Mov_r32_rm32
        || load.op0_kind() != OpKind::Register
        || load.op0_register().full_register() != index
        || load.op1_kind() != OpKind::Memory
        || load.memory_index() != index
        || load.memory_index_scale() != ROW_BYTES as u32
        || !matches!(add.code(), Code::Add_r64_rm64 | Code::Add_rm64_r64)
        || !register_pair(&add, index, base)
        || jump.code() != Code::Jmp_rm64
        || jump.op0_kind() != OpKind::Register
        || jump.op0_register() != index
    {
        return None;
    }
    Some(Calculation {
        source,
        calculations: [lea.ip(), and.ip(), copy.ip(), shr.ip()],
        jump,
        index,
        base,
        addend,
        mask,
        shift,
        table_displacement: load.memory_displacement64(),
    })
}

fn finish(
    graph: &FunctionGraph,
    maps: &Maps<'_>,
    setup: &Setup<'_>,
    owner: Range<u64>,
    read_table: impl Fn(u64, usize) -> Option<(u64, Vec<u8>)>,
    executable: impl Fn(u64) -> bool,
) -> Option<Dispatch> {
    let calculation = &setup.calculation;
    let protected = setup.start().checked_add(1)?..calculation.jump.next_ip();
    if !owner.contains(&setup.start())
        || setup.default().is_some_and(|default| {
            !owner.contains(&default) || !maps.block_starts.contains(&default)
        })
        || protected.end > owner.end
        || protected.contains(&graph.entry)
    {
        return None;
    }
    check_protected(maps, setup, &protected)?;
    let (records, incoming) = (&maps.records, &maps.incoming);
    let base = prove_base(maps, &owner, graph.entry, setup.start(), calculation.base)?;
    let table_address = base.checked_add_signed(calculation.table_displacement as i64)?;
    // Every way in proves an unsigned value below limit. Addition cannot
    // wrap, so the rounded and shifted value stays in this exact row range.
    let last_row = ((setup.limit - 1).checked_add(calculation.addend)? & calculation.mask)
        >> calculation.shift;
    let count = last_row.checked_add(1)?;
    let length = count.checked_mul(ROW_BYTES)?;
    let table_end = table_address.checked_add(length)?;
    if !table_address.is_multiple_of(ROW_BYTES)
        || maps.overlapping(table_address..table_end).next().is_some()
        || maps
            .call_targets
            .range(table_address..table_end)
            .next()
            .is_some()
        || incoming.range(table_address..table_end).next().is_some()
    {
        return None;
    }

    let (file_offset, bytes) = read_table(table_address, length.try_into().ok()?)?;
    if bytes.len() as u64 != length {
        return None;
    }
    let cases = bytes
        .chunks_exact(ROW_BYTES as usize)
        .enumerate()
        .map(|(index, row)| {
            let target_address =
                base.checked_add(u32::from_le_bytes(row.try_into().ok()?).into())?;
            if !owner.contains(&target_address)
                || !executable(target_address)
                || (table_address..table_end).contains(&target_address)
                || protected.contains(&target_address)
                || records
                    .range(..target_address)
                    .next_back()
                    .is_some_and(|(address, record)| {
                        address.saturating_add(u64::from(record.size)) > target_address
                    })
            {
                return None;
            }
            let offset = index as u64 * ROW_BYTES;
            Some(JumpTableEntry {
                index: index.try_into().ok()?,
                entry_address: table_address.checked_add(offset)?,
                file_offset: file_offset.checked_add(offset)?,
                bytes: row.iter().map(|byte| format!("{byte:02x}")).collect(),
                target_address,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let terminal = setup.setup.instructions.last()?;
    if !terminal.successors.is_empty() {
        let actual: BTreeSet<_> = terminal.successors.iter().copied().collect();
        let expected: BTreeSet<_> = cases.iter().map(|row| row.target_address).collect();
        if actual != expected
            || setup
                .setup
                .successors
                .iter()
                .copied()
                .collect::<BTreeSet<_>>()
                != expected
        {
            return None;
        }
    } else if !setup.setup.successors.is_empty() {
        return None;
    }

    let input_upper_bound = setup.limit - 1;
    let source = register_name(calculation.source);
    let calculation_addresses = calculation.calculations.to_vec();
    let (guard_address, proof) = match &setup.entry {
        Entry::Guard { compare, guard } => (
            guard.ip(),
            SelectorProof::RoundedUnsigned {
                compare_address: compare.ip(),
                source,
                input_upper_bound,
                addend: calculation.addend,
                mask: calculation.mask,
                shift: calculation.shift,
                calculation_addresses,
            },
        ),
        Entry::Joined { compares } => (
            setup.start(),
            SelectorProof::JoinedUnsigned {
                compare_addresses: compares.clone(),
                source,
                input_upper_bound,
                addend: calculation.addend,
                mask: calculation.mask,
                shift: calculation.shift,
                calculation_addresses,
            },
        ),
    };
    Some(Dispatch {
        compare_address: setup.start(),
        protected_start: protected.start,
        jump_address: calculation.jump.ip(),
        evidence: JumpTableEvidence {
            encoding: "x86_64_pe_rounded_rva_u32".to_owned(),
            selector: register_name(calculation.index),
            guard_address,
            alternate_guard_address: None,
            reentry_guards: Vec::new(),
            default_address: setup.default(),
            table_address,
            table_file_offset: file_offset,
            target_base: Some(base),
            index_remap: None,
            selector_proof: Some(proof),
            entries: cases,
            assumptions: Vec::new(),
        },
    })
}

#[cfg(test)]
thread_local! {
    /// Instruction records visited on this thread: one per record put into
    /// a whole-function map and one per step of the base walk.
    static WORK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

type Records<'a> = BTreeMap<u64, &'a InstructionRecord>;
type Incoming = BTreeMap<u64, Vec<u64>>;

/// No x86-64 instruction is longer than this; longer records (only in a
/// tampered graph) are kept apart so overlap queries stay ranged.
const MAX_INSTRUCTION_BYTES: u64 = 15;

/// Whole-function maps that do not depend on the guard candidate. Before
/// P2-M7 they were rebuilt for every candidate, which made a function with
/// many guarded setups quadratic.
pub(super) struct Maps<'a> {
    records: Records<'a>,
    incoming: Incoming,
    block_starts: BTreeSet<u64>,
    call_targets: BTreeSet<u64>,
    /// Records longer than any instruction.
    long: Vec<(u64, u64)>,
}

impl<'a> Maps<'a> {
    /// `None` when the graph is not consistent enough for any proof: a
    /// block whose edges differ from its last instruction's, a repeated
    /// instruction address or an instruction end past the address space.
    fn new(graph: &'a FunctionGraph) -> Option<Self> {
        let mut records = BTreeMap::new();
        let mut incoming: Incoming = BTreeMap::new();
        let mut block_starts = BTreeSet::new();
        let mut long = Vec::new();
        for block in &graph.blocks {
            if block.instructions.last()?.successors != block.successors {
                return None;
            }
            block_starts.insert(block.start);
            for record in &block.instructions {
                #[cfg(test)]
                WORK.with(|work| work.set(work.get() + 1));
                let end = record.address.checked_add(u64::from(record.size))?;
                if records.insert(record.address, record).is_some() {
                    return None;
                }
                if u64::from(record.size) > MAX_INSTRUCTION_BYTES {
                    long.push((record.address, end));
                }
                for &target in &record.successors {
                    incoming.entry(target).or_default().push(record.address);
                }
            }
        }
        Some(Self {
            records,
            incoming,
            block_starts,
            call_targets: graph.call_targets.iter().copied().collect(),
            long,
        })
    }

    fn end(record: &InstructionRecord) -> u64 {
        // Checked in `new`.
        record.address + u64::from(record.size)
    }

    /// The addresses of the records that overlap `range`.
    fn overlapping(&self, range: Range<u64>) -> impl Iterator<Item = u64> + '_ {
        let short = self
            .records
            .range(range.start.saturating_sub(MAX_INSTRUCTION_BYTES)..range.end)
            .filter(move |(_, record)| Self::end(record) > range.start)
            .map(|(&address, _)| address);
        let long = self
            .long
            .iter()
            .filter(move |&&(start, end)| start < range.end && end > range.start)
            .map(|&(start, _)| start);
        short.chain(long)
    }
}

/// No alternate transfer may enter the guard branch or table setup, even
/// at a byte between recorded instruction starts.
fn check_protected(maps: &Maps<'_>, setup: &Setup<'_>, protected: &Range<u64>) -> Option<()> {
    let allowed: BTreeSet<_> = setup
        .setup
        .instructions
        .iter()
        .map(|r| r.address)
        .chain(match &setup.entry {
            Entry::Guard { guard, .. } => Some(guard.ip()),
            Entry::Joined { .. } => None,
        })
        .collect();
    let permitted = |address: u64| address == setup.start() || allowed.contains(&address);
    if maps.call_targets.range(protected.clone()).next().is_some()
        || maps
            .block_starts
            .range(protected.clone())
            .any(|&start| start != setup.setup.start)
        || maps
            .overlapping(protected.clone())
            .any(|address| !permitted(address))
    {
        return None;
    }
    for (&target, sources) in maps.incoming.range(protected.clone()) {
        for &source in sources {
            #[cfg(test)]
            WORK.with(|work| work.set(work.get() + 1));
            let end = Maps::end(maps.records.get(&source)?);
            if !allowed.contains(&target)
                || !permitted(source)
                || source == setup.calculation.jump.ip()
                || end != target
            {
                return None;
            }
        }
    }
    Some(())
}

/// Track the table's base backwards to an exact RIP-relative LEA on every
/// incoming path. The reverse walk visits each decoded instruction once.
/// A second LEA is accepted only if it proves the same address.
fn prove_base(
    maps: &Maps<'_>,
    owner: &Range<u64>,
    entry: u64,
    start: u64,
    base: Register,
) -> Option<u64> {
    let (records, incoming, call_targets) = (&maps.records, &maps.incoming, &maps.call_targets);
    let mut work = vec![start];
    let mut visited = BTreeSet::new();
    let mut proved = None;
    let mut used = InstructionInfoFactory::new();
    while let Some(address) = work.pop() {
        if !visited.insert(address) {
            continue;
        }
        #[cfg(test)]
        WORK.with(|work| work.set(work.get() + 1));
        let record = records.get(&address)?;
        let instruction = decode_any(record)?;
        let end = instruction.next_ip();
        if !owner.contains(&address)
            || end > owner.end
            || incoming
                .range(address.checked_add(1)?..end)
                .next()
                .is_some()
            || call_targets
                .range(address.checked_add(1)?..end)
                .next()
                .is_some()
        {
            return None;
        }
        if instruction.code() == Code::Lea_r64_m
            && instruction.op0_register() == base
            && instruction.memory_base() == Register::RIP
            && decode(record).is_some()
        {
            let resolved = instruction.ip_rel_memory_address();
            if proved.is_some_and(|old| old != resolved) {
                return None;
            }
            proved = Some(resolved);
            continue;
        }
        if matches!(
            instruction.flow_control(),
            FlowControl::Call | FlowControl::IndirectCall
        ) || entry == address
            || call_targets.contains(&address)
            || used
                .info(&instruction)
                .used_registers()
                .iter()
                .any(|access| {
                    access.register().full_register() == base
                        && !matches!(
                            access.access(),
                            OpAccess::Read | OpAccess::CondRead | OpAccess::None
                        )
                })
        {
            return None;
        }
        work.extend(incoming.get(&address)?);
    }
    proved
}

fn exact_guard_edges(successors: &[u64], guard: &Instruction) -> bool {
    successors.len() == 2
        && successors.contains(&guard.next_ip())
        && successors.contains(&guard.near_branch_target())
}

fn is_gpr64(register: Register) -> bool {
    (Register::RAX..=Register::R15).contains(&register)
}

fn register_pair(instruction: &Instruction, destination: Register, source: Register) -> bool {
    instruction.op0_kind() == OpKind::Register
        && instruction.op1_kind() == OpKind::Register
        && instruction.op0_register() == destination
        && instruction.op1_register() == source
}

fn register_name(register: Register) -> String {
    format!("{register:?}").to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::{AnalysisStatus, BoundaryConfidence, Limits};

    const ENTRY: u64 = 0x2000;
    const LOOP: u64 = 0x2007;
    const COMPARE: u64 = 0x200a;
    const GUARD: u64 = 0x2011;
    const SETUP: u64 = 0x2013;
    const CASE: u64 = 0x2060;
    const BASE: u64 = 0x1000;
    const TABLE: u64 = BASE + 0x14fca4;

    fn record(address: u64, bytes: &[u8], successors: &[u64]) -> InstructionRecord {
        InstructionRecord {
            address,
            size: bytes.len() as u32,
            bytes: bytes.iter().map(|byte| format!("{byte:02x}")).collect(),
            text: String::new(),
            flow: String::new(),
            successors: successors.to_vec(),
            thumb_it: None,
            jump_table: None,
            go_call: None,
            pe_import: None,
            xbe_kernel_import: None,
        }
    }

    fn next(address: u64, bytes: &[u8]) -> InstructionRecord {
        record(address, bytes, &[address + bytes.len() as u64])
    }

    fn block(instructions: Vec<InstructionRecord>) -> Block {
        Block {
            start: instructions[0].address,
            successors: instructions.last().unwrap().successors.clone(),
            instructions,
        }
    }

    fn fixture() -> FunctionGraph {
        let entry = block(vec![next(
            ENTRY,
            &[0x4c, 0x8d, 0x15, 0xf9, 0xef, 0xff, 0xff],
        )]);
        let mut guard = record(GUARD, &[0x73, 0xf4], &[LOOP, SETUP]);
        guard.flow = "conditional_branch".to_owned();
        let loop_block = block(vec![
            next(LOOP, &[0x0f, 0x1f, 0x00]),
            next(COMPARE, &[0x49, 0x81, 0xf8, 0, 1, 0, 0]),
            guard,
        ]);
        let mut address = SETUP;
        let mut instructions: Vec<_> = [
            &[0x4d, 0x8d, 0x48, 0x1f][..],                  // lea r9,[r8+31]
            &[0x49, 0x83, 0xe1, 0xe0],                      // and r9,-32
            &[0x4d, 0x8b, 0xd9],                            // mov r11,r9
            &[0x49, 0xc1, 0xeb, 0x05],                      // shr r11,5
            &[0x47, 0x8b, 0x9c, 0x9a, 0xa4, 0xfc, 0x14, 0], // mov r11d,[r10+r11*4+0x14fca4]
            &[0x4d, 0x03, 0xda],                            // add r11,r10
        ]
        .into_iter()
        .map(|bytes| {
            let r = next(address, bytes);
            address += u64::from(r.size);
            r
        })
        .collect();
        instructions.push(record(address, &[0x41, 0xff, 0xe3], &[]));
        FunctionGraph {
            schema_version: 1,
            stage: String::new(),
            format: "pe".to_owned(),
            architecture: "x86_64".to_owned(),
            arm_mode: None,
            entry: ENTRY,
            limits: Limits {
                max_instructions: 128,
                max_blocks: 32,
            },
            status: AnalysisStatus::Partial,
            boundary_confidence: BoundaryConfidence::Verified,
            instruction_count: 12,
            blocks: vec![
                entry,
                loop_block,
                block(instructions),
                block(vec![record(CASE, &[0xc3], &[])]),
            ],
            exception_cleanup: None,
            call_targets: Vec::new(),
            warnings: Vec::new(),
        }
    }

    fn prove(graph: &FunctionGraph) -> Option<Dispatch> {
        prove_with(graph, &Maps::new(graph)?)
    }

    fn prove_with(graph: &FunctionGraph, maps: &Maps<'_>) -> Option<Dispatch> {
        let setup = guarded_setup(graph, &graph.blocks[1])?;
        finish(
            graph,
            maps,
            &setup,
            ENTRY..0x2100,
            |address, length| {
                (address == TABLE).then(|| {
                    (
                        0x100,
                        ((CASE - BASE) as u32).to_le_bytes().repeat(length / 4),
                    )
                })
            },
            |address| address == CASE,
        )
    }

    #[test]
    fn proves_rounded_input_range_and_rechecks_the_expanded_graph() {
        let mut graph = fixture();
        let first = prove(&graph).unwrap();
        assert_eq!(first.evidence.entries.len(), 9);
        assert!(
            first
                .evidence
                .entries
                .iter()
                .enumerate()
                .all(|(index, row)| row.index as usize == index
                    && row.entry_address == TABLE + index as u64 * ROW_BYTES
                    && row.target_address == CASE)
        );
        assert_eq!(first.evidence.guard_address, GUARD);
        assert_eq!(first.evidence.default_address, Some(LOOP));
        assert!(matches!(
            first.evidence.selector_proof,
            Some(SelectorProof::RoundedUnsigned {
                input_upper_bound: 255,
                addend: 31,
                shift: 5,
                ..
            })
        ));
        let setup = &mut graph.blocks[2];
        setup.instructions.last_mut().unwrap().successors = vec![CASE];
        setup.successors = vec![CASE];
        assert!(prove(&graph).is_some());

        let mut modified = fixture();
        modified.blocks[1].instructions[1].bytes = "4981f821000000".to_owned();
        assert_eq!(prove(&modified).unwrap().evidence.entries.len(), 2);
    }

    const FIRST: u64 = 0x2007;
    const FIRST_JUMP: u64 = 0x200e;
    const AGAIN: u64 = 0x2010;
    const LAST: u64 = 0x2013;
    const LAST_JUMP: u64 = 0x201a;
    const JOIN: u64 = 0x201c;

    /// `cmp r8, 0x100; jbe tail; again: nop; cmp r8, 0x100; jae again; tail:`
    fn joined() -> FunctionGraph {
        let mut graph = fixture();
        graph.blocks[0].instructions.extend([
            next(FIRST, &[0x49, 0x81, 0xf8, 0, 1, 0, 0]),
            record(FIRST_JUMP, &[0x76, 0x0c], &[JOIN, AGAIN]),
        ]);
        graph.blocks[0].successors = vec![JOIN, AGAIN];
        graph.blocks[1] = block(vec![
            next(AGAIN, &[0x0f, 0x1f, 0x00]),
            next(LAST, &[0x49, 0x81, 0xf8, 0, 1, 0, 0]),
            record(LAST_JUMP, &[0x73, 0xf4], &[AGAIN, JOIN]),
        ]);
        let tail = &mut graph.blocks[2];
        for instruction in &mut tail.instructions {
            instruction.address = instruction.address - SETUP + JOIN;
            for next in &mut instruction.successors {
                *next = *next - SETUP + JOIN;
            }
        }
        tail.start = JOIN;
        graph
    }

    fn prove_joined(graph: &FunctionGraph) -> Option<Dispatch> {
        let maps = Maps::new(graph)?;
        let block = &graph.blocks[2];
        let setup = joined_setup(&maps, block, calculation(block)?)?;
        finish(
            graph,
            &maps,
            &setup,
            ENTRY..0x2100,
            |address, length| {
                (address == TABLE).then(|| {
                    (
                        0x100,
                        ((CASE - BASE) as u32).to_le_bytes().repeat(length / 4),
                    )
                })
            },
            |address| address == CASE,
        )
    }

    /// The first way in brings 0 to 256, the second 0 to 255: 256 rounds to
    /// row 8, so the table has nine rows and no other destination.
    #[test]
    fn every_way_into_the_block_bounds_the_index() {
        let mut graph = joined();
        let first = prove_joined(&graph).unwrap();
        assert_eq!(first.evidence.entries.len(), 9);
        assert_eq!(first.evidence.default_address, None);
        assert_eq!(first.protected_start, JOIN + 1);
        assert!(matches!(
            &first.evidence.selector_proof,
            Some(SelectorProof::JoinedUnsigned {
                compare_addresses,
                input_upper_bound: 256,
                ..
            }) if *compare_addresses == [FIRST, LAST]
        ));
        let tail = &mut graph.blocks[2];
        tail.instructions.last_mut().unwrap().successors = vec![CASE];
        tail.successors = vec![CASE];
        assert!(prove_joined(&graph).is_some());

        // 0x101 in the first comparison lets 257 in, which has row 9.
        let mut wider = joined();
        wider.blocks[0].instructions[1].bytes = "4981f801010000".to_owned();
        assert_eq!(prove_joined(&wider).unwrap().evidence.entries.len(), 10);
    }

    #[test]
    fn a_way_into_the_block_without_a_bound_refuses_the_table() {
        for (block, instruction, bytes) in [
            (0, 1, "4981f901010000"), // compares r9
            (0, 1, "4181f800010000"), // compares the low half
            (0, 2, "7e0c"),           // signed JLE
            (0, 2, "770c"),           // JA enters with the values above
            (0, 2, "750c"),           // JNE
            (1, 2, "76f4"),           // the way on holds the values above
            (1, 0, "4d31d2"),         // XOR clears the base in the loop
        ] {
            let mut graph = joined();
            graph.blocks[block].instructions[instruction].bytes = bytes.to_owned();
            assert!(
                prove_joined(&graph).is_none(),
                "{block}/{instruction}: {bytes}"
            );
        }
        for target in [FIRST_JUMP, LAST_JUMP, JOIN, JOIN + 1, JOIN + 4] {
            let mut graph = joined();
            graph.call_targets.push(target);
            assert!(prove_joined(&graph).is_none(), "{target:#x}");
        }
        // Another block jumps to the calculation, into it, or to a branch.
        for target in [JOIN, JOIN + 4, FIRST_JUMP, LAST_JUMP] {
            let mut graph = joined();
            graph.blocks[3] = block(vec![record(CASE, &[0xeb, 0x00], &[target])]);
            assert!(prove_joined(&graph).is_none(), "{target:#x}");
        }
    }

    #[test]
    fn rejects_wrong_bounds_arithmetic_and_entry_seeds() {
        for (block, instruction, bytes) in [
            (1, 1, "4981f801020000"),   // bounded work limit exceeded
            (1, 2, "7df4"),             // signed JGE
            (2, 0, "4d8d481e"),         // wrong rounding addend
            (2, 1, "4983e1f0"),         // inconsistent mask
            (2, 2, "4d8bda"),           // MOV from base instead of rounded selector
            (2, 3, "49c1fb05"),         // arithmetic shift
            (2, 4, "478b9c5aa4fc1400"), // wrong scale
            (1, 0, "4d31d2"),           // XOR clears the base on loop ingress
        ] {
            let mut graph = fixture();
            graph.blocks[block].instructions[instruction].bytes = bytes.to_owned();
            assert!(prove(&graph).is_none(), "{block}/{instruction}: {bytes}");
        }
        for target in [COMPARE, GUARD, GUARD + 1, SETUP, SETUP + 1] {
            let mut graph = fixture();
            graph.call_targets.push(target);
            assert!(prove(&graph).is_none(), "{target:#x}");
        }
        let mut graph = fixture();
        graph.blocks[0].instructions[0].successors.push(SETUP);
        graph.blocks[0].successors.push(SETUP);
        assert!(prove(&graph).is_none());

        let mut graph = fixture();
        graph.blocks[2].instructions.last_mut().unwrap().successors = vec![CASE + 1];
        graph.blocks[2].successors = vec![CASE + 1];
        assert!(prove(&graph).is_none());
    }

    #[test]
    fn rejects_a_table_overlapping_code_or_a_non_executable_case() {
        let mut graph = fixture();
        graph
            .blocks
            .push(block(vec![record(TABLE - 1, &[0xeb, 0], &[])]));
        assert!(prove(&graph).is_none());

        let graph = fixture();
        let setup = guarded_setup(&graph, &graph.blocks[1]).unwrap();
        assert!(
            finish(
                &graph,
                &Maps::new(&graph).unwrap(),
                &setup,
                ENTRY..0x2100,
                |_, length| { Some((0, ((CASE - BASE) as u32).to_le_bytes().repeat(length / 4))) },
                |_| false
            )
            .is_none()
        );
    }
    /// `graph` with every address moved up by `delta`. Its instructions
    /// address the table and each other relative to themselves.
    fn shifted(mut graph: FunctionGraph, delta: u64) -> FunctionGraph {
        graph.entry += delta;
        for block in &mut graph.blocks {
            block.start += delta;
            block
                .successors
                .iter_mut()
                .for_each(|target| *target += delta);
            for record in &mut block.instructions {
                record.address += delta;
                record
                    .successors
                    .iter_mut()
                    .for_each(|target| *target += delta);
            }
        }
        graph
    }

    /// The switch in an image whose exception directory lists the
    /// function's row after `fillers` filler rows: the row is what proves
    /// the table's targets lie inside the function.
    #[test]
    fn the_row_of_a_function_past_many_unwind_rows_bounds_its_switch() {
        use crate::image::test_pe::{FILLERS, IMAGE_BASE, Section, image, open};
        // The fixture's addresses are RVAs of an image at 0, moved up by
        // `MOVED` within the image.
        const MOVED: u32 = 0x100000;
        let rva = |address: u64| MOVED + address as u32;
        let mut code = vec![0xcc_u8; 0x100];
        code[(CASE - ENTRY) as usize] = 0xc3;
        let mut table = vec![0_u8; 0x1000];
        let at = (TABLE & 0xfff) as usize;
        for row in 0..64 {
            let entry = at + 4 * row;
            table[entry..entry + 4].copy_from_slice(&((CASE - BASE) as u32).to_le_bytes());
        }
        let sections = [
            Section {
                name: ".text",
                rva: rva(ENTRY),
                bytes: code,
                executable: true,
            },
            Section {
                name: ".rdata",
                rva: rva(TABLE & !0xfff),
                bytes: table,
                executable: false,
            },
        ];
        for fillers in [0, FILLERS] {
            let bytes = image(&sections, &[(rva(ENTRY), rva(0x2100), None)], fillers);
            let opened = open(&bytes, &format!("bounds-{fillers}")).unwrap();
            let graph = shifted(fixture(), IMAGE_BASE + u64::from(MOVED));
            let dispatch = infer(&opened.image, &graph, &graph.blocks[1], &mut None)
                .unwrap_or_else(|| panic!("no switch after {fillers} filler rows"));
            assert_eq!(dispatch.evidence.entries.len(), 9);
            assert!(
                dispatch
                    .evidence
                    .entries
                    .iter()
                    .all(|row| row.target_address == IMAGE_BASE + u64::from(rva(CASE)))
            );
        }
    }

    /// The fixture with `extra` one-instruction blocks away from the switch.
    fn padded_fixture(extra: u64) -> FunctionGraph {
        let mut graph = fixture();
        for index in 0..extra {
            graph
                .blocks
                .push(block(vec![record(0x4000 + index, &[0xc3], &[])]));
        }
        graph
    }

    /// P2-M7: the guard candidates of one function share its instruction
    /// maps instead of rebuilding them.
    #[test]
    fn guard_candidates_share_the_whole_function_maps() {
        const EXTRA: u64 = 2000;
        const CANDIDATES: u64 = 50;
        let graph = padded_fixture(EXTRA);
        WORK.with(|work| work.set(0));
        // As `jump_table::infer_all` does: one set of maps per graph.
        let maps = Maps::new(&graph).unwrap();
        for _ in 0..CANDIDATES {
            assert!(prove_with(&graph, &maps).is_some());
        }
        let work = WORK.with(std::cell::Cell::get);
        // One pass over the function, then a few instructions per candidate.
        assert!(
            work <= EXTRA + 64 + CANDIDATES * 32,
            "{work} records visited"
        );
    }
}
