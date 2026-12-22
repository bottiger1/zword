//! What a function's code says of the tables it names: the counts stored or
//! passed with an address, and the sizes it steps by.
//!
//! This is evidence only. A count is taken when it also fits the object (see
//! [`super::table`]), so the walk may be simple: instructions in address
//! order, values forgotten wherever another path may join.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use iced_x86::{
    Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory, Mnemonic, OpAccess,
    OpKind, Register,
};

use super::{Count, Data, Hints, How, Pointer};

/// Bytes of one function read.
const MAX_CODE_BYTES: u64 = 256 * 1024;
/// Largest count taken.
const MAX_ROWS: u64 = 1 << 16;
/// How far from the stored address a stored count lies.
const NEAR: i64 = 16;

/// What a value is relative to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Base {
    Number,
    /// An address of the image: the offset is the address.
    Image,
    /// The stack pointer at the start.
    Stack,
    /// A value that is not known, told from others.
    Other(u32),
}

/// A 64-bit value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Value {
    pub base: Base,
    pub offset: u64,
}

impl Value {
    pub fn number(value: u64) -> Self {
        Self {
            base: Base::Number,
            offset: value,
        }
    }

    pub fn image(address: u64) -> Self {
        Self {
            base: Base::Image,
            offset: address,
        }
    }

    pub fn plus(self, by: u64) -> Self {
        Self {
            offset: self.offset.wrapping_add(by),
            ..self
        }
    }
}

/// The general registers.
#[derive(Debug, Clone)]
pub(super) struct Registers {
    values: HashMap<Register, Value>,
    next: u32,
}

impl Registers {
    pub fn new() -> Self {
        Self {
            values: HashMap::from([(
                Register::RSP,
                Value {
                    base: Base::Stack,
                    offset: 0,
                },
            )]),
            next: 0,
        }
    }

    pub fn fresh(&mut self) -> Value {
        self.next += 1;
        Value {
            base: Base::Other(self.next),
            offset: 0,
        }
    }

    pub fn get(&mut self, register: Register) -> Value {
        let full = register.full_register();
        if let Some(value) = self.values.get(&full) {
            return *value;
        }
        let value = self.fresh();
        self.values.insert(full, value);
        value
    }

    /// The value of a register operand of four or eight bytes.
    pub fn read(&mut self, register: Register) -> Value {
        let value = self.get(register);
        match (register.size(), value.base) {
            (8, _) => value,
            (4, Base::Number) => Value::number(value.offset & 0xffff_ffff),
            _ => self.fresh(),
        }
    }

    /// Write a register operand: four bytes clear the upper half, fewer
    /// leave a value that is not known.
    pub fn write(&mut self, register: Register, value: Value) {
        let value = match (register.size(), value.base) {
            (8, _) => value,
            (4, Base::Number) => Value::number(value.offset & 0xffff_ffff),
            _ => self.fresh(),
        };
        self.values.insert(register.full_register(), value);
    }

    pub fn forget(&mut self, register: Register) {
        let value = self.fresh();
        self.values.insert(register.full_register(), value);
    }

    /// What a call may change.
    pub fn forget_volatile(&mut self, windows: bool) {
        for register in [
            Register::RAX,
            Register::RCX,
            Register::RDX,
            Register::R8,
            Register::R9,
            Register::R10,
            Register::R11,
        ] {
            self.forget(register);
        }
        if !windows {
            self.forget(Register::RSI);
            self.forget(Register::RDI);
        }
    }

    pub fn forget_all(&mut self) {
        let stack = self.get(Register::RSP);
        self.values.clear();
        self.values.insert(Register::RSP, stack);
    }

    /// The address a memory operand names, without a segment base or an
    /// index that is not a known number.
    pub fn address(&mut self, instruction: &Instruction) -> Option<Value> {
        if matches!(instruction.memory_segment(), Register::FS | Register::GS) {
            return None;
        }
        if instruction.is_ip_rel_memory_operand() {
            return Some(Value::image(instruction.ip_rel_memory_address()));
        }
        let displacement = instruction.memory_displacement64();
        let mut at = match instruction.memory_base() {
            Register::None => Value::image(displacement),
            base if base.size() == 8 => self.get(base).plus(displacement),
            _ => return None,
        };
        if instruction.memory_index() != Register::None {
            let index = self.get(instruction.memory_index());
            if instruction.memory_index().size() != 8 || index.base != Base::Number {
                return None;
            }
            at = at.plus(
                index
                    .offset
                    .wrapping_mul(u64::from(instruction.memory_index_scale())),
            );
        }
        Some(at)
    }
}

/// An immediate operand, widened to 64 bits as the instruction does.
pub(super) fn immediate(instruction: &Instruction, operand: u32) -> Option<u64> {
    instruction.try_immediate(operand).ok()
}

/// The general register one `mov`-like instruction writes and its value, for
/// the forms compilers move addresses and counts with. `None` for others.
pub(super) fn moved(
    instruction: &Instruction,
    registers: &mut Registers,
) -> Option<(Register, Value)> {
    if instruction.op_count() < 2 || instruction.op0_kind() != OpKind::Register {
        return None;
    }
    let to = instruction.op0_register();
    if !to.is_gpr() {
        return None;
    }
    let both = instruction.op1_kind() == OpKind::Register;
    let value = match instruction.mnemonic() {
        Mnemonic::Mov if both => registers.read(instruction.op1_register()),
        Mnemonic::Mov => Value::number(immediate(instruction, 1)?),
        Mnemonic::Lea => registers.address(instruction)?,
        Mnemonic::Xor | Mnemonic::Sub if both && to == instruction.op1_register() => {
            Value::number(0)
        }
        Mnemonic::Add => registers.read(to).plus(immediate(instruction, 1)?),
        Mnemonic::Sub => registers
            .read(to)
            .plus(immediate(instruction, 1)?.wrapping_neg()),
        _ => return None,
    };
    Some((to, value))
}

/// Forget every general register an instruction writes.
pub(super) fn forget_written(
    instruction: &Instruction,
    registers: &mut Registers,
    info: &mut InstructionInfoFactory,
) {
    for used in info.info(instruction).used_registers() {
        if writes(used.access()) && used.register().is_gpr() {
            registers.forget(used.register());
        }
    }
}

pub(super) fn writes(access: OpAccess) -> bool {
    !matches!(
        access,
        OpAccess::None | OpAccess::Read | OpAccess::CondRead | OpAccess::NoMemAccess
    )
}

/// What one function says of data addresses it takes.
#[derive(Debug, Default)]
pub(crate) struct Evidence {
    /// The data addresses the code takes, in the order it does.
    pub taken: Vec<u64>,
    counts: BTreeMap<u64, BTreeSet<Count>>,
    steps: BTreeSet<u64>,
}

impl Evidence {
    pub fn hints(&self, address: u64) -> Hints {
        Hints {
            counts: self
                .counts
                .get(&address)
                .map(|counts| counts.iter().cloned().collect())
                .unwrap_or_default(),
            steps: self.steps.iter().copied().collect(),
            record: None,
        }
    }

    /// Whether the code gives a count with the address.
    pub fn counted(&self, address: u64) -> bool {
        self.counts.contains_key(&address)
    }

    /// Read the code of `[start, end)`.
    pub fn read(data: &Data, start: u64, end: u64) -> Self {
        let mut out = Self::default();
        let length = end.saturating_sub(start).min(MAX_CODE_BYTES);
        let Some(code) = code_bytes(data, start, length) else {
            return out;
        };
        let instructions: Vec<Instruction> =
            Decoder::with_ip(64, &code, start, DecoderOptions::NONE)
                .iter()
                .take_while(|instruction| !instruction.is_invalid())
                .collect();
        let joins: BTreeSet<u64> = instructions
            .iter()
            .filter(|instruction| {
                matches!(
                    instruction.flow_control(),
                    FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch
                )
            })
            .map(Instruction::near_branch_target)
            .collect();
        let windows = data.image.info.format == "pe";
        let arguments: &[Register] = if windows {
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
        let mut info = InstructionInfoFactory::new();
        let mut registers = Registers::new();
        // Registers set since the last call or join: its arguments.
        let mut set: Vec<Register> = Vec::new();
        // What the code stores, by where.
        let mut addresses: Vec<(Value, u64)> = Vec::new();
        let mut numbers: Vec<(Value, u64)> = Vec::new();
        for instruction in &instructions {
            if joins.contains(&instruction.ip()) {
                registers.forget_all();
                set.clear();
                addresses.clear();
                numbers.clear();
            }
            match instruction.mnemonic() {
                Mnemonic::Add
                    if instruction.op0_kind() == OpKind::Register
                        && instruction.op0_register().full_register() != Register::RSP =>
                {
                    out.steps.extend(immediate(instruction, 1));
                }
                Mnemonic::Imul if instruction.op_count() == 3 => {
                    out.steps.extend(immediate(instruction, 2));
                }
                Mnemonic::Lea
                    if instruction.memory_base().full_register()
                        == instruction.op0_register().full_register()
                        && instruction.op0_register() != Register::RSP
                        && instruction.memory_index() == Register::None =>
                {
                    out.steps.insert(instruction.memory_displacement64());
                }
                _ => {}
            }
            match instruction.flow_control() {
                FlowControl::Next => {}
                FlowControl::Call | FlowControl::IndirectCall => {
                    let given: Vec<Value> = arguments
                        .iter()
                        .filter(|register| set.contains(register))
                        .map(|register| registers.get(*register))
                        .collect();
                    for address in given.iter().filter(|value| value.base == Base::Image) {
                        for count in given.iter().filter(|value| value.base == Base::Number) {
                            out.count(address.offset, count.offset & 0xffff_ffff, How::Passed);
                        }
                    }
                    registers.forget_volatile(windows);
                    set.clear();
                    continue;
                }
                FlowControl::ConditionalBranch => continue,
                _ => {
                    registers.forget_all();
                    set.clear();
                    continue;
                }
            }
            // A pointer the linker leaves in the global offset table.
            let loaded = (instruction.mnemonic() == Mnemonic::Mov
                && instruction.op0_kind() == OpKind::Register
                && instruction.op0_register().size() == 8
                && instruction.is_ip_rel_memory_operand())
            .then(|| data.bound_target(instruction.ip_rel_memory_address()))
            .flatten();
            let value = match loaded {
                Some(target) => Some((instruction.op0_register(), Value::image(target))),
                None => moved(instruction, &mut registers),
            };
            if let Some((mut to, mut value)) = value {
                // An image at a fixed address names its data by number.
                if value.base == Base::Number
                    && instruction.mnemonic() == Mnemonic::Mov
                    && data.fixed()
                    && data.is_data(value.offset)
                {
                    (to, value) = (to.full_register(), Value::image(value.offset));
                }
                registers.write(to, value);
                set.push(to.full_register());
                if value.base == Base::Image
                    && data.is_data(value.offset)
                    && !out.taken.contains(&value.offset)
                {
                    out.taken.push(value.offset);
                }
                continue;
            }
            if instruction.mnemonic() == Mnemonic::Mov
                && instruction.op0_kind() == OpKind::Memory
                && let Some(at) = registers.address(instruction)
            {
                let value = match instruction.op1_kind() {
                    OpKind::Register => registers.read(instruction.op1_register()),
                    _ => match immediate(instruction, 1) {
                        Some(value) => Value::number(value),
                        None => continue,
                    },
                };
                match value.base {
                    Base::Image => addresses.push((at, value.offset)),
                    Base::Number => numbers.push((at, value.offset)),
                    _ => continue,
                }
                // The stack holds arguments and saved values side by side.
                if at.base == Base::Stack {
                    continue;
                }
                for (address_at, address) in &addresses {
                    for (number_at, number) in &numbers {
                        let apart = number_at.offset.wrapping_sub(address_at.offset) as i64;
                        if address_at.base == number_at.base
                            && apart != 0
                            && (-NEAR..=NEAR).contains(&apart)
                        {
                            out.count(*address, *number, How::Stored);
                        }
                    }
                }
                addresses.drain(..addresses.len().saturating_sub(8));
                numbers.drain(..numbers.len().saturating_sub(16));
                continue;
            }
            forget_written(instruction, &mut registers, &mut info);
        }
        out
    }

    fn count(&mut self, address: u64, rows: u64, how: How) {
        if (1..=MAX_ROWS).contains(&rows) {
            let count = Count { rows, how };
            self.counts.entry(address).or_default().insert(count);
        }
    }
}

/// Up to `length` bytes of code at `start`; fewer where a mapping ends.
pub(super) fn code_bytes(data: &Data, start: u64, length: u64) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    while (out.len() as u64) < length {
        let want = (length - out.len() as u64).min(4096) as usize;
        let Ok(read) = data
            .image
            .read_mapped_prefix(start + out.len() as u64, want)
        else {
            break;
        };
        if read.bytes.is_empty() {
            break;
        }
        out.extend_from_slice(&read.bytes);
    }
    (!out.is_empty()).then_some(out)
}

impl Data {
    /// The image is not relocated, so code and data hold plain addresses.
    pub(super) fn fixed(&self) -> bool {
        self.loader.filter == crate::data_refs::Filter::NotApplicable
    }

    /// The address in this image a global offset table slot at `slot` holds.
    pub(super) fn bound_target(&self, slot: u64) -> Option<u64> {
        let got = self
            .region(slot)
            .is_some_and(|region| region.name.starts_with(".got"));
        if !got {
            return None;
        }
        match self.word(slot)?.pointer? {
            Pointer::To(target) => Some(target),
            Pointer::Import(_) => None,
        }
    }
}
