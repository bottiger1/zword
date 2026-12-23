//! Which addresses x86-64 code takes are pointers of its source.
//!
//! A compiler may put the constant part of an index into the address a loop
//! starts from: `for (i = 1; i <= n; i++) use(tab[i - 1])` may hold `tab - 8`
//! in a register, which lies in the object before `tab`. So the address of an
//! instruction does not say which object the code reads. A pointer the program
//! hands on does: it points into its object, or right behind it.
//!
//! What a compiler makes up for itself it reads itself, or changes: it keeps
//! it in registers, in stack slots and in the operands of the code. So an
//! address is taken for the source's only where no instruction, on any path
//! from the one that takes it, reads or changes the value, and
//!
//! - it is stored, all eight bytes, to memory that is no stack slot, or
//! - it is in an argument's register at a call, or returned.
//!
//! That a path in the graph leads to a store says less: the first value of a
//! loop's own pointer may reach one on a path the program never takes.
//!
//! Neither rule sees what the source itself computes. A program may keep the
//! address of a table less the first index it holds, which may lie in another
//! object. So the caller asks this only of addresses no such number is likely
//! to be: a virtual table's address point and the start of a text (see
//! `features::place_rows`), and a row that rests on it says what it assumes.
//!
//! Anything not followed (a jump to code outside the extent that is no
//! function, an indirect jump, bytes that are no instruction, a limit) proves
//! nothing.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
};

use iced_x86::{
    ConditionCode, Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory,
    Mnemonic, OpAccess, OpKind, Register,
};

/// Most instructions followed from one that takes an address.
const MAX_STEPS: usize = 256;
/// Most instructions looked at behind a call for one that reads a register.
const MAX_READ_STEPS: usize = 4096;
/// Most instructions of a function looked at.
const MAX_INSTRUCTIONS: usize = 1 << 15;

/// The number of a general register, whatever part of it `register` is.
fn number(register: Register) -> Option<u32> {
    register
        .is_gpr()
        .then(|| register.full_register() as u32 - Register::RAX as u32)
}

fn bit(register: Register) -> u16 {
    number(register).map_or(0, |number| 1 << number)
}

const fn bits(numbers: &[u16]) -> u16 {
    let (mut bits, mut at) = (0, 0);
    while at < numbers.len() {
        bits |= 1 << numbers[at];
        at += 1;
    }
    bits
}

/// The registers that pass arguments and those a call keeps, by number (rax,
/// rcx, rdx, rbx, rsp, rbp, rsi, rdi, r8...).
struct Convention {
    arguments: u16,
    kept: u16,
}

const SYSTEM_V: Convention = Convention {
    arguments: bits(&[7, 6, 2, 1, 8, 9]),
    kept: bits(&[3, 4, 5, 12, 13, 14, 15]),
};
const WINDOWS: Convention = Convention {
    arguments: bits(&[1, 2, 8, 9]),
    kept: bits(&[3, 4, 5, 6, 7, 12, 13, 14, 15]),
};
const RAX: u16 = 1;
const RSP: u16 = 1 << 4;

/// Where the value may be: general registers, and the low and the high half
/// of vector registers.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
struct Held {
    general: u16,
    low: u16,
    high: u16,
}

/// What one instruction reads and writes of the general registers.
#[derive(Clone, Copy, Default)]
struct Use {
    reads: u16,
    /// Written on every path through it, all of the register.
    writes: u16,
    /// Written at all: what it held before may be gone.
    changes: u16,
}

/// The number of a vector register of 16 bytes.
fn vector(register: Register) -> Option<u16> {
    register
        .is_xmm()
        .then(|| register as u32 - Register::XMM0 as u32)
        .filter(|number| *number < 16)
        .map(|number| 1 << number)
}

/// `cmovcc`: no other instruction of two operands has a condition.
fn is_conditional_move(instruction: &Instruction) -> bool {
    instruction.condition_code() != ConditionCode::None && instruction.op_count() == 2
}

/// The code of one function.
pub(super) struct Code<'a> {
    /// Whether a function the image names starts at an address, one that is
    /// called as any other: no part of another.
    is_function: &'a dyn Fn(u64) -> bool,
    instructions: Vec<Instruction>,
    /// Read as they are asked for: most are not.
    uses: Vec<Cell<Option<Use>>>,
    factory: RefCell<InstructionInfoFactory>,
    /// The registers that hold a stack address at some place of the code.
    stack: u16,
    convention: &'static Convention,
}

impl<'a> Code<'a> {
    /// `None` for code not read to its end.
    pub fn new(
        start: u64,
        bytes: &[u8],
        windows: bool,
        is_function: &'a dyn Fn(u64) -> bool,
    ) -> Option<Self> {
        let mut decoder = Decoder::with_ip(64, bytes, start, DecoderOptions::NONE);
        let mut instructions = Vec::new();
        while decoder.can_decode() {
            if instructions.len() >= MAX_INSTRUCTIONS {
                return None;
            }
            instructions.push(decoder.decode());
        }
        let mut stack = RSP;
        // A register that takes an address of the stack at one place counts
        // as one everywhere.
        loop {
            let before = stack;
            for instruction in &instructions {
                let copies = matches!(
                    instruction.mnemonic(),
                    Mnemonic::Mov | Mnemonic::Lea | Mnemonic::Add | Mnemonic::Sub | Mnemonic::And
                ) || is_conditional_move(instruction);
                let from = match instruction.op1_kind() {
                    OpKind::Memory if instruction.mnemonic() == Mnemonic::Lea => {
                        bit(instruction.memory_base()) | bit(instruction.memory_index())
                    }
                    OpKind::Register => bit(instruction.op1_register()),
                    _ => 0,
                };
                if copies && from & stack != 0 && instruction.op0_kind() == OpKind::Register {
                    stack |= bit(instruction.op0_register());
                }
            }
            if stack == before {
                break;
            }
        }
        Some(Self {
            is_function,
            uses: vec![Cell::new(None); instructions.len()],
            factory: RefCell::new(InstructionInfoFactory::new()),
            instructions,
            stack,
            convention: if windows { &WINDOWS } else { &SYSTEM_V },
        })
    }

    fn uses(&self, at: usize) -> Use {
        if let Some(known) = self.uses[at].get() {
            return known;
        }
        let instruction = &self.instructions[at];
        let mut one = Use::default();
        for used in self.factory.borrow_mut().info(instruction).used_registers() {
            let register = used.register();
            let bit = bit(register);
            match used.access() {
                OpAccess::Read | OpAccess::CondRead => one.reads |= bit,
                // Of a register of 32 bits the rest is zeroed.
                OpAccess::Write if register.size() >= 4 => {
                    one.writes |= bit;
                    one.changes |= bit;
                }
                // Some of what it held may be in what it holds now.
                OpAccess::Write
                | OpAccess::CondWrite
                | OpAccess::ReadWrite
                | OpAccess::ReadCondWrite => {
                    one.reads |= bit;
                    one.changes |= bit;
                }
                OpAccess::None | OpAccess::NoMemAccess => {}
            }
        }
        // `xor eax, eax` reads nothing.
        if matches!(instruction.mnemonic(), Mnemonic::Xor | Mnemonic::Sub)
            && instruction.op1_kind() == OpKind::Register
            && instruction.op0_kind() == OpKind::Register
            && instruction.op0_register() == instruction.op1_register()
            && instruction.op0_register().size() >= 4
        {
            one.writes = bit(instruction.op0_register());
            one.changes = one.writes;
            one.reads = 0;
        }
        self.uses[at].set(Some(one));
        one
    }

    fn at(&self, address: u64) -> Option<usize> {
        self.instructions
            .binary_search_by_key(&address, Instruction::ip)
            .ok()
    }

    /// The instructions control goes to from one. `None` where that is not
    /// known, or outside the code.
    fn next(&self, at: usize) -> Option<[Option<usize>; 2]> {
        let instruction = &self.instructions[at];
        let following = (at + 1 < self.instructions.len()).then_some(at + 1);
        match instruction.flow_control() {
            FlowControl::Next => following.map(|next| [Some(next), None]),
            // Nothing behind the last call: it does not return.
            FlowControl::Call | FlowControl::IndirectCall => Some([following, None]),
            FlowControl::ConditionalBranch => Some([
                Some(following?),
                Some(self.at(instruction.near_branch_target())?),
            ]),
            FlowControl::UnconditionalBranch => {
                Some([Some(self.at(instruction.near_branch_target())?), None])
            }
            FlowControl::Return => Some([None, None]),
            FlowControl::Exception | FlowControl::Interrupt
                if matches!(
                    instruction.mnemonic(),
                    Mnemonic::Ud2 | Mnemonic::Int3 | Mnemonic::Hlt
                ) =>
            {
                Some([None, None])
            }
            _ => None,
        }
    }

    /// The function a jump leaves the code for, and where it goes on when it
    /// does not jump. What it finds in the registers is what a call passes.
    fn leaves(&self, at: usize) -> Option<Option<usize>> {
        let instruction = &self.instructions[at];
        let conditional = match instruction.flow_control() {
            FlowControl::ConditionalBranch => true,
            FlowControl::UnconditionalBranch => false,
            _ => return None,
        };
        let target = instruction.near_branch_target();
        let following = (at + 1 < self.instructions.len()).then_some(at + 1);
        (self.at(target).is_none()
            && (self.is_function)(target)
            && (!conditional || following.is_some()))
        .then_some(following.filter(|_| conditional))
    }

    /// Whether an instruction some path behind `from` leads to may read one of
    /// `registers` before it is written. What a function returns or passes on,
    /// the source gives away: no more is asked of it.
    fn may_read_after(&self, from: usize, registers: u16) -> bool {
        let mut open = vec![(from, registers)];
        let mut seen: HashMap<usize, u16> = HashMap::new();
        let mut steps = 0;
        while let Some((at, held)) = open.pop() {
            let next = match self.leaves(at) {
                Some(following) => [following, None],
                None => match self.next(at) {
                    Some(next) => next,
                    None => return true,
                },
            };
            for next in next.into_iter().flatten() {
                let known = seen.entry(next).or_default();
                let more = held & !*known;
                *known |= held;
                if more == 0 {
                    continue;
                }
                steps += 1;
                let used = self.uses(next);
                if used.reads & more != 0 || steps > MAX_READ_STEPS {
                    return true;
                }
                if more & !used.writes != 0 {
                    open.push((next, more & !used.writes));
                }
            }
        }
        false
    }

    /// The addresses `wanted` accepts that instructions take, each with its
    /// instruction, by address and then in order.
    pub fn takes(&self, wanted: impl Fn(u64) -> bool) -> Vec<(u64, usize)> {
        let mut found = Vec::new();
        for (at, instruction) in self.instructions.iter().enumerate() {
            let target = match instruction.mnemonic() {
                Mnemonic::Lea if instruction.is_ip_rel_memory_operand() => {
                    instruction.ip_rel_memory_address()
                }
                Mnemonic::Mov
                    if instruction.op_count() == 2
                        && matches!(
                            instruction.op1_kind(),
                            OpKind::Immediate32 | OpKind::Immediate32to64 | OpKind::Immediate64
                        ) =>
                {
                    instruction.immediate(1)
                }
                _ => continue,
            };
            if wanted(target) {
                found.push((target, at));
            }
        }
        found.sort_unstable();
        found
    }

    /// Whether the eight bytes an instruction stores go to memory that is no
    /// stack slot.
    fn stores_away(&self, instruction: &Instruction) -> bool {
        instruction.op0_kind() == OpKind::Memory
            && !instruction.is_stack_instruction()
            && (bit(instruction.memory_base()) | bit(instruction.memory_index())) & self.stack == 0
    }

    /// Whether the address the instruction at `from` takes is a pointer of
    /// the source (see the module).
    pub fn is_of_the_source(&self, from: usize) -> bool {
        let first = &self.instructions[from];
        if first.op0_kind() == OpKind::Memory {
            return first.memory_size().size() == 8 && self.stores_away(first);
        }
        let size = if first.mnemonic() == Mnemonic::Lea {
            8
        } else {
            4
        };
        if first.op0_kind() != OpKind::Register || first.op0_register().size() < size {
            return false;
        }
        let held = Held {
            general: bit(first.op0_register()),
            ..Held::default()
        };
        let Some(next) = self.next(from) else {
            return false;
        };
        let mut open: Vec<(usize, Held)> =
            next.into_iter().flatten().map(|at| (at, held)).collect();
        let mut seen: Vec<(usize, Held)> = Vec::new();
        // Whether something other than the code itself gets it.
        let mut given = false;
        while let Some((at, mut held)) = open.pop() {
            if seen.contains(&(at, held)) {
                continue;
            }
            if seen.len() >= MAX_STEPS {
                return false;
            }
            seen.push((at, held));
            let is_passed = held.general & self.convention.arguments != 0
                && held.general & self.convention.kept == 0
                && held.low | held.high == 0;
            if let Some(following) = self.leaves(at) {
                given |= is_passed;
                open.extend(following.map(|at| (at, held)));
                continue;
            }
            match self.instructions[at].flow_control() {
                FlowControl::Call | FlowControl::IndirectCall => {
                    // An indirect call reads its operand. A compiler that
                    // knows the function may read a register behind the call
                    // that calls need not keep, a vector register too, which
                    // is followed as if the call kept it.
                    let lost = held.general & !self.convention.kept;
                    if self.uses(at).reads & !RSP & held.general != 0
                        || lost != 0 && self.may_read_after(at, lost)
                    {
                        return false;
                    }
                    given |= is_passed;
                    held.general &= self.convention.kept;
                }
                FlowControl::Return => {
                    given |= held.general & RAX != 0;
                    continue;
                }
                _ => match self.step(at, held) {
                    Step::Read => return false,
                    Step::Stored => given = true,
                    Step::Holds(next) => held = next,
                },
            }
            if held == Held::default() {
                continue;
            }
            match self.next(at) {
                Some(next) => open.extend(next.into_iter().flatten().map(|at| (at, held))),
                None => return false,
            }
        }
        given
    }

    /// Whether an instruction reads one of the vector registers of `lanes`.
    fn reads_vector(&self, at: usize, lanes: u16) -> bool {
        self.factory
            .borrow_mut()
            .info(&self.instructions[at])
            .used_registers()
            .iter()
            .any(|used| {
                used.register().is_vector_register()
                    && used.access() != OpAccess::Write
                    // Of a register of more bytes, its first 16.
                    && match (used.register().full_register() as u32)
                        .checked_sub(Register::ZMM0 as u32)
                    {
                        Some(number) if number < 16 => lanes & 1 << number != 0,
                        _ => false,
                    }
            })
    }

    /// What holds the value behind an instruction that is no call.
    fn step(&self, at: usize, held: Held) -> Step {
        let instruction = &self.instructions[at];
        let used = self.uses(at);
        let mut after = Held {
            general: held.general & !used.changes,
            ..held
        };
        let mnemonic = instruction.mnemonic();
        let has_memory = (0..instruction.op_count())
            .any(|operand| instruction.op_kind(operand) == OpKind::Memory);
        if has_memory
            && (bit(instruction.memory_base()) | bit(instruction.memory_index())) & held.general
                != 0
        {
            return Step::Read;
        }
        let to_register = instruction.op0_kind() == OpKind::Register;
        let to = instruction.op0_register();
        let from = if instruction.op_count() >= 2 && instruction.op1_kind() == OpKind::Register {
            instruction.op1_register()
        } else {
            Register::None
        };
        let whole = from.size() == 8 && bit(from) & held.general != 0;
        if mnemonic == Mnemonic::Mov && whole {
            if to_register && to.size() == 8 {
                after.general |= bit(to);
                return Step::Holds(after);
            }
            return if self.stores_away(instruction) {
                Step::Stored
            } else {
                Step::Read
            };
        }
        // One of two values: the paths that choose this one hold it.
        if is_conditional_move(instruction)
            && to_register
            && to.size() == 8
            && from != Register::None
        {
            after.general |= held.general & bit(to);
            if whole {
                after.general |= bit(to);
            }
            return Step::Holds(after);
        }
        let vectors = held.low | held.high;
        if let Some(to) = vector(to).filter(|_| to_register) {
            let source = vector(from);
            let has = |lanes: u16| source.is_some_and(|source| lanes & source != 0);
            let set = |lanes: u16, holds: bool| if holds { lanes | to } else { lanes & !to };
            // A copy of what is followed: no more is read of it.
            let copies = match mnemonic {
                Mnemonic::Movq => {
                    after.low = set(after.low, whole || has(held.low));
                    after.high &= !to;
                    true
                }
                Mnemonic::Pinsrq if instruction.op2_kind() == OpKind::Immediate8 => {
                    if instruction.immediate8() & 1 == 1 {
                        after.high = set(after.high, whole);
                    } else {
                        after.low = set(after.low, whole);
                    }
                    true
                }
                Mnemonic::Punpcklqdq => {
                    after.high = set(after.high, has(held.low));
                    true
                }
                Mnemonic::Movhps | Mnemonic::Movhpd => {
                    after.high &= !to;
                    true
                }
                Mnemonic::Movaps
                | Mnemonic::Movups
                | Mnemonic::Movdqa
                | Mnemonic::Movdqu
                | Mnemonic::Movapd
                | Mnemonic::Movupd => {
                    after.low = set(after.low, has(held.low));
                    after.high = set(after.high, has(held.high));
                    true
                }
                _ => {
                    after.low &= !to;
                    after.high &= !to;
                    false
                }
            };
            if copies {
                return Step::Holds(after);
            }
        }
        if instruction.op0_kind() == OpKind::Memory
            && let Some(from) = vector(from)
        {
            let stored = match mnemonic {
                Mnemonic::Movq => Some(held.low & from != 0),
                Mnemonic::Movhps | Mnemonic::Movhpd => Some(held.high & from != 0),
                Mnemonic::Movaps
                | Mnemonic::Movups
                | Mnemonic::Movdqa
                | Mnemonic::Movdqu
                | Mnemonic::Movapd
                | Mnemonic::Movupd => Some(vectors & from != 0),
                _ => None,
            };
            match stored {
                Some(false) => return Step::Holds(after),
                Some(true) if self.stores_away(instruction) => return Step::Stored,
                _ => {}
            }
        }
        if used.reads & held.general != 0 || vectors != 0 && self.reads_vector(at, vectors) {
            return Step::Read;
        }
        Step::Holds(after)
    }
}

enum Step {
    /// The value is in memory other than a stack slot too.
    Stored,
    /// What holds it now.
    Holds(Held),
    /// Something reads it, or makes another value of it.
    Read,
}

#[cfg(test)]
mod tests {
    use super::Code;

    const START: u64 = 0x1000;
    const TABLE: u64 = START + 0x8000;

    /// What each does, for the convention of Windows or of System V, whether
    /// the address of `T` is then a pointer of the source, and its bytes.
    #[rustfmt::skip]
    const CASES: &[(&str, bool, bool, &str)] = &[
        // lea rax,[rip+T]; mov [rdi],rax; ret
        ("stored_in_an_object", false, true, "488d05f97f0000488907c3"),
        // lea rax,[rip+T]; movq xmm1,rax; movq xmm0,rcx; punpcklqdq xmm0,xmm1; movups [rdi],xmm0; ret
        ("stored_in_a_vector", false, true, "488d05f97f000066480f6ec866480f6ec1660f6cc10f1107c3"),
        // lea rax,[rip+T]; movq xmm1,rax; punpcklqdq xmm0,xmm1; movq [rdi],xmm0; xor eax,eax; ret
        ("the_other_half_is_stored", false, false, "488d05f97f000066480f6ec8660f6cc1660fd60731c0c3"),
        // lea rax,[rip+T]; movq xmm1,rax; movq xmm1,rcx; movups [rdi],xmm1; xor eax,eax; ret
        ("the_vector_is_overwritten", false, false, "488d05f97f000066480f6ec866480f6ec90f110f31c0c3"),
        // lea rax,[rip+T]; mov [rdi],eax; ret
        ("half_of_it_is_stored", false, false, "488d05f97f00008907c3"),
        // lea rax,[rip+T]; add rax,8; mov [rdi],rax; ret
        ("another_value_is_stored", false, false, "488d05f97f00004883c008488907c3"),
        // lea rax,[rip+T]; mov al,1; mov [rdi],rax; ret
        ("a_byte_of_it_is_overwritten", false, false, "488d05f97f0000b001488907c3"),
        // lea rdx,[rip+T]; mov dl,1; call _s+0x4000; ret
        ("another_value_is_passed", false, false, "488d15f97f0000b201e8f23f0000c3"),
        // lea rax,[rip+T]; mov [rsp+8],rax; ret
        ("a_stack_slot", false, false, "488d05f97f00004889442408c3"),
        // mov r11,rsp; lea rax,[rip+T]; mov [r11-8],rax; ret
        ("a_stack_slot_by_another_register", true, false, "4989e3488d05f67f0000498943f8c3"),
        // lea rax,[rip+T]; test rsi,rsi; je 1f; mov [rdi],rax; 1: ret
        ("stored_behind_a_branch", false, true, "488d05f97f00004885f67403488907c3"),
        // lea rdx,[rip+T]; 1: add eax,[rdx+rdi*4]; dec rdi; jne 1b; ret
        ("the_base_of_a_loop", false, false, "488d15f97f00000304ba48ffcf75f8c3"),
        // lea rdx,[rip+T]; call _s+0x4000; xor edx,edx; add eax,edx; ret
        ("passed", false, true, "488d15f97f0000e8f43f000031d201d0c3"),
        // lea rdx,[rip+T]; test rdi,rdi; cmove rdx,rdi; call _s+0x4000; ret
        ("one_of_two_passed", false, true, "488d15f97f00004885ff480f44d7e8ed3f0000c3"),
        // lea rax,[rip+T]; ret
        ("returned", false, true, "488d05f97f0000c3"),
        // lea rdx,[rip+T]; call _s+0x4000; mov eax,[rdx+rax*4]; ret
        ("read_behind_the_call", false, false, "488d15f97f0000e8f43f00008b0482c3"),
        // lea rdx,[rip+T]; call _s+0x4000; test eax,eax; jne 1f; ret; 1: mov eax,[rdx+4]; ret
        ("read_behind_the_call_and_a_branch", false, false, "488d15f97f0000e8f43f000085c07501c38b4204c3"),
        // lea rax,[rip+T]; mov [rdi],rax; jmp _s+0x4000 (a function); ret
        ("stored_before_a_tail_call", false, true, "488d05f97f0000488907e9f13f0000"),
        // lea rax,[rip+T]; mov [rdi],rax; jmp _s+0x6000 (no function known); ret
        ("stored_before_another_part", false, false, "488d05f97f0000488907e9f15f0000"),
        // lea rax,[rip+T]; 1: cmp dword [rdi],0; je 2f; mov [rdi],rax; 2: add rdi,8; add rax,4; dec rsi; jne 1b; ret
        ("a_loop_stores_and_steps", false, false,
         "488d05f97f0000833f0074034889074883c7084883c00448ffce75ebc3"),
        // lea rax,[rip+T]; mov [rdi],rax; mov eax,[rax+4]; ret
        ("stored_and_read", false, false, "488d05f97f00004889078b4004c3"),
        // lea rax,[rip+T]; movq xmm1,rax; paddq xmm1,xmm2; movups [rdi],xmm1; ret
        // lea rax,[rip+T]; movq xmm1,rax; movups [rdi],xmm1; call _s+0x4000; ret
        ("the_vector_is_stored_before_a_call", false, true,
         "488d05f97f000066480f6ec80f110fe8ec3f0000c3"),
        ("the_vector_is_added_to", false, false, "488d05f97f000066480f6ec8660fd4ca0f110fc3"),
        // lea rax,[rip+T]; movq xmm1,rax; movups [rdi],xmm1; paddq xmm1,xmm2; movups [rsi],xmm1; ret
        ("the_vector_is_stored_and_added_to", false, false,
         "488d05f97f000066480f6ec80f110f660fd4ca0f110ec3"),
        // lea rdx,[rip+T]; call _s+0x4000; test eax,eax; jne _s+0x6000; ret
        ("leaves_behind_the_call", false, false, "488d15f97f0000e8f43f000085c00f85ec5f0000c3"),
        // lea rdi,[rip+T]; call _s+0x4000; ret
        ("no_argument_there", true, false, "488d3df97f0000e8f43f0000c3"),
        // lea rbx,[rip+T]; mov rdi,rbx; call _s+0x4000; ret
        ("kept_over_the_call", false, false, "488d1df97f00004889dfe8f13f0000c3"),
        // lea rdi,[rip+T]; mov esi,[rdi+4]; call _s+0x4000; ret
        ("passed_and_read", false, false, "488d3df97f00008b7704e8f13f0000c3"),
    ];

    #[test]
    fn an_address_is_the_sources_where_the_compiler_gives_it_away() {
        for (name, windows, expected, bytes) in CASES {
            let bytes: Vec<u8> = (0..bytes.len() / 2)
                .map(|at| u8::from_str_radix(&bytes[2 * at..][..2], 16).unwrap())
                .collect();
            let code = Code::new(START, &bytes, *windows, &|at| at == START + 0x4000).unwrap();
            let takes = code.takes(|target| target == TABLE);
            assert_eq!(takes.len(), 1, "{name}");
            assert_eq!(code.is_of_the_source(takes[0].1), *expected, "{name}");
        }
    }
}
