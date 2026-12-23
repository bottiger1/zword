//! Which addresses x86-64 code takes are pointers of its source.
//!
//! A compiler may put the constant part of an index into the address a loop
//! starts from: `for (i = 1; i <= n; i++) use(tab[i - 1])` may hold `tab - 8`
//! in a register, which lies in the object before `tab`. So the address of an
//! instruction does not say which object the code reads. A pointer of the
//! source does: it points into its object, or right behind it, and the
//! language gives no other meaning to one that does not.
//!
//! What a compiler makes up for itself it keeps for itself. It is in
//! registers and in stack slots, and in the operands of the code. So an
//! address is the source's where the very value
//!
//! - is stored, all eight bytes, to memory that is no stack slot, on some
//!   path from the instruction that takes it, or
//! - is read by nothing but the functions it is passed to, or returned to: it
//!   is in an argument's register at every call it reaches, no instruction
//!   reads it, and none may after the call.
//!
//! Anything not followed (a jump to code outside the extent, an indirect
//! jump, bytes that are no instruction, a limit) proves nothing.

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
pub(super) struct Code {
    instructions: Vec<Instruction>,
    /// Read as they are asked for: most are not.
    uses: Vec<Cell<Option<Use>>>,
    factory: RefCell<InstructionInfoFactory>,
    /// The registers that hold a stack address at some place of the code.
    stack: u16,
    convention: &'static Convention,
}

impl Code {
    /// `None` for code not read to its end.
    pub fn new(start: u64, bytes: &[u8], windows: bool) -> Option<Self> {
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

    /// Whether an instruction some path behind `from` leads to may read one of
    /// `registers` before it is written. What a function returns, the source
    /// gives away: no more is asked of it.
    fn may_read_after(&self, from: usize, registers: u16) -> bool {
        let mut open = vec![(from, registers)];
        let mut seen: HashMap<usize, u16> = HashMap::new();
        let mut steps = 0;
        while let Some((at, held)) = open.pop() {
            let Some(next) = self.next(at) else {
                return true;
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
        // Whether no instruction reads it so far, and some function gets it.
        let (mut unread, mut given) = (true, false);
        while let Some((at, mut held)) = open.pop() {
            if seen.contains(&(at, held)) {
                continue;
            }
            if seen.len() >= MAX_STEPS {
                return false;
            }
            seen.push((at, held));
            let instruction = &self.instructions[at];
            match instruction.flow_control() {
                FlowControl::Call | FlowControl::IndirectCall => {
                    // An indirect call reads its operand.
                    if self.uses(at).reads & !RSP & held.general != 0
                        || held.general & self.convention.kept != 0
                        || held.low | held.high != 0
                        || held.general & self.convention.arguments == 0
                        || self.may_read_after(at, held.general)
                    {
                        unread = false;
                    } else {
                        given = true;
                    }
                    // What follows may still store it, where the call keeps
                    // the register.
                    held.general &= self.convention.kept;
                    (held.low, held.high) = (0, 0);
                }
                FlowControl::Return => {
                    given |= held.general & RAX != 0;
                    continue;
                }
                _ => match self.step(at, held) {
                    Step::Stored => return true,
                    Step::Holds(next, read) => {
                        held = next;
                        unread &= !read;
                    }
                },
            }
            if held == Held::default() {
                continue;
            }
            match self.next(at) {
                Some(next) => open.extend(next.into_iter().flatten().map(|at| (at, held))),
                None => unread = false,
            }
        }
        unread && given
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
        let registers = instruction.op0_kind() == OpKind::Register
            && instruction.op1_kind() == OpKind::Register;
        let (to, by) = (instruction.op0_register(), instruction.op1_register());
        let from = if instruction.op_count() >= 2 && instruction.op1_kind() == OpKind::Register {
            by
        } else {
            Register::None
        };
        let whole = from.size() == 8 && bit(from) & held.general != 0;
        if mnemonic == Mnemonic::Mov && whole {
            if registers && to.size() == 8 {
                after.general |= bit(to);
                return Step::Holds(after, false);
            }
            if self.stores_away(instruction) {
                return Step::Stored;
            }
        }
        // One of two values: the paths that choose this one hold it.
        if is_conditional_move(instruction) && registers && to.size() == 8 {
            after.general |= held.general & bit(to);
            if whole {
                after.general |= bit(to);
            }
            return Step::Holds(after, false);
        }
        if let Some(to) = vector(to).filter(|_| instruction.op0_kind() == OpKind::Register) {
            let (source, more) = (vector(from), instruction.op_count() > 2);
            let has = |lanes: u16| source.is_some_and(|source| lanes & source != 0);
            let set = |lanes: u16, holds: bool| if holds { lanes | to } else { lanes & !to };
            match mnemonic {
                Mnemonic::Movq => {
                    after.low = set(after.low, whole || has(held.low));
                    after.high &= !to;
                }
                Mnemonic::Pinsrq if more && instruction.immediate8() & 1 == 1 => {
                    after.high = set(after.high, whole);
                }
                Mnemonic::Punpcklqdq => after.high = set(after.high, has(held.low)),
                Mnemonic::Movhps | Mnemonic::Movhpd => after.high &= !to,
                Mnemonic::Movaps
                | Mnemonic::Movups
                | Mnemonic::Movdqa
                | Mnemonic::Movdqu
                | Mnemonic::Movapd
                | Mnemonic::Movupd => {
                    after.low = set(after.low, has(held.low));
                    after.high = set(after.high, has(held.high));
                }
                _ => {
                    after.low &= !to;
                    after.high &= !to;
                }
            }
        }
        if instruction.op0_kind() == OpKind::Memory
            && let Some(from) = vector(from)
        {
            let stored = match mnemonic {
                Mnemonic::Movq => held.low & from != 0,
                Mnemonic::Movhps | Mnemonic::Movhpd => held.high & from != 0,
                Mnemonic::Movaps
                | Mnemonic::Movups
                | Mnemonic::Movdqa
                | Mnemonic::Movdqu
                | Mnemonic::Movapd
                | Mnemonic::Movupd => (held.low | held.high) & from != 0,
                _ => false,
            };
            if stored && self.stores_away(instruction) {
                return Step::Stored;
            }
        }
        // What the vector registers hold is given to no function here.
        let read = used.reads & held.general != 0 || after.low | after.high != 0;
        Step::Holds(after, read)
    }
}

enum Step {
    /// The value is in memory other than a stack slot.
    Stored,
    /// What holds it now, and whether something read it otherwise.
    Holds(Held, bool),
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
        // lea rax,[rip+T]; movq xmm1,rax; punpcklqdq xmm0,xmm1; movq [rdi],xmm0; ret
        ("the_other_half_is_stored", false, false, "488d05f97f000066480f6ec8660f6cc1660fd607c3"),
        // lea rax,[rip+T]; movq xmm1,rax; movq xmm1,rcx; movups [rdi],xmm1; ret
        ("the_vector_is_overwritten", false, false, "488d05f97f000066480f6ec866480f6ec90f110fc3"),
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
            let code = Code::new(START, &bytes, *windows).unwrap();
            let takes = code.takes(|target| target == TABLE);
            assert_eq!(takes.len(), 1, "{name}");
            assert_eq!(code.is_of_the_source(takes[0].1), *expected, "{name}");
        }
    }
}
