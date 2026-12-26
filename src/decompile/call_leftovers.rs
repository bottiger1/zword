//! Whether an argument register still holds, where a call is made, what the
//! code before it left there for its own use, or what the function itself was
//! called with: nothing the function put there for the call.
//!
//! A call hands every register on, and the text prints the ones its callee
//! may read. Where the callee's prototype has fewer parameters, the readable
//! view leaves the others out as a guess (`crate::types::present`), but never
//! one the function writes for nothing else: `mov r8d, 5` whose value nothing
//! but the call can take is an argument, whatever the prototype says.

use std::collections::{BTreeMap, HashSet};

use iced_x86::{
    Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory, OpAccess, OpKind,
    Register,
};

use crate::analysis::FunctionGraph;

/// The argument registers of the Microsoft x64 convention, in order.
const REGISTERS: [Register; 4] = [Register::RCX, Register::RDX, Register::R8, Register::R9];

/// The XMM registers of the same positions, as `Register::full_register`
/// names them.
const NUMBERS: [Register; 4] = [
    Register::ZMM0,
    Register::ZMM1,
    Register::ZMM2,
    Register::ZMM3,
];

/// The instructions of an x86-64 function's blocks.
pub(crate) struct Code {
    pub(super) entry: u64,
    pub(super) blocks: BTreeMap<u64, Vec<Instruction>>,
    pub(super) successors: BTreeMap<u64, Vec<u64>>,
    pub(super) before: BTreeMap<u64, Vec<u64>>,
    /// Jumps nothing says where they go.
    pub(super) open: Vec<u64>,
    /// The parts of the function its image tells apart from the code around
    /// them: where each starts and ends. Code read on behind a call that
    /// does not return is in none, or in another function's.
    pub(super) parts: BTreeMap<u64, u64>,
}

/// The register an x86-64 argument named `name` arrives in, as
/// `Register::full_register` names it.
pub(super) fn argument(name: &str) -> Option<Register> {
    Some(match name {
        "rdi" => Register::RDI,
        "rsi" => Register::RSI,
        "rdx" => Register::RDX,
        "rcx" => Register::RCX,
        "r8" => Register::R8,
        "r9" => Register::R9,
        _ => {
            let number: usize = name.strip_prefix("xmm")?.parse().ok()?;
            *[
                Register::ZMM0,
                Register::ZMM1,
                Register::ZMM2,
                Register::ZMM3,
                Register::ZMM4,
                Register::ZMM5,
                Register::ZMM6,
                Register::ZMM7,
            ]
            .get(number)?
        }
    })
}

/// Whom a call of the text calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Called {
    /// The function at the address.
    Function(u64),
    /// The function whose address stands so many bytes into a table, which
    /// is a virtual call.
    Entry(i64),
    /// What a variable or a global points to.
    Pointer,
}

impl Called {
    /// Whether `instruction` calls it, or may do so: a call through a
    /// register does not say what was loaded there.
    pub(super) fn called_by(self, instruction: &Instruction) -> bool {
        match self {
            Called::Function(address) => instruction.near_branch_target() == address,
            Called::Pointer => indirect(instruction),
            Called::Entry(offset) => {
                indirect(instruction)
                    && (instruction.op0_kind() != OpKind::Memory
                        || !instruction.is_ip_rel_memory_operand()
                            && instruction.memory_displacement64() == offset.cast_unsigned())
            }
        }
    }
}

/// The registers a function leaves as they were in every calling convention
/// of x86-64.
const PRESERVED: [Register; 6] = [
    Register::RBX,
    Register::RBP,
    Register::R12,
    Register::R13,
    Register::R14,
    Register::R15,
];

/// The register whole of which `instruction` copies to `register`.
fn copied(instruction: &Instruction, register: Register) -> Option<Register> {
    (instruction.mnemonic() == iced_x86::Mnemonic::Mov
        && instruction.op0_kind() == OpKind::Register
        && instruction.op1_kind() == OpKind::Register
        && instruction.op0_register() == register
        && instruction.op1_register().is_gpr64())
    .then(|| instruction.op1_register())
}

/// Whether `instruction` calls or jumps to what a pointer says.
fn indirect(instruction: &Instruction) -> bool {
    matches!(
        instruction.flow_control(),
        FlowControl::IndirectCall | FlowControl::IndirectBranch
    )
}

/// What an instruction does with a register.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Use {
    pub(super) reads: bool,
    pub(super) writes: bool,
    /// It writes the register on a condition and leaves it alone otherwise
    /// (`cmovb rax, rcx`).
    pub(super) may_keep: bool,
}

pub(super) fn used(instruction: &Instruction, register: Register) -> Use {
    let mut out = Use::default();
    let mut factory = InstructionInfoFactory::new();
    for used in factory.info(instruction).used_registers() {
        if used.register().full_register() != register {
            continue;
        }
        match used.access() {
            OpAccess::Read | OpAccess::CondRead => out.reads = true,
            OpAccess::Write => out.writes = true,
            OpAccess::CondWrite => {
                out.writes = true;
                out.may_keep = true;
            }
            OpAccess::ReadWrite | OpAccess::ReadCondWrite => {
                out.reads = true;
                out.writes = true;
            }
            OpAccess::None | OpAccess::NoMemAccess => {}
        }
    }
    out
}

/// Whether what an instruction writes to its first operand owes nothing to
/// what was there: `xor r8d, r8d`, `xorps xmm1, xmm1`, and `cvtsi2ss xmm1,
/// eax`, which keeps the lanes above the number.
pub(super) fn forgets(instruction: &Instruction) -> bool {
    use iced_x86::Mnemonic;
    let same = instruction.op_count() == 2
        && instruction.op0_register() == instruction.op1_register()
        && matches!(
            instruction.mnemonic(),
            Mnemonic::Xor | Mnemonic::Sub | Mnemonic::Xorps | Mnemonic::Xorpd | Mnemonic::Pxor
        );
    same || matches!(
        instruction.mnemonic(),
        Mnemonic::Cvtsi2ss | Mnemonic::Cvtsi2sd | Mnemonic::Cvtss2sd | Mnemonic::Cvtsd2ss
    ) && instruction.op0_register().full_register()
        != instruction.op1_register().full_register()
}

/// Whether control leaves for a function there and comes back, or does not.
pub(super) fn calls(instruction: &Instruction) -> bool {
    matches!(
        instruction.flow_control(),
        FlowControl::Call | FlowControl::IndirectCall
    )
}

/// Whether the indirect jump whose `bytes` are these is a call in tail
/// position by its form. The Microsoft x64 convention has such a jump carry
/// REX.W, a prefix that changes nothing in 64-bit mode, so that the unwinder
/// knows it for the end of an epilogue; a `switch` jumps without it.
fn leaves(bytes: &[u8]) -> bool {
    // jmp r/m64
    matches!(bytes, [0x48..=0x4f, 0xff, form, ..] if form >> 3 & 7 == 4)
}

/// Whether `instruction` writes `register` because it cannot do otherwise:
/// the high half of a product, or the remainder or quotient, of which the
/// code wanted the other.
fn beside(instruction: &Instruction, register: Register) -> bool {
    use iced_x86::Mnemonic;
    let one = instruction.op_count() == 1;
    register == Register::RDX
        && one
        && matches!(
            instruction.mnemonic(),
            Mnemonic::Mul | Mnemonic::Imul | Mnemonic::Div | Mnemonic::Idiv
        )
}

impl Code {
    /// The code of `graph`; None where it is not all of the function's, as a
    /// way into a block may then be missing. What a debugger goes on with
    /// after `int3` is no such way: the program stops there.
    pub(crate) fn of(graph: &FunctionGraph) -> Option<Self> {
        if graph.architecture != "x86_64" || !super::callee_reads::holds_all_code_but_traps(graph) {
            return None;
        }
        // Nothing says where a jump without a known target goes, but for one
        // that leaves the function.
        let mut open = Vec::new();
        for address in graph
            .warnings
            .iter()
            .filter_map(|warning| warning.strip_prefix("unresolved indirect branch at 0x"))
        {
            let address = u64::from_str_radix(address, 16).ok()?;
            let leaves = graph
                .blocks
                .iter()
                .flat_map(|block| &block.instructions)
                .find(|instruction| instruction.address == address)
                .and_then(|instruction| crate::ir::decode_hex(&instruction.bytes))
                .is_some_and(|bytes| leaves(&bytes));
            if !leaves {
                open.push(address);
            }
        }
        let mut code = Code {
            entry: graph.entry,
            blocks: BTreeMap::new(),
            successors: BTreeMap::new(),
            before: BTreeMap::new(),
            open,
            parts: BTreeMap::new(),
        };
        for block in &graph.blocks {
            let mut instructions = Vec::with_capacity(block.instructions.len());
            for record in &block.instructions {
                let bytes = crate::ir::decode_hex(&record.bytes)?;
                let instruction =
                    Decoder::with_ip(64, &bytes, record.address, DecoderOptions::NONE).decode();
                if instruction.is_invalid() || instruction.len() != bytes.len() {
                    return None;
                }
                instructions.push(instruction);
            }
            code.blocks.insert(block.start, instructions);
            code.successors
                .insert(block.start, block.successors.clone());
            for &next in &block.successors {
                code.before.entry(next).or_default().push(block.start);
            }
        }
        Some(code)
    }

    /// Has `row` say which code around an address is of one function.
    pub(crate) fn with_parts(mut self, row: impl Fn(u64) -> Option<std::ops::Range<u64>>) -> Self {
        for instruction in self.blocks.values().flatten() {
            let address = instruction.ip();
            let known = self.parts.range(..=address).next_back();
            if known.is_none_or(|(_, &end)| end <= address)
                && let Some(row) = row(address)
            {
                self.parts.insert(row.start, row.end);
            }
        }
        self
    }

    /// Where the part of the function with the code at `address` starts and
    /// ends.
    pub(super) fn part(&self, address: u64) -> Option<(u64, u64)> {
        let (&start, &end) = self.parts.range(..=address).next_back()?;
        (address < end).then_some((start, end))
    }

    /// Whether every call and jump to `callee` at the addresses `sites`, or
    /// every one the function has where none is known (a text whose lines do
    /// not record the calls they print), finds in each of the argument registers `positions` something the function
    /// did not put there for it, and in the XMM registers of those whose bit
    /// `floats` has. False where there is no such call.
    pub(crate) fn left_over(
        &self,
        sites: &[u64],
        callee: Called,
        positions: std::ops::Range<usize>,
        floats: u8,
    ) -> bool {
        let Some(registers) = REGISTERS.get(positions.clone()) else {
            return false;
        };
        if !self.open.is_empty() {
            return false;
        }
        let mut registers = registers.to_vec();
        registers.extend(
            positions
                .filter(|position| floats & (1 << position) != 0)
                .map(|position| NUMBERS[position]),
        );
        let mut found = false;
        for (&start, block) in &self.blocks {
            for (index, instruction) in block.iter().enumerate() {
                let here = sites.is_empty() || sites.contains(&instruction.ip());
                if !here || !callee.called_by(instruction) {
                    continue;
                }
                found = true;
                // `call [rdx + 0x10]` finds its target with what the
                // register holds.
                let target =
                    matches!(callee, Called::Entry(_)) && instruction.op0_kind() == OpKind::Memory;
                if !registers.iter().all(|&register| {
                    target && instruction.memory_base() == register
                        || self.left_in(register, start, index)
                }) {
                    return false;
                }
            }
        }
        found
    }

    /// Whether every call of `callee` the function makes at the addresses
    /// `sites` (every call of it, where none is given) finds in the argument
    /// `registers` what the function was called with. False where there is
    /// no such call. The text shows the jumps at `sites` as calls: they
    /// leave the function.
    pub(crate) fn handed_on(&self, sites: &[u64], callee: Called, registers: &[&str]) -> bool {
        let registers: Option<Vec<Register>> =
            registers.iter().map(|name| argument(name)).collect();
        let Some(registers) = registers else {
            return false;
        };
        if !self.open.iter().all(|address| sites.contains(address)) {
            return false;
        }
        let mut found = false;
        for (&start, block) in &self.blocks {
            for (index, instruction) in block.iter().enumerate() {
                let here = sites.is_empty() || sites.contains(&instruction.ip());
                if !here || !callee.called_by(instruction) {
                    continue;
                }
                found = true;
                if !registers
                    .iter()
                    .all(|&register| self.received(register, start, index))
                {
                    return false;
                }
            }
        }
        found
    }

    /// Whether `register` holds what it held at the entry before instruction
    /// `index` of the block at `start`, whatever way led there: nothing
    /// wrote it since, or it was copied back from a register that every
    /// function preserves (`mov rbx, rcx` ... `mov rcx, rbx`).
    fn received(&self, register: Register, start: u64, index: usize) -> bool {
        let mut seen = HashSet::new();
        let mut work = vec![(start, index, register)];
        while let Some((at, end, mut held)) = work.pop() {
            let Some(block) = self.blocks.get(&at) else {
                return false;
            };
            for instruction in block[..end].iter().rev() {
                if let Some(from) = copied(instruction, held) {
                    held = from;
                } else if calls(instruction) && !PRESERVED.contains(&held)
                    || used(instruction, held).writes
                {
                    return false;
                }
            }
            let before = self.before.get(&at).map_or(&[][..], Vec::as_slice);
            if at == self.entry && held != register || before.is_empty() && at != self.entry {
                return false;
            }
            for &previous in before {
                if seen.insert((previous, held)) {
                    let length = self.blocks.get(&previous).map_or(0, Vec::len);
                    work.push((previous, length, held));
                }
            }
        }
        true
    }

    /// [`Self::left_over`] of `register` before instruction `index` of the
    /// block at `start`.
    pub(super) fn left_in(&self, register: Register, start: u64, index: usize) -> bool {
        let mut seen = HashSet::new();
        let mut work = vec![(start, index)];
        while let Some((at, end)) = work.pop() {
            let Some(block) = self.blocks.get(&at) else {
                return false;
            };
            let last = block[..end]
                .iter()
                .enumerate()
                .rev()
                .find(|(_, instruction)| calls(instruction) || used(instruction, register).writes);
            if let Some((index, instruction)) = last {
                // What a call left there, or took and kept.
                if calls(instruction)
                    || self.read_after(register, at, index + 1)
                    || beside(instruction, register)
                        && self.read_after(Register::RAX, at, index + 1)
                {
                    continue;
                }
                return false;
            }
            let before = self.before.get(&at).map_or(&[][..], Vec::as_slice);
            // What the function was called with.
            if before.is_empty() && at != self.entry {
                return false;
            }
            for &previous in before {
                if seen.insert(previous) {
                    let length = self.blocks.get(&previous).map_or(0, Vec::len);
                    work.push((previous, length));
                }
            }
        }
        true
    }

    /// Whether an instruction that is no call reads `register` on a way from
    /// instruction `index` of the block at `start`, before it is written.
    fn read_after(&self, register: Register, start: u64, index: usize) -> bool {
        let mut seen = HashSet::new();
        let mut work = vec![(start, index)];
        while let Some((at, from)) = work.pop() {
            let Some(block) = self.blocks.get(&at) else {
                continue;
            };
            let mut ended = false;
            for instruction in &block[from..] {
                if calls(instruction) {
                    ended = true;
                    break;
                }
                let used = used(instruction, register);
                if used.reads && !(used.writes && forgets(instruction)) {
                    return true;
                }
                if used.writes && !used.may_keep {
                    ended = true;
                    break;
                }
            }
            if !ended {
                for &next in self.successors.get(&at).into_iter().flatten() {
                    if seen.insert(next) {
                        work.push((next, 0));
                    }
                }
            }
        }
        false
    }
}

#[cfg(test)]
#[path = "call_leftovers_tests.rs"]
pub(super) mod tests;
