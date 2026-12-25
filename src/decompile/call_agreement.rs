//! What the instructions around a call say of the prototype the call is
//! given: how many bytes of its result they use, and which registers they
//! put arguments in.
//!
//! Only a few plain facts speak against a prototype: the first instruction
//! that reads the result, in the block of the call, and the last one there
//! that writes the register of an argument. All else that does not fit may
//! be the walk's own limit, and is only not known.
//!
//! A prototype a user states for a function no code of the image shows can be
//! wrong, and only the caller can tell. Each question has three answers: what
//! the code shows, that it shows nothing, and that it was not seen whole. The
//! text is not asked: the width of a variable there is not the width of the
//! instruction that reads the register (`add r12d, eax` in a sum kept in 64
//! bits).

use iced_x86::{ConditionCode, FlowControl, Instruction, Mnemonic, OpAccess, OpKind, Register};
use std::collections::HashSet;

use super::call_leftovers::{Called, Code, argument, calls, forgets, used};

/// The states of a walk after which it is given up.
const MAX_STATES: usize = 4000;

/// The first that is done with a register of the result, in the block of the
/// call, where that alone tells how much of it is taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Read {
    /// So many of its lowest bytes.
    Bytes(u8),
    /// The function returns with it as the call left it.
    Returned,
}

/// What the code does with the result of a call.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ResultUse {
    /// What is certain of RAX, and of the number in XMM0.
    pub first: Option<Read>,
    pub first_number: Option<Read>,
    /// The bytes of RAX, from the lowest, that something depends on.
    pub needed: u8,
    /// Those that something may depend on: they are handed to a call, kept
    /// on the stack, or met by an instruction not known here.
    pub possible: u8,
    /// What RAX still has of them where the function returns.
    returned: Bytes,
    /// Whether an instruction reads XMM0 as the call left it, and the bytes
    /// of the number it takes there, where all agree.
    pub number_read: bool,
    pub number: Option<u8>,
    /// Whether the function returns with XMM0 as the call left it.
    pub number_returned: bool,
}

/// The arguments of a call against the registers its prototype takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Placed {
    /// Nothing the code shows speaks against it.
    Agrees,
    /// A register the prototype takes is not set, and one of the other kind
    /// that it does not take is, for this call alone.
    OtherKind,
    /// The parameter with this index is given a number of so many bytes.
    OtherNumber(usize, u8),
    /// How wide the number is that the parameter with this index is given is
    /// not known.
    AnyNumber(usize),
    /// Nothing sets a register the prototype takes, which is no parameter
    /// of the function shown either, as far as is known.
    Missing,
    /// The code was not seen whole.
    Unknown,
}

/// For each byte of a register, how many of the lowest bytes of the result it
/// depends on; 0 where it does not.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(crate) struct Bytes([u8; 8]);

impl Bytes {
    const NONE: Self = Self([0; 8]);
    const RESULT: Self = Self([1, 2, 3, 4, 5, 6, 7, 8]);

    fn made(byte: impl Fn(usize) -> u8) -> Self {
        Self(std::array::from_fn(byte))
    }

    fn at(self, at: usize) -> u8 {
        self.0.get(at).copied().unwrap_or(0)
    }

    /// The most bytes of the result any of it depends on.
    fn width(self) -> u8 {
        self.0.into_iter().max().unwrap_or(0)
    }

    /// Its lowest `size` bytes, zeros above them.
    fn lowest(self, size: usize) -> Self {
        Self::made(|at| if at < size { self.at(at) } else { 0 })
    }

    /// Its lowest `from` bytes, the sign of them above.
    fn extended(self, from: usize) -> Self {
        Self::made(|at| self.at(at.min(from.max(1) - 1)))
    }

    /// Both, byte for byte.
    fn and(self, other: Self) -> Self {
        Self::made(|at| self.at(at).max(other.at(at)))
    }

    /// What a sum has of it: each byte depends on those below it too.
    fn carried(self) -> Self {
        Self::made(|at| self.lowest(at + 1).width())
    }

    /// `below` in its lowest `size` bytes.
    fn with(self, size: usize, below: Self) -> Self {
        Self::made(|at| if at < size { below.at(at) } else { self.at(at) })
    }

    fn shifted_up(self, bits: usize) -> Self {
        Self::made(|at| {
            at.checked_sub(bits / 8)
                .map_or(0, |at| self.lowest(at + 1).width())
        })
    }

    fn shifted_down(self, bits: usize, size: usize, signed: bool) -> Self {
        let high = |at: usize| {
            if at < size {
                self.at(at)
            } else if signed {
                self.at(size - 1)
            } else {
                0
            }
        };
        Self::made(|at| {
            if at < size {
                high(at + bits / 8).max(high(at + bits.div_ceil(8)))
            } else {
                0
            }
        })
    }
}

/// Where the result is before an instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Held {
    registers: [Bytes; 16],
    /// The bytes the flags were computed from.
    flags: u8,
    /// The XMM registers that hold XMM0 as the call left it.
    numbers: u16,
}

impl Held {
    fn anywhere(&self) -> bool {
        self.numbers != 0
            || self.flags > 0
            || self.registers.iter().any(|bytes| *bytes != Bytes::NONE)
    }

    fn of(&self, register: Register) -> Bytes {
        if register.full_register().is_gpr64() {
            self.registers[register.full_register().number()]
        } else {
            Bytes::NONE
        }
    }

    fn widest(&self, registers: &[usize]) -> u8 {
        let bytes = registers.iter().map(|&at| self.registers[at].width());
        bytes.max().unwrap_or(0)
    }
}

/// Whether the operand of `instruction` in memory is on the stack: a value
/// kept there may be read with fewer bytes.
fn on_stack(instruction: &Instruction) -> bool {
    matches!(instruction.memory_base(), Register::RSP | Register::RBP)
}

/// The bytes of a number an instruction on scalars takes from its last
/// operand or gives, by its mnemonic.
fn scalar_read(instruction: &Instruction) -> Option<u8> {
    use Mnemonic::*;
    match instruction.mnemonic() {
        Addss | Subss | Mulss | Divss | Sqrtss | Minss | Maxss | Comiss | Ucomiss | Cvtss2sd
        | Cvttss2si | Cvtss2si | Cvtps2pd | Movd | Movss => Some(4),
        Addsd | Subsd | Mulsd | Divsd | Sqrtsd | Minsd | Maxsd | Comisd | Ucomisd | Cvtsd2ss
        | Cvttsd2si | Cvtsd2si | Cvtpd2ps | Movq | Movsd => Some(8),
        _ => None,
    }
}

fn scalar_written(instruction: &Instruction) -> Option<u8> {
    use Mnemonic::*;
    match instruction.mnemonic() {
        Xorps | Xorpd | Pxor if forgets(instruction) => Some(0),
        Cvtss2sd | Cvtps2pd | Cvtsi2sd => Some(8),
        Cvtsd2ss | Cvtpd2ps | Cvtsi2ss => Some(4),
        Comiss | Ucomiss | Comisd | Ucomisd => None,
        _ => scalar_read(instruction),
    }
}

/// Whether `instruction` changes no more of a number than its sign.
fn signs(instruction: &Instruction) -> bool {
    use Mnemonic::*;
    !forgets(instruction)
        && matches!(
            instruction.mnemonic(),
            Andps | Andpd | Andnps | Andnpd | Orps | Orpd | Xorps | Xorpd
        )
}

/// Whether `instruction` puts all that counts of its second operand in its
/// first, both XMM registers.
fn copies(instruction: &Instruction) -> bool {
    use Mnemonic::*;
    instruction.op_count() == 2
        && instruction.op0_kind() == OpKind::Register
        && instruction.op1_kind() == OpKind::Register
        && matches!(
            instruction.mnemonic(),
            Movaps | Movapd | Movups | Movupd | Movdqa | Movdqu | Movss | Movsd
        )
}

/// The last operand of `instruction` where it is an immediate.
fn immediate(instruction: &Instruction) -> Option<u64> {
    let last = instruction.op_count().checked_sub(1)?;
    is_immediate(instruction.op_kind(last)).then(|| instruction.immediate(last))
}

fn is_immediate(kind: OpKind) -> bool {
    matches!(
        kind,
        OpKind::Immediate8
            | OpKind::Immediate8to16
            | OpKind::Immediate8to32
            | OpKind::Immediate8to64
            | OpKind::Immediate16
            | OpKind::Immediate32
            | OpKind::Immediate32to64
            | OpKind::Immediate64
    )
}

/// What is first done with `register` in `rest`, the code after a call in
/// its block: by `width` of the instruction that reads it.
fn first_read(
    rest: &[Instruction],
    register: Register,
    width: fn(&Instruction) -> Option<u8>,
) -> Option<Read> {
    for instruction in rest {
        if instruction.flow_control() == FlowControl::Return {
            return Some(Read::Returned);
        }
        let one = used(instruction, register);
        if one.reads && !forgets(instruction) {
            return width(instruction).map(Read::Bytes);
        }
        if one.reads || one.writes || calls(instruction) {
            return None;
        }
    }
    None
}

/// The lowest bytes of RAX that `instruction`, which reads it, cannot do
/// without. A copy or a sum may be of more than is used of it later.
fn width_read(instruction: &Instruction) -> Option<u8> {
    use Mnemonic::*;
    let mnemonic = instruction.mnemonic();
    if matches!(mnemonic, Nop | Lea) {
        return None;
    }
    let low = |register: Register| {
        matches!(
            register,
            Register::AL | Register::AX | Register::EAX | Register::RAX
        )
        .then(|| register.size() as u8)
    };
    let in_address = [instruction.memory_base(), instruction.memory_index()];
    if in_address.contains(&Register::RAX) {
        return Some(8);
    }
    let operand = |at: u32| {
        (at < instruction.op_count() && instruction.op_kind(at) == OpKind::Register)
            .then(|| low(instruction.op_register(at)))
            .flatten()
    };
    match mnemonic {
        Cbw => Some(1),
        Cwde => Some(2),
        Cdqe | Cdq => Some(4),
        Cqo => Some(8),
        // Of `test eax, 1` one byte counts.
        Test => match immediate(instruction) {
            Some(bits) => operand(0).map(|size| {
                let bits = bits & (u64::MAX >> (64 - 8 * u32::from(size)));
                (64 - bits.leading_zeros()).div_ceil(8) as u8
            }),
            None => operand(0).or(operand(1)),
        },
        Cmp => operand(0).or(operand(1)),
        Movsx | Movsxd | Movzx | Cvtsi2ss | Cvtsi2sd => operand(1),
        Mov if instruction.op0_kind() == OpKind::Memory && !on_stack(instruction) => operand(1),
        Call | Jmp => operand(0),
        _ => None,
    }
}

/// The bytes of the number in XMM0 that `instruction`, which reads the
/// register, computes with or stores.
fn number_taken(instruction: &Instruction) -> Option<u8> {
    use Mnemonic::*;
    let is_xmm0 = |at: u32| {
        instruction.op_kind(at) == OpKind::Register && instruction.op_register(at) == Register::XMM0
    };
    match instruction.mnemonic() {
        // Eight bytes may be two numbers.
        Movd | Movq => None,
        Movss | Movsd
            if instruction.op0_kind() != OpKind::Memory || on_stack(instruction) || !is_xmm0(1) =>
        {
            None
        }
        Addss | Subss | Mulss | Divss | Minss | Maxss | Comiss | Ucomiss | Addsd | Subsd
        | Mulsd | Divsd | Minsd | Maxsd | Comisd | Ucomisd => scalar_read(instruction),
        _ => scalar_read(instruction).filter(|_| is_xmm0(1)),
    }
}

/// What an instruction puts in the register of an argument, where it can be
/// nothing else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Put {
    Integer,
    Number(u8),
}

fn puts(instruction: &Instruction, register: Register) -> Option<Put> {
    use Mnemonic::*;
    if instruction.op0_kind() != OpKind::Register
        || instruction.op0_register().full_register() != register
    {
        return None;
    }
    if register.is_gpr64() {
        return (instruction.op0_register().size() >= 4
            && matches!(
                instruction.mnemonic(),
                Mov | Movzx
                    | Movsx
                    | Movsxd
                    | Lea
                    | Add
                    | Sub
                    | Xor
                    | And
                    | Or
                    | Shl
                    | Shr
                    | Sar
                    | Neg
                    | Not
                    | Inc
                    | Dec
            )
            || instruction.mnemonic() == Imul && instruction.op_count() > 1)
            .then_some(Put::Integer);
    }
    match instruction.mnemonic() {
        // Eight bytes loaded or moved may be two numbers.
        Movd | Movq | Movsd => None,
        Movss if instruction.op1_kind() != OpKind::Memory => None,
        Xorps | Xorpd | Pxor => None,
        _ => scalar_written(instruction).map(Put::Number),
    }
}

impl ResultUse {
    /// How many bytes of the result a function returns that itself returns
    /// so many bytes in RAX.
    pub(crate) fn returned(&self, bytes: u64) -> u8 {
        self.returned
            .lowest(usize::try_from(bytes).unwrap_or(8))
            .width()
    }

    fn need(&mut self, bytes: Bytes) {
        self.needed = self.needed.max(bytes.width());
    }

    fn may_need(&mut self, bytes: Bytes) {
        self.possible = self.possible.max(bytes.width());
    }

    fn number_of(&mut self, bytes: Option<u8>) {
        self.number = if self.number_read && self.number != bytes {
            None
        } else {
            bytes
        };
        self.number_read = true;
    }

    /// Of two calls the text shows as one: certain is what both show, and
    /// possible what either does.
    fn and(self, other: Self) -> Self {
        Self {
            first: self.first.filter(|_| self.first == other.first),
            first_number: self
                .first_number
                .filter(|_| self.first_number == other.first_number),
            needed: self.needed.max(other.needed),
            possible: self.possible.max(other.possible),
            returned: self.returned.and(other.returned),
            number_read: self.number_read || other.number_read,
            number: match (self.number_read, other.number_read) {
                (true, true) => self.number.filter(|_| self.number == other.number),
                (true, false) => self.number,
                _ => other.number,
            },
            number_returned: self.number_returned || other.number_returned,
        }
    }

    /// Follows `held` over `instruction`, which is no call and does not
    /// leave the function.
    fn step(&mut self, instruction: &Instruction, held: &mut Held) {
        use Mnemonic::*;
        // `nop word [rax+rax+0]` names registers and reads none.
        if matches!(instruction.mnemonic(), Nop | Endbr64) {
            return;
        }
        if instruction.rflags_read() != 0 && held.flags > 0 {
            self.needed = self.needed.max(held.flags);
        }
        self.step_number(instruction, held);
        let mnemonic = instruction.mnemonic();
        // `sbb eax, eax`: 0 or all ones, by the flags alone.
        if mnemonic == Sbb
            && instruction.op1_kind() == OpKind::Register
            && instruction.op0_register() == instruction.op1_register()
            && instruction.op0_register().size() >= 4
        {
            held.registers[instruction.op0_register().full_register().number()] = Bytes::NONE;
            held.flags = 0;
            return;
        }
        let moves = instruction.condition_code() != ConditionCode::None
            && instruction.op_count() == 2
            && instruction.op0_kind() == OpKind::Register;
        let address = [instruction.memory_base(), instruction.memory_index()];
        if mnemonic != Lea {
            for register in address {
                self.need(held.of(register));
            }
        }
        let lower = matches!(
            mnemonic,
            Mov | Movzx
                | Movsx
                | Movsxd
                | Lea
                | Add
                | Sub
                | And
                | Or
                | Xor
                | Shl
                | Shr
                | Sar
                | Not
                | Neg
                | Inc
                | Dec
                | Cdqe
                | Cwde
                | Cbw
                | Cdq
                | Cqo
                | Cmp
                | Test
        ) || mnemonic == Imul && instruction.op_count() > 1
            || moves;
        let high = (0..instruction.op_count()).any(|at| {
            instruction.op_kind(at) == OpKind::Register
                && matches!(
                    instruction.op_register(at),
                    Register::AH | Register::BH | Register::CH | Register::DH
                )
        });
        let shifts = matches!(mnemonic, Shl | Shr | Sar);
        if !lower || high || shifts && immediate(instruction).is_none() {
            return self.step_other(instruction, held);
        }
        let size = match instruction.op0_kind() {
            OpKind::Register => instruction.op0_register().size(),
            _ => instruction.memory_size().size(),
        };
        let rax = held.of(Register::RAX);
        // What stands in the operands it is made of.
        let replaces = matches!(mnemonic, Mov | Movzx | Movsx | Movsxd)
            || mnemonic == Imul && instruction.op_count() == 3;
        let mut source = Bytes::NONE;
        let mut last_size = size;
        for at in u32::from(replaces)..instruction.op_count() {
            if instruction.op_kind(at) == OpKind::Register {
                let register = instruction.op_register(at);
                last_size = register.size();
                source = source.and(held.of(register).lowest(register.size()));
            }
        }
        let value = match mnemonic {
            Mov | Movzx => source,
            Movsx | Movsxd => source.extended(last_size),
            Cbw => rax.extended(1),
            Cwde => rax.extended(2),
            Cdqe => rax.extended(4),
            Cdq => Bytes::made(|_| rax.at(3)),
            Cqo => Bytes::made(|_| rax.at(7)),
            Lea => address
                .into_iter()
                .fold(Bytes::NONE, |all, register| all.and(held.of(register)))
                .carried(),
            _ if forgets(instruction) => Bytes::NONE,
            Shl | Shr | Sar => {
                let bits =
                    immediate(instruction).unwrap_or(0) as usize & if size == 8 { 63 } else { 31 };
                if mnemonic == Shl {
                    source.shifted_up(bits)
                } else {
                    source.shifted_down(bits, size, mnemonic == Sar)
                }
            }
            // A byte an immediate clears or sets has nothing of it left.
            And | Or | Test => match immediate(instruction) {
                Some(bits) => {
                    let gone = if mnemonic == Or { 0xff } else { 0 };
                    Bytes::made(|at| {
                        if (bits >> (at * 8)) & 0xff == gone {
                            0
                        } else {
                            source.at(at)
                        }
                    })
                }
                None => source,
            },
            Xor | Not => source,
            _ if moves => source,
            _ => source.carried(),
        }
        .lowest(match mnemonic {
            Cbw => 2,
            Cwde | Cdq => 4,
            Cdqe | Cqo => 8,
            _ => size,
        });
        if instruction.rflags_modified() != 0 {
            held.flags = value.width();
        }
        if matches!(mnemonic, Cmp | Test) {
            return;
        }
        let into = match mnemonic {
            Cdqe | Cwde | Cbw => Register::RAX,
            Cdq | Cqo => Register::RDX,
            _ if instruction.op0_kind() == OpKind::Register => instruction.op0_register(),
            _ if on_stack(instruction) => return self.may_need(value),
            _ => return self.need(value),
        };
        if !into.full_register().is_gpr64() {
            return self.may_need(value);
        }
        let there = &mut held.registers[into.full_register().number()];
        *there = match mnemonic {
            Cbw => there.with(2, value),
            Cwde | Cdqe | Cdq | Cqo => value,
            _ if size < 4 => there.with(size, value),
            _ => value,
        };
    }

    /// An instruction not known to make its low bytes of low bytes only.
    fn step_other(&mut self, instruction: &Instruction, held: &mut Held) {
        use Mnemonic::*;
        let whole = matches!(instruction.mnemonic(), Cvtsi2ss | Cvtsi2sd | Div | Idiv);
        for register in HELD {
            let there = held.registers[register.number()];
            if there == Bytes::NONE {
                continue;
            }
            let mut factory = iced_x86::InstructionInfoFactory::new();
            let mut written = 0;
            for part in factory.info(instruction).used_registers() {
                if part.register().full_register() != register {
                    continue;
                }
                let size = part.register().size();
                // `div ecx` reads EAX and writes all of RAX.
                let (reads, writes) = match part.access() {
                    OpAccess::Read | OpAccess::CondRead => (true, false),
                    OpAccess::Write | OpAccess::CondWrite => (false, true),
                    OpAccess::ReadWrite | OpAccess::ReadCondWrite => (true, true),
                    OpAccess::None | OpAccess::NoMemAccess => (false, false),
                };
                if reads && !forgets(instruction) {
                    let read = there.lowest(size);
                    if whole {
                        self.need(read);
                    } else {
                        self.may_need(read);
                    }
                }
                if writes {
                    written = written.max(size);
                }
            }
            if written >= 4 {
                held.registers[register.number()] = Bytes::NONE;
            } else if written > 0 {
                held.registers[register.number()] = there.with(written, Bytes::NONE);
            }
        }
        if instruction.rflags_modified() != 0 {
            held.flags = 0;
        }
    }

    fn step_number(&mut self, instruction: &Instruction, held: &mut Held) {
        if held.numbers == 0 {
            return;
        }
        let bit = |register: Register| 1u16 << register.number();
        let operand = |at: u32| {
            (at < instruction.op_count() && instruction.op_kind(at) == OpKind::Register)
                .then(|| instruction.op_register(at))
                .filter(|register| register.is_xmm() && register.number() < 16)
        };
        let target = operand(0);
        let source = operand(1).filter(|&register| held.numbers & bit(register) != 0);
        let held_there = target.is_some_and(|register| held.numbers & bit(register) != 0);
        // `pcmpeqd xmm0, xmm0`: all ones, whatever was there.
        let ones = matches!(
            instruction.mnemonic(),
            Mnemonic::Pcmpeqb | Mnemonic::Pcmpeqw | Mnemonic::Pcmpeqd
        );
        if (forgets(instruction) || ones) && source == target {
            if let Some(target) = target {
                held.numbers &= !bit(target);
            }
            return;
        }
        if signs(instruction) {
            if let (Some(_), Some(target)) = (source, target) {
                held.numbers |= bit(target);
            }
            return;
        }
        if copies(instruction) {
            if let Some(target) = target {
                held.numbers &= !bit(target);
                if source.is_some() {
                    held.numbers |= bit(target);
                }
            }
            return;
        }
        // What `movss xmm0, [m]` and `cvtsi2ss xmm0, eax` keep of their
        // target is the part above the number.
        let replaces = matches!(
            instruction.mnemonic(),
            Mnemonic::Movss
                | Mnemonic::Movsd
                | Mnemonic::Sqrtss
                | Mnemonic::Sqrtsd
                | Mnemonic::Cvtsi2ss
                | Mnemonic::Cvtsi2sd
                | Mnemonic::Cvtss2sd
                | Mnemonic::Cvtsd2ss
        );
        for register in ALL_XMM {
            if held.numbers & (1 << register.number()) == 0 {
                continue;
            }
            let one = used(instruction, register);
            let is_target = target.is_some_and(|target| target.full_register() == register);
            let is_source = source.is_some_and(|source| source.full_register() == register);
            // `movss [m], xmm0` has it as the only operand in a register.
            if one.reads && (is_source || !(is_target && replaces)) {
                self.number_of(scalar_read(instruction));
            }
            if one.writes || is_target && held_there {
                held.numbers &= !(1 << register.number());
            }
        }
    }
}

const ALL_XMM: [Register; 16] = [
    Register::ZMM0,
    Register::ZMM1,
    Register::ZMM2,
    Register::ZMM3,
    Register::ZMM4,
    Register::ZMM5,
    Register::ZMM6,
    Register::ZMM7,
    Register::ZMM8,
    Register::ZMM9,
    Register::ZMM10,
    Register::ZMM11,
    Register::ZMM12,
    Register::ZMM13,
    Register::ZMM14,
    Register::ZMM15,
];

const HELD: [Register; 16] = [
    Register::RAX,
    Register::RCX,
    Register::RDX,
    Register::RBX,
    Register::RSP,
    Register::RBP,
    Register::RSI,
    Register::RDI,
    Register::R8,
    Register::R9,
    Register::R10,
    Register::R11,
    Register::R12,
    Register::R13,
    Register::R14,
    Register::R15,
];

const ALL: [usize; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];

/// The numbers of the registers a call may change, and of those that may
/// pass it an argument, by the convention.
fn convention(win64: bool) -> (&'static [usize], &'static [usize]) {
    if win64 {
        (&[0, 1, 2, 8, 9, 10, 11], &[1, 2, 8, 9])
    } else {
        (&[0, 1, 2, 6, 7, 8, 9, 10, 11], &[7, 6, 2, 1, 8, 9])
    }
}

/// How a register gets what it holds at a call, over all the ways there.
#[derive(Debug, Clone, Copy, Default)]
struct Origin {
    /// An instruction of the function writes it, on some way.
    set: bool,
    /// None does: what a call left there, or the function was called with.
    left: bool,
    received: bool,
    /// The bytes of the number written there, where every way agrees; 0
    /// for a zero.
    number: Option<u8>,
    several: bool,
}

impl Origin {
    fn number_of(&mut self, bytes: Option<u8>) {
        // A zero is one of either width.
        self.number = match (self.several.then_some(self.number), bytes) {
            (None | Some(Some(0)), _) => bytes,
            (Some(number), Some(0)) => number,
            (Some(number), _) => number.filter(|_| number == bytes),
        };
        self.several = true;
    }
}

impl Code {
    /// The calls at `sites`, or every one that may be of `callee`: where
    /// each stands.
    fn calls_of(&self, sites: &[u64], callee: Called) -> Vec<(u64, usize)> {
        let mut out = Vec::new();
        for (&start, block) in &self.blocks {
            for (index, instruction) in block.iter().enumerate() {
                if (sites.is_empty() || sites.contains(&instruction.ip()))
                    && callee.called_by(instruction)
                {
                    out.push((start, index));
                }
            }
        }
        out
    }

    /// What the function does with the result of the calls of `callee` at
    /// `sites`. None where a call is not found, or the code is too large.
    pub(crate) fn result_use(
        &self,
        sites: &[u64],
        callee: Called,
        win64: bool,
    ) -> Option<ResultUse> {
        self.calls_of(sites, callee)
            .into_iter()
            .map(|(start, index)| self.use_after(start, index, sites, win64))
            .reduce(|one, other| Some(one?.and(other?)))?
    }

    /// The code after the call in its block that runs after it for certain,
    /// and whether a return there is this function's own. A call that does
    /// not come back has what follows it in the image read on for its
    /// block: another function, or what only a jump without a known target
    /// reaches.
    fn follows(&self, start: u64, index: usize, sites: &[u64]) -> (&[Instruction], bool) {
        let block = self.blocks.get(&start).map_or(&[][..], Vec::as_slice);
        let known = block
            .get(index)
            .and_then(|call| self.part(call.ip()))
            .filter(|_| self.open.iter().all(|address| sites.contains(address)));
        let Some((first, end)) = known else {
            return (&[], false);
        };
        let rest = &block[index + 1..];
        let inside = rest.partition_point(|instruction| instruction.ip() < end);
        (&rest[..inside], (first..end).contains(&self.entry))
    }

    /// Whether the jump at `index` of the block at `start` is certainly this
    /// function's own.
    fn own_jump(&self, start: u64, index: usize) -> bool {
        let block = self.blocks.get(&start).map_or(&[][..], Vec::as_slice);
        // Straight from the entry nothing but a call leads out.
        start == self.entry && !block.iter().take(index).any(calls)
            || block
                .get(index)
                .and_then(|jump| self.part(jump.ip()))
                .is_some_and(|(first, end)| (first..end).contains(&self.entry))
    }

    fn use_after(&self, start: u64, index: usize, sites: &[u64], win64: bool) -> Option<ResultUse> {
        let (lost, passed) = convention(win64);
        let mut out = ResultUse::default();
        if !calls(self.blocks.get(&start)?.get(index)?) {
            // A jump: the caller gets all of it.
            out.returned = Bytes::RESULT;
            out.number_returned = true;
            out.first = self.own_jump(start, index).then_some(Read::Returned);
            out.first_number = out.first;
            return Some(out);
        }
        let (rest, own) = self.follows(start, index, sites);
        let certain = |read: &Read| own || *read != Read::Returned;
        out.first = first_read(rest, Register::RAX, width_read).filter(certain);
        out.first_number = first_read(rest, Register::ZMM0, number_taken).filter(certain);
        let mut registers = [Bytes::NONE; 16];
        registers[0] = Bytes::RESULT;
        let held = Held {
            registers,
            flags: 0,
            numbers: 1,
        };
        let mut seen = HashSet::new();
        let mut work = vec![(start, index + 1, held)];
        while let Some((at, from, mut held)) = work.pop() {
            if seen.len() > MAX_STATES {
                return None;
            }
            let Some(block) = self.blocks.get(&at) else {
                out.possible = out.possible.max(held.widest(&ALL)).max(held.flags);
                continue;
            };
            let next = self.successors.get(&at).map_or(&[][..], Vec::as_slice);
            let mut ended = false;
            for (place, instruction) in block.iter().enumerate().skip(from) {
                if !held.anywhere() {
                    ended = true;
                    break;
                }
                let flow = instruction.flow_control();
                let jumps = matches!(
                    flow,
                    FlowControl::UnconditionalBranch | FlowControl::IndirectBranch
                );
                if calls(instruction) || jumps && next.is_empty() && place + 1 == block.len() {
                    for register in [
                        instruction.memory_base(),
                        instruction.memory_index(),
                        if instruction.op0_kind() == OpKind::Register {
                            instruction.op0_register()
                        } else {
                            Register::None
                        },
                    ] {
                        out.need(held.of(register));
                    }
                    out.possible = out.possible.max(held.widest(passed));
                    for &register in lost {
                        held.registers[register] = Bytes::NONE;
                    }
                    held.flags = 0;
                    // The Microsoft x64 convention keeps XMM6 and up.
                    held.numbers &= if win64 { !0x3f } else { 0 };
                    if jumps {
                        ended = true;
                        break;
                    }
                    continue;
                }
                if flow == FlowControl::Return {
                    out.returned = out.returned.and(held.registers[0]);
                    out.number_returned |= held.numbers & 1 != 0;
                    ended = true;
                    break;
                }
                if flow == FlowControl::IndirectBranch && self.open.contains(&instruction.ip()) {
                    out.possible = out.possible.max(held.widest(&ALL)).max(held.flags);
                }
                out.step(instruction, &mut held);
            }
            if !ended {
                for &next in next {
                    if seen.insert((next, held)) {
                        work.push((next, 0, held));
                    }
                }
            }
        }
        Some(out)
    }

    /// Whether the calls of `callee` at `sites` find their arguments where
    /// the prototype has its parameters: `taken` names the register of each
    /// one in a register, with the bytes of a `float` or `double`.
    /// `received` says whether the function shown has a parameter in a
    /// register, by the bytes of the number it is, or 0.
    pub(crate) fn arguments_placed(
        &self,
        sites: &[u64],
        callee: Called,
        taken: &[(usize, &str, Option<u8>)],
        win64: bool,
        received: &dyn Fn(&str) -> Option<u8>,
    ) -> Placed {
        let calls = self.calls_of(sites, callee);
        let mut out = None;
        for (start, index) in calls {
            let one = self.placed_at((start, index), sites, taken, win64, received);
            if *out.get_or_insert(one) != one {
                return Placed::Unknown;
            }
        }
        out.unwrap_or(Placed::Unknown)
    }

    fn placed_at(
        &self,
        (start, index): (u64, usize),
        sites: &[u64],
        taken: &[(usize, &str, Option<u8>)],
        win64: bool,
        received: &dyn Fn(&str) -> Option<u8>,
    ) -> Placed {
        let (integers, numbers) = if win64 {
            (&WIN64[..], 4)
        } else {
            (&SYSV[..], 8)
        };
        let is_number = |name: &str| name.starts_with("xmm");
        let mut unknown = None;
        let mut missing = false;
        let given = |register: Register| {
            let name = format!("xmm{}", register.number());
            received(&name).filter(|bytes| *bytes != 0)
        };
        // A register written for nothing but the call, whose own operand
        // reads the one with the table.
        let call = self.blocks.get(&start).and_then(|block| block.get(index));
        let put = |name: &str| {
            argument(name).is_some_and(|register| {
                call.is_some_and(|call| !used(call, register).reads)
                    && self.put_there(register, start, index, true).is_some()
            })
        };
        for &(parameter, name, bytes) in taken {
            let Some((register, origin)) = argument(name).and_then(|register| {
                Some((
                    register,
                    self.origin(register, start, index, sites, &given)?,
                ))
            }) else {
                return Placed::Unknown;
            };
            if origin.set {
                let Some(bytes) = bytes else {
                    continue;
                };
                match self.put_there(register, start, index, false) {
                    Some(Put::Number(given)) if given != bytes => {
                        return Placed::OtherNumber(parameter, given);
                    }
                    _ if matches!(origin.number, Some(given) if given == 0 || given == bytes) => {}
                    _ => unknown = unknown.or(Some(parameter)),
                }
                continue;
            }
            let own = origin.received.then(|| received(name)).flatten();
            if let (Some(bytes), Some(given)) = (bytes, own)
                && given != 0
                && given != bytes
            {
                unknown = unknown.or(Some(parameter));
                continue;
            }
            let other = |name: &str| taken.iter().all(|(_, taken, _)| *taken != name);
            let elsewhere = if win64 {
                let position = integers
                    .iter()
                    .position(|one| *one == name)
                    .or_else(|| name.strip_prefix("xmm")?.parse().ok());
                position.is_some_and(|at| {
                    if is_number(name) {
                        integers.get(at).is_some_and(|name| put(name))
                    } else {
                        put(&format!("xmm{at}"))
                    }
                })
            } else if own.is_some() {
                false
            } else if is_number(name) {
                integers.iter().any(|name| other(name) && put(name))
            } else {
                (0..numbers).any(|at| {
                    let name = format!("xmm{at}");
                    other(&name) && put(&name)
                })
            };
            if elsewhere {
                return Placed::OtherKind;
            }
            missing |= own.is_none();
        }
        if missing {
            return Placed::Missing;
        }
        unknown.map_or(Placed::Agrees, Placed::AnyNumber)
    }

    /// What the last instruction to write `register` before instruction
    /// `index` of the block at `start` puts there, in that block and after
    /// any other call. With `alone`, nothing before the call reads it: it is
    /// there for the call.
    fn put_there(&self, register: Register, start: u64, index: usize, alone: bool) -> Option<Put> {
        let mut register = register;
        let mut alone = alone;
        for instruction in self.blocks.get(&start)?.get(..index)?.iter().rev() {
            if calls(instruction) {
                return None;
            }
            let one = used(instruction, register);
            if one.writes {
                if register.is_zmm() && copies(instruction) {
                    register = instruction.op1_register().full_register();
                    alone = false;
                    continue;
                }
                return puts(instruction, register);
            }
            if one.reads && alone {
                return None;
            }
        }
        None
    }

    /// How `register` gets what it holds before instruction `index` of the
    /// block at `start`; `given`: the bytes of the number the function shown
    /// has as a parameter in an XMM register.
    fn origin(
        &self,
        register: Register,
        start: u64,
        index: usize,
        sites: &[u64],
        given: &dyn Fn(Register) -> Option<u8>,
    ) -> Option<Origin> {
        let mut out = Origin::default();
        let mut seen = HashSet::new();
        // With each place whether it is a copy that is followed: only its
        // number is of interest.
        let mut work = vec![(start, index, register, false)];
        while let Some((at, end, register, copy)) = work.pop() {
            let block = self.blocks.get(&at)?;
            let last = block
                .get(..end)?
                .iter()
                .enumerate()
                .rev()
                .find(|(_, one)| calls(one) || used(one, register).writes);
            if let Some((place, instruction)) = last {
                if calls(instruction) {
                    // XMM0 may hold its result; one it preserves goes on.
                    if copy && register.number() >= 6 {
                        if seen.insert((at, place, register, copy)) {
                            work.push((at, place, register, copy));
                        }
                    } else if copy || register == Register::ZMM0 {
                        out.number_of(None);
                        out.set |= !copy;
                    } else {
                        out.left = true;
                    }
                    continue;
                }
                out.set |= !copy;
                if !register.is_zmm() {
                    continue;
                }
                if signs(instruction) {
                    if seen.insert((at, place, register, true)) {
                        work.push((at, place, register, true));
                    }
                } else if copies(instruction) {
                    let from = instruction.op1_register().full_register();
                    if seen.insert((at, place, from, true)) {
                        work.push((at, place, from, true));
                    }
                } else {
                    out.number_of(scalar_written(instruction));
                }
                continue;
            }
            let before = self.before.get(&at).map_or(&[][..], Vec::as_slice);
            // A jump nothing says where it goes may come here too, though
            // not to where the function starts.
            if !(at == self.entry && before.is_empty())
                && !self.open.iter().all(|address| sites.contains(address))
            {
                return None;
            }
            if at == self.entry {
                if copy {
                    out.number_of(given(register));
                } else {
                    out.left = true;
                    out.received = true;
                }
            } else if before.is_empty() {
                return None;
            }
            for &previous in before {
                let length = self.blocks.get(&previous)?.len();
                if seen.insert((previous, length, register, copy)) {
                    work.push((previous, length, register, copy));
                }
            }
        }
        Some(out)
    }
}

const WIN64: [&str; 4] = ["rcx", "rdx", "r8", "r9"];
const SYSV: [&str; 6] = ["rdi", "rsi", "rdx", "rcx", "r8", "r9"];

#[cfg(test)]
#[path = "call_agreement_tests.rs"]
mod tests;
