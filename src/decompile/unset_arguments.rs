//! Argument registers a caller leaves unset: the direct calls of a function
//! at which an argument register holds nothing the caller can rely on, because
//! an earlier call destroyed it and nothing was written there since.
//!
//! A compiler gives every parameter a call passes a value, and all direct
//! calls of one function pass the same parameters in the same registers. So
//! one such call shows that the register passes none, whatever the function's
//! own code hands on from there. Under Microsoft x64 each register is asked
//! for by itself: an empty class passed by value takes a position and leaves
//! its register unset, and says nothing about the positions behind it. System
//! V skips no integer register: behind an unset one none passes anything.
//!
//! What counts is a run of instructions from an earlier call to the call
//! asked about, in the rows the unwind table gives one function:
//!
//! - nothing leads into the run from elsewhere. A label there may be reached
//!   with the register set, where the earlier call does not return. Direct
//!   jumps are in the index, and so is every address code or data may take. A
//!   function with a jump to a place not known ([`leaves`]) is no witness;
//! - the earlier call destroys the register for certain ([`Left::lost`],
//!   answered by whoever asks; [`called`] tells the calls with a contract of
//!   their own), and nothing in the run reads or writes any part of it since;
//! - the register does not hold what the earlier call returned. Microsoft x64
//!   returns in RAX or, a number or the several of `__vectorcall`, in XMM0 to
//!   XMM3: these count only where the code goes on to read the RAX the call
//!   left. System V returns a structure of an integer and a number in RAX and
//!   XMM0, and one of two numbers in XMM0 and XMM1: these count only where
//!   the call is declared to return none ([`Left::no_number`]). RDX, the
//!   second half of a result there, is never found unset by itself.
//!
//! A linker may merge two functions of the same code of which one has more
//! parameters, `void f() { g(); }` and `void h(int n) { k(n); }` with `g` and
//! `k` in the same slot of two tables, and a source may pass a variable it
//! never set. So nothing is claimed of a register that the caller wrote on
//! some way to any of the direct calls or tail calls, with no call in between
//! that destroys it; nor where the code of one of them is not followed. The
//! value may as well be left over from other code: such a register is given as
//! disputed, for a call whose text shows it. Every register set that way is
//! given as well: one that a text leaves out is no unset one. Claimed all the
//! same, and false, where the calls of the function with the parameter only
//! hand on what their own function received there.

use std::collections::HashMap;
use std::sync::Arc;

use iced_x86::{
    Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory, Mnemonic, OpAccess,
    OpKind, Register,
};

use super::super::calls::argument_registers;
use super::super::register_flow::{Registers, number};
use super::{CallerIndex, near_target, targeted};
use crate::ir::CallConvention;

/// What the direct calls of one function say of its argument registers: bit N
/// for position N of [`argument_registers`], bit `8 + N` for XMM N.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UnsetArguments {
    /// Some call leaves the register unset, and none may set it.
    pub unset: u16,
    /// Some call leaves the register unset, and another may set it; or it is the
    /// RDX of System V, where the call before may have left a result.
    pub disputed: u16,
    /// The register may hold a value the caller wrote there at some call.
    pub set: u16,
    /// Some call stores no stack argument, and no caller is seen to store one.
    pub no_stack: bool,
}

impl UnsetArguments {
    /// Whether a call that shows `integers` and `numbers` leaves out nothing
    /// its callee takes in a register (Microsoft x64: `integers` positions of
    /// either kind): no call sets one behind those shown, and the XMM
    /// registers behind them (System V: the first) are unset at one, or in
    /// `no_numbers`. What the callee does with an XMM register it hands on is
    /// not followed.
    pub fn nothing_behind(
        self,
        win64: bool,
        integers: usize,
        numbers: usize,
        no_numbers: u32,
    ) -> bool {
        let behind = |shown: usize| u8::MAX.checked_shl(shown as u32).unwrap_or(0);
        let halves = |mask: u16| (mask as u8, (mask >> 8) as u8);
        let (set, set_numbers) = halves(self.set);
        let unset = halves(self.unset).1 | no_numbers as u8;
        if win64 {
            let behind = behind(integers) & 0xf;
            return (set | set_numbers) & behind == 0 && unset & behind == behind;
        }
        set & behind(integers) == 0
            && set_numbers & behind(numbers) == 0
            && (numbers >= 8 || unset & 1 << numbers != 0)
    }
}

/// What a call goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Called {
    Function(u64),
    /// The pointer at a fixed address.
    Slot(u64),
    /// A pointer in memory at an address the code computes, called like any
    /// function of the convention.
    Pointer,
    /// A pointer in a register: the address of a known function, or not.
    Register,
    /// A pointer in memory that may have a contract of its own: the resolver
    /// of a TLS descriptor is called by `lea rax, [descriptor]; call [rax]`
    /// and keeps every register but RAX.
    Unknown,
}

/// What a call leaves behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Left {
    /// The registers it destroys for certain.
    pub lost: Registers,
    /// What it returns is declared, and is nothing or no number.
    pub no_number: bool,
}

const RAX: Registers = 1;
const VECTORS: Registers = 0xff << 16;

/// The bit of `register`, or of the one it is a part of.
fn bit(register: Register) -> Registers {
    let full = register.full_register();
    if full.is_gpr64() {
        1 << full.number()
    } else if register.is_vector_register() && register.number() < 8 {
        1 << (16 + register.number())
    } else {
        0
    }
}

/// What the code of one function does with its frame, as far as it says
/// that no call in it passes a stack argument: each needs a store or a push.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Frame {
    /// The registers pushed so far and the bytes they take, before the frame
    /// is made.
    Pushing(Registers, i64),
    /// Bytes of the frame, and from the stack pointer to the return address;
    /// nothing below the return address was used.
    Unused(i64, i64),
    /// Used, or not followed.
    Other,
}

impl Frame {
    /// The home space a Microsoft x64 call leaves its callee.
    const HOME: i64 = 0x20;
    /// RBX, RBP, RSI, RDI and R12 to R15: one pushed a first time is saved.
    /// System V keeps no value in RSI and RDI.
    const SAVED: Registers = 0xf0e8;

    /// Whether a call with the frame as it is now passes nothing there.
    fn passes_nothing(self, win64: bool) -> bool {
        match self {
            Self::Pushing(..) => !win64,
            Self::Unused(..) => true,
            Self::Other => false,
        }
    }

    fn step(
        self,
        instruction: &Instruction,
        win64: bool,
        factory: &mut InstructionInfoFactory,
    ) -> Self {
        let above = match self {
            Self::Pushing(_, pushed) => pushed,
            Self::Unused(_, all) => all,
            Self::Other => return self,
        };
        let register = match instruction.op0_kind() {
            OpKind::Register => instruction.op0_register(),
            _ => Register::None,
        };
        let sized = match instruction.op1_kind() {
            OpKind::Immediate8to64 | OpKind::Immediate32to64 => {
                Some(instruction.immediate(1) as i64)
            }
            _ => None,
        };
        match (instruction.mnemonic(), self) {
            (Mnemonic::Push, Self::Pushing(saved, pushed)) => {
                let kept = if win64 {
                    Self::SAVED
                } else {
                    Self::SAVED & !(1 << 6 | 1 << 7)
                };
                let bit = if register.is_gpr64() {
                    bit(register)
                } else {
                    0
                };
                return if bit & kept & !saved != 0 {
                    Self::Pushing(saved | bit, pushed + 8)
                } else {
                    Self::Other
                };
            }
            (Mnemonic::Sub, Self::Pushing(_, pushed)) if register == Register::RSP => {
                return match sized {
                    Some(size) if size >= if win64 { Self::HOME } else { 0 } => {
                        Self::Unused(size, size + pushed)
                    }
                    _ => Self::Other,
                };
            }
            (Mnemonic::Add, Self::Unused(size, _))
                if register == Register::RSP && sized == Some(size) =>
            {
                return self;
            }
            (Mnemonic::Pop, _) if register.is_gpr64() && register != Register::RSP => return self,
            _ => {}
        }
        if matches!(
            instruction.flow_control(),
            FlowControl::Call | FlowControl::IndirectCall | FlowControl::Return
        ) {
            return self;
        }
        // The stack pointer as anything but the base of an address.
        let named = (0..instruction.op_count()).any(|at| {
            instruction.op_kind(at) == OpKind::Register
                && instruction.op_register(at).full_register() == Register::RSP
        });
        let moved = (factory.info(instruction).used_registers().iter()).any(|used| {
            used.register().full_register() == Register::RSP && used.access() != OpAccess::Read
        });
        let based = instruction.memory_base().full_register() == Register::RSP;
        let outside = instruction.memory_index() == Register::None
            && instruction.memory_base() == Register::RSP
            && instruction.mnemonic() != Mnemonic::Lea
            && instruction.memory_displacement64() as i64 >= above;
        if named || moved || based && !outside {
            Self::Other
        } else {
            self
        }
    }
}

/// What the code of one function says at a call or a jump out of it. Kept
/// once per function, without what the functions called destroy.
#[derive(Debug)]
struct Site {
    at: u64,
    /// `None` for a jump.
    called: Option<Called>,
    /// Registers written since the last call, on some way here.
    set: Registers,
    /// Registers written before one of the calls `crossed` (by position in
    /// the list of sites), on some way here: set still where that call keeps
    /// them. Empty where there are too many.
    old: Registers,
    crossed: Box<[u32]>,
    /// The call before, where nothing but the code in between leads here,
    /// the registers read or written since, and whether the RAX it left is
    /// read.
    before: Option<(u32, Registers, bool)>,
    /// No stack argument is stored.
    no_stack: bool,
}

/// The [`Site`]s of one function, by address.
#[derive(Debug, Default)]
pub(super) struct CallerFacts {
    sites: Vec<Site>,
    /// The function may store a stack argument for a call.
    stores_stack: bool,
    /// It jumps to another function through a pointer at no fixed address.
    jumps_away: bool,
    /// Not all of it was decoded.
    cut: bool,
}

/// The [`CallerFacts`] of the functions asked about so far: by entry, and whether
/// for Microsoft x64.
pub(super) type FactsByCaller = HashMap<(u64, bool), Option<Arc<CallerFacts>>>;

/// Registers set on the ways to one place, as in [`Site`].
#[derive(Clone, Default, PartialEq)]
struct Set {
    here: Registers,
    old: Registers,
    crossed: Vec<u32>,
    many: bool,
}

impl Set {
    /// Calls a place keeps apart.
    const MOST: usize = 12;

    /// Takes in what another way brings; whether that is more.
    fn join(&mut self, other: &Self) -> bool {
        let before = (self.here, self.old, self.crossed.len(), self.many);
        self.here |= other.here;
        self.old |= other.old;
        self.many |= other.many;
        for &call in &other.crossed {
            if !self.many && !self.crossed.contains(&call) {
                self.crossed.push(call);
            }
        }
        if self.many || self.crossed.len() > Self::MOST {
            self.many = true;
            self.crossed.clear();
        }
        before != (self.here, self.old, self.crossed.len(), self.many)
    }

    fn call(&mut self, call: u32) {
        *self = Self {
            here: 0,
            old: self.here | self.old,
            crossed: vec![call],
            many: false,
        };
    }
}

/// One instruction, for the walk that looks for the registers set.
enum Step {
    /// The registers written.
    Write(Registers),
    /// A call or a jump out of the function, by its position in the list.
    Site(u32),
    /// A jump in the function, and whether the code behind it goes on.
    Jump(u64, bool),
    /// A jump to a place not known.
    Dispatch,
    /// The code behind is not reached from here.
    End,
}

/// What the call `instruction` goes to. `loaded`: RAX holds what was last
/// loaded from memory other than the frame.
fn called(instruction: &Instruction, win64: bool, loaded: bool) -> Called {
    if let Some(target) = near_target(instruction) {
        Called::Function(target)
    } else if instruction.op0_kind() != OpKind::Memory {
        Called::Register
    } else if instruction.is_ip_rel_memory_operand() {
        Called::Slot(instruction.ip_rel_memory_address())
    } else if instruction.memory_base() == Register::None
        || instruction.memory_segment() == Register::FS
        || instruction.memory_segment() == Register::GS
        || !win64
            && !loaded
            && instruction.memory_base() == Register::RAX
            && instruction.memory_index() == Register::None
            && instruction.memory_displacement64() == 0
    {
        Called::Unknown
    } else {
        Called::Pointer
    }
}

/// Whether the jump `instruction` through a pointer leaves the function for
/// certain: one with the REX prefix with W set that MSVC gives a tail call and
/// no other jump (the unwinder tells the end of a function by it), or one
/// through a pointer at a fixed address or behind one in a register, as a tail
/// call through a table. A `goto *p` in C looks like the latter; but then the
/// addresses of its labels are `taken` somewhere.
fn leaves(instruction: &Instruction, bytes: &[u8], win64: bool, taken: bool) -> bool {
    win64 && bytes.first().is_some_and(|byte| byte & 0xf8 == 0x48)
        || !taken
            && instruction.op0_kind() == OpKind::Memory
            && instruction.memory_index() == Register::None
            && instruction.memory_base() != Register::None
}

/// Whether `instruction` may store the first stack argument of a call.
fn stores_stack(instruction: &Instruction, win64: bool) -> bool {
    let slot = if win64 { Frame::HOME } else { 0 };
    let from = instruction.memory_displacement64() as i64;
    instruction.op0_kind() == OpKind::Memory
        && instruction.memory_base() == Register::RSP
        && instruction.memory_index() == Register::None
        && !matches!(
            instruction.flow_control(),
            FlowControl::IndirectCall | FlowControl::IndirectBranch
        )
        && !matches!(instruction.mnemonic(), Mnemonic::Cmp | Mnemonic::Test)
        && from < slot + 8
        && from + instruction.memory_size().size().max(1) as i64 > slot
}

/// What was last written to RAX, as far as [`called`] asks.
fn loads_rax(instruction: &Instruction) -> bool {
    instruction.mnemonic() == Mnemonic::Mov
        && instruction.op0_kind() == OpKind::Register
        && instruction.op0_register() == Register::RAX
        && instruction.op1_kind() == OpKind::Memory
        && !matches!(
            instruction.memory_base(),
            Register::RSP | Register::RBP | Register::None
        )
}

impl CallerIndex {
    /// The argument registers of `convention` that some direct call of
    /// `entry` leaves unset, as the module says. `left` gives what a call
    /// leaves behind. Where one of the calls is in code that is not followed,
    /// nothing is claimed.
    pub fn unset_at_a_call(
        &self,
        entry: u64,
        convention: CallConvention,
        left: &mut dyn FnMut(Called) -> Left,
    ) -> UnsetArguments {
        let registers = argument_registers(convention);
        let win64 = convention == CallConvention::MicrosoftX64;
        if !win64 && convention != CallConvention::SysvAmd64 {
            return UnsetArguments::default();
        }
        // General registers by position, and the XMM registers.
        let general = (registers.iter())
            .filter_map(|name| number(name))
            .fold(0, |all, at| all | 1 << at);
        // The second half of a result.
        let half: Registers = if win64 { 0 } else { 1 << 2 };
        let numbers = if win64 { 0xf << 16 } else { VECTORS };
        let wanted = general | numbers;
        // The callers, and where each calls `entry` or jumps to it.
        let calls = targeted(&self.calls, entry)
            .iter()
            .map(|&(_, next)| next.wrapping_sub(5));
        let jumps = targeted(&self.jumps, entry).iter().map(|&(_, at)| at);
        let mut at: Vec<(u64, u64)> = Vec::new();
        for (site, call) in calls
            .map(|at| (at, true))
            .chain(jumps.map(|at| (at, false)))
        {
            match self.owner(site) {
                // A loop back to the first instruction.
                Some(owner) if owner == entry && !call => {}
                Some(owner) => at.push((owner, site)),
                // A function without unwind data may set the register
                // before its jump.
                None => match self.between_rows(site) {
                    Some((start, _)) if win64 => at.push((start, site)),
                    _ => return UnsetArguments::default(),
                },
            }
        }
        at.sort_unstable();
        // Not one unset, and every one set.
        let mut set = 0;
        let mut stores_stack = false;
        let mut places = Vec::with_capacity(at.len());
        for (owner, site) in at {
            let Some(facts) = self.caller_facts(owner, win64) else {
                return UnsetArguments::default();
            };
            stores_stack |= facts.stores_stack;
            match facts.sites.binary_search_by_key(&site, |site| site.at) {
                Ok(found) => {
                    set |= facts.sites[found].set & wanted;
                    places.push((facts, found));
                }
                // No instruction begins there.
                Err(_) if !facts.cut && self.rows_of.contains_key(&owner) => {}
                Err(_) => return UnsetArguments::default(),
            }
        }
        let (mut unset, mut no_stack) = (0, false);
        for (facts, found) in places {
            let site = &facts.sites[found];
            let mut lost = |call: u32| {
                let called = facts.sites[call as usize].called;
                called.map_or((Called::Unknown, Left::default()), |called| {
                    (called, left(called))
                })
            };
            if site.old & wanted & !set != 0 {
                let mut kept = if site.crossed.is_empty() { site.old } else { 0 };
                for &call in &site.crossed {
                    kept |= match lost(call) {
                        (Called::Register, _) => 0,
                        (_, left) => site.old & !left.lost,
                    };
                }
                set |= kept & wanted;
            }
            if site.called.is_none() {
                continue;
            }
            no_stack |= site.no_stack;
            let mut before = site.before;
            let mut open = wanted;
            let mut first = true;
            while let Some((call, touched, read)) = before {
                open &= !touched;
                if open & !unset == 0 {
                    break;
                }
                let (_, left) = lost(call);
                // A register a call may return something in is unset only
                // behind that call, where it returns nothing there.
                let results: Registers = if win64 { 0xf << 16 } else { 0b11 << 16 };
                if !first || !(left.no_number || win64 && read) {
                    open &= !results;
                }
                unset |= open & left.lost;
                open &= !results;
                first = false;
                before = facts.sites[call as usize].before;
            }
        }
        let (found, halves) = (unset & !half, unset & half);
        let positions = |mask: Registers| {
            registers
                .iter()
                .enumerate()
                .fold(mask >> 8 & 0xff00, |all, (index, name)| {
                    let has = number(name).is_some_and(|at| mask & (1 << at) != 0);
                    all | u32::from(has) << index
                }) as u16
        };
        let (mut unset, mut disputed) = (positions(found & !set), positions(found & set));
        let integers = positions(found) & 0xff;
        if !win64 && integers != 0 {
            // No register is skipped: where one passes nothing, none behind
            // it does.
            let behind = ((1 << registers.len()) - 1) & (!0u16 << integers.trailing_zeros());
            let last = u16::BITS - (positions(set) & behind).leading_zeros();
            unset = unset & 0xff00 | behind & u16::MAX.checked_shl(last).unwrap_or(0);
            disputed = disputed & 0xff00 | behind & !unset;
        }
        UnsetArguments {
            unset,
            disputed: disputed | positions(halves) & !unset,
            set: positions(set),
            no_stack: no_stack && !stores_stack,
        }
    }

    /// The code between two rows of the unwind table around `address`: of
    /// Microsoft x64 functions that call nothing and keep no register.
    fn between_rows(&self, address: u64) -> Option<(u64, u64)> {
        const MOST: u64 = 1 << 16;
        self.image_base?;
        let next = self.rows.partition_point(|&(start, _, _)| start <= address);
        let start = self.rows.get(next.checked_sub(1)?)?.1;
        let end = self.rows.get(next)?.0;
        (start <= address && address < end && end - start <= MOST).then_some((start, end))
    }

    /// Whether the code of the function at `entry` jumps to another function
    /// through a pointer that is at no fixed address: a compiler that sees it
    /// counts every volatile register as lost over its calls.
    pub fn jumps_away(&self, entry: u64, win64: bool) -> bool {
        if self.rows_of.contains_key(&entry) {
            return (self.caller_facts(entry, win64)).is_some_and(|facts| facts.jumps_away);
        }
        // The first block of a function without unwind data.
        const MOST: usize = 64;
        let Some(bytes) = self.code_at(entry).filter(|_| win64) else {
            return false;
        };
        let mut decoder = Decoder::with_ip(64, bytes, entry, DecoderOptions::NONE);
        for _ in 0..MOST {
            if !decoder.can_decode() {
                return false;
            }
            let at = decoder.position();
            let instruction = decoder.decode();
            if instruction.is_invalid() || instruction.flow_control() != FlowControl::Next {
                return !instruction.is_invalid()
                    && instruction.flow_control() == FlowControl::IndirectBranch
                    && !instruction.is_ip_rel_memory_operand()
                    && bytes.get(at).is_some_and(|byte| byte & 0xf8 == 0x48);
            }
        }
        false
    }

    /// What the function at `owner` says at its calls, computed once. `None`
    /// where not all of its code decodes.
    fn caller_facts(&self, owner: u64, win64: bool) -> Option<Arc<CallerFacts>> {
        let known = || {
            self.caller_facts
                .lock()
                .unwrap_or_else(|error| error.into_inner())
        };
        if let Some(known) = known().get(&(owner, win64)) {
            return known.clone();
        }
        let found = self.read_caller(owner, win64).map(Arc::new);
        known().insert((owner, win64), found.clone());
        found
    }

    fn read_caller(&self, owner: u64, win64: bool) -> Option<CallerFacts> {
        let between;
        let (rows, stated) = match self.rows_of.get(&owner) {
            Some(rows) => (rows.as_slice(), true),
            None => {
                between = [self.between_rows(owner)?];
                (&between[..], false)
            }
        };
        let inside = |address: u64| {
            rows.iter()
                .any(|&(start, end)| (start..end).contains(&address))
        };
        let taken = rows.iter().any(|&(start, end)| {
            let from = self.taken.partition_point(|&at| at <= start);
            self.taken.get(from).is_some_and(|&at| at < end)
        });
        let mut factory = InstructionInfoFactory::new();
        let mut facts = CallerFacts::default();
        let mut steps: Vec<(u64, Step)> = Vec::new();
        let mut frame = if stated && rows.first().is_some_and(|row| row.0 == owner) {
            Frame::Pushing(0, 0)
        } else {
            Frame::Other
        };
        let (mut dispatches, mut last) = (false, None);
        for &(start, end) in rows {
            let bytes = self.code_at(start)?;
            let bytes = bytes.get(..usize::try_from(end - start).ok()?)?;
            let mut decoder = Decoder::with_ip(64, bytes, start, DecoderOptions::NONE);
            let mut before: Option<(u32, Registers, bool)> = None;
            // RAX is as the call before left it; or it was loaded.
            let (mut result, mut loaded) = (false, false);
            // The code of one row may run on into the next.
            if last.is_some_and(|last| last != start) {
                steps.push((start - 1, Step::End));
            }
            last = Some(end);
            let mut instruction = Instruction::default();
            while decoder.can_decode() {
                let at = decoder.position();
                decoder.decode_out(&mut instruction);
                let here = instruction.ip();
                if instruction.is_invalid() {
                    // A table behind the code.
                    if dispatches {
                        facts.cut = true;
                        break;
                    }
                    return None;
                }
                if !targeted(&self.jumps, here).is_empty()
                    || taken && self.taken.binary_search(&here).is_ok()
                {
                    (before, loaded) = (None, false);
                }
                facts.stores_stack |= stores_stack(&instruction, win64);
                frame = frame.step(&instruction, win64, &mut factory);
                // Pushes before a System V call pass arguments.
                facts.stores_stack |=
                    !win64 && instruction.mnemonic() == Mnemonic::Push && frame == Frame::Other;
                let mut site = |called: Option<Called>, before, steps: &mut Vec<_>| {
                    let index = facts.sites.len() as u32;
                    facts.sites.push(Site {
                        at: here,
                        called,
                        set: 0,
                        old: 0,
                        crossed: Box::default(),
                        before,
                        no_stack: frame.passes_nothing(win64),
                    });
                    steps.push((here, Step::Site(index)));
                    index
                };
                let flow = instruction.flow_control();
                match flow {
                    FlowControl::Call | FlowControl::IndirectCall => {
                        let called = called(&instruction, win64, loaded);
                        let index = site(Some(called), before, &mut steps);
                        before = Some((index, 0, false));
                        (result, loaded) = (true, false);
                        continue;
                    }
                    FlowControl::UnconditionalBranch | FlowControl::ConditionalBranch => {
                        let on = flow == FlowControl::ConditionalBranch;
                        match near_target(&instruction) {
                            Some(target) if inside(target) => {
                                // Possibly to another function.
                                if !stated {
                                    site(None, None, &mut steps);
                                }
                                steps.push((here, Step::Jump(target, on)));
                            }
                            _ => {
                                site(None, None, &mut steps);
                                if !on {
                                    steps.push((here, Step::End));
                                }
                            }
                        }
                        if !on {
                            before = None;
                        }
                    }
                    FlowControl::IndirectBranch => {
                        if leaves(&instruction, &bytes[at..], win64, taken) {
                            facts.jumps_away |= !instruction.is_ip_rel_memory_operand();
                            steps.push((here, Step::End));
                        } else {
                            dispatches = true;
                            steps.push((here, Step::Dispatch));
                        }
                        before = None;
                        continue;
                    }
                    FlowControl::Return => {
                        steps.push((here, Step::End));
                        before = None;
                        continue;
                    }
                    FlowControl::Next => {}
                    _ => before = None,
                }
                let (mut read, mut written) = (0, 0);
                let mut whole = true;
                for used in factory.info(&instruction).used_registers() {
                    let bit = bit(used.register());
                    match used.access() {
                        OpAccess::Read | OpAccess::CondRead => read |= bit,
                        OpAccess::None | OpAccess::NoMemAccess => {}
                        access => {
                            written |= bit;
                            whole &= bit != RAX || access == OpAccess::Write;
                        }
                    }
                }
                // `or eax, -1` and `sbb eax, eax` need nothing of the RAX
                // they change, and a push may only make room.
                let addressed = [instruction.memory_base(), instruction.memory_index()]
                    .iter()
                    .any(|register| register.full_register() == Register::RAX);
                let reads_result = result
                    && read & RAX != 0
                    && (written & RAX == 0 || addressed)
                    && instruction.mnemonic() != Mnemonic::Push;
                if let Some((_, touched, rax)) = &mut before {
                    *touched |= read | written;
                    *rax |= reads_result;
                }
                if written & RAX != 0 {
                    result = false;
                    loaded = whole && loads_rax(&instruction);
                }
                if written & !RAX != 0 {
                    steps.push((here, Step::Write(written)));
                }
            }
        }
        if dispatches || !stated {
            // What leads to a place in this function is not all known.
            for site in &mut facts.sites {
                (site.before, site.no_stack) = (None, false);
            }
        }
        find_set(&steps, &mut facts.sites)?;
        facts.sites.sort_by_key(|site| site.at);
        Some(facts)
    }
}

/// Fills in the registers set at each of `sites`, whichever way the code
/// goes. `None` where that takes too long.
fn find_set(steps: &[(u64, Step)], sites: &mut [Site]) -> Option<()> {
    /// Times the code is gone through.
    const MOST: usize = 24;
    let mut labels: HashMap<u64, Set> = HashMap::new();
    for (_, step) in steps {
        if let Step::Jump(target, _) = step {
            labels.entry(*target).or_default();
        }
    }
    let mut order: Vec<u64> = labels.keys().copied().collect();
    order.sort_unstable();
    let mut anywhere = Set::default();
    for _ in 0..MOST {
        let mut changed = false;
        let mut now = Set::default();
        let mut next = 0;
        for (here, step) in steps {
            while let Some(label) = order.get(next).filter(|&label| label <= here) {
                now.join(&labels[label]);
                next += 1;
            }
            match step {
                Step::Write(registers) => now.here |= registers,
                Step::Site(index) => {
                    let site = &mut sites[*index as usize];
                    (site.set, site.old) = (now.here, now.old);
                    if now.many {
                        site.crossed = Box::default();
                    } else if *site.crossed != *now.crossed {
                        site.crossed = now.crossed.clone().into_boxed_slice();
                    }
                    if site.called.is_some() {
                        now.call(*index);
                    }
                }
                Step::Jump(target, on) => {
                    changed |= (labels.get_mut(target)).is_some_and(|label| label.join(&now));
                    if !on {
                        now = anywhere.clone();
                    }
                }
                Step::Dispatch => {
                    changed |= anywhere.join(&now);
                    now = anywhere.clone();
                }
                Step::End => now = anywhere.clone(),
            }
        }
        if !changed {
            return Some(());
        }
    }
    None
}

#[cfg(test)]
#[path = "unset_arguments_tests.rs"]
mod tests;
