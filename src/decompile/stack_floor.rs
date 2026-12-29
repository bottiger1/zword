//! The lowest stack pointer an x86-64 function sets, from its graph: the
//! bottom of the frame it allocates, which every byte its callees may
//! reach through a frame address lies above (`stack_objects`). With it, what
//! the function does with the bytes above the return address
//! ([`StackFacts`]): the readable view names those as locals and parameters
//! (`super::stack_locals`).

use std::collections::{BTreeMap, BTreeSet};

use iced_x86::{
    Code, Decoder, DecoderOptions, Instruction, InstructionInfoFactory, OpAccess, OpKind, Register,
};

use crate::analysis::{FunctionGraph, InstructionRecord};

/// What is known at a point: for each 64-bit general register, its value
/// from the entry stack pointer when it holds a stack address.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct State {
    registers: [Option<i64>; 16],
    /// The bytes from the entry stack pointer up ([`TRACKED`] of them) that
    /// were written, by the function or by a callee that may have their
    /// address, on every path to here.
    written: [u64; TRACKED / 64],
    /// The 8-byte slots of those bytes no register had the address of on any
    /// path to here, one bit each.
    unaddressed: u64,
    /// The 8-byte slots of those bytes the function stored in on some path
    /// to here, one bit each.
    stored: u64,
    /// Which of [`ARGUMENTS`] still hold what the caller left in them.
    own: [bool; 4],
    /// Which of [`PRESERVED`] do, one bit each.
    preserved: u8,
}

/// Bytes above the entry stack pointer whose writes are followed.
const TRACKED: usize = 0x200;

/// The integer argument registers of the Microsoft x64 convention; the home
/// slot of the one at index `i` is at `8 * i + 8`.
const ARGUMENTS: [Register; 4] = [Register::RCX, Register::RDX, Register::R8, Register::R9];

/// The registers a Microsoft x64 function leaves to its caller as they were.
const PRESERVED: [Register; 8] = [
    Register::RBX,
    Register::RBP,
    Register::RSI,
    Register::RDI,
    Register::R12,
    Register::R13,
    Register::R14,
    Register::R15,
];

/// What a function's graph says about its stack.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StackFacts {
    /// The function's entry.
    pub entry: u64,
    /// Whether that is shown to be entered by a call, so that the stack
    /// pointer there is at the return address and the slots above are the
    /// home space and the stack arguments ([`crate::entered_by_call`]). False
    /// until the image was asked: a part of a function runs in the frame of
    /// that function, whose slots these are then.
    pub entered_by_call: bool,
    /// The part of another function this one is the code of
    /// (`crate::funclets`); `None` until the image was asked.
    pub part: Option<String>,
    /// [`lowest_stack_pointer`].
    pub lowest: i64,
    /// Whether the image is a Windows one, whose functions own the 32 bytes
    /// above their return address (the home space).
    pub microsoft: bool,
    /// The 8-byte slots above the return address (their offsets from the
    /// entry stack pointer) read on some path before the function has
    /// written every byte read or called anything with the slot's address
    /// at hand: their value may be the caller's.
    pub entry_reads: BTreeSet<i64>,
    /// The stack addresses (never 0) some register other than RSP, RBP and
    /// R11, which hold frame bases, takes.
    pub addresses: BTreeSet<i64>,
    /// The home slots the function stores their own argument register in.
    pub homed: BTreeSet<i64>,
    /// The home slots it stores a register in that its caller must get back,
    /// as the caller left it: a value the program has no name for.
    pub saved: BTreeSet<i64>,
    /// The slots above the return address it stores anything else in: a
    /// parameter or a local, never an unnamed argument, which a program has
    /// no name to write by.
    pub rewritten: BTreeSet<i64>,
    /// The types of its stack objects, by their offset from the entry stack
    /// pointer, that the prototypes of its callees give
    /// (`super::stack_types`).
    pub typed: std::collections::BTreeMap<i64, super::stack_types::ObjectType>,
    /// The parameters its prototype passes on the stack, by their slots
    /// (`super::stack_arguments`).
    pub received: std::collections::BTreeMap<i64, super::stack_arguments::Received>,
    /// What the operators and the instances of templates it calls take
    /// (`super::stack_types`).
    pub taken: super::stack_types::Taken,
    /// Where the stack pointer is when the function allocates a number of
    /// bytes it computes (`alloca`): the bottom of the part of the frame
    /// whose size is known, below which the text names no byte.
    pub variable: BTreeSet<i64>,
    /// The bytes below the return address (offset, size) it stores in at
    /// addresses known exactly: with the saves of the registers it must give
    /// back, but no other push, which may only make room.
    pub stored: BTreeSet<(i64, i64)>,
    /// Whether it calls anything, which has the 32 bytes above its return
    /// address on Windows.
    pub calls: bool,
    /// The slots it may have stored in when it jumps out of its graph: they
    /// are the arguments of a tail call then, which the target reads. The
    /// home space is the target's own.
    pub handed: BTreeSet<i64>,
    /// The registers the image's unwind data says its prologue saves, by
    /// their slots. Empty until the image was asked.
    pub unwound: BTreeSet<(i64, String)>,
    /// Whether an exception runs other code in this frame, or the graph says
    /// anything of one: that code reads the frame as it is when a load
    /// faults or a call throws.
    pub guarded: bool,
}

impl StackFacts {
    /// Whether what the slot at `offset` holds at entry may be read.
    pub fn read_at_entry(&self, offset: i64) -> bool {
        offset + 8 > TRACKED as i64 || self.entry_reads.contains(&offset)
    }

    /// Whether a tail call may take the slot at `offset`, which the function
    /// stored in, as an argument.
    pub fn handed_on(&self, offset: i64) -> bool {
        self.handed.contains(&offset)
            || offset + 8 > TRACKED as i64 && self.rewritten.contains(&offset)
    }

    /// Whether the function reads or writes the slot at `offset`.
    pub fn uses(&self, offset: i64) -> bool {
        self.entry_reads.contains(&offset) || self.stores(offset)
    }

    /// Whether the function stores in the slot at `offset`.
    pub fn stores(&self, offset: i64) -> bool {
        [&self.homed, &self.saved, &self.rewritten]
            .iter()
            .any(|slots| slots.contains(&offset))
    }

    /// Whether the slot at `offset` holds a saved register and nothing else,
    /// so that no object of the program lies there.
    pub fn only_saves(&self, offset: i64) -> bool {
        self.saved.contains(&offset)
            && !self.homed.contains(&offset)
            && !self.rewritten.contains(&offset)
    }
}

impl State {
    fn rsp(&self) -> Option<i64> {
        self.registers[slot(Register::RSP)?]
    }

    fn get(&self, register: Register) -> Option<i64> {
        self.registers[slot(register)?]
    }

    fn set(&mut self, register: Register, value: Option<i64>) {
        if let Some(at) = slot(register) {
            self.registers[at] = value;
        }
    }

    /// What both states know alike.
    fn meet(&self, other: &Self) -> Self {
        let mut registers = self.registers;
        for (mine, theirs) in registers.iter_mut().zip(other.registers) {
            if *mine != theirs {
                *mine = None;
            }
        }
        let mut written = self.written;
        for (mine, theirs) in written.iter_mut().zip(other.written) {
            *mine &= theirs;
        }
        let unaddressed = self.unaddressed & other.unaddressed;
        let mut own = self.own;
        for (mine, theirs) in own.iter_mut().zip(other.own) {
            *mine &= theirs;
        }
        Self {
            registers,
            written,
            unaddressed,
            stored: self.stored | other.stored,
            own,
            preserved: self.preserved & other.preserved,
        }
    }

    fn mark(&mut self, offset: i64, bytes: i64) {
        for at in offset.max(0)..(offset + bytes).min(TRACKED as i64) {
            self.written[at as usize / 64] |= 1 << (at % 64);
        }
    }

    fn marked(&self, offset: i64, bytes: i64) -> bool {
        (offset.max(0)..offset + bytes).all(|at| {
            self.written
                .get(at as usize / 64)
                .is_some_and(|word| word >> (at % 64) & 1 != 0)
        })
    }
}

fn slot(register: Register) -> Option<usize> {
    let full = register.full_register();
    (full.is_gpr64()).then(|| full as usize - Register::RAX as usize)
}

/// The lowest value, from the entry stack pointer, the stack pointer takes
/// on any path of the function's graph: `None` unless the stack pointer is
/// known exactly at every instruction of every block (a variable
/// allocation, an alignment of the stack pointer, a block the walk from the
/// entry does not reach, or an indirect jump that is no tail jump leave it
/// unknown). `mov eax, N; call f; sub rsp, rax` allocates N bytes only
/// where the graph records `f` as the Microsoft x64 stack probe
/// ([`crate::analysis::STACK_PROBE_WARNING_PREFIX`]); after any other
/// call RAX is unknown.
pub fn lowest_stack_pointer(graph: &FunctionGraph) -> Option<i64> {
    walk(graph, None)
}

/// [`StackFacts`] of the function: `None` where [`lowest_stack_pointer`] is.
/// Exception handlers and landing pads are not walked. A function that
/// allocates a computed number of bytes has facts of the part of its frame
/// above them ([`StackFacts::variable`]).
pub fn stack_facts(graph: &FunctionGraph) -> Option<StackFacts> {
    let cookie = (graph.exception_cleanup.as_deref()).is_some_and(only_checks_the_cookie);
    let mut facts = StackFacts {
        entry: graph.entry,
        microsoft: graph.format == "pe",
        guarded: graph.exception_cleanup.is_some() && !cookie
            || graph.warnings.iter().any(|warning| {
                let known = crate::analysis::HANDLER_PROVENANCE_PREFIX;
                ["exception", "handler", "landing pad"]
                    .iter()
                    .any(|word| warning.contains(word))
                    // How that handler was read.
                    && !(cookie && warning.starts_with(known))
            }),
        ..StackFacts::default()
    };
    facts.lowest = walk(graph, Some(&mut facts))?;
    Some(facts)
}

/// Whether all an exception runs for the function is the check of its stack
/// cookie (`/GS`): the image analysis read the handler, which compares the
/// cookie and lets the search go on, so no code of the program sees the frame
/// again.
fn only_checks_the_cookie(cleanup: &crate::analysis::ExceptionCleanup) -> bool {
    let evidence = &cleanup.evidence;
    cleanup.blocks.is_empty()
        && evidence.call_sites.is_empty()
        && evidence.call_targets.is_empty()
        && evidence.lsda_address.is_none()
        && evidence.go_recovery.is_none()
        && evidence.pe_scope_table.as_ref().is_some_and(|table| {
            table.kind == "gs_cookie_check"
                && table.fh4.is_none()
                && table.termination_callbacks.is_empty()
        })
}

/// Whether the function's code may go on after other code has run in its frame:
/// a landing pad, a catch, a `__try`'s handler or a second return of a call.
/// Not after a cookie check, nor after the cleanups of a C++ function without a
/// catch that takes the exception up: the unwinder leaves the frame then. True
/// as well where the exception tables were not all read.
pub(super) fn goes_on_after_other_code(graph: &FunctionGraph) -> bool {
    let resumed = graph.exception_cleanup.as_ref().is_some_and(|cleanup| {
        let evidence = &cleanup.evidence;
        evidence.lsda_address.is_some()
            || evidence.go_recovery.is_some()
            || !evidence.call_sites.is_empty()
            || !evidence.pe_scope_table.as_ref().is_some_and(|scope| {
                matches!(
                    scope.kind.as_str(),
                    "gs_cookie_check" | "fh3_catch" | "fh4" | "continue_search"
                ) && scope.termination_callbacks.is_empty()
                    && scope.fh4.as_ref().is_none_or(|fh4| {
                        fh4.catch_continuations.is_empty() && fh4.unsupported.is_empty()
                    })
            })
    });
    // Each catch that goes on in the function, known or not, has a warning.
    resumed
        || graph.warnings.iter().any(|warning| {
            warning.starts_with("Windows ")
                && !warning.starts_with(crate::analysis::HANDLER_PROVENANCE_PREFIX)
                || warning.starts_with(crate::analysis::RETURNS_TWICE_WARNING_PREFIX)
                || warning.starts_with(crate::analysis::LANDING_PAD_WARNING_PREFIX)
                || warning.contains(crate::image::PE_EXCEPTION_DIRECTORY_NOT_INDEXED)
        })
}

/// The walk of both: without `facts` only the registers are followed.
fn walk(graph: &FunctionGraph, mut facts: Option<&mut StackFacts>) -> Option<i64> {
    if graph.architecture != "x86_64" {
        return None;
    }
    let probes = crate::analysis::stack_probe_targets(graph);
    let blocks: BTreeMap<u64, &[InstructionRecord]> = graph
        .blocks
        .iter()
        .map(|block| (block.start, block.instructions.as_slice()))
        .collect();
    let successors: BTreeMap<u64, &[u64]> = graph
        .blocks
        .iter()
        .map(|block| (block.start, block.successors.as_slice()))
        .collect();
    let mut entry_states: BTreeMap<u64, State> = BTreeMap::new();
    let mut start_state = State {
        registers: [None; 16],
        written: [0; TRACKED / 64],
        unaddressed: u64::MAX,
        stored: 0,
        own: [facts.is_some(); 4],
        preserved: if facts.is_some() { u8::MAX } else { 0 },
    };
    let limit = if facts.is_some() { 256 } else { 32 };
    start_state.set(Register::RSP, Some(0));
    entry_states.insert(graph.entry, start_state);
    let mut pending = vec![graph.entry];
    let mut lowest = 0i64;
    let mut visits = 0usize;
    let mut info = InstructionInfoFactory::new();
    while let Some(start) = pending.pop() {
        visits += 1;
        if visits > limit * graph.blocks.len() + 16 {
            return None;
        }
        let records = blocks.get(&start)?;
        let mut state = entry_states[&start];
        let mut decoded: Vec<Instruction> = Vec::with_capacity(records.len());
        for record in records.iter() {
            let bytes = crate::ir::decode_hex(&record.bytes)?;
            let mut decoder = Decoder::with_ip(64, &bytes, record.address, DecoderOptions::NONE);
            let instruction = decoder.decode();
            if instruction.is_invalid() {
                return None;
            }
            // An indirect jump the graph has no targets for is a tail jump
            // only where the frame is gone.
            if record.flow == "indirect_branch"
                && record.jump_table.is_none()
                && record.successors.is_empty()
                && state.rsp()? != 0
            {
                return None;
            }
            if let Some(facts) = facts.as_deref_mut() {
                follow_memory(&mut state, &instruction, facts, &mut info);
            }
            let before = state;
            state = match state.rsp() {
                Some(rsp) if facts.is_some() && allocates_variable(&instruction) => {
                    let known = step(state, &instruction, &decoded, &probes, &mut info);
                    if known.is_none()
                        && let Some(facts) = facts.as_deref_mut()
                    {
                        facts.variable.insert(rsp);
                        state.set(Register::RSP, None);
                    }
                    known.unwrap_or(state)
                }
                _ => step(state, &instruction, &decoded, &probes, &mut info)?,
            };
            if let Some(facts) = facts.as_deref_mut() {
                for (at, (old, new)) in before.registers.iter().zip(state.registers).enumerate() {
                    let base = [Register::RSP, Register::RBP, Register::R11]
                        .iter()
                        .any(|&register| slot(register) == Some(at));
                    if let Some(address) = new.filter(|&address| address != 0)
                        && *old != new
                        && !base
                    {
                        facts.addresses.insert(address);
                    }
                }
            }
            lowest = lowest.min(state.rsp().unwrap_or(lowest));
            decoded.push(instruction);
        }
        let targets = successors.get(&start).copied().unwrap_or(&[]);
        if let Some(facts) = facts.as_deref_mut()
            && records.last().is_some_and(|last| {
                matches!(
                    last.flow.as_str(),
                    "branch" | "conditional_branch" | "indirect_branch"
                ) && (targets.is_empty()
                    || targets
                        .iter()
                        .chain(&last.successors)
                        .any(|target| !blocks.contains_key(target)))
            })
        {
            // Code that is not in the graph has the home space too where the
            // frame is still there.
            let first = if facts.microsoft && state.rsp()? == 0 {
                5
            } else {
                1
            };
            facts.handed.extend(
                (first..64)
                    .filter(|at| state.stored >> at & 1 != 0)
                    .map(|at| 8 * at),
            );
        }
        for &next in targets {
            if !blocks.contains_key(&next) {
                // A tail jump or a target outside the graph.
                continue;
            }
            match entry_states.get(&next) {
                None => {
                    entry_states.insert(next, state);
                    pending.push(next);
                }
                // Unknown only below a computed allocation (`step`).
                Some(known)
                    if known.rsp().is_some()
                        && state.rsp().is_some()
                        && known.rsp() != state.rsp() =>
                {
                    return None;
                }
                Some(known) => {
                    let met = known.meet(&state);
                    if met != *known {
                        entry_states.insert(next, met);
                        pending.push(next);
                    }
                }
            }
        }
    }
    // Code the walk does not reach may be reached by an edge the graph does
    // not know, with a stack pointer of its own.
    if entry_states.len() != blocks.len() {
        return None;
    }
    Some(lowest)
}

/// Whether `instruction` saves a register the function must give back, as
/// its caller left it, by a push.
fn pushes_saved(state: &State, instruction: &Instruction, microsoft: bool) -> bool {
    instruction.code() == Code::Push_r64
        && PRESERVED.iter().enumerate().any(|(at, &register)| {
            register == instruction.op0_register()
                && state.preserved >> at & 1 != 0
                // System V callees may change these two.
                && (microsoft || !matches!(register, Register::RSI | Register::RDI))
        })
}

/// Record what `instruction` reads and writes above the return address, and
/// the argument registers it leaves changed.
fn follow_memory(
    state: &mut State,
    instruction: &Instruction,
    facts: &mut StackFacts,
    info: &mut InstructionInfoFactory,
) {
    let used = info.info(instruction);
    let place = |state: &State, memory: &iced_x86::UsedMemory| {
        (memory.index() == Register::None && memory.segment() != Register::FS)
            .then(|| state.get(memory.base()))
            .flatten()
            .map(|base| {
                (
                    base.wrapping_add(memory.displacement() as i64),
                    memory.memory_size().size() as i64,
                )
            })
    };
    for memory in used.used_memory() {
        let Some((offset, bytes)) = place(state, memory) else {
            continue;
        };
        let reads = !matches!(
            memory.access(),
            OpAccess::None | OpAccess::Write | OpAccess::CondWrite | OpAccess::NoMemAccess
        );
        let end = offset.saturating_add(bytes.max(1));
        if reads && end > 8 && !state.marked(offset.max(8), end - offset.max(8)) {
            // Past the tracked bytes `read_at_entry` answers.
            for slot in (offset.max(8) / 8)..=((end - 1).min(TRACKED as i64) / 8) {
                facts.entry_reads.insert(slot * 8);
            }
        }
    }
    for memory in used.used_memory() {
        if let Some((offset, bytes)) = place(state, memory)
            && matches!(
                memory.access(),
                OpAccess::Write
                    | OpAccess::ReadWrite
                    | OpAccess::CondWrite
                    | OpAccess::ReadCondWrite
            )
        {
            let own = facts.microsoft
                && ARGUMENTS.iter().enumerate().any(|(at, &register)| {
                    offset == 8 * at as i64 + 8
                        && state.own[at]
                        && instruction.op1_kind() == OpKind::Register
                        && instruction.op1_register().full_register() == register
                });
            let whole = instruction.code() == Code::Mov_rm64_r64;
            let saves = facts.microsoft
                && whole
                && (8..0x28).contains(&offset)
                && offset % 8 == 0
                && PRESERVED.iter().enumerate().any(|(at, &register)| {
                    state.preserved >> at & 1 != 0 && instruction.op1_register() == register
                });
            let pushes = matches!(
                instruction.code(),
                Code::Push_r64
                    | Code::Pushq_imm8
                    | Code::Pushq_imm32
                    | Code::Push_rm64
                    | Code::Pushfq
                    | Code::Call_rel32_64
                    | Code::Call_rm64
            );
            if offset < 0
                && bytes > 0
                && (!pushes || pushes_saved(state, instruction, facts.microsoft))
            {
                facts.stored.insert((offset, bytes));
            }
            if own && whole {
                facts.homed.insert(offset);
            } else if saves {
                facts.saved.insert(offset);
            } else if !own {
                for at in (offset.max(8) / 8)..=((offset + bytes.max(1) - 1).div_euclid(8)) {
                    facts.rewritten.insert(8 * at);
                    if at < 64 {
                        state.stored |= 1 << at;
                    }
                }
            }
            if matches!(memory.access(), OpAccess::Write | OpAccess::ReadWrite) {
                state.mark(offset, bytes);
            }
        }
    }
    let taken = plain_lea(instruction)
        .and_then(|(base, displacement)| Some(state.get(base)?.wrapping_add(displacement)));
    let called = matches!(instruction.code(), Code::Call_rel32_64 | Code::Call_rm64);
    facts.calls |= called;
    let held = state.registers.iter().flatten().filter(|_| called);
    for offset in held.copied().chain(taken) {
        if (8..TRACKED as i64).contains(&offset) {
            state.unaddressed &= !(1 << (offset / 8));
        }
    }
    if called {
        for at in (8..TRACKED as i64).step_by(8) {
            if state.unaddressed >> (at / 8) & 1 == 0 {
                state.mark(at, 8);
            }
        }
    }
    let changed = |register: Register| {
        used.used_registers().iter().any(|used| {
            used.register().full_register() == register
                && !matches!(used.access(), OpAccess::Read | OpAccess::CondRead)
        })
    };
    for (at, &argument) in ARGUMENTS.iter().enumerate() {
        state.own[at] &= !called && !changed(argument);
    }
    for (at, &register) in PRESERVED.iter().enumerate() {
        if changed(register) {
            state.preserved &= !(1 << at);
        }
    }
}

fn immediate(instruction: &Instruction) -> Option<i64> {
    match instruction.op1_kind() {
        OpKind::Immediate8to64
        | OpKind::Immediate32to64
        | OpKind::Immediate8to32
        | OpKind::Immediate32
        | OpKind::Immediate8
        | OpKind::Immediate16 => Some(instruction.immediate(1) as i64),
        _ => None,
    }
}

/// `lea r, [base + displacement]` with no index: the base and displacement.
fn plain_lea(instruction: &Instruction) -> Option<(Register, i64)> {
    (instruction.code() == Code::Lea_r64_m
        && instruction.memory_index() == Register::None
        && instruction.memory_base() != Register::RIP
        && instruction.memory_base() != Register::None)
        .then(|| {
            (
                instruction.memory_base(),
                instruction.memory_displacement64() as i64,
            )
        })
}

fn step(
    state: State,
    instruction: &Instruction,
    before: &[Instruction],
    probes: &BTreeSet<u64>,
    info: &mut InstructionInfoFactory,
) -> Option<State> {
    // Unknown after a computed allocation, until a register that kept a
    // frame address gives it back.
    let rsp = state.rsp();
    let mut next = state;
    match instruction.code() {
        Code::Push_r64 | Code::Pushq_imm8 | Code::Pushq_imm32 | Code::Push_rm64 | Code::Pushfq => {
            next.set(Register::RSP, rsp.map(|rsp| rsp - 8));
            return Some(next);
        }
        Code::Pop_r64 | Code::Pop_rm64 | Code::Popfq => {
            next.set(Register::RSP, rsp.map(|rsp| rsp + 8));
            if instruction.op0_kind() == OpKind::Register {
                if instruction.op0_register() == Register::RSP {
                    return None;
                }
                next.set(instruction.op0_register(), None);
            }
            return Some(next);
        }
        Code::Leaveq => {
            let base = state.get(Register::RBP)?;
            next.set(Register::RSP, Some(base + 8));
            next.set(Register::RBP, None);
            return Some(next);
        }
        Code::Call_rel32_64 | Code::Call_rm64 => {
            // The callee may change every volatile register; the stack
            // pointer comes back as it was (callers pop arguments).
            for register in [
                Register::RAX,
                Register::RCX,
                Register::RDX,
                Register::RSI,
                Register::RDI,
                Register::R8,
                Register::R9,
                Register::R10,
                Register::R11,
            ] {
                next.set(register, None);
            }
            return Some(next);
        }
        Code::Retnq | Code::Retnq_imm16 => return Some(next),
        _ => {}
    }
    let used = info.info(instruction);
    let written: Vec<Register> = used
        .used_registers()
        .iter()
        .filter(|used| {
            matches!(
                used.access(),
                OpAccess::Write
                    | OpAccess::ReadWrite
                    | OpAccess::CondWrite
                    | OpAccess::ReadCondWrite
            )
        })
        .map(|used| used.register().full_register())
        .collect();
    let explicit = (instruction.op_count() > 0 && instruction.op0_kind() == OpKind::Register)
        .then(|| instruction.op0_register());
    // The value a 64-bit register written explicitly takes, when it is a
    // stack address.
    let value = |target: Register| -> Option<i64> {
        if explicit != Some(target) {
            return None;
        }
        match instruction.code() {
            Code::Mov_r64_rm64 | Code::Mov_rm64_r64
                if instruction.op1_kind() == OpKind::Register =>
            {
                state.get(instruction.op1_register())
            }
            Code::Lea_r64_m => {
                let (base, displacement) = plain_lea(instruction)?;
                Some(state.get(base)? + displacement)
            }
            Code::Sub_rm64_imm8 | Code::Sub_rm64_imm32 => {
                Some(state.get(target)? - immediate(instruction)?)
            }
            Code::Add_rm64_imm8 | Code::Add_rm64_imm32 => {
                Some(state.get(target)? + immediate(instruction)?)
            }
            _ => None,
        }
    };
    for register in written {
        if register == Register::RSP
            && rsp.is_none()
            && matches!(
                instruction.code(),
                Code::Sub_rm64_r64
                    | Code::Sub_r64_rm64
                    | Code::Sub_rm64_imm8
                    | Code::Sub_rm64_imm32
                    | Code::Add_rm64_imm8
                    | Code::Add_rm64_imm32
            )
        {
            continue;
        }
        if register == Register::RSP {
            let target = explicit.filter(|&target| target == Register::RSP)?;
            let known = value(target).or_else(|| {
                // MSVC's large frames: `mov eax, N; call __chkstk; sub rsp, rax`.
                matches!(instruction.code(), Code::Sub_rm64_r64 | Code::Sub_r64_rm64)
                    .then_some(())
                    .filter(|()| {
                        instruction.op1_kind() == OpKind::Register
                            && instruction.op1_register() == Register::RAX
                    })
                    .and_then(|()| Some(rsp? - probed_size(before, probes)?))
            })?;
            next.set(Register::RSP, Some(known));
        } else if slot(register).is_some() {
            next.set(register, value(register));
        }
    }
    Some(next)
}

/// `sub rsp, r64`.
fn allocates_variable(instruction: &Instruction) -> bool {
    matches!(instruction.code(), Code::Sub_rm64_r64 | Code::Sub_r64_rm64)
        && instruction.op0_kind() == OpKind::Register
        && instruction.op0_register() == Register::RSP
        && instruction.op1_kind() == OpKind::Register
}

/// The constant `mov eax, N` (or `mov rax, N`) right before a direct call
/// of a stack probe in `probes` right before `sub rsp, rax`.
fn probed_size(before: &[Instruction], probes: &BTreeSet<u64>) -> Option<i64> {
    let [.., set, call] = before else {
        return None;
    };
    if call.code() != Code::Call_rel32_64 || !probes.contains(&call.near_branch_target()) {
        return None;
    }
    match set.code() {
        Code::Mov_r32_imm32 if set.op0_register() == Register::EAX => {
            Some(i64::from(set.immediate32()))
        }
        Code::Mov_r64_imm64 | Code::Mov_rm64_imm32 if set.op0_register() == Register::RAX => {
            Some(set.immediate(1) as i64)
        }
        _ => None,
    }
}

/// [`stack_facts`] of the stored graph `artifact_id` of the
/// function at `entry`: the graph its stored text was decompiled from.
pub(crate) fn stored_stack_facts(
    root: &std::path::Path,
    binary_id: &str,
    entry: u64,
    artifact_id: &str,
) -> Option<StackFacts> {
    let (graph, _) = crate::store::load_function_graph(
        root,
        binary_id,
        entry,
        Some(artifact_id),
        100_000,
        10_000,
    )
    .ok()?;
    stack_facts(&graph)
}

/// [`stored_stack_facts`] of the function a decompile answer
/// shows (its `address` and `graph.artifact_id`).
pub(crate) fn answer_stack_facts(
    root: &std::path::Path,
    binary_id: &str,
    answer: &serde_json::Value,
) -> Option<StackFacts> {
    let address = answer["address"].as_str()?.strip_prefix("0x")?;
    let entry = u64::from_str_radix(address, 16).ok()?;
    let artifact = answer["graph"]["artifact_id"]
        .as_str()
        .or_else(|| answer["decompilation"]["graph_artifact_id"].as_str())?;
    stored_stack_facts(root, binary_id, entry, artifact)
}
