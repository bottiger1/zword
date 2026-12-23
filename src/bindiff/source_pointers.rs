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
//! object. So the caller asks this only of the start of a text (see
//! `features::place_rows`), and a row that rests on it says what it assumes.
//!
//! The address point of a virtual table may be such a number too, `names - 8`
//! where a table with one function lies before `names`. It is the table's only
//! where the place says so: a constructor or destructor that stores it where
//! its own object has the pointer to a virtual table (see
//! [`Code::tables_set`] and [`super::class_tables`]). What else becomes of the value is the compiler's
//! doing then, and stays in the table.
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
/// Most instructions looked at for what the registers hold.
const MAX_KNOWN_STEPS: usize = 1 << 16;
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

/// What a register is known to hold on every path that leads somewhere.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Known {
    #[default]
    Nothing,
    /// The object of the constructor or destructor, and so many bytes more.
    This(i64),
    /// What the instruction at this number takes the address of.
    Taken(usize),
}

/// What the registers are known to hold: general ones, and the two halves of
/// those of vectors.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Registers {
    general: [Known; 16],
    lanes: [[Known; 2]; 16],
}

impl Registers {
    const NOTHING: Self = Self {
        general: [Known::Nothing; 16],
        lanes: [[Known::Nothing; 2]; 16],
    };

    fn general(&self, register: Register) -> Known {
        match number(register) {
            Some(number) if register.size() == 8 => self.general[number as usize],
            _ => Known::Nothing,
        }
    }

    /// Keep what both know. Whether that is less than before.
    fn meet(&mut self, other: &Self) -> bool {
        let mut less = false;
        let mine = self.general.iter_mut().chain(self.lanes.as_flattened_mut());
        let theirs = other.general.iter().chain(other.lanes.as_flattened());
        for (mine, theirs) in mine.zip(theirs) {
            if mine != theirs && *mine != Known::Nothing {
                *mine = Known::Nothing;
                less = true;
            }
        }
        less
    }
}

fn lane(register: Register) -> Option<usize> {
    vector(register).map(|bit| bit.trailing_zeros() as usize)
}

impl Code<'_> {
    /// Where its calls, and its jumps to elsewhere, go to, as far as the code
    /// says it.
    pub fn callees(&self) -> impl Iterator<Item = Callee> + '_ {
        self.instructions
            .iter()
            .filter_map(|instruction| match instruction.flow_control() {
                FlowControl::Call
                | FlowControl::UnconditionalBranch
                | FlowControl::ConditionalBranch => Some(instruction.near_branch_target())
                    .filter(|target| self.at(*target).is_none())
                    .map(Callee::At),
                FlowControl::IndirectCall | FlowControl::IndirectBranch => instruction
                    .is_ip_rel_memory_operand()
                    .then(|| Callee::Through(instruction.ip_rel_memory_address())),
                _ => None,
            })
    }

    /// Of the instructions `taken`, sorted, that take addresses: those whose
    /// address this constructor or destructor stores at one of `places` of
    /// its object, where the object has the pointer to a virtual table and
    /// nothing else. The first argument (System V) is that object and `at` bytes
    /// more.
    ///
    /// Both the address and the object are followed as what a register holds
    /// on every path to the store, so that the store runs with this address
    /// if it runs. Code nothing here leads to, as a landing pad, is taken to
    /// be entered with nothing known.
    pub fn tables_set(&self, taken: &[usize], at: i64, places: &[i64]) -> Vec<usize> {
        let count = self.instructions.len();
        let mut entered: Vec<Option<Box<Registers>>> = vec![None; count];
        let mut first = Registers::NOTHING;
        first.general[7] = Known::This(at);
        let mut open = Vec::new();
        if count != 0 {
            entered[0] = Some(Box::new(first));
            open.push(0);
        }
        let mut unseen = 0;
        let mut steps = 0;
        loop {
            let Some(at) = open.pop() else {
                // The next instruction no path leads to.
                while unseen < count && entered[unseen].is_some() {
                    unseen += 1;
                }
                if unseen == count {
                    break;
                }
                entered[unseen] = Some(Box::new(Registers::NOTHING));
                open.push(unseen);
                continue;
            };
            steps += 1;
            if steps > MAX_KNOWN_STEPS {
                return Vec::new();
            }
            let Some(before) = entered[at].as_deref() else {
                continue;
            };
            let after = self.after(at, before, taken);
            let next = match self.leaves(at) {
                Some(following) => [following, None],
                None => match self.next(at) {
                    Some(next) => next,
                    // It goes where this does not follow, and may come back.
                    None => return Vec::new(),
                },
            };
            for next in next.into_iter().flatten() {
                match &mut entered[next] {
                    Some(known) => {
                        if known.meet(&after) {
                            open.push(next);
                        }
                    }
                    none => {
                        *none = Some(Box::new(after));
                        open.push(next);
                    }
                }
            }
        }
        let mut set = Vec::new();
        for (at, known) in entered.iter().enumerate() {
            if let Some(known) = known {
                self.sets(at, known, taken, places, &mut set);
            }
        }
        set.sort_unstable();
        set.dedup();
        set
    }

    /// Adds what the instruction at `at` stores of `taken` at one of `places`.
    fn sets(
        &self,
        at: usize,
        known: &Registers,
        taken: &[usize],
        places: &[i64],
        set: &mut Vec<usize>,
    ) {
        let instruction = &self.instructions[at];
        if instruction.op0_kind() != OpKind::Memory
            || instruction.op_count() != 2
            || instruction.memory_index() != Register::None
            || instruction.has_segment_prefix()
        {
            return;
        }
        let Known::This(object) = known.general(instruction.memory_base()) else {
            return;
        };
        let place = object.wrapping_add(instruction.memory_displacement64() as i64);
        let from = match instruction.op1_kind() {
            OpKind::Register => instruction.op1_register(),
            _ => Register::None,
        };
        let halves = lane(from).map_or([Known::Nothing; 2], |lane| known.lanes[lane]);
        let stored = match instruction.mnemonic() {
            Mnemonic::Mov if from != Register::None => [known.general(from), Known::Nothing],
            Mnemonic::Mov
                if instruction.memory_size().size() == 8 && taken.binary_search(&at).is_ok() =>
            {
                [Known::Taken(at), Known::Nothing]
            }
            Mnemonic::Movq => [halves[0], Known::Nothing],
            Mnemonic::Movhps | Mnemonic::Movhpd => [halves[1], Known::Nothing],
            Mnemonic::Movaps
            | Mnemonic::Movups
            | Mnemonic::Movdqa
            | Mnemonic::Movdqu
            | Mnemonic::Movapd
            | Mnemonic::Movupd => halves,
            _ => return,
        };
        for (stored, place) in stored.into_iter().zip([place, place.wrapping_add(8)]) {
            if let Known::Taken(take) = stored
                && places.contains(&place)
            {
                set.push(take);
            }
        }
    }

    /// What the registers are known to hold behind the instruction at `at`.
    fn after(&self, at: usize, before: &Registers, taken: &[usize]) -> Registers {
        let instruction = &self.instructions[at];
        let mut after = *before;
        if matches!(
            instruction.flow_control(),
            FlowControl::Call | FlowControl::IndirectCall
        ) {
            after.lanes = Registers::NOTHING.lanes;
            for (number, known) in after.general.iter_mut().enumerate() {
                if self.convention.kept & 1 << number == 0 {
                    *known = Known::Nothing;
                }
            }
            return after;
        }
        // What an instruction writes holds nothing known, but for the few
        // that are read below.
        let changes = self.uses(at).changes;
        for (number, known) in after.general.iter_mut().enumerate() {
            if changes & 1 << number != 0 {
                *known = Known::Nothing;
            }
        }
        for used in self.factory.borrow_mut().info(instruction).used_registers() {
            let register = used.register();
            if register.is_vector_register() && !matches!(used.access(), OpAccess::Read) {
                let number = register.full_register() as u32 - Register::ZMM0 as u32;
                if let Some(lanes) = after.lanes.get_mut(number as usize) {
                    *lanes = [Known::Nothing; 2];
                }
            }
        }
        if instruction.op0_kind() != OpKind::Register {
            return after;
        }
        let to = instruction.op0_register();
        let from = if instruction.op_count() >= 2 && instruction.op1_kind() == OpKind::Register {
            instruction.op1_register()
        } else {
            Register::None
        };
        if let Some(number) = number(to) {
            let size = to.size();
            let moved = |known: Known, by: i64| match known {
                Known::This(object) => Known::This(object.wrapping_add(by)),
                _ => Known::Nothing,
            };
            after.general[number as usize] = match instruction.mnemonic() {
                Mnemonic::Lea | Mnemonic::Mov if taken.binary_search(&at).is_ok() => {
                    // Of a register of 32 bits the rest is zeroed: an address
                    // above them is not taken so.
                    if size == 8 || size == 4 && instruction.mnemonic() == Mnemonic::Mov {
                        Known::Taken(at)
                    } else {
                        Known::Nothing
                    }
                }
                Mnemonic::Mov if size == 8 && from != Register::None => before.general(from),
                Mnemonic::Lea
                    if size == 8
                        && instruction.memory_index() == Register::None
                        && instruction.memory_base().size() == 8 =>
                {
                    moved(
                        before.general(instruction.memory_base()),
                        instruction.memory_displacement64() as i64,
                    )
                }
                Mnemonic::Add | Mnemonic::Sub
                    if size == 8
                        && matches!(
                            instruction.op1_kind(),
                            OpKind::Immediate8to64 | OpKind::Immediate32to64
                        ) =>
                {
                    let by = instruction.immediate(1) as i64;
                    let by = match instruction.mnemonic() {
                        Mnemonic::Sub => by.wrapping_neg(),
                        _ => by,
                    };
                    moved(before.general(to), by)
                }
                // Changed or not, as the loop above has it.
                _ => after.general[number as usize],
            };
            return after;
        }
        let Some(to) = lane(to) else {
            return after;
        };
        let (own, source) = (
            before.lanes[to],
            lane(from)
                .map(|from| before.lanes[from])
                .unwrap_or_default(),
        );
        after.lanes[to] = match instruction.mnemonic() {
            Mnemonic::Movq if number(from).is_some() => [before.general(from), Known::Nothing],
            Mnemonic::Movq => [source[0], Known::Nothing],
            Mnemonic::Pinsrq if instruction.op2_kind() == OpKind::Immediate8 => {
                let value = before.general(from);
                match instruction.immediate8() & 1 {
                    0 => [value, own[1]],
                    _ => [own[0], value],
                }
            }
            Mnemonic::Punpcklqdq => [own[0], source[0]],
            Mnemonic::Movhps | Mnemonic::Movhpd => [own[0], Known::Nothing],
            Mnemonic::Movaps
            | Mnemonic::Movups
            | Mnemonic::Movdqa
            | Mnemonic::Movdqu
            | Mnemonic::Movapd
            | Mnemonic::Movupd => source,
            _ => after.lanes[to],
        };
        after
    }
}

/// What a constructor or destructor is one of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Constructor,
    /// One that makes a base of an object.
    BaseConstructor,
    Destructor,
    /// The destructor, and the class's `operator delete` behind it.
    Deleting,
}

/// What a function may be, and the names the virtual table of its class would
/// have then.
type Member = (Kind, [String; 2]);

/// Of `name`, a symbol as g++ writes it: what it may be, and the names the
/// virtual table of its class would have then. It is that if the image has
/// the table: up to there both names read alike, so what stands behind the
/// class is what the function is. And where in the object its first argument
/// points: a thunk is given a base of it.
pub(super) fn special_member(name: &str) -> Option<(i64, Vec<Member>)> {
    const KINDS: [(&str, Kind); 5] = [
        ("C1E", Kind::Constructor),
        ("C2E", Kind::BaseConstructor),
        ("D0E", Kind::Deleting),
        ("D1E", Kind::Destructor),
        ("D2E", Kind::Destructor),
    ];
    let (at, class) = match name.strip_prefix("_ZN") {
        Some(class) => (0, class),
        None => {
            let (by, name) = name.strip_prefix("_ZThn")?.split_once('_')?;
            (by.parse().ok()?, name.strip_prefix('N')?)
        }
    };
    let members = class
        .char_indices()
        .map(|(at, _)| class.split_at(at))
        .filter(|(class, _)| !class.is_empty())
        .filter_map(|(class, rest)| {
            let (_, kind) = KINDS.iter().find(|kind| rest.starts_with(kind.0))?;
            Some((*kind, [format!("_ZTVN{class}E"), format!("_ZTV{class}")]))
        })
        .collect();
    Some((at, members))
}

/// What a call or a jump out of the code goes to.
pub(super) enum Callee {
    At(u64),
    /// What the slot there holds.
    Through(u64),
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
    use super::{Code, Kind, special_member};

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

    /// What each does, how many bytes of the object lie before its first
    /// argument, where the object has pointers to virtual tables, whether the
    /// address of `T` is then one, and its bytes.
    #[rustfmt::skip]
    const TABLES: &[(&str, i64, &[i64], bool, &str)] = &[
        // lea rax,[rip+T]; mov [rdi],rax; ret
        ("in_its_place", 0, &[0], true, "488d05f97f0000488907c3"),
        ("no_place_of_one", 0, &[8], false, "488d05f97f0000488907c3"),
        // lea rax,[rip+T]; mov [rdi-16],rax; ret
        ("by_a_thunk", 16, &[0], true, "488d05f97f0000488947f0c3"),
        ("before_the_object", 0, &[0], false, "488d05f97f0000488947f0c3"),
        // push rbx; mov rbx,rdi; call _s+0x4000; lea rax,[rip+T]; mov [rbx],rax; pop rbx; ret
        ("behind_a_call", 0, &[0], true, "534889fbe8f73f0000488d05f07f00004889035bc3"),
        // call _s+0x4000; lea rax,[rip+T]; mov [rdi],rax; ret
        ("the_object_is_not_known_behind_a_call", 0, &[0], false, "e8fb3f0000488d05f47f0000488907c3"),
        // lea rax,[rip+T]; mov [rdi],rax; add rax,40; mov [rdi+8],rax; ret
        ("the_next_table_by_the_same_register", 0, &[0], true, "488d05f97f00004889074883c02848894708c3"),
        // lea rax,[rip+T]; mov rdi,rsi; mov [rdi],rax; ret
        ("in_another_object", 0, &[0], false, "488d05f97f00004889f7488907c3"),
        // lea rax,[rip+T]; add rax,8; mov [rdi],rax; ret
        ("another_value", 0, &[0], false, "488d05f97f00004883c008488907c3"),
        // lea rax,[rip+T]; mov [rdi],eax; ret
        ("half_of_it", 0, &[0], false, "488d05f97f00008907c3"),
        // lea rax,[rip+T]; test rsi,rsi; je 1f; xor eax,eax; 1: mov [rdi],rax; ret
        ("one_of_two_values", 0, &[0], false, "488d05f97f00004885f6740231c0488907c3"),
        // lea rax,[rip+T]; movq xmm0,rax; punpcklqdq xmm0,xmm0; movups [rdi],xmm0; ret
        ("the_high_half_of_a_vector", 0, &[8], true, "488d05f97f000066480f6ec0660f6cc00f1107c3"),
        // lea rax,[rip+T]; movq xmm0,rax; movups [rdi],xmm0; ret
        ("the_other_half_of_a_vector", 0, &[8], false, "488d05f97f000066480f6ec00f1107c3"),
        // lea rax,[rip+T]; movq xmm0,rax; paddq xmm0,xmm1; movups [rdi],xmm0; ret
        ("a_vector_added_to", 0, &[0], false, "488d05f97f000066480f6ec0660fd4c10f1107c3"),
        // lea rax,[rip+T]; 1: cmp dword [rdi],0; je 2f; mov [rdi],rax; 2: add rdi,8; add rax,4; dec rsi; jne 1b; ret
        ("a_loop_stores_and_steps", 0, &[0, 8], false,
         "488d05f97f0000833f0074034889074883c7084883c00448ffce75ebc3"),
        // lea rax,[rip+T]; mov [rdi],rax; jmp _s+0x6000 (no function known); ret
        ("goes_on_elsewhere", 0, &[0], false, "488d05f97f0000488907e9f15f0000"),
    ];

    #[test]
    fn a_constructor_sets_a_table_where_its_object_has_one() {
        for (name, at, places, expected, bytes) in TABLES {
            let bytes: Vec<u8> = (0..bytes.len() / 2)
                .map(|at| u8::from_str_radix(&bytes[2 * at..][..2], 16).unwrap())
                .collect();
            let code = Code::new(START, &bytes, false, &|at| at == START + 0x4000).unwrap();
            let takes = code.takes(|target| target == TABLE);
            assert_eq!(takes.len(), 1, "{name}");
            let set = code.tables_set(&[takes[0].1], *at, places);
            assert_eq!(set == [takes[0].1], *expected, "{name}: {set:?}");
        }
    }

    #[test]
    fn a_constructor_is_told_by_the_name_of_its_class() {
        for (name, at, kind, table) in [
            ("_ZN4BothC1Ev", 0, Kind::Constructor, "_ZTV4Both"),
            ("_ZN2ns3BoxIiED0Ev", 0, Kind::Deleting, "_ZTVN2ns3BoxIiEE"),
            (
                "_ZNSt9exceptionD2Ev",
                0,
                Kind::Destructor,
                "_ZTVSt9exception",
            ),
            ("_ZThn16_N4BothD1Ev", 16, Kind::Destructor, "_ZTV4Both"),
        ] {
            let (where_to, members) = special_member(name).unwrap();
            assert_eq!(where_to, at, "{name}");
            assert!(
                members
                    .iter()
                    .any(|(known, tables)| *known == kind && tables.iter().any(|it| it == table)),
                "{name}: {members:?}"
            );
        }
        // Something inside one, a function of that spelling, and another
        // member.
        for name in ["_ZZN4BothC1EvE4made", "_Z3C1Ev", "_ZN4Both3setEv"] {
            let members = special_member(name).map_or(Vec::new(), |(_, members)| members);
            assert_eq!(members, [], "{name}");
        }
    }
}
