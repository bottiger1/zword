//! Whether an expression of the text is what the instructions compute.
//!
//! Both are computed for the same made-up values of what neither says: the
//! registers at the entry, the results of calls, joins, and memory. Where
//! every one of several rounds ends with the same number, the two are the
//! same; an instruction or a piece of the text that is not understood ends
//! the proof, and nothing is known.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use iced_x86::{ConditionCode, FlowControl, Instruction, Mnemonic, OpKind, Register};

use super::{FLAGS, Flow, Origin, RAX, Value, XMM0, index};
use crate::decompile::tokens::{EntityRef, Token, TokenKind};

const RSP: usize = 4;

/// How often both sides are computed.
pub(super) const ROUNDS: u64 = 16;
/// The first of them have small numbers.
const SMALL: u64 = 6;
/// Instructions one behind the other that are followed.
const DEPTH: usize = 200;

/// A number that depends on all of `parts` and on nothing else.
fn noise(parts: &[u64]) -> u64 {
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    for part in parts {
        state = (state ^ part).wrapping_mul(0xff51_afd7_ed55_8ccd);
        state = (state ^ state >> 32).wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        state ^= state >> 29;
    }
    state
}

/// The low `bytes` of `value`.
fn low(value: u64, bytes: u32) -> u64 {
    match bytes {
        8.. => value,
        _ => value & ((1u64 << (8 * bytes)) - 1),
    }
}

/// The low `bytes` of `value` with their sign.
fn signed(value: u64, bytes: u32) -> u64 {
    match bytes {
        8.. => value,
        _ => {
            let shift = 64 - 8 * bytes;
            ((value << shift) as i64 >> shift) as u64
        }
    }
}

/// What two computations of floats have in common: what they do, to what.
fn float(operation: u64, bytes: u32, one: u64, two: u64) -> u64 {
    let (one, two) = (low(one, bytes), low(two, bytes));
    let (one, two) = match operation {
        ADD | TIMES => (one.min(two), one.max(two)),
        _ => (one, two),
    };
    low(noise(&[operation, u64::from(bytes), one, two]), bytes)
}

const ADD: u64 = 1;
const LESS: u64 = 2;
const TIMES: u64 = 3;
const OVER: u64 = 4;
const FROM_INTEGER: u64 = 5;
const TO_INTEGER: u64 = 6;
const TO_FLOAT: u64 = 7;

/// One round's values of what the instructions of a function compute.
pub(super) struct Machine<'a> {
    flow: &'a Flow,
    round: u64,
    known: RefCell<HashMap<Value, u64>>,
    /// The bytes read at an address, and whether as a float.
    loads: RefCell<BTreeMap<u64, BTreeSet<(u32, bool)>>>,
}

impl<'a> Machine<'a> {
    pub fn new(flow: &'a Flow, round: u64) -> Self {
        Self {
            flow,
            round,
            known: RefCell::default(),
            loads: RefCell::default(),
        }
    }

    /// The number `value` is in this round. What no known instruction makes
    /// has one of its own.
    pub fn value(&self, value: Value) -> u64 {
        self.value_at(value, 0)
    }

    fn value_at(&self, value: Value, depth: usize) -> u64 {
        if let Some(known) = self.known.borrow().get(&value) {
            return *known;
        }
        let computed = match self.flow.values[value as usize] {
            Origin::Set(at, register) if depth < DEPTH => self.step(at, register, depth + 1),
            _ => None,
        };
        let number = computed.unwrap_or_else(|| {
            let any = noise(&[self.round, u64::from(value)]);
            // Small numbers in some rounds, for tests such as `n == 5`.
            let any = if self.round < SMALL { any % 8 + 1 } else { any };
            low(any, self.flow.bytes(value))
        });
        self.known.borrow_mut().insert(value, number);
        number
    }

    fn held(&self, at: usize, register: Register, depth: usize) -> Option<u64> {
        if matches!(
            register,
            Register::AH | Register::BH | Register::CH | Register::DH
        ) {
            return None;
        }
        let value = self.flow.before[at].as_ref()?[index(register)?];
        let number = self.value_at(value, depth);
        Some(low(number, register.size().min(8) as u32))
    }

    fn address(&self, at: usize, depth: usize) -> Option<u64> {
        let instruction = &self.flow.code[at];
        if matches!(instruction.segment_prefix(), Register::FS | Register::GS) {
            return None;
        }
        let mut address = instruction.memory_displacement64();
        if instruction.is_ip_rel_memory_operand() {
            return Some(address);
        }
        if instruction.memory_base() != Register::None {
            address = address.wrapping_add(self.held(at, instruction.memory_base(), depth)?);
        }
        if instruction.memory_index() != Register::None {
            let index = self.held(at, instruction.memory_index(), depth)?;
            let scale = u64::from(instruction.memory_index_scale());
            address = address.wrapping_add(index.wrapping_mul(scale));
        }
        Some(address)
    }

    /// The `bytes` of memory at `address`: of each byte its own.
    fn memory(&self, address: u64, bytes: u32) -> u64 {
        (0..u64::from(bytes)).fold(0, |all, byte| {
            let one = noise(&[self.round, 0x006d_656d, address.wrapping_add(byte)]) & 0xff;
            let one = match byte {
                _ if self.round >= SMALL => one,
                0 => one % 8 + 1,
                _ => 0,
            };
            all | one << (8 * byte)
        })
    }

    fn operand(&self, at: usize, operand: u32, bytes: u32, depth: usize) -> Option<u64> {
        let instruction = &self.flow.code[at];
        match instruction.op_kind(operand) {
            OpKind::Register => self.held(at, instruction.op_register(operand), depth),
            OpKind::Memory => {
                let read = instruction.memory_size().size() as u32;
                (read <= 8).then_some(())?;
                let address = self.address(at, depth)?;
                let is_float = instruction.op0_register().is_vector_register();
                (self.loads.borrow_mut().entry(address).or_default()).insert((read, is_float));
                Some(self.memory(address, read))
            }
            _ => Some(low(instruction.immediate(operand), bytes)),
        }
    }

    /// What the instruction at `at` leaves in `register`.
    fn step(&self, at: usize, register: usize, depth: usize) -> Option<u64> {
        use Mnemonic as M;
        let instruction = &self.flow.code[at];
        let mnemonic = instruction.mnemonic();
        if register == RSP && matches!(mnemonic, M::Push | M::Pop) {
            let stack = self.value_at(self.flow.before[at].as_ref()?[RSP], depth);
            return Some(match mnemonic {
                M::Push => stack.wrapping_sub(8),
                _ => stack.wrapping_add(8),
            });
        }
        if self.flow.calls(at) || register == FLAGS || instruction.op_count() == 0 {
            return self.divided(at, register, depth);
        }
        if index(instruction.op0_register()) != Some(register)
            || instruction.op0_kind() != OpKind::Register
            || instruction.op_count() == 1
                && matches!(mnemonic, M::Mul | M::Imul | M::Div | M::Idiv)
        {
            return self.divided(at, register, depth);
        }
        if instruction.op0_register().is_vector_register() {
            return self.vector(at, depth);
        }
        let bytes = instruction.op0_register().size() as u32;
        let one = || self.held(at, instruction.op0_register(), depth);
        let two = || self.operand(at, 1, bytes, depth);
        let bits = 8 * bytes;
        let count = || Some(two()? as u32 & if bytes == 8 { 63 } else { 31 });
        let itself = instruction.op_count() == 2
            && instruction.op1_kind() == OpKind::Register
            && instruction.op0_register() == instruction.op1_register();
        let result = match mnemonic {
            M::Mov => two()?,
            M::Movzx => two()?,
            M::Movsx | M::Movsxd => {
                let from = match instruction.op1_kind() {
                    OpKind::Register => instruction.op1_register().size() as u32,
                    _ => instruction.memory_size().size() as u32,
                };
                signed(two()?, from)
            }
            M::Lea => self.address(at, depth)?,
            M::Xor | M::Sub if itself => 0,
            M::Add => one()?.wrapping_add(two()?),
            M::Sub => one()?.wrapping_sub(two()?),
            M::Inc => one()?.wrapping_add(1),
            M::Dec => one()?.wrapping_sub(1),
            M::Neg => one()?.wrapping_neg(),
            M::Not => !one()?,
            M::And => one()? & two()?,
            M::Or => one()? | two()?,
            M::Xor => one()? ^ two()?,
            M::Shl | M::Sal => one()?.wrapping_shl(count()?),
            M::Shr => one()?.wrapping_shr(count()?),
            M::Sar => (signed(one()?, bytes) as i64).wrapping_shr(count()?) as u64,
            M::Rol | M::Ror if bytes >= 4 => {
                let (value, count) = (one()?, count()? % bits);
                let left = if mnemonic == M::Rol {
                    count
                } else {
                    (bits - count) % bits
                };
                match left {
                    0 => value,
                    _ => value << left | value >> (bits - left),
                }
            }
            M::Imul => {
                let (one, two) = match instruction.op_count() {
                    2 => (one()?, two()?),
                    _ => (two()?, self.operand(at, 2, bytes, depth)?),
                };
                one.wrapping_mul(two)
            }
            M::Movd | M::Movq => two()?,
            M::Cvttss2si | M::Cvttsd2si => {
                let from = if mnemonic == M::Cvttss2si { 4 } else { 8 };
                float(TO_INTEGER, from, two()?, 0)
            }
            _ if instruction.condition_code() != ConditionCode::None && bytes == 1 => {
                u64::from(self.condition(at, instruction.condition_code(), depth)?)
            }
            _ => return None,
        };
        Some(match bytes {
            4 | 8 => low(result, bytes),
            // The rest of the register stays.
            _ => {
                let old = self.flow.before[at].as_ref()?[register];
                let old = self.value_at(old, depth);
                old & !low(u64::MAX, bytes) | low(result, bytes)
            }
        })
    }

    /// The products and quotients that go to RAX and RDX, and the signs
    /// put there for them.
    fn divided(&self, at: usize, register: usize, depth: usize) -> Option<u64> {
        use Mnemonic as M;
        let instruction = &self.flow.code[at];
        let state = self.flow.before[at].as_ref()?;
        let held = |register: usize| self.value_at(state[register], depth);
        let mnemonic = instruction.mnemonic();
        match (mnemonic, register) {
            (M::Cdqe, RAX) => return Some(signed(held(RAX), 4)),
            (M::Cdq, 2) => return Some(low((signed(held(RAX), 4) as i64 >> 63) as u64, 4)),
            (M::Cqo, 2) => return Some((held(RAX) as i64 >> 63) as u64),
            _ => {}
        }
        if instruction.op_count() != 1 || !matches!(register, RAX | 2) {
            return None;
        }
        let bytes = match instruction.op0_kind() {
            OpKind::Register => instruction.op0_register().size() as u32,
            OpKind::Memory => instruction.memory_size().size() as u32,
            _ => return None,
        };
        if !matches!(bytes, 4 | 8) {
            return None;
        }
        let bits = 8 * bytes;
        let by = self.operand(at, 0, bytes, depth)?;
        let (rax, rdx) = (low(held(RAX), bytes), low(held(2), bytes));
        let (first, second) = match mnemonic {
            M::Mul => {
                let all = u128::from(rax) * u128::from(by);
                (all as u64, (all >> bits) as u64)
            }
            M::Imul => {
                let sign = |value| i128::from(signed(value, bytes) as i64);
                let all = sign(rax) * sign(by);
                (all as u64, (all >> bits) as u64)
            }
            M::Div if rdx == 0 => (rax.checked_div(by)?, rax.checked_rem(by)?),
            M::Idiv if signed(rdx, bytes) == (signed(rax, bytes) as i64 >> 63) as u64 => {
                let (rax, by) = (signed(rax, bytes) as i64, signed(by, bytes) as i64);
                (rax.checked_div(by)? as u64, rax.checked_rem(by)? as u64)
            }
            _ => return None,
        };
        Some(low(if register == RAX { first } else { second }, bytes))
    }

    fn vector(&self, at: usize, depth: usize) -> Option<u64> {
        use Mnemonic as M;
        let instruction = &self.flow.code[at];
        let one = || self.held(at, instruction.op0_register(), depth);
        let two = || self.operand(at, 1, 8, depth);
        let itself = instruction.op_count() == 2
            && instruction.op1_kind() == OpKind::Register
            && instruction.op0_register() == instruction.op1_register();
        let of = |operation, bytes| Some(float(operation, bytes, one()?, two()?));
        match instruction.mnemonic() {
            M::Xorps | M::Xorpd | M::Pxor if itself => Some(0),
            M::Movss | M::Movsd if instruction.op1_kind() == OpKind::Memory => two(),
            M::Movd => Some(low(two()?, 4)),
            M::Movq => two(),
            M::Addss => of(ADD, 4),
            M::Addsd => of(ADD, 8),
            M::Subss => of(LESS, 4),
            M::Subsd => of(LESS, 8),
            M::Mulss => of(TIMES, 4),
            M::Mulsd => of(TIMES, 8),
            M::Divss => of(OVER, 4),
            M::Divsd => of(OVER, 8),
            M::Cvtss2sd => Some(float(TO_FLOAT, 8, low(two()?, 4), 0)),
            M::Cvtsd2ss => Some(float(TO_FLOAT, 4, two()?, 0)),
            M::Cvtsi2ss | M::Cvtsi2sd => {
                let bytes = match instruction.op1_kind() {
                    OpKind::Register => instruction.op1_register().size() as u32,
                    _ => instruction.memory_size().size() as u32,
                };
                let to = if instruction.mnemonic() == M::Cvtsi2ss {
                    4
                } else {
                    8
                };
                Some(from_integer(to, signed(two()?, bytes)))
            }
            _ => None,
        }
    }

    /// Whether `code` holds after what set the flags the instruction reads.
    fn condition(&self, at: usize, code: ConditionCode, depth: usize) -> Option<bool> {
        use ConditionCode as C;
        use Mnemonic as M;
        let flags = self.flow.before[at].as_ref()?[FLAGS];
        let Origin::Set(set, _) = self.flow.values[flags as usize] else {
            return None;
        };
        let instruction = &self.flow.code[set];
        let bytes = match instruction.op0_kind() {
            OpKind::Register if instruction.op0_register().is_gpr() => {
                instruction.op0_register().size() as u32
            }
            OpKind::Memory => instruction.memory_size().size() as u32,
            _ => return None,
        };
        let one = self.operand(set, 0, bytes, depth)?;
        let two = self.operand(set, 1, bytes, depth)?;
        let (one, two) = match instruction.mnemonic() {
            M::Cmp | M::Sub => (one, two),
            M::Test | M::And => (one & two, 0),
            M::Or => (one | two, 0),
            M::Xor => (one ^ two, 0),
            _ => return None,
        };
        let (minus, less) = (
            signed(one.wrapping_sub(two), bytes) as i64,
            (signed(one, bytes) as i64) < signed(two, bytes) as i64,
        );
        Some(match code {
            C::e => one == two,
            C::ne => one != two,
            C::b => one < two,
            C::ae => one >= two,
            C::be => one <= two,
            C::a => one > two,
            C::l => less,
            C::ge => !less,
            C::le => less || one == two,
            C::g => !less && one != two,
            C::s => minus < 0,
            C::ns => minus >= 0,
            _ => return None,
        })
    }
}

fn from_integer(to: u32, value: u64) -> u64 {
    match value {
        0 => 0,
        _ => low(noise(&[FROM_INTEGER, u64::from(to), value]), to),
    }
}

impl Flow {
    /// How many low bytes of its register `value` may use; the others are
    /// zero.
    pub(super) fn bytes(&self, value: Value) -> u32 {
        let mut pending = vec![value];
        let mut seen = BTreeSet::from([value]);
        let mut most = 1;
        while let Some(next) = pending.pop() {
            most = most.max(match self.values[next as usize] {
                Origin::Join(..) => {
                    let inputs = self.inputs.get(&next).into_iter().flatten().copied();
                    pending.extend(inputs.filter(|input| seen.insert(*input)));
                    1
                }
                Origin::Set(at, _) if !self.calls(at) => made_bytes(&self.code[at]),
                _ => 8,
            });
        }
        most
    }
}

/// The bytes of its register an instruction sets to more than zero.
fn made_bytes(instruction: &Instruction) -> u32 {
    let register = instruction.op0_register();
    if instruction.op0_kind() != OpKind::Register
        || !register.is_gpr()
        || instruction.flow_control() != FlowControl::Next
        || instruction.op_count() < 2 && instruction.mnemonic() != Mnemonic::Neg
    {
        return 8;
    }
    if instruction.mnemonic() == Mnemonic::Movzx {
        return match instruction.op1_kind() {
            OpKind::Register => instruction.op1_register().size() as u32,
            _ => instruction.memory_size().size() as u32,
        };
    }
    match register.size() {
        4 => 4,
        _ => 8,
    }
}

/// The type of an expression, as far as it says what C does with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Type {
    Bool,
    Integer(u32, bool),
    Float(u32),
    Pointer(Box<Type>),
    /// Of no known size.
    Struct,
}

impl Type {
    /// The type `text` spells.
    pub fn read(text: &str) -> Option<Self> {
        let text = text.trim();
        if let Some(to) = text.strip_suffix('*') {
            return Some(Self::Pointer(Box::new(Self::read(to)?)));
        }
        let words: Vec<&str> = (text.split_whitespace())
            .filter(|word| !matches!(*word, "const" | "volatile"))
            .collect();
        Some(match words[..] {
            ["bool"] => Self::Bool,
            ["char" | "int8_t"] => Self::Integer(1, true),
            ["uint8_t"] | ["unsigned", "char"] => Self::Integer(1, false),
            ["int16_t" | "short"] => Self::Integer(2, true),
            ["uint16_t"] | ["unsigned", "short"] => Self::Integer(2, false),
            ["int32_t" | "int"] => Self::Integer(4, true),
            ["uint32_t" | "unsigned"] | ["unsigned", "int"] => Self::Integer(4, false),
            ["int64_t"] | ["long", "long"] => Self::Integer(8, true),
            ["uint64_t"] | ["unsigned", "long", "long"] => Self::Integer(8, false),
            ["float"] => Self::Float(4),
            ["double"] => Self::Float(8),
            ["BYTE"] => Self::Integer(1, false),
            ["WORD"] => Self::Integer(2, false),
            ["BOOL"] => Self::Integer(4, true),
            ["DWORD" | "UINT"] => Self::Integer(4, false),
            ["SIZE_T" | "SOCKET"] => Self::Integer(8, false),
            ["HANDLE" | "HMODULE" | "PVOID" | "LPVOID"] => Self::Pointer(Box::new(Self::Struct)),
            ["void"] | ["struct", _] => Self::Struct,
            _ => return None,
        })
    }

    pub fn size(&self) -> Option<u32> {
        match self {
            Self::Bool => Some(1),
            Self::Integer(bytes, _) | Self::Float(bytes) => Some(*bytes),
            Self::Pointer(_) => Some(8),
            Self::Struct => None,
        }
    }
}

/// A number and its type; integers are extended to 64 bits by their sign.
type Typed = (u64, Type);

enum Item {
    Number(Typed),
    /// Memory at an address, of no type where only the code says how much of
    /// it is read.
    Place(u64, Option<Type>),
}

/// What the text of an expression says, computed with the numbers `machine`
/// has for what it names.
pub(super) struct Text<'a> {
    pub machine: &'a Machine<'a>,
    pub flow: &'a Flow,
    pub line: &'a str,
    pub tokens: &'a [&'a Token],
    /// The instructions the expression comes from.
    pub members: &'a BTreeSet<usize>,
    /// What they read and leave in registers.
    pub near: &'a BTreeSet<Value>,
    /// The value and type of a variable or parameter.
    pub names: &'a dyn Fn(&str) -> Option<(Value, Type)>,
    /// Whether what is loaded by no type has a sign.
    pub signs: bool,
    /// Whether a call returns a float, and of how many bytes.
    pub returns: Option<u32>,
    pub at: usize,
    pub end: usize,
}

impl Text<'_> {
    /// The number the whole expression gives a variable of type `to`.
    pub fn assigned(&mut self, to: &Type) -> Option<u64> {
        let item = self.binary(0)?;
        self.skip()?;
        if self.at != self.end {
            return None;
        }
        let typed = self.read(item)?;
        Some(convert(typed, to)?.0)
    }

    /// Goes on to what is no blank and no comment.
    fn skip(&mut self) -> Option<()> {
        loop {
            let rest = self.line.get(self.at..self.end)?;
            let blank = rest.len() - rest.trim_start().len();
            self.at += blank;
            if !rest[blank..].starts_with("/*") {
                return Some(());
            }
            self.at += rest[blank..].find("*/")? + 2;
        }
    }

    fn rest(&mut self) -> Option<&str> {
        self.skip()?;
        self.line.get(self.at..self.end)
    }

    fn take(&mut self, what: &str) -> Option<bool> {
        let found = self.rest()?.starts_with(what);
        if found {
            self.at += what.len();
        }
        Some(found)
    }

    fn word(&mut self) -> Option<&str> {
        self.skip()?;
        let rest = self.line.get(self.at..self.end)?;
        let length = (rest.bytes())
            .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
            .count();
        self.at += length;
        (length > 0).then_some(&rest[..length])
    }

    /// The bracket that closes the one `at` stands behind.
    fn close(&self) -> Option<usize> {
        let mut depth = 0usize;
        let mut quote = None;
        let mut escaped = false;
        for (at, byte) in self.line.get(self.at..self.end)?.bytes().enumerate() {
            if let Some(open) = quote {
                if !escaped && byte == open {
                    quote = None;
                }
                escaped = !escaped && byte == b'\\';
                continue;
            }
            match byte {
                b'"' | b'\'' => quote = Some(byte),
                b'(' | b'[' => depth += 1,
                b')' | b']' if depth == 0 => return Some(self.at + at),
                b')' | b']' => depth -= 1,
                _ => {}
            }
        }
        None
    }

    fn read(&self, item: Item) -> Option<Typed> {
        let (address, ty) = match item {
            Item::Number(typed) => return Some(typed),
            Item::Place(address, ty) => (address, ty),
        };
        let ty = match ty {
            Some(ty) => ty,
            None => {
                let loads = self.machine.loads.borrow();
                let read = loads.get(&address)?;
                let (&(bytes, is_float), 1) = (read.first()?, read.len()) else {
                    return None;
                };
                match is_float {
                    true => Type::Float(bytes),
                    false => Type::Integer(bytes, self.signs),
                }
            }
        };
        let bits = self.machine.memory(address, ty.size()?);
        Some((extended(bits, &ty), ty))
    }

    fn binary(&mut self, least: u32) -> Option<Item> {
        let mut left = self.unary()?;
        loop {
            const OPERATORS: [(&str, u32); 18] = [
                ("<<", 8),
                (">>", 8),
                ("<=", 7),
                (">=", 7),
                ("==", 6),
                ("!=", 6),
                ("&&", 0),
                ("||", 0),
                ("*", 10),
                ("/", 10),
                ("%", 10),
                ("+", 9),
                ("-", 9),
                ("<", 7),
                (">", 7),
                ("&", 5),
                ("^", 4),
                ("|", 3),
            ];
            let rest = self.rest()?;
            if rest.is_empty() || rest.starts_with([')', ']', ',']) {
                return Some(left);
            }
            let (operator, binds) =
                *(OPERATORS.iter()).find(|(operator, _)| rest.starts_with(operator))?;
            // `&&` and `||` are no part of what one place computes.
            if binds == 0 || rest[operator.len()..].starts_with('=') {
                return None;
            }
            if binds <= least {
                return Some(left);
            }
            self.at += operator.len();
            let one = self.read(left)?;
            let right = self.binary(binds)?;
            let two = self.read(right)?;
            left = Item::Number(applied(operator, one, two)?);
        }
    }

    fn unary(&mut self) -> Option<Item> {
        let rest = self.rest()?;
        let first = rest.bytes().next()?;
        if first == b'(' {
            // A cast or brackets.
            self.at += 1;
            let close = self.close()?;
            if let Some(to) = Type::read(&self.line[self.at..close]) {
                self.at = close + 1;
                let of = self.unary()?;
                let of = self.read(of)?;
                return Some(Item::Number(convert(of, &to)?));
            }
            self.at -= 1;
            return self.primary();
        }
        if !b"*&-~!".contains(&first) {
            return self.primary();
        }
        self.at += 1;
        let of = self.unary()?;
        if first == b'&' {
            let Item::Place(address, ty) = of else {
                return None;
            };
            let to = Box::new(ty.unwrap_or(Type::Struct));
            return Some(Item::Number((address, Type::Pointer(to))));
        }
        let (number, ty) = self.read(of)?;
        if first == b'*' {
            let Type::Pointer(to) = ty else {
                return None;
            };
            return Some(Item::Place(
                number,
                Some(*to).filter(|to| *to != Type::Struct),
            ));
        }
        if first == b'!' {
            matches!(ty, Type::Bool | Type::Integer(..) | Type::Pointer(_)).then_some(())?;
            return Some(Item::Number((
                u64::from(number == 0),
                Type::Integer(4, true),
            )));
        }
        let (number, ty) = promoted((number, ty))?;
        let result = if first == b'-' {
            number.wrapping_neg()
        } else {
            !number
        };
        Some(Item::Number((extended(result, &ty), ty)))
    }

    fn primary(&mut self) -> Option<Item> {
        let start = {
            self.skip()?;
            self.at
        };
        let first = self.rest()?.bytes().next()?;
        let mut item = if first == b'(' {
            self.at += 1;
            let close = self.close()?;
            if self.line[close + 1..self.end].trim_start().starts_with('(') {
                // A call through a pointer, whatever that is.
                self.at = close + 1;
                self.skip()?;
                return self.called();
            }
            let end = std::mem::replace(&mut self.end, close);
            let inside = self.binary(0)?;
            self.skip()?;
            (self.at == close).then_some(())?;
            self.end = end;
            self.at = close + 1;
            inside
        } else if first.is_ascii_digit() {
            Item::Number(self.literal()?)
        } else {
            let word = self.word()?.to_owned();
            if self.rest()?.starts_with('(') {
                // Its arguments are the call's; an intrinsic is none.
                let token = (self.tokens.iter()).find(|token| token.start as usize == start)?;
                matches!(token.kind, TokenKind::Function | TokenKind::Import).then_some(())?;
                return self.called();
            }
            match &word[..] {
                "true" | "false" => {
                    Item::Number((u64::from(word == "true"), Type::Integer(4, true)))
                }
                _ => self.named(&word, start)?,
            }
        };
        loop {
            let rest = self.rest()?;
            if rest.starts_with('(') {
                return self.called();
            }
            if self.take("[")? {
                let close = self.close()?;
                let end = std::mem::replace(&mut self.end, close);
                let index = self.binary(0)?;
                let index = self.read(index)?;
                self.skip()?;
                (self.at == close).then_some(())?;
                self.end = end;
                self.at = close + 1;
                let of = self.read(item)?;
                let (address, Type::Pointer(to)) = applied("+", of, index)? else {
                    return None;
                };
                item = Item::Place(address, Some(*to));
            } else if self.take("->")? {
                let (address, ty) = self.read(item)?;
                matches!(ty, Type::Pointer(_) | Type::Integer(8, _)).then_some(())?;
                item = Item::Place(address.wrapping_add(self.field()?), None);
            } else if rest_is_member(self.rest()?) {
                self.at += 1;
                let Item::Place(address, _) = item else {
                    return None;
                };
                item = Item::Place(address.wrapping_add(self.field()?), None);
            } else {
                return Some(item);
            }
        }
    }

    /// The offset `field_1c` says.
    fn field(&mut self) -> Option<u64> {
        u64::from_str_radix(self.word()?.strip_prefix("field_")?, 16).ok()
    }

    fn called(&mut self) -> Option<Item> {
        self.at += 1;
        self.at = self.close()? + 1;
        let result = if self.returns.is_some() { XMM0 } else { RAX };
        let of_call = |value: &&Value| {
            matches!(self.flow.values[**value as usize],
                Origin::Set(at, register) if register == result && self.flow.calls(at))
        };
        let own = self.members.iter().filter(|at| self.flow.calls(**at));
        let own: BTreeSet<Value> = (own.filter_map(|&at| self.flow.set(at, result))).collect();
        // The expression may only have the moves of what a call returned.
        let from = if own.is_empty() { self.near } else { &own };
        let mut calls = from.iter().filter(of_call);
        let (Some(&value), None) = (calls.next(), calls.next()) else {
            return None;
        };
        let rest = self.rest()?;
        // Only the whole of what a call returns.
        (!rest.starts_with(['[', '-', '.']) || rest.starts_with("- ")).then_some(())?;
        Some(Item::Number((
            self.machine.value(value),
            match self.returns {
                Some(bytes) => Type::Float(bytes),
                None => Type::Integer(8, false),
            },
        )))
    }

    fn named(&mut self, word: &str, start: usize) -> Option<Item> {
        let token = (self.tokens.iter()).find(|token| token.start as usize == start)?;
        if token.kind == TokenKind::Global {
            let address = match token.entity {
                Some(EntityRef::Address { address }) => address,
                _ => u64::from_str_radix(word.strip_prefix("g_")?, 16).ok()?,
            };
            return Some(Item::Place(address, None));
        }
        matches!(token.kind, TokenKind::Local | TokenKind::Param).then_some(())?;
        let (value, ty) = (self.names)(word)?;
        let number = self.machine.value(value);
        Some(Item::Number((extended(number, &ty), ty)))
    }

    fn literal(&mut self) -> Option<Typed> {
        self.skip()?;
        let rest = self.line.get(self.at..self.end)?;
        let hex = rest.starts_with("0x");
        let length = (rest.bytes())
            .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'.')
            .count();
        let word = &rest[..length];
        self.at += length;
        if !hex && word.contains('.') {
            return Some(match word.strip_suffix('f') {
                Some(word) => (
                    u64::from(word.parse::<f32>().ok()?.to_bits()),
                    Type::Float(4),
                ),
                None => (word.parse::<f64>().ok()?.to_bits(), Type::Float(8)),
            });
        }
        let digits = word.trim_end_matches(['u', 'U', 'l', 'L']);
        let suffix = word[digits.len()..].to_ascii_lowercase();
        let value = match digits.strip_prefix("0x") {
            Some(digits) => u64::from_str_radix(digits, 16).ok()?,
            None => digits.parse().ok()?,
        };
        let long = suffix.contains('l');
        let unsigned = suffix.contains('u');
        let ty = if !long && !unsigned && value <= i32::MAX as u64 {
            Type::Integer(4, true)
        } else if !long && (unsigned || hex) && value <= u64::from(u32::MAX) {
            Type::Integer(4, false)
        } else if !unsigned && value <= i64::MAX as u64 {
            Type::Integer(8, true)
        } else {
            Type::Integer(8, false)
        };
        Some((value, ty))
    }
}

fn rest_is_member(rest: &str) -> bool {
    rest.starts_with('.')
}

/// The bits of a value of type `ty` as a number of 64 bits.
fn extended(bits: u64, ty: &Type) -> u64 {
    match ty {
        Type::Integer(bytes, true) => signed(bits, *bytes),
        _ => low(bits, ty.size().unwrap_or(8)),
    }
}

/// C's conversion of a value to type `to`.
fn convert((number, from): Typed, to: &Type) -> Option<Typed> {
    let number = match (&from, to) {
        (_, Type::Struct) | (Type::Struct, _) => return None,
        (Type::Float(one), Type::Float(two)) if one == two => number,
        (Type::Float(from), Type::Float(bytes)) => float(TO_FLOAT, *bytes, low(number, *from), 0),
        (Type::Float(bytes), Type::Integer(..)) => float(TO_INTEGER, *bytes, number, 0),
        (Type::Float(_), _) => return None,
        (Type::Integer(..) | Type::Bool, Type::Float(bytes)) => from_integer(*bytes, number),
        (_, Type::Float(_)) => return None,
        (_, Type::Bool) => u64::from(number != 0),
        _ => extended(number, to),
    };
    Some((number, to.clone()))
}

/// An integer of fewer than four bytes is an `int` in every computation.
fn promoted((number, ty): Typed) -> Option<Typed> {
    match ty {
        Type::Bool | Type::Integer(1 | 2, _) => Some((number, Type::Integer(4, true))),
        Type::Integer(..) => Some((number, ty)),
        _ => None,
    }
}

fn applied(operator: &str, one: Typed, two: Typed) -> Option<Typed> {
    let compared = matches!(operator, "<" | ">" | "<=" | ">=" | "==" | "!=");
    match (&one.1, &two.1) {
        (Type::Float(_), _) | (_, Type::Float(_)) => {
            let bytes = one.1.size()?.max(two.1.size()?);
            let bytes = match (&one.1, &two.1) {
                (Type::Float(one), Type::Float(two)) => *one.max(two),
                (Type::Float(bytes), _) | (_, Type::Float(bytes)) => *bytes,
                _ => bytes,
            };
            let ty = Type::Float(bytes);
            let (one, two) = (convert(one, &ty)?.0, convert(two, &ty)?.0);
            let operation = match operator {
                "+" => ADD,
                "-" => LESS,
                "*" => TIMES,
                "/" => OVER,
                _ => return None,
            };
            return Some((float(operation, bytes, one, two), ty));
        }
        (Type::Pointer(to), Type::Pointer(_)) if !compared => {
            let bytes = i64::from(to.size()?);
            (operator == "-" && one.1 == two.1).then_some(())?;
            let apart = one.0.wrapping_sub(two.0) as i64;
            return Some(((apart / bytes) as u64, Type::Integer(8, true)));
        }
        (Type::Pointer(to), _) if !compared => {
            let by = promoted(two)?.0.wrapping_mul(u64::from(to.size()?));
            let sum = match operator {
                "+" => one.0.wrapping_add(by),
                "-" => one.0.wrapping_sub(by),
                _ => return None,
            };
            return Some((sum, one.1));
        }
        (_, Type::Pointer(_)) if !compared => {
            return (operator == "+").then(|| applied("+", two, one)).flatten();
        }
        _ => {}
    }
    let whole = |typed: Typed| match typed.1 {
        Type::Pointer(_) => Some((typed.0, Type::Integer(8, false))),
        _ => promoted(typed),
    };
    let (one, two) = (whole(one)?, whole(two)?);
    let (Type::Integer(first, first_signed), Type::Integer(second, second_signed)) =
        (&one.1, &two.1)
    else {
        return None;
    };
    if matches!(operator, "<<" | ">>") {
        let count = two.0;
        (count < u64::from(8 * first)).then_some(())?;
        let result = match (operator, first_signed) {
            ("<<", _) => one.0 << count,
            (_, true) => (one.0 as i64 >> count) as u64,
            (_, false) => one.0 >> count,
        };
        return Some((extended(result, &one.1), one.1));
    }
    let bytes = *first.max(second);
    let sign = match first.cmp(second) {
        std::cmp::Ordering::Equal => *first_signed && *second_signed,
        std::cmp::Ordering::Greater => *first_signed,
        std::cmp::Ordering::Less => *second_signed,
    };
    let ty = Type::Integer(bytes, sign);
    let (one, two) = (extended(one.0, &ty), extended(two.0, &ty));
    let less = match sign {
        true => (one as i64) < two as i64,
        false => one < two,
    };
    if compared {
        let holds = match operator {
            "<" => less,
            ">" => !less && one != two,
            "<=" => less || one == two,
            ">=" => !less,
            "==" => one == two,
            _ => one != two,
        };
        return Some((u64::from(holds), Type::Integer(4, true)));
    }
    let result = match operator {
        "+" => one.wrapping_add(two),
        "-" => one.wrapping_sub(two),
        "*" => one.wrapping_mul(two),
        "/" if sign => (one as i64).checked_div(two as i64)? as u64,
        "/" => one.checked_div(two)?,
        "%" if sign => (one as i64).checked_rem(two as i64)? as u64,
        "%" => one.checked_rem(two)?,
        "&" => one & two,
        "|" => one | two,
        "^" => one ^ two,
        _ => return None,
    };
    Some((extended(result, &ty), ty))
}

/// Whether the instruction that sets `value`, if any does, is understood.
pub(super) fn understood(flow: &Flow, value: Value) -> bool {
    let Origin::Set(at, register) = flow.values[value as usize] else {
        return true;
    };
    if flow.calls(at) {
        return matches!(register, RAX | XMM0);
    }
    Machine::new(flow, 0).step(at, register, 0).is_some()
}

/// The values the instructions `members` leave in registers, move or read.
pub(super) fn results(flow: &Flow, members: &BTreeSet<usize>, is_float: bool) -> BTreeSet<Value> {
    let mut found = BTreeSet::new();
    for &at in members {
        if let Some((from, _)) = flow.copy(at) {
            found.extend(flow.before[at].map(|state| state[from]));
        }
        if flow.calls(at) {
            found.extend(flow.set(at, if is_float { XMM0 } else { RAX }));
            continue;
        }
        let set = (0..FLAGS).filter(|register| flow.writes[at] >> register & 1 != 0);
        found.extend(set.filter_map(|register| flow.set(at, register)));
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decompile::origin::Basis;

    /// Whether `text`, of a `ty`, is what the instruction at `at` of `code`
    /// leaves in `register`. In it `a` is rcx and `p` rdx, `half` ecx.
    fn says(code: &[u8], at: u64, register: &str, text: &str, ty: &str, wide: bool) -> bool {
        let mut graph = crate::analysis::test_x64_graph(code, 0x1000, 0x1000);
        graph.format = "pe".to_owned();
        let flow = Flow::of(&graph, wide).expect("the code reads");
        let at = flow.at[&(0x1000 + at)];
        // A move of a whole value sets no new one.
        let value = match flow.copy(at) {
            Some((from, _)) => flow.before[at].expect("a state")[from],
            None => (flow.set(at, index_of(register))).expect("the register is set"),
        };
        let ty = Type::read(ty).expect("a type");
        let entry = |name: &str| flow.before[0].expect("a state")[index_of(name)];
        let names = |name: &str| {
            let (register, ty) = match name {
                "a" => ("rcx", "uint64_t"),
                "half" => ("rcx", "uint32_t"),
                "p" => ("rdx", "uint32_t *"),
                _ => return None,
            };
            Some((entry(register), Type::read(ty)?))
        };
        let parameters: Vec<Token> = (text.char_indices())
            .filter(|(start, _)| {
                !text[..*start].ends_with(|c: char| c.is_ascii_alphanumeric())
                    && ["a", "half", "p"].iter().any(|name| {
                        text[*start..]
                            .strip_prefix(name)
                            .is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphanumeric()))
                    })
            })
            .map(|(start, _)| Token {
                start: start as u32,
                len: 1,
                kind: TokenKind::Param,
                origin: 0,
                basis: Basis::Observed,
                origin_truncated: false,
                entity: None,
                assumption: None,
            })
            .collect();
        let parameters: Vec<&Token> = parameters.iter().collect();
        let cut = u64::MAX >> (64 - 8 * ty.size().expect("a size"));
        (0..ROUNDS).all(|round| {
            let machine = Machine::new(&flow, round);
            // The code first: it says how much is read from memory.
            let number = machine.value(value);
            let mut said = Text {
                machine: &machine,
                flow: &flow,
                line: text,
                tokens: &parameters,
                members: &BTreeSet::from([at]),
                near: &BTreeSet::new(),
                names: &names,
                signs: false,
                returns: None,
                at: 0,
                end: text.len(),
            };
            (said.assigned(&ty)).is_some_and(|said| (said ^ number) & cut == 0)
        })
    }

    fn index_of(register: &str) -> usize {
        super::super::number(register).expect("a register")
    }

    #[test]
    fn only_the_whole_expression_is_the_value() {
        // lea rax,[rcx+rcx*4]; shl rax,1; ret
        let code = b"\x48\x8d\x04\x89\x48\xd1\xe0\xc3";
        assert!(says(code, 4, "rax", "a * 10", "uint64_t", true));
        assert!(says(code, 0, "rax", "a * 4 + a", "uint64_t", true));
        // One step before the end, and one after it.
        assert!(!says(code, 0, "rax", "a * 10", "uint64_t", true));
        assert!(!says(code, 4, "rax", "a * 5", "uint64_t", true));
    }

    #[test]
    fn the_address_of_an_operand_is_not_the_value() {
        // mov eax,[rdx+4]; add eax,[rdx]; ret
        let code = b"\x8b\x42\x04\x03\x02\xc3";
        assert!(says(code, 0, "rax", "p[1]", "uint32_t", false));
        assert!(says(code, 3, "rax", "p[1] + *p", "uint32_t", false));
        for other in ["p[1]", "*p", "p[0] + p[2]", "p[1] - *p"] {
            assert!(!says(code, 3, "rax", other, "uint32_t", false), "{other}");
        }
        assert!(!says(code, 3, "rax", "p", "uint32_t *", true));
        assert!(!says(code, 3, "rax", "&p[1]", "uint32_t *", true));
    }

    #[test]
    fn half_of_a_value_is_another_one() {
        // mov eax,ecx; ret
        let code = b"\x8b\xc1\xc3";
        assert!(says(code, 0, "rax", "(uint32_t)a", "uint64_t", true));
        assert!(!says(code, 0, "rax", "a", "uint64_t", true));
        // movsxd rax,ecx; ret
        let code = b"\x48\x63\xc1\xc3";
        assert!(says(code, 0, "rax", "(int32_t)half", "int64_t", true));
        assert!(!says(code, 0, "rax", "half", "uint64_t", true));
    }

    #[test]
    fn what_is_not_understood_is_no_proof() {
        // rdtsc; ret
        let code = b"\x0f\x31\xc3";
        assert!(!says(code, 0, "rax", "a", "uint32_t", false));
        let mut graph = crate::analysis::test_x64_graph(code, 0x1000, 0x1000);
        graph.format = "pe".to_owned();
        let flow = Flow::of(&graph, false).expect("the code reads");
        let value = flow.set(0, RAX).expect("a value");
        assert!(!understood(&flow, value));
        // mov eax,ecx; ret, and text that is none of a known kind.
        let code = b"\x8b\xc1\xc3";
        for text in [
            "",
            "half half",
            "(half",
            "other",
            "__cast(half)",
            "half ? a : a",
        ] {
            assert!(!says(code, 0, "rax", text, "uint32_t", false), "{text}");
        }
        assert!(says(code, 0, "rax", "half", "uint32_t", false));
    }
}
