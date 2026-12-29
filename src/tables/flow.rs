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
    /// What is so on every path.
    known: Known,
    /// Handed on by a jump: what the code returns, the one it came from does.
    tail: bool,
}

/// Registers of which something is known, one bit each.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
struct Known {
    /// They hold an address in the data, and came by it in this function: by
    /// its address, a copy, or a step along it.
    inside: u32,
    /// Of those, the ones that have made a step.
    moved: u32,
    /// They hold a number, no address.
    number: u32,
}

impl Known {
    fn masked(self, mask: u32) -> Self {
        Self {
            inside: self.inside & mask,
            moved: self.moved & mask,
            number: self.number & mask,
        }
    }

    fn both(self, other: Self) -> Self {
        Self {
            inside: self.inside & other.inside,
            moved: self.moved & other.moved,
            number: self.number & other.number,
        }
    }

    fn or(self, other: Self) -> Self {
        Self {
            inside: self.inside | other.inside,
            moved: self.moved | other.moved,
            number: self.number | other.number,
        }
    }

    /// What is known of `from`, as of the registers `to`.
    fn copied(self, from: Register, to: u32) -> Self {
        let bits = |bits: u32| if bits & bit(from) != 0 { to } else { 0 };
        Self {
            inside: bits(self.inside),
            moved: bits(self.moved),
            number: bits(self.number),
        }
    }
}

impl Taint {
    fn join(self, other: Self) -> Self {
        Self {
            to: self.to | other.to,
            holder: self.holder | other.holder,
            stack: self.stack | other.stack,
            base: self.base | other.base,
            known: self.known,
            tail: self.tail | other.tail,
        }
    }

    /// What holds where two paths meet.
    fn meet(self, other: Self) -> Self {
        Self {
            known: self.known.both(other.known),
            ..self.join(other)
        }
    }

    fn masked(self, mask: u32) -> Self {
        Self {
            to: self.to & mask,
            holder: self.holder & mask,
            stack: self.stack & mask,
            base: self.base & mask,
            known: self.known.masked(mask),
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
            known: Known::default(),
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
    /// Slots of the global offset table that hold an address in it.
    pub slots: Vec<u64>,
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
    /// One of them does: its address is one in the data on every path.
    pub sure: bool,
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

/// Whether the memory operand lies in the data for certain: behind a register
/// that holds an address in it ([`Known::inside`]), by a number less than the
/// data is long, or before one that has moved along it. A second register is
/// an index only where it is multiplied or holds a number: `[rcx + rdx]` with
/// an address in RDX may as well be a place of another array, RCX the way from
/// one to the other.
fn sure_place(
    watched: &Watched,
    known: Known,
    (base, index, scale): (Register, Register, u32),
    displacement: u64,
) -> bool {
    let has = |bits: u32, register: Register| register.is_gpr64() && bits & bit(register) != 0;
    let through = |base: Register, index: Register, scale: u32| {
        let length = watched.data.end - watched.data.start;
        has(known.inside, base)
            && (index == Register::None || scale > 1 || has(known.number, index))
            && (displacement < length
                || has(known.moved, base) && (displacement as i64).unsigned_abs() <= length)
    };
    through(base, index, scale) || scale == 1 && through(index, base, 1)
}

/// What is known after `one` of the register it leaves its result in.
fn known_after(one: &Instruction, known: Known, watched: &Watched) -> Known {
    let mut out = Known::default();
    if one.op_count() == 0 || one.op0_kind() != OpKind::Register || !one.op0_register().is_gpr() {
        return out;
    }
    let result = bit(one.op0_register());
    // Four bytes hold a number: an image is loaded above them.
    if one.op0_register().size() == 4 && !watched.fixed {
        out.number = result;
        return out;
    }
    if !one.op0_register().is_gpr64() {
        return out;
    }
    let copy = |register: Register| known.copied(register, result);
    let step = |by: u64| (by as i64).unsigned_abs() <= watched.data.end - watched.data.start;
    let moved = |mut known: Known| {
        known.moved = known.inside;
        known
    };
    match one.mnemonic() {
        Mnemonic::Lea if one.is_ip_rel_memory_operand() => {
            if watched.data.contains(&one.ip_rel_memory_address()) {
                out.inside = result;
            }
        }
        Mnemonic::Lea => {
            let place = (
                one.memory_base(),
                one.memory_index(),
                one.memory_index_scale(),
            );
            if sure_place(watched, known, place, one.memory_displacement64()) {
                (out.inside, out.moved) = (result, result);
            }
        }
        Mnemonic::Mov if one.op1_kind() == OpKind::Register => out = copy(one.op1_register()),
        Mnemonic::Mov => {
            if one.is_ip_rel_memory_operand()
                && watched.slots.contains(&one.ip_rel_memory_address())
            {
                out.inside = result;
            }
        }
        // A step to the next element.
        Mnemonic::Inc | Mnemonic::Dec => out = moved(copy(one.op0_register())),
        Mnemonic::Add | Mnemonic::Sub if one.try_immediate(1).is_ok_and(step) => {
            out = moved(copy(one.op0_register()));
        }
        Mnemonic::Shl | Mnemonic::Sal | Mnemonic::Imul | Mnemonic::Movsxd => out.number = result,
        _ => {}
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
        known: Known::default(),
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
        let state = slot.map_or(state, |known| known.meet(state));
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
                        let given = Taint {
                            tail,
                            known: Known::default(),
                            ..state
                        };
                        out.handed.push((To::Address(to), given));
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
    // Only now all paths have met.
    if !out.cut {
        out.sure = code.iter().zip(&states).any(|(one, state)| {
            let state = state.unwrap_or_default();
            state.known.inside != 0
                && info.info(one).used_memory().iter().any(|memory| {
                    writes(memory.access())
                        && memory.memory_size().size() != 0
                        && !matches!(memory.segment(), Register::FS | Register::GS)
                        && sure_place(
                            watched,
                            state.known,
                            (memory.base(), memory.index(), memory.scale()),
                            memory.displacement(),
                        )
                })
        });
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
    // What it is given is for the code there to say.
    given.known = Known::default();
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
            known: Known::default(),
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
    let known = known_after(one, state.known, watched);
    // The stack pointer stays one.
    let stack_pointer = bit(Register::RSP);
    let before = *state;
    *state = before
        .masked(!written | kept)
        .join(value.masked(written & !STACK & !narrow));
    state.known = before.known.masked(!written).or(known);
    if written & stack_pointer != 0 {
        state.stack |= stack_pointer;
        state.to &= !stack_pointer;
        state.holder &= !stack_pointer;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the code at 0x1000 does with the data at 0x2000..0x2040.
    fn found(code: &[u8]) -> (bool, bool) {
        let watched = Watched {
            data: 0x2000..0x2040,
            holders: Vec::new(),
            slots: Vec::new(),
            near: Vec::new(),
            image_base: 0,
            fixed: false,
        };
        let returns = |_| Returned::default();
        let found = walk(code, 0x1000, &watched, Taint::default(), true, &returns);
        (found.writes.is_some(), found.sure)
    }

    #[test]
    fn a_store_is_certain_where_its_address_is_in_the_data_on_every_path() {
        // lea rax, [0x2000]; L: mov dword [rax], 1; add rax, 8; cmp rax, rcx;
        // jne L; ret
        let looped = [
            0x48, 0x8d, 0x05, 0xf9, 0x0f, 0, 0, 0xc7, 0, 1, 0, 0, 0, 0x48, 0x83, 0xc0, 8, 0x48,
            0x39, 0xc8, 0x75, 0xf1, 0xc3,
        ];
        assert_eq!(found(&looped), (true, true));
        // lea rdx, [0x2000]; sub rcx, rdx; mov [rcx + rdx], al; ret: the place
        // RCX pointed to.
        let other = [
            0x48, 0x8d, 0x15, 0xf9, 0x0f, 0, 0, 0x48, 0x29, 0xd1, 0x88, 0x04, 0x11, 0xc3,
        ];
        assert_eq!(found(&other), (true, false));
        // lea rax, [0x2000]; test ecx, ecx; je L; mov rax, r8; L: mov byte [rax], 1; ret
        let either = [
            0x48, 0x8d, 0x05, 0xf9, 0x0f, 0, 0, 0x85, 0xc9, 0x74, 3, 0x4c, 0x89, 0xc0, 0xc6, 0, 1,
            0xc3,
        ];
        assert_eq!(found(&either), (true, false));
        // lea rdx, [0x2000]; call 0x3000; mov [rsp + 0x20], eax;
        // mov rcx, [rsp + 0x20]; mov byte [rcx], 1; ret
        let handed = [
            0x48, 0x8d, 0x15, 0xf9, 0x0f, 0, 0, 0xe8, 0xf4, 0x1f, 0, 0, 0x89, 0x44, 0x24, 0x20,
            0x48, 0x8b, 0x4c, 0x24, 0x20, 0xc6, 0x01, 1, 0xc3,
        ];
        assert_eq!(found(&handed), (true, false));
        // movsxd rcx, ecx; shl rcx, 4; lea rax, [0x2000]; mov [rcx + rax + 8], edx; ret
        let indexed = [
            0x48, 0x63, 0xc9, 0x48, 0xc1, 0xe1, 4, 0x48, 0x8d, 0x05, 0xf2, 0x0f, 0, 0, 0x89, 0x54,
            0x01, 8, 0xc3,
        ];
        assert_eq!(found(&indexed), (true, true));
        // lea rax, [0x2000]; mov byte [rax - 8], 1; ret: before the data.
        let before = [
            0x48, 0x8d, 0x05, 0xf9, 0x0f, 0, 0, 0xc6, 0x40, 0xf8, 1, 0xc3,
        ];
        assert_eq!(found(&before), (true, false));
        // lea rax, [0x2000]; add rax, 8; mov byte [rax - 8], 1; ret
        let stepped = [
            0x48, 0x8d, 0x05, 0xf9, 0x0f, 0, 0, 0x48, 0x83, 0xc0, 8, 0xc6, 0x40, 0xf8, 1, 0xc3,
        ];
        assert_eq!(found(&stepped), (true, true));
        // The same without the store.
        assert_eq!(found(&handed[..21]), (false, false));
    }
}
