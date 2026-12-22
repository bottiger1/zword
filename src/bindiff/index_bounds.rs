//! How far past its displacement an indexed x86-64 memory operand reads.
//!
//! In code that is not position independent a compiler folds the constant
//! part of an index into the address of a table: `tab[i - 2]` reads at
//! `tab - 8` plus the index, and that address may be another object's (see
//! `Reference::indexed`). Where the code itself bounds the registers it
//! adds (`tab[x & 7]`, an index loaded from a byte, a range check before the
//! read), the bytes read are those from the address up to the bound,
//! whatever object the source names.
//!
//! The bounds are upper bounds of registers read as unsigned numbers,
//! carried along every path that reaches an instruction. Anything unknown
//! (another function's jump into the code, an exception's landing pad, a
//! limit reached) leaves the registers unbounded. So does a call: one that
//! never returns has code after it that other paths enter, and nothing in
//! the call says which it is.

use std::collections::HashMap;

use iced_x86::{
    ConditionCode, Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory,
    Mnemonic, OpAccess, OpKind, Register,
};

/// Most instructions of a function whose bounds are followed.
const MAX_INSTRUCTIONS: usize = 1 << 15;
/// How often the state at one instruction may grow before the registers
/// that still grow are unbounded.
const MAX_GROWTH: u8 = 4;

/// The most a register's low 8, 16, 32 and 64 bits may hold.
type Bound = [u64; 4];
const MASKS: Bound = [0xff, 0xffff, 0xffff_ffff, u64::MAX];

#[derive(Clone, Copy, PartialEq, Eq)]
struct State([Bound; 16]);

const UNKNOWN: State = State([MASKS; 16]);

/// A general register: its number, which of [`MASKS`] its width is, and
/// whether it is the second byte (`ah`).
fn general(register: Register) -> Option<(usize, usize, bool)> {
    if !register.is_gpr() {
        return None;
    }
    let number = register.full_register() as u32 - Register::RAX as u32;
    let width = match register.size() {
        1 => 0,
        2 => 1,
        4 => 2,
        _ => 3,
    };
    let high = matches!(
        register,
        Register::AH | Register::CH | Register::DH | Register::BH
    );
    Some((number as usize, width, high))
}

impl State {
    /// The most `register` may hold.
    fn of(&self, register: Register) -> Option<u64> {
        let (number, width, high) = general(register)?;
        Some(if high {
            MASKS[0]
        } else {
            self.0[number][width]
        })
    }

    /// The most operand `operand` may hold, of `width` bytes.
    fn operand(&self, instruction: &Instruction, operand: u32, width: usize) -> u64 {
        let mask = mask_of(width);
        match instruction.op_kind(operand) {
            OpKind::Register => self
                .of(instruction.op_register(operand))
                .map_or(mask, |bound| bound.min(mask)),
            OpKind::Memory => mask,
            _ => instruction
                .try_immediate(operand)
                .map_or(mask, |value| value & mask),
        }
    }

    /// `register` now holds at most `bound`: writing four bytes clears the
    /// four above, writing fewer keeps the rest.
    fn write(&mut self, register: Register, bound: u64) {
        let Some((number, width, high)) = general(register) else {
            return;
        };
        let held = &mut self.0[number];
        if high {
            for (at, held) in held.iter_mut().enumerate().skip(1) {
                *held = (*held | 0xffff) & MASKS[at];
            }
            return;
        }
        for (at, held) in held.iter_mut().enumerate() {
            *held = if at <= width || width == 2 {
                bound.min(MASKS[at])
            } else {
                *held | MASKS[width]
            };
        }
    }

    /// `register` is known to hold at most `bound` on this path.
    fn refine(&mut self, register: Register, bound: u64) {
        let Some((number, width, false)) = general(register) else {
            return;
        };
        let held = &mut self.0[number];
        for (at, held) in held.iter_mut().enumerate() {
            // Fewer bytes hold no more; more bytes hold the same number
            // only where the bytes above are zero.
            if at <= width || *held <= MASKS[width] {
                *held = (*held).min(bound);
            }
        }
    }

    fn join(&self, other: &Self) -> Self {
        let mut out = *self;
        for (held, other) in out.0.iter_mut().zip(&other.0) {
            for (held, other) in held.iter_mut().zip(other) {
                *held = (*held).max(*other);
            }
        }
        out
    }
}

fn mask_of(width: usize) -> u64 {
    match width {
        1 => MASKS[0],
        2 => MASKS[1],
        4 => MASKS[2],
        _ => MASKS[3],
    }
}

/// The most the sum of a memory operand's registers may be: `None` when
/// unbounded or not of 64-bit registers.
fn address_registers(state: &State, instruction: &Instruction) -> Option<u64> {
    let mut sum = 0_u64;
    for (register, scale) in [
        (instruction.memory_base(), 1),
        (
            instruction.memory_index(),
            u64::from(instruction.memory_index_scale()),
        ),
    ] {
        if register == Register::None {
            continue;
        }
        if register.size() != 8 {
            return None;
        }
        sum = sum.checked_add(state.of(register)?.checked_mul(scale)?)?;
    }
    Some(sum)
}

/// The most `instruction` leaves in its first operand, a register, where
/// it writes that register alone and says how much; `None` otherwise.
fn result(state: &State, instruction: &Instruction) -> Option<u64> {
    let target = match instruction.mnemonic() {
        Mnemonic::Cdqe => Register::RAX,
        _ if instruction.op_count() > 0 && instruction.op0_kind() == OpKind::Register => {
            instruction.op0_register()
        }
        _ => return None,
    };
    let (_, _, high) = general(target)?;
    if high {
        return None;
    }
    let width = target.size();
    let mask = mask_of(width);
    let source_width = |operand: u32| match instruction.op_kind(operand) {
        OpKind::Register => instruction.op_register(operand).size(),
        OpKind::Memory => instruction.memory_size().size(),
        _ => width,
    };
    match instruction.mnemonic() {
        Mnemonic::Mov | Mnemonic::Movzx => Some(state.operand(instruction, 1, source_width(1))),
        Mnemonic::Movsx | Mnemonic::Movsxd => {
            let from = source_width(1);
            let bound = state.operand(instruction, 1, from);
            // The sign bit is clear: the number is the same, wider.
            (bound <= mask_of(from) >> 1).then_some(bound)
        }
        Mnemonic::Cdqe => {
            let bound = state.of(Register::EAX)?;
            (bound <= MASKS[2] >> 1).then_some(bound)
        }
        Mnemonic::And if instruction.op_count() == 2 => Some(
            state
                .operand(instruction, 0, width)
                .min(state.operand(instruction, 1, width)),
        ),
        Mnemonic::Shr if instruction.op1_kind() == OpKind::Immediate8 => {
            let count = instruction.immediate8() & if width == 8 { 63 } else { 31 };
            Some(state.operand(instruction, 0, width) >> count)
        }
        Mnemonic::Xor | Mnemonic::Sub
            if instruction.op1_kind() == OpKind::Register
                && instruction.op1_register() == target =>
        {
            Some(0)
        }
        Mnemonic::Add => state
            .operand(instruction, 0, width)
            .checked_add(state.operand(instruction, 1, width))
            .filter(|sum| *sum <= mask),
        Mnemonic::Lea if !instruction.is_ip_rel_memory_operand() => {
            address_registers(state, instruction)?
                .checked_add(instruction.memory_displacement64())
                .filter(|sum| *sum <= mask)
        }
        _ => None,
    }
}

/// What the compare right before a conditional branch says where the
/// branch is taken (`true`) or not: the register compared and the most it
/// holds there.
fn compared(before: &Instruction, branch: &Instruction) -> Option<(bool, Register, u64)> {
    if before.mnemonic() != Mnemonic::Cmp
        || before.op0_kind() != OpKind::Register
        || matches!(before.op1_kind(), OpKind::Register | OpKind::Memory)
        || before.next_ip() != branch.ip()
    {
        return None;
    }
    let register = before.op0_register();
    let limit = before.try_immediate(1).ok()? & mask_of(register.size());
    let (taken, bound) = match branch.condition_code() {
        ConditionCode::a => (false, limit),
        ConditionCode::be => (true, limit),
        ConditionCode::ae => (false, limit.checked_sub(1)?),
        ConditionCode::b => (true, limit.checked_sub(1)?),
        ConditionCode::e => (true, limit),
        ConditionCode::ne => (false, limit),
        _ => return None,
    };
    Some((taken, register, bound))
}

/// For each instruction of the x86-64 code `bytes` at `start` that reads
/// or writes memory at a displacement plus registers whose sum is bounded,
/// how many bytes from the displacement on it may reach. `entries` are the
/// addresses control may reach from elsewhere: other code's jumps and
/// calls, exceptions' landing pads, places whose address is taken, and
/// where the code's own indirect jumps go. Empty when the code
/// is not followed to the end.
pub(super) fn reach(start: u64, bytes: &[u8], entries: &[u64]) -> HashMap<u64, u64> {
    let mut decoder = Decoder::with_ip(64, bytes, start, DecoderOptions::NONE);
    let mut instructions: Vec<Instruction> = Vec::new();
    while decoder.can_decode() {
        if instructions.len() == MAX_INSTRUCTIONS {
            return HashMap::new();
        }
        instructions.push(decoder.decode());
    }
    if instructions.is_empty() {
        return HashMap::new();
    }
    let end = start + bytes.len() as u64;
    let inside = |address: u64| start <= address && address < end;
    let at = |address: u64| {
        instructions
            .binary_search_by_key(&address, Instruction::ip)
            .ok()
    };
    let mut states: Vec<Option<State>> = vec![None; instructions.len()];
    let mut grown = vec![0_u8; instructions.len()];
    // An instruction other code or a branch enters: the compare before a
    // conditional branch there says nothing of the flags.
    let mut entered = vec![false; instructions.len()];
    let mut work = vec![0_usize];
    states[0] = Some(UNKNOWN);
    let branches = instructions
        .iter()
        .filter(|instruction| {
            matches!(
                instruction.op0_kind(),
                OpKind::NearBranch64 | OpKind::NearBranch32 | OpKind::NearBranch16
            )
        })
        .map(Instruction::near_branch_target);
    for address in branches.clone().filter(|address| inside(*address)) {
        // Code that branches into the middle of what reads as one
        // instruction does not read as it runs.
        let Some(ordinal) = at(address) else {
            return HashMap::new();
        };
        entered[ordinal] = true;
    }
    // A call to a place inside the code, other than its start, enters it
    // with whatever the caller holds, as another function's jump does.
    let calls = instructions
        .iter()
        .filter(|instruction| instruction.flow_control() == FlowControl::Call)
        .map(Instruction::near_branch_target);
    for address in calls
        .chain(entries.iter().copied())
        .filter(|address| inside(*address))
    {
        let Some(ordinal) = at(address) else {
            return HashMap::new();
        };
        entered[ordinal] = true;
        states[ordinal] = Some(UNKNOWN);
        work.push(ordinal);
    }
    let mut info = InstructionInfoFactory::new();
    let mut unreached = 0;
    loop {
        let Some(ordinal) = work.pop() else {
            // Code no path known here reaches runs from somewhere (an
            // exception's landing pad), with anything in its registers.
            while unreached < states.len() && states[unreached].is_some() {
                unreached += 1;
            }
            if unreached == states.len() {
                break;
            }
            states[unreached] = Some(UNKNOWN);
            // Padding between blocks runs only where a path runs into it.
            if !matches!(
                instructions[unreached].mnemonic(),
                Mnemonic::Nop | Mnemonic::Int3
            ) {
                work.push(unreached);
            }
            continue;
        };
        let instruction = &instructions[ordinal];
        let Some(before) = states[ordinal] else {
            continue;
        };
        let mut after = before;
        let info = info.info(instruction);
        let written = matches!(info.op0_access(), OpAccess::Write | OpAccess::ReadWrite);
        for used in info.used_registers() {
            if matches!(
                used.access(),
                OpAccess::Write
                    | OpAccess::CondWrite
                    | OpAccess::ReadWrite
                    | OpAccess::ReadCondWrite
            ) && let Some((number, ..)) = general(used.register())
            {
                after.0[number] = MASKS;
            }
        }
        if let Some(bound) = result(&before, instruction) {
            let register = match instruction.mnemonic() {
                Mnemonic::Cdqe => Register::RAX,
                _ => instruction.op0_register(),
            };
            if let Some((number, ..)) = general(register) {
                after.0[number] = before.0[number];
                after.write(register, bound);
            }
        } else if written
            && instruction.op0_kind() == OpKind::Register
            && instruction.op0_register().is_gpr32()
        {
            after.write(instruction.op0_register(), MASKS[2]);
        }
        let next = ordinal + 1;
        let mut successors: Vec<(usize, State)> = Vec::new();
        let target = at(instruction.near_branch_target());
        match instruction.flow_control() {
            // Nothing runs on from these, or a call may not return: what
            // follows may be entered only from elsewhere (a landing pad).
            FlowControl::Call | FlowControl::IndirectCall => successors.push((next, UNKNOWN)),
            FlowControl::Next
                if matches!(instruction.mnemonic(), Mnemonic::Hlt | Mnemonic::Syscall) =>
            {
                successors.push((next, UNKNOWN));
            }
            FlowControl::Next => successors.push((next, after)),
            FlowControl::ConditionalBranch => {
                let (mut taken, mut not) = (after, after);
                if let Some((on_taken, register, bound)) = ordinal
                    .checked_sub(1)
                    .filter(|_| !entered[ordinal])
                    .and_then(|before| compared(&instructions[before], instruction))
                {
                    let side = if on_taken { &mut taken } else { &mut not };
                    side.refine(register, bound);
                }
                successors.push((next, not));
                successors.extend(target.map(|target| (target, taken)));
            }
            FlowControl::UnconditionalBranch => {
                successors.extend(target.map(|target| (target, after)));
            }
            // Where these go is among `entries`.
            FlowControl::IndirectBranch | FlowControl::Return | FlowControl::Exception => {}
            // An interrupt, a transaction: control may come back with
            // other registers, or go to the abort's handler.
            FlowControl::Interrupt | FlowControl::XbeginXabortXend => {
                successors.push((next, UNKNOWN));
                successors.extend(target.map(|target| (target, UNKNOWN)));
            }
        }
        for (successor, state) in successors {
            let Some(held) = states.get(successor).copied() else {
                continue;
            };
            let Some(held) = held else {
                states[successor] = Some(state);
                work.push(successor);
                continue;
            };
            let mut joined = held.join(&state);
            if joined == held {
                continue;
            }
            grown[successor] = grown[successor].saturating_add(1);
            if grown[successor] > MAX_GROWTH {
                for (joined, held) in joined.0.iter_mut().zip(&held.0) {
                    if joined != held {
                        *joined = MASKS;
                    }
                }
            }
            states[successor] = Some(joined);
            work.push(successor);
        }
    }
    instructions
        .iter()
        .zip(&states)
        .filter_map(|(instruction, state)| {
            let state = state.as_ref()?;
            let size = instruction.memory_size().size() as u64;
            // An address only computed is read elsewhere, at offsets not
            // known here; a repeated string operation reads on.
            if size == 0
                || instruction.mnemonic() == Mnemonic::Lea
                || !(0..instruction.op_count())
                    .any(|operand| instruction.op_kind(operand) == OpKind::Memory)
                || instruction.is_vsib()
                || matches!(instruction.segment_prefix(), Register::FS | Register::GS)
            {
                return None;
            }
            let reach = address_registers(state, instruction)?.checked_add(size)?;
            Some((instruction.ip(), reach))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: u64 = 0x40_1000;
    /// `mov eax, [rcx * 4 + 0x402000]; ret`.
    const READ: &[u8] = &[0x8b, 0x04, 0x8d, 0x00, 0x20, 0x40, 0x00, 0xc3];
    /// `and ecx, 7`.
    const MASK: &[u8] = &[0x83, 0xe1, 0x07];
    /// How far a 32-bit index reaches.
    const FOUR_BYTES: u64 = 0xffff_ffff * 4 + 4;

    /// How far the one read of a table in `code` reaches past its start.
    fn table_reach(code: &[&[u8]], entries: &[u64]) -> Option<u64> {
        let bytes = code.concat();
        let read = Decoder::with_ip(64, &bytes, START, DecoderOptions::NONE)
            .iter()
            .find(|instruction| instruction.memory_index_scale() == 4)
            .unwrap();
        reach(START, &bytes, entries).get(&read.ip()).copied()
    }

    #[test]
    fn an_index_is_bounded_by_what_its_definition_leaves_in_it() {
        // x & 7 reads eight entries, a byte 256, the top four bits 16.
        assert_eq!(table_reach(&[MASK, READ], &[]), Some(32));
        // movzx ecx, dil; shr ecx, 28
        assert_eq!(
            table_reach(&[&[0x40, 0x0f, 0xb6, 0xcf], READ], &[]),
            Some(1024)
        );
        assert_eq!(table_reach(&[&[0xc1, 0xe9, 0x1c], READ], &[]), Some(64));
        // Nothing bounds an argument, a mask with its high bits set (and
        // rcx, -8), a byte of an unknown register (mov cl, 1) or a byte
        // that may be negative (movsx rcx, dil).
        assert_eq!(table_reach(&[READ], &[]), None);
        assert_eq!(table_reach(&[&[0x48, 0x83, 0xe1, 0xf8], READ], &[]), None);
        assert_eq!(table_reach(&[&[0xb1, 0x01], READ], &[]), None);
        assert_eq!(table_reach(&[&[0x48, 0x0f, 0xbe, 0xcf], READ], &[]), None);
        // mov ecx, edi; and a decrement after the mask, which may wrap.
        assert_eq!(table_reach(&[&[0x89, 0xf9], READ], &[]), Some(FOUR_BYTES));
        assert_eq!(
            table_reach(&[MASK, &[0xff, 0xc9], READ], &[]),
            Some(FOUR_BYTES)
        );
    }

    #[test]
    fn a_range_check_bounds_the_index_on_its_own_side_alone() {
        // cmp ecx, 7; ja past the read; mov ecx, ecx: 0 to 7.
        let check: &[u8] = &[0x83, 0xf9, 0x07];
        let clear: &[u8] = &[0x89, 0xc9];
        assert_eq!(
            table_reach(&[check, &[0x77, 0x0a], clear, READ, &[0xc3]], &[]),
            Some(32)
        );
        // Without the last, the check says nothing of the bits above 32.
        assert_eq!(
            table_reach(&[check, &[0x77, 0x08], READ, &[0xc3]], &[]),
            None
        );
        // jbe past the read: it runs where the index is over 7.
        assert_eq!(
            table_reach(&[check, &[0x76, 0x0a], clear, READ, &[0xc3]], &[]),
            Some(FOUR_BYTES)
        );
        // jg is a signed check: the index may be negative.
        assert_eq!(
            table_reach(&[check, &[0x7f, 0x0a], clear, READ, &[0xc3]], &[]),
            Some(FOUR_BYTES)
        );
        // ja to the read itself, which both ways then reach.
        assert_eq!(
            table_reach(&[check, &[0x77, 0x00], clear, READ], &[]),
            Some(FOUR_BYTES)
        );
        // A jump from elsewhere to the branch brings flags of its own.
        assert_eq!(
            table_reach(&[check, &[0x77, 0x0a], clear, READ, &[0xc3]], &[START + 3]),
            Some(FOUR_BYTES)
        );
    }

    #[test]
    fn a_call_a_loop_and_a_jump_from_elsewhere_unbound_an_index() {
        // call rax may change rcx.
        assert_eq!(table_reach(&[MASK, &[0xff, 0xd0], READ], &[]), None);
        // and ebx, 7; call rax; mov eax, [rbx * 4 + 0x402000]: a call that
        // returns keeps rbx, but one that throws has the landing pad of an
        // earlier call after it.
        let read_rbx: &[u8] = &[0x8b, 0x04, 0x9d, 0x00, 0x20, 0x40, 0x00, 0xc3];
        let mask_rbx: &[u8] = &[0x83, 0xe3, 0x07];
        assert_eq!(table_reach(&[mask_rbx, read_rbx], &[]), Some(32));
        assert_eq!(table_reach(&[mask_rbx, &[0xff, 0xd0], read_rbx], &[]), None);
        // xor ecx, ecx; top: read; add rcx, 1; test eax, eax; jne top.
        assert_eq!(
            table_reach(
                &[
                    &[0x31, 0xc9],
                    &READ[..7],
                    &[0x48, 0x83, 0xc1, 0x01, 0x85, 0xc0, 0x75, 0xf1, 0xc3],
                ],
                &[]
            ),
            None
        );
        // Other code enters after the mask, or inside it.
        assert_eq!(table_reach(&[MASK, READ], &[START + 3]), None);
        assert_eq!(table_reach(&[MASK, READ], &[START + 2]), None);
        // Code nothing seen here reaches (a landing pad) runs on into the
        // read past the mask: jmp read; pad: push rax; read.
        assert_eq!(
            table_reach(&[MASK, &[0xeb, 0x01], &[0x50], READ], &[]),
            None
        );
    }
}
