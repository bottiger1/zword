//! The lowest stack pointer an x86-64 function sets, from its graph: the
//! bottom of the frame it allocates, which every byte its callees may
//! reach through a frame address lies above (`stack_objects`).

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
        Self { registers }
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
    };
    start_state.set(Register::RSP, Some(0));
    entry_states.insert(graph.entry, start_state);
    let mut pending = vec![graph.entry];
    let mut lowest = 0i64;
    let mut visits = 0usize;
    let mut info = InstructionInfoFactory::new();
    while let Some(start) = pending.pop() {
        visits += 1;
        if visits > 32 * graph.blocks.len() + 16 {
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
            state = step(state, &instruction, &decoded, &probes, &mut info)?;
            lowest = lowest.min(state.rsp()?);
            decoded.push(instruction);
        }
        for &next in successors.get(&start).copied().unwrap_or(&[]) {
            if !blocks.contains_key(&next) {
                // A tail jump or a target outside the graph.
                continue;
            }
            match entry_states.get(&next) {
                None => {
                    entry_states.insert(next, state);
                    pending.push(next);
                }
                Some(known) if known.rsp() != state.rsp() => return None,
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
    let rsp = state.rsp()?;
    let mut next = state;
    match instruction.code() {
        Code::Push_r64 | Code::Pushq_imm8 | Code::Pushq_imm32 | Code::Push_rm64 | Code::Pushfq => {
            next.set(Register::RSP, Some(rsp - 8));
            return Some(next);
        }
        Code::Pop_r64 | Code::Pop_rm64 | Code::Popfq => {
            next.set(Register::RSP, Some(rsp + 8));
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
                    .and_then(|()| Some(rsp - probed_size(before, probes)?))
            })?;
            next.set(Register::RSP, Some(known));
        } else if slot(register).is_some() {
            next.set(register, value(register));
        }
    }
    Some(next)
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

/// [`lowest_stack_pointer`] of the stored graph `artifact_id` of the
/// function at `entry`: the graph its stored text was decompiled from.
pub(crate) fn stored_lowest_stack_pointer(
    root: &std::path::Path,
    binary_id: &str,
    entry: u64,
    artifact_id: &str,
) -> Option<i64> {
    let (graph, _) = crate::store::load_function_graph(
        root,
        binary_id,
        entry,
        Some(artifact_id),
        100_000,
        10_000,
    )
    .ok()?;
    lowest_stack_pointer(&graph)
}

/// [`stored_lowest_stack_pointer`] of the function a decompile answer
/// shows (its `address` and `graph.artifact_id`).
pub(crate) fn answer_lowest_stack_pointer(
    root: &std::path::Path,
    binary_id: &str,
    answer: &serde_json::Value,
) -> Option<i64> {
    let address = answer["address"].as_str()?.strip_prefix("0x")?;
    let entry = u64::from_str_radix(address, 16).ok()?;
    let artifact = answer["graph"]["artifact_id"]
        .as_str()
        .or_else(|| answer["decompilation"]["graph_artifact_id"].as_str())?;
    stored_lowest_stack_pointer(root, binary_id, entry, artifact)
}
