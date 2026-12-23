//! Whether code may write a piece of data through an address it takes.
//!
//! The question decides whether the bytes the file holds are still those a
//! running program finds, so every answer errs towards "may write". The walk
//! keeps, for each register, whether it may hold an address in the data
//! ([`Taint::to`]), an address of something that holds such an address
//! ([`Taint::holder`]), a stack address, or the image's base. Paths that join
//! add up.

use std::{collections::HashMap, ops::Range};

use iced_x86::{
    Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory, Mnemonic, OpAccess,
    OpKind, Register,
};

use super::evidence::writes;

const STACK: u32 = 1 << 16;
const VECTORS: u32 = 1 << 17;
/// Passes over one function's code.
const MAX_VISITS: usize = 64;

/// Registers by bit, with one bit for the stack's memory and one for all
/// vector registers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(super) struct Taint {
    pub to: u32,
    pub holder: u32,
    stack: u32,
    base: u32,
    /// Handed on by a jump: what the code returns, the one it came from does.
    tail: bool,
}

impl Taint {
    fn join(self, other: Self) -> Self {
        Self {
            to: self.to | other.to,
            holder: self.holder | other.holder,
            stack: self.stack | other.stack,
            base: self.base | other.base,
            tail: self.tail | other.tail,
        }
    }

    fn masked(self, mask: u32) -> Self {
        Self {
            to: self.to & mask,
            holder: self.holder & mask,
            stack: self.stack & mask,
            base: self.base & mask,
            tail: false,
        }
    }

    pub fn is_clean(&self) -> bool {
        self.to | self.holder == 0
    }

    /// All of `mask` hold what the bits of `from` hold.
    fn spread(self, from: u32, mask: u32) -> Self {
        let bits = |value: u32| if value & from != 0 { mask } else { 0 };
        Self {
            to: bits(self.to),
            holder: bits(self.holder),
            stack: bits(self.stack),
            base: bits(self.base),
            tail: false,
        }
    }
}

/// Whether a function returns an address in the data, or of a holder.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Returned {
    pub to: bool,
    pub holder: bool,
}

/// The data asked about.
#[derive(Debug, Clone)]
pub(super) struct Watched {
    pub data: Range<u64>,
    /// Places that hold an address in it, or in another of them.
    pub holders: Vec<Range<u64>>,
    /// Addresses just outside the data that code takes to index it from.
    pub near: Vec<u64>,
    pub image_base: u64,
    /// The image is not relocated: a displacement may be an address.
    pub fixed: bool,
}

impl Watched {
    /// The data holds an address in itself.
    fn holds_itself(&self) -> bool {
        self.holders
            .iter()
            .any(|range| range.start < self.data.end && self.data.start < range.end)
    }

    fn holds(&self, address: u64) -> bool {
        self.holders.iter().any(|range| range.contains(&address))
    }
}

/// What a function hands on: where to, and what may reach it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum To {
    /// The target of a direct call or jump, or the slot it goes through.
    Address(u64),
    Unknown,
}

#[derive(Debug, Default)]
pub(super) struct Found {
    /// The first instruction that may write the data.
    pub writes: Option<u64>,
    /// Bytes of the data it stores to by their address.
    pub stores: Vec<Range<u64>>,
    pub handed: Vec<(To, Taint)>,
    /// The first instruction that stores an address in the data where it is
    /// not followed.
    pub kept: Option<u64>,
    /// Places of the image it stores one in.
    pub kept_at: Vec<u64>,
    /// It returns one it was not given.
    pub returns: Returned,
    /// The code was not read to its end.
    pub cut: bool,
}

fn bit(register: Register) -> u32 {
    if register.is_gpr() {
        1 << register.full_register().number()
    } else if register.is_vector_register() {
        VECTORS
    } else {
        0
    }
}

fn argument_bits(windows: bool) -> u32 {
    let registers: &[Register] = if windows {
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
    registers.iter().fold(0, |all, one| all | bit(*one))
}

/// What a memory operand's address may be.
#[derive(Default, Clone, Copy)]
struct Place {
    to: bool,
    holder: bool,
    stack: bool,
}

fn place(
    watched: &Watched,
    state: &Taint,
    base: Register,
    index: (Register, u32),
    displacement: u64,
    segment: Register,
) -> Place {
    if matches!(segment, Register::FS | Register::GS) {
        return Place::default();
    }
    let (index, scale) = index;
    let registers = bit(base) | bit(index);
    // An address is not multiplied.
    let used = bit(base) | if scale <= 1 { bit(index) } else { 0 };
    let mut out = Place {
        to: state.to & used != 0,
        holder: state.holder & used != 0,
        stack: state.stack & used != 0,
    };
    let mut at = |address: u64| {
        out.to |= watched.data.contains(&address);
        out.holder |= watched.holds(address);
    };
    if registers == 0 || watched.fixed {
        at(displacement);
    }
    if state.base & used != 0 {
        at(watched.image_base.wrapping_add(displacement));
    }
    out
}

/// Walk the code `bytes` at `start`, entered with `entry`.
pub(super) fn walk(
    bytes: &[u8],
    start: u64,
    watched: &Watched,
    entry: Taint,
    windows: bool,
    returns: &dyn Fn(u64) -> Returned,
) -> Found {
    let mut out = Found::default();
    let code: Vec<Instruction> = Decoder::with_ip(64, bytes, start, DecoderOptions::NONE)
        .iter()
        .take_while(|one| !one.is_invalid())
        .collect();
    let end = code.last().map_or(start, Instruction::next_ip);
    out.cut = end < start + bytes.len() as u64;
    let by_address: HashMap<u64, usize> = code
        .iter()
        .enumerate()
        .map(|(at, one)| (one.ip(), at))
        .collect();
    let mut states: Vec<Option<Taint>> = vec![None; code.len()];
    let first = Taint {
        stack: entry.stack | bit(Register::RSP),
        tail: false,
        ..entry
    };
    let tail = entry.tail || entry.is_clean();
    let mut work: Vec<(usize, Taint)> = vec![(0, first)];
    // Code no direct jump reaches, as a switch's cases: entered with all that
    // is seen anywhere.
    for (at, one) in code.iter().enumerate().skip(1) {
        let falls = !matches!(
            code[at - 1].flow_control(),
            FlowControl::UnconditionalBranch
                | FlowControl::Return
                | FlowControl::IndirectBranch
                | FlowControl::Exception
                | FlowControl::Interrupt
        );
        if !falls && !matches!(one.mnemonic(), Mnemonic::Nop | Mnemonic::Int3) {
            work.push((at, first));
        }
    }
    let orphans: Vec<usize> = work.iter().skip(1).map(|(at, _)| *at).collect();
    let mut info = InstructionInfoFactory::new();
    let mut visits = 0;
    while let Some((at, state)) = work.pop() {
        let Some(slot) = states.get_mut(at) else {
            continue;
        };
        let state = slot.map_or(state, |known| known.join(state));
        if *slot == Some(state) {
            continue;
        }
        *slot = Some(state);
        visits += 1;
        if visits > MAX_VISITS * code.len().max(16) {
            out.cut = true;
            break;
        }
        let one = &code[at];
        let mut state = state;
        match one.flow_control() {
            FlowControl::Next => {
                step(one, &mut state, watched, &mut info, &mut out);
                work.push((at + 1, state));
            }
            FlowControl::Call | FlowControl::IndirectCall => {
                let to = target(one);
                let mut result = hand(&mut out, to, state, argument_bits(windows));
                if result.stack != 0 {
                    // The callee may put what it is given behind them.
                    state = state.join(result.spread(!0, STACK));
                }
                result.stack = 0;
                if let To::Address(to) = to {
                    let returned = returns(to);
                    if returned.to {
                        result.to = !0;
                    }
                    if returned.holder {
                        result.holder = !0;
                    }
                }
                let mut lost = 0;
                for register in [
                    Register::RAX,
                    Register::RCX,
                    Register::RDX,
                    Register::R8,
                    Register::R9,
                    Register::R10,
                    Register::R11,
                ] {
                    lost |= bit(register);
                }
                if !windows {
                    lost |= bit(Register::RSI) | bit(Register::RDI);
                }
                state = state.masked(!(lost | VECTORS));
                let rax = bit(Register::RAX);
                state = state.join(result.spread(!0, rax));
                work.push((at + 1, state));
            }
            FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch => {
                let to = one.near_branch_target();
                match by_address.get(&to) {
                    Some(to) => work.push((*to, state)),
                    // Another part of the function, or a call as the last act.
                    None if !state.is_clean() => {
                        out.handed.push((To::Address(to), Taint { tail, ..state }));
                    }
                    None => {}
                }
                if one.flow_control() == FlowControl::ConditionalBranch {
                    work.push((at + 1, state));
                }
            }
            FlowControl::IndirectBranch => {
                let to = target(one);
                if to != To::Unknown || orphans.is_empty() {
                    let given = hand(&mut out, to, state, argument_bits(windows));
                    if tail && !given.is_clean() {
                        out.handed.push((to, Taint { tail, ..given }));
                    }
                } else {
                    work.extend(orphans.iter().map(|at| (*at, state)));
                }
            }
            FlowControl::Return => {
                let result = state.masked(bit(Register::RAX));
                if tail {
                    out.returns.to |= result.to != 0;
                    out.returns.holder |= result.holder != 0;
                }
            }
            _ => {}
        }
    }
    out
}

/// Where a call or an indirect jump goes.
fn target(one: &Instruction) -> To {
    match one.flow_control() {
        FlowControl::Call => To::Address(one.near_branch_target()),
        _ if one.is_ip_rel_memory_operand() => To::Address(one.ip_rel_memory_address()),
        _ => To::Unknown,
    }
}

/// Note what a call is given, and give it back: the callee may return it.
fn hand(out: &mut Found, to: To, state: Taint, arguments: u32) -> Taint {
    let mut given = state.masked(arguments);
    // Further arguments lie on the stack, and a stack address leads there.
    let on_stack = state.masked(STACK);
    if !on_stack.is_clean() {
        given = given.join(on_stack);
        if state.stack & arguments != 0 {
            given.holder |= state.stack & arguments;
        }
    }
    if !given.is_clean() && !out.handed.contains(&(to, given)) {
        out.handed.push((to, given));
    }
    given
}

fn step(
    one: &Instruction,
    state: &mut Taint,
    watched: &Watched,
    info: &mut InstructionInfoFactory,
    out: &mut Found,
) {
    let mnemonic = one.mnemonic();
    // Every memory operand, those that are not spelled out included.
    let mut loaded = Taint::default();
    let mut stores_stack = false;
    // Where it stores, but for the stack: a place of the image, or unknown.
    let mut stored: Option<Option<u64>> = None;
    let whole = !0_u32;
    let used = info.info(one);
    for memory in used.used_memory() {
        let at = place(
            watched,
            state,
            memory.base(),
            (memory.index(), memory.scale()),
            memory.displacement(),
            memory.segment(),
        );
        // Too few bytes for an address, unless they are moved one by one.
        let size = memory.memory_size().size();
        let whole_address =
            size == 0 || size >= 8 || watched.fixed && size == 4 || one.is_string_instruction();
        let access = memory.access();
        if writes(access) {
            let registers = bit(memory.base()) | bit(memory.index());
            if at.to && registers == 0 && size != 0 && !one.is_string_instruction() {
                let start = memory.displacement();
                out.stores.push(start..start + size as u64);
            } else if at.to {
                out.writes.get_or_insert(one.ip());
            } else if registers == 0
                && memory.displacement() < watched.data.start
                && watched.data.start < memory.displacement() + size.max(1) as u64
            {
                // It starts before the data and reaches into it.
                out.stores
                    .push(watched.data.start..memory.displacement() + size as u64);
            }
            stores_stack |= at.stack;
            if whole_address && !at.stack && !at.holder && !at.to {
                let fixed = bit(memory.base()) | bit(memory.index()) == 0;
                stored = Some(fixed.then(|| memory.displacement()));
            }
        }
        if !matches!(
            access,
            OpAccess::Write | OpAccess::CondWrite | OpAccess::None | OpAccess::NoMemAccess
        ) {
            if whole_address && (at.holder || at.to && watched.holds_itself()) {
                loaded.to = whole;
                loaded.holder = whole;
            }
            if whole_address && at.stack {
                loaded = loaded.join(state.spread(STACK, whole));
            }
        }
    }
    // The registers whose values go into the result.
    let mut from = 0;
    for operand in 0..one.op_count() {
        if one.op_kind(operand) == OpKind::Register
            && !matches!(
                info.info(one).op_access(operand),
                OpAccess::Write | OpAccess::None | OpAccess::NoMemAccess
            )
        {
            from |= bit(one.op_register(operand));
        }
    }
    let mut value = state.spread(from, whole).join(loaded);
    if mnemonic == Mnemonic::Lea {
        let at = if one.is_ip_rel_memory_operand() {
            let near = watched.near.contains(&one.ip_rel_memory_address());
            Place {
                to: near || watched.data.contains(&one.ip_rel_memory_address()),
                holder: watched.holds(one.ip_rel_memory_address()),
                stack: false,
            }
        } else {
            place(
                watched,
                state,
                one.memory_base(),
                (one.memory_index(), one.memory_index_scale()),
                one.memory_displacement64(),
                Register::None,
            )
        };
        let bits = |yes: bool| if yes { whole } else { 0 };
        let used = bit(one.memory_base()) | bit(one.memory_index());
        value = Taint {
            to: bits(at.to),
            holder: bits(at.holder),
            stack: bits(at.stack),
            base: bits(
                state.base & used != 0
                    || one.is_ip_rel_memory_operand()
                        && one.ip_rel_memory_address() == watched.image_base,
            ),
            tail: false,
        };
    }
    for operand in 0..one.op_count() {
        if let Ok(number) = one.try_immediate(operand) {
            if watched.data.contains(&number) {
                value.to = whole;
            }
            if watched.holds(number) {
                value.holder = whole;
            }
            if number == watched.image_base && number != 0 {
                value.base = whole;
            }
        }
    }
    let cleared = matches!(
        mnemonic,
        Mnemonic::Xor | Mnemonic::Sub | Mnemonic::Pxor | Mnemonic::Xorps | Mnemonic::Xorpd
    ) && one.op_count() == 2
        && one.op0_kind() == OpKind::Register
        && one.op1_kind() == OpKind::Register
        && one.op0_register() == one.op1_register();
    if cleared {
        value = Taint::default();
    }
    // A store writes its operands' values: the source registers, a number, or
    // what a string instruction or a push loads.
    if let Some(at) = stored
        && !value.is_clean()
    {
        match at {
            Some(at) => out.kept_at.push(at),
            None => {
                out.kept.get_or_insert(one.ip());
            }
        }
    }
    if stores_stack {
        *state = state.join(value.masked(STACK));
    }
    let mut written = 0;
    let mut kept = 0;
    // Four bytes hold no address of an image that is loaded anywhere.
    let narrow = if !watched.fixed
        && one.op_count() > 0
        && one.op0_kind() == OpKind::Register
        && one.op0_register().is_gpr()
        && one.op0_register().size() == 4
    {
        bit(one.op0_register())
    } else {
        0
    };
    for register in info.info(one).used_registers() {
        let access = register.access();
        if !writes(access) {
            continue;
        }
        let one_bit = bit(register.register());
        written |= one_bit;
        // Part of a register, one of many vector registers, or perhaps not
        // written at all: what it held stays. So does the register a string
        // instruction moves along.
        let partial = register.register().size() < 4
            || one_bit == VECTORS
            || matches!(access, OpAccess::CondWrite | OpAccess::ReadCondWrite)
            || access == OpAccess::ReadWrite && one.is_string_instruction();
        if partial && !cleared {
            kept |= one_bit;
        }
    }
    // The stack pointer stays one.
    let stack_pointer = bit(Register::RSP);
    let before = *state;
    *state = before
        .masked(!written | kept)
        .join(value.masked(written & !STACK & !narrow));
    if written & stack_pointer != 0 {
        state.stack |= stack_pointer;
        state.to &= !stack_pointer;
        state.holder &= !stack_pointer;
    }
}
