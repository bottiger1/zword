//! Which parameters of a function are an array and the number of its rows.
//!
//! A number passed beside an address may be a count, a record size or flags.
//! It is a count where the called function runs a loop as often as the number
//! says and moves by one record each time. The proof is small on purpose: one
//! loop with one jump back, a register that starts at the pointer parameter
//! and grows by the record size, an access through it that stays within one
//! record, and a bound that makes the loop run exactly as often as another
//! parameter says. An unrolled loop has another bound and proves nothing.

use std::collections::{BTreeMap, HashMap};

use iced_x86::{
    Code, Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory, Mnemonic,
    OpKind, Register,
};

use super::evidence::{immediate, writes};

/// Instructions of one function read.
const MAX_INSTRUCTIONS: usize = 4096;
/// Parameters passed in registers that are told apart.
const PARAMETERS: usize = 6;

/// A pointer parameter, the parameter that counts its rows, and their size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rows {
    pub pointer: usize,
    pub count: usize,
    pub record: u64,
}

/// A sum of parameters, each times a number, and a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Linear {
    of: [i64; PARAMETERS],
    number: i64,
    /// Parameters that went through a 32-bit operation: no address any more.
    narrow: u8,
}

impl Linear {
    fn number(number: i64) -> Self {
        Self {
            number,
            ..Self::default()
        }
    }

    fn parameter(at: usize) -> Self {
        let mut out = Self::default();
        out.of[at] = 1;
        out
    }

    fn plus(self, other: Self) -> Option<Self> {
        let mut out = self;
        for (at, value) in other.of.iter().enumerate() {
            out.of[at] = out.of[at].checked_add(*value)?;
        }
        out.number = out.number.checked_add(other.number)?;
        out.narrow |= other.narrow;
        Some(out)
    }

    fn times(self, by: i64) -> Option<Self> {
        let mut out = self;
        for value in &mut out.of {
            *value = value.checked_mul(by)?;
        }
        out.number = out.number.checked_mul(by)?;
        Some(out)
    }

    fn over(self, by: i64) -> Option<Self> {
        let mut out = self;
        for value in out.of.iter_mut().chain([&mut out.number]) {
            if *value % by != 0 {
                return None;
            }
            *value /= by;
        }
        Some(out)
    }

    /// As a register of `size` bytes keeps it.
    fn sized(mut self, size: usize) -> Option<Self> {
        match size {
            8 => Some(self),
            4 => {
                for at in 0..PARAMETERS {
                    if self.of[at] != 0 {
                        self.narrow |= 1 << at;
                    }
                }
                Some(self)
            }
            _ => None,
        }
    }

    /// The one parameter this is, plus a number.
    fn single(&self) -> Option<(usize, i64)> {
        let mut used = (0..PARAMETERS).filter(|at| self.of[*at] != 0);
        let at = used.next()?;
        (used.next().is_none() && self.of[at] == 1).then_some((at, self.number))
    }
}

/// The general registers, those that are known.
type State = [Option<Linear>; 16];

fn gpr(register: Register) -> Option<usize> {
    register
        .is_gpr()
        .then(|| register.full_register().number())
        .filter(|number| *number < 16)
}

fn get(state: &State, register: Register) -> Option<Linear> {
    state[gpr(register)?]?.sized(register.size())
}

/// The value of an address operand.
fn address(state: &State, instruction: &Instruction) -> Option<Linear> {
    if instruction.is_ip_rel_memory_operand()
        || matches!(instruction.memory_segment(), Register::FS | Register::GS)
    {
        return None;
    }
    let mut out = Linear::number(instruction.memory_displacement64() as i64);
    for (register, scale) in [
        (instruction.memory_base(), 1),
        (
            instruction.memory_index(),
            i64::from(instruction.memory_index_scale()),
        ),
    ] {
        if register != Register::None {
            out = out.plus(get(state, register)?.times(scale)?)?;
        }
    }
    Some(out)
}

/// The registers an instruction writes.
fn written(instruction: &Instruction, info: &mut InstructionInfoFactory) -> u16 {
    let mut out = 0;
    for used in info.info(instruction).used_registers() {
        if writes(used.access())
            && let Some(at) = gpr(used.register())
        {
            out |= 1 << at;
        }
    }
    out
}

/// Registers a call may change.
fn volatile(windows: bool) -> u16 {
    let mut out = 0;
    for register in [
        Register::RAX,
        Register::RCX,
        Register::RDX,
        Register::R8,
        Register::R9,
        Register::R10,
        Register::R11,
    ] {
        out |= 1 << register.number();
    }
    if !windows {
        out |= 1 << Register::RSI.number() | 1 << Register::RDI.number();
    }
    out
}

fn is_call(instruction: &Instruction) -> bool {
    matches!(
        instruction.flow_control(),
        FlowControl::Call | FlowControl::IndirectCall
    )
}

/// What the instruction leaves in the one register it computes, for the forms
/// that keep a sum of parameters.
fn computed(state: &State, instruction: &Instruction) -> Option<(usize, Linear)> {
    if instruction.op_count() == 0 || instruction.op0_kind() != OpKind::Register {
        return None;
    }
    let to = instruction.op0_register();
    let into = gpr(to)?;
    let second = |state: &State| match instruction.op1_kind() {
        OpKind::Register => get(state, instruction.op1_register()),
        OpKind::Memory => None,
        _ => immediate(instruction, 1).map(|value| Linear::number(value as i64)),
    };
    let same = instruction.op_count() == 2
        && instruction.op1_kind() == OpKind::Register
        && instruction.op1_register() == to;
    let value = match instruction.mnemonic() {
        Mnemonic::Mov | Mnemonic::Movsxd => second(state)?,
        Mnemonic::Lea => address(state, instruction)?,
        Mnemonic::Xor | Mnemonic::Sub if same => Linear::number(0),
        Mnemonic::Add => get(state, to)?.plus(second(state)?)?,
        Mnemonic::Sub => get(state, to)?.plus(second(state)?.times(-1)?)?,
        Mnemonic::Inc => get(state, to)?.plus(Linear::number(1))?,
        Mnemonic::Dec => get(state, to)?.plus(Linear::number(-1))?,
        Mnemonic::Neg => get(state, to)?.times(-1)?,
        Mnemonic::Shl => {
            let by = instruction.try_immediate(1).ok()?;
            get(state, to)?.times(1_i64.checked_shl(u32::try_from(by).ok()?)?)?
        }
        Mnemonic::Imul if instruction.op_count() == 3 => {
            let from = match instruction.op1_kind() {
                OpKind::Register => get(state, instruction.op1_register())?,
                _ => return None,
            };
            from.times(instruction.try_immediate(2).ok()? as i64)?
        }
        _ => return None,
    };
    Some((into, value.sized(to.size())?))
}

fn step(
    state: &mut State,
    instruction: &Instruction,
    info: &mut InstructionInfoFactory,
    windows: bool,
) {
    if is_call(instruction) {
        let lost = volatile(windows);
        for (at, value) in state.iter_mut().enumerate() {
            if lost & (1 << at) != 0 {
                *value = None;
            }
        }
        return;
    }
    let value = computed(state, instruction);
    let lost = written(instruction, info);
    for (at, kept) in state.iter_mut().enumerate() {
        if lost & (1 << at) != 0 {
            *kept = None;
        }
    }
    if let Some((into, value)) = value {
        state[into] = Some(value);
    }
}

/// A constant an instruction adds to its first operand, a whole register.
fn added(instruction: &Instruction) -> Option<(usize, i64)> {
    if instruction.op_count() == 0 || instruction.op0_kind() != OpKind::Register {
        return None;
    }
    let to = instruction.op0_register();
    if to.size() < 4 {
        return None;
    }
    let by = match instruction.mnemonic() {
        Mnemonic::Inc => 1,
        Mnemonic::Dec => -1,
        Mnemonic::Add if instruction.op1_kind() != OpKind::Register => {
            immediate(instruction, 1)? as i64
        }
        Mnemonic::Sub if instruction.op1_kind() != OpKind::Register => {
            (immediate(instruction, 1)? as i64).checked_neg()?
        }
        Mnemonic::Lea
            if instruction.memory_base() == to && instruction.memory_index() == Register::None =>
        {
            instruction.memory_displacement64() as i64
        }
        _ => return None,
    };
    Some((gpr(to)?, by))
}

/// One loop: the first instruction and the jump back to it.
struct Loop {
    first: usize,
    last: usize,
}

struct Function<'c> {
    code: &'c [Instruction],
    /// Where each direct jump goes, for those inside the function.
    jumps: Vec<(usize, usize)>,
    windows: bool,
}

/// The array parameters of the function whose code is `bytes` at `start`.
pub(super) fn rows(bytes: &[u8], start: u64, windows: bool) -> Vec<Rows> {
    let code: Vec<Instruction> = Decoder::with_ip(64, bytes, start, DecoderOptions::NONE)
        .iter()
        .take(MAX_INSTRUCTIONS + 1)
        .collect();
    if code.len() > MAX_INSTRUCTIONS || code.iter().any(|one| one.code() == Code::INVALID) {
        return Vec::new();
    }
    let by_address: HashMap<u64, usize> = code
        .iter()
        .enumerate()
        .map(|(at, one)| (one.ip(), at))
        .collect();
    let mut jumps = Vec::new();
    for (at, one) in code.iter().enumerate() {
        match one.flow_control() {
            FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch => {
                if let Some(to) = by_address.get(&one.near_branch_target()) {
                    jumps.push((at, *to));
                }
            }
            // A switch: where its cases start is not read here.
            FlowControl::IndirectBranch => return Vec::new(),
            _ => {}
        }
    }
    let function = Function {
        code: &code,
        jumps,
        windows,
    };
    function.rows()
}

impl Function<'_> {
    fn rows(&self) -> Vec<Rows> {
        let mut info = InstructionInfoFactory::new();
        // What each instruction writes, a call included.
        let lost: Vec<u16> = self
            .code
            .iter()
            .map(|one| {
                if is_call(one) {
                    volatile(self.windows)
                } else {
                    written(one, &mut info)
                }
            })
            .collect();
        // Every jump back, with the registers its range changes: they are not
        // known where the range starts.
        let mut back: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (from, to) in &self.jumps {
            if to <= from {
                back.entry(*to).or_default().push(*from);
            }
        }
        let arguments: &[Register] = if self.windows {
            &[Register::RCX, Register::RDX, Register::R8, Register::R9]
        } else {
            &[
                Register::RDI,
                Register::RSI,
                Register::RDX,
                Register::RCX,
                Register::R8,
                Register::R9,
            ]
        };
        let mut entry: State = [None; 16];
        for (at, register) in arguments.iter().enumerate() {
            entry[register.number()] = Some(Linear::parameter(at));
        }
        let mut pending: HashMap<usize, State> = HashMap::new();
        let mut state = Some(entry);
        let mut out: Vec<Rows> = Vec::new();
        for (at, one) in self.code.iter().enumerate() {
            if let Some(other) = pending.remove(&at) {
                state = Some(match state {
                    Some(mut state) => {
                        for (value, other) in state.iter_mut().zip(&other) {
                            if value != other {
                                *value = None;
                            }
                        }
                        state
                    }
                    None => other,
                });
            }
            // Only reached from code further on: nothing is known.
            let mut now = state.unwrap_or([None; 16]);
            if let Some(ends) = back.get(&at) {
                if let [last] = ends[..]
                    && state.is_some()
                {
                    let found = self.counted(&Loop { first: at, last }, &now, &lost);
                    out.extend(found);
                }
                for last in ends {
                    for lost in &lost[at..=*last] {
                        for (register, value) in now.iter_mut().enumerate() {
                            if lost & (1 << register) != 0 {
                                *value = None;
                            }
                        }
                    }
                }
            }
            match one.flow_control() {
                FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch => {
                    for (_, to) in self.jumps.iter().filter(|(from, _)| *from == at) {
                        if *to > at {
                            pending
                                .entry(*to)
                                .and_modify(|state| {
                                    for (value, other) in state.iter_mut().zip(&now) {
                                        if value != other {
                                            *value = None;
                                        }
                                    }
                                })
                                .or_insert(now);
                        }
                    }
                    state = (one.flow_control() == FlowControl::ConditionalBranch).then_some(now);
                }
                FlowControl::Next | FlowControl::Call | FlowControl::IndirectCall => {
                    step(&mut now, one, &mut info, self.windows);
                    state = Some(now);
                }
                _ => state = None,
            }
        }
        out.dedup();
        out
    }

    /// Whether `at` runs once in each pass of the loop.
    fn each_pass(&self, inside: &Loop, at: usize) -> bool {
        self.jumps.iter().all(|(from, to)| {
            if *from < inside.first || *from >= inside.last {
                return true;
            }
            // Jumped over, or inside a loop of its own.
            let skipped = *from < at && *to > at && *to <= inside.last;
            let repeated = *to <= at && at <= *from;
            !skipped && !repeated
        })
    }

    /// The array a loop walks and what counts it.
    fn counted(&self, inside: &Loop, before: &State, lost: &[u16]) -> Vec<Rows> {
        let (first, last) = (inside.first, inside.last);
        if self.code[last].flow_control() != FlowControl::ConditionalBranch {
            return Vec::new();
        }
        // Entered anywhere but at its start.
        let entered = self
            .jumps
            .iter()
            .any(|(from, to)| (*from < first || *from > last) && *to > first && *to <= last);
        if entered {
            return Vec::new();
        }
        let changed = lost[first..=last].iter().fold(0, |all, one| all | one);
        // A register's value before the loop, its growth in one pass, and
        // where it grows; no growth for one the loop leaves alone.
        let grows = |register: Register| -> Option<(Linear, i64, Option<usize>)> {
            let at = gpr(register)?;
            let start = before[at]?.sized(register.size())?;
            if changed & (1 << at) == 0 {
                return Some((start, 0, None));
            }
            let mut writers = (first..=last).filter(|one| lost[*one] & (1 << at) != 0);
            let place = writers.next()?;
            if writers.next().is_some() || !self.each_pass(inside, place) {
                return None;
            }
            let (to, by) = added(&self.code[place])?;
            (to == at && by != 0).then_some((start, by, Some(place)))
        };
        let Some(count) = self.passes(inside, &grows) else {
            return Vec::new();
        };
        let Some((count, 0)) = count.single() else {
            return Vec::new();
        };
        let mut out: Vec<Rows> = Vec::new();
        for at in first..=last {
            let one = &self.code[at];
            let memory = (0..one.op_count()).any(|op| one.op_kind(op) == OpKind::Memory);
            if !memory
                || one.mnemonic() == Mnemonic::Lea
                || one.is_ip_rel_memory_operand()
                || matches!(one.memory_segment(), Register::FS | Register::GS)
            {
                continue;
            }
            let mut start = Some(Linear::number(one.memory_displacement64() as i64));
            let mut record = 0_i64;
            for (register, scale) in [
                (one.memory_base(), 1),
                (one.memory_index(), i64::from(one.memory_index_scale())),
            ] {
                if register == Register::None {
                    continue;
                }
                let Some((value, by, place)) = grows(register) else {
                    start = None;
                    break;
                };
                // Read after the growth of the same pass.
                let ahead = if place.is_some_and(|place| place < at) {
                    by
                } else {
                    0
                };
                start = start
                    .and_then(|sum| sum.plus(value.times(scale)?))
                    .and_then(|sum| sum.plus(Linear::number(ahead.checked_mul(scale)?)));
                record = record.saturating_add(by.saturating_mul(scale));
            }
            let Some((pointer, offset)) = start.as_ref().and_then(Linear::single) else {
                continue;
            };
            let narrow = start.is_some_and(|start| start.narrow & (1 << pointer) != 0);
            if narrow || pointer == count || record <= 0 {
                continue;
            }
            let size = one.memory_size().size() as i64;
            if offset < 0 || offset + size > record {
                // It reads outside of the row the pass is for.
                return Vec::new();
            }
            let row = Rows {
                pointer,
                count,
                record: record as u64,
            };
            if !out.contains(&row) {
                out.push(row);
            }
        }
        out
    }

    /// How often the loop runs where nothing leaves it early.
    fn passes(
        &self,
        inside: &Loop,
        grows: &dyn Fn(Register) -> Option<(Linear, i64, Option<usize>)>,
    ) -> Option<Linear> {
        let last = inside.last;
        let place = (inside.first..last)
            .rev()
            .find(|at| self.code[*at].rflags_modified() != 0)?;
        // Nothing else reaches the jump, or with other flags.
        if self.code[place..last].iter().any(is_call) {
            return None;
        }
        if self
            .jumps
            .iter()
            .any(|(_, to)| *to > place && *to <= last || *to == place && *to != inside.first)
        {
            return None;
        }
        let compare = &self.code[place];
        // How far a register is where the comparison reads it, in pass one.
        let at_first = |register: Register| -> Option<(Linear, i64)> {
            let (start, by, grown) = grows(register)?;
            let ahead = if grown.is_some_and(|grown| grown < place) {
                by
            } else {
                0
            };
            Some((start.plus(Linear::number(ahead))?, by))
        };
        let (left, right) = match compare.mnemonic() {
            Mnemonic::Cmp if compare.op0_kind() == OpKind::Register => {
                let left = at_first(compare.op0_register())?;
                let right = match compare.op1_kind() {
                    OpKind::Register => at_first(compare.op1_register())?,
                    OpKind::Memory => return None,
                    _ => (Linear::number(immediate(compare, 1)? as i64), 0),
                };
                (left, right)
            }
            Mnemonic::Test
                if compare.op0_kind() == OpKind::Register
                    && compare.op1_kind() == OpKind::Register
                    && compare.op0_register() == compare.op1_register() =>
            {
                (at_first(compare.op0_register())?, (Linear::number(0), 0))
            }
            // The flags of the growth itself: its result against zero.
            Mnemonic::Sub | Mnemonic::Dec | Mnemonic::Add | Mnemonic::Inc => {
                let register = compare.op0_register();
                let (start, by, grown) = grows(register)?;
                (grown == Some(place)).then_some(())?;
                let zero = matches!(self.code[last].mnemonic(), Mnemonic::Jne);
                zero.then_some(())?;
                (
                    (start.plus(Linear::number(by))?, by),
                    (Linear::number(0), 0),
                )
            }
            _ => return None,
        };
        // Which side grows; the jump is read with that side on the left.
        let jump = self.code[last].mnemonic();
        let (value, by, bound, jump) = match (left, right) {
            ((value, by), (bound, 0)) if by != 0 => (value, by, bound, jump),
            ((bound, 0), (value, by)) if by != 0 => {
                let turned = match jump {
                    Mnemonic::Jl => Mnemonic::Jg,
                    Mnemonic::Jg => Mnemonic::Jl,
                    Mnemonic::Jle => Mnemonic::Jge,
                    Mnemonic::Jge => Mnemonic::Jle,
                    Mnemonic::Jb => Mnemonic::Ja,
                    Mnemonic::Ja => Mnemonic::Jb,
                    Mnemonic::Jbe => Mnemonic::Jae,
                    Mnemonic::Jae => Mnemonic::Jbe,
                    other => other,
                };
                (value, by, bound, turned)
            }
            _ => return None,
        };
        // Pass k compares value + (k - 1) * by. It goes on while that is not
        // the bound yet, or not past it.
        let extra = match jump {
            Mnemonic::Jne => 1,
            Mnemonic::Jl | Mnemonic::Jb if by > 0 => 1,
            Mnemonic::Jg | Mnemonic::Ja if by < 0 => 1,
            Mnemonic::Jle | Mnemonic::Jbe if by > 0 => 2,
            Mnemonic::Jge | Mnemonic::Jae if by < 0 => 2,
            _ => return None,
        };
        bound
            .plus(value.times(-1)?)?
            .over(by)?
            .plus(Linear::number(extra))
    }
}
