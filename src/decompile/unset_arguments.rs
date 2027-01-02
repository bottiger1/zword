//! Argument registers a caller leaves unset: the direct calls of a function
//! at which an argument register holds nothing the caller can rely on, because
//! an earlier call destroyed it and nothing was written there since.
//!
//! A compiler gives every parameter a call passes a value, and all direct
//! calls of one function pass the same parameters in the same registers. So
//! one such call shows that the register passes none, whatever it holds at
//! the other calls and whatever the function's own code hands on from there.
//! Under Microsoft x64 each register is asked for by itself: an empty class
//! passed by value takes a position and leaves its register unset, and says
//! nothing about the positions behind it. System V skips no integer register:
//! behind an unset one none passes anything.
//!
//! What counts is a run of instructions from an earlier call to the call
//! asked about, in the rows the unwind table gives one function:
//!
//! - nothing jumps into the run from elsewhere. A label there may be reached
//!   with the register set, where the earlier call does not return. Direct
//!   jumps are in the index; a function with a jump through a table, or
//!   through a register that may come from one, is not asked;
//! - the earlier call destroys the register ([`Called`], answered by whoever
//!   asks), and nothing in the run reads or writes any part of it since;
//! - the register does not hold what the earlier call returned. A call
//!   returns in RAX or in XMM0, System V also in XMM1: these count only where
//!   the code goes on to read the RAX the call left. System V returns in RDX
//!   too, which is never found unset by itself, and a structure of an integer
//!   and a number in RAX and XMM0: whoever asks leaves out the XMM0 of a call
//!   that may.
//!
//! A linker may merge two functions of the same code of which one has more
//! parameters, `void f() { g(); }` and `void h(int n) { k(n); }` with `g` and
//! `k` in the same slot of two tables, and a source may pass a variable it
//! never set. So nothing is claimed of a register that another of the calls
//! looked at sets, with neither a read of it nor a branch before that call.
//! The value may as well be left over from other code: such a register is
//! given as disputed, for a call whose text shows it. Every register a call
//! sets is given as well: one that a text leaves out is no unset one.
//! Claimed all the same, and false, where every other call only hands on what
//! its own function received there.

use iced_x86::{
    Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory, Mnemonic, OpAccess,
    OpKind, Register,
};

use super::super::calls::argument_registers;
use super::super::register_flow::{Registers, number};
use super::{CallerIndex, MAX_READERS, near_target, targeted};
use crate::ir::CallConvention;

/// Bytes of callers one answer decodes.
const MAX_BYTES: u64 = 4 << 20;

/// What the direct calls of one function say of its argument registers: bit N
/// for position N of [`argument_registers`], bit `8 + N` for XMM N.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UnsetArguments {
    /// Some call leaves the register unset, and none is seen to set it.
    pub unset: u16,
    /// Some call leaves the register unset, and another sets it; or it is the
    /// RDX of System V, where the call before may have left a result.
    pub disputed: u16,
    /// Some call is seen to set the register before it; an integer register
    /// with no branch in between, as for `disputed`.
    pub set: u16,
    /// Some call stores no stack argument.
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
    /// A pointer in memory at an address the code computes.
    Pointer,
}

const RAX: Registers = 1;
const GENERAL: Registers = 0xffff;
/// In the registers found: the caller stored no stack argument.
const STACK: Registers = 1 << 31;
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

/// Whether `instruction` may be the jump of a `switch`: one through a table,
/// or through a register. MSVC gives a jump to another function through a
/// register a REX prefix with W set, which the jump does not need: the
/// unwinder tells the end of a function by it.
fn may_dispatch(instruction: &Instruction, bytes: &[u8], win64: bool) -> bool {
    if instruction.flow_control() != FlowControl::IndirectBranch {
        return false;
    }
    match instruction.op0_kind() {
        OpKind::Memory => {
            instruction.memory_index() != Register::None
                || instruction.memory_base() == Register::None
        }
        _ => !(win64 && bytes.first().is_some_and(|byte| byte & 0xf8 == 0x48)),
    }
}

impl CallerIndex {
    /// The argument registers of `convention` that some direct call of
    /// `entry` leaves unset, as the module says. `destroys` gives the
    /// registers a call destroys for certain. A limit reached, code outside
    /// the unwind table and anything else not followed claim nothing.
    pub fn unset_at_a_call(
        &self,
        entry: u64,
        convention: CallConvention,
        destroys: &mut dyn FnMut(Called) -> Registers,
    ) -> UnsetArguments {
        let registers = argument_registers(convention);
        let win64 = convention == CallConvention::MicrosoftX64;
        if !win64 && convention != CallConvention::SysvAmd64 {
            return UnsetArguments::default();
        }
        // General registers by position, and the XMM registers.
        let mut wanted = registers
            .iter()
            .filter_map(|name| number(name))
            .fold(0, |all, at| all | 1 << at)
            | STACK
            | if win64 { 0xf << 16 } else { VECTORS };
        // The second half of a result.
        let half: Registers = if win64 { 0 } else { 1 << 2 };
        wanted &= !half;
        let (mut found, mut passed, mut any): (Registers, Registers, Registers) = (0, 0, 0);
        let mut halves: Registers = 0;
        let mut left = MAX_BYTES;
        let mut factory = InstructionInfoFactory::new();
        for &(_, next) in targeted(&self.calls, entry).iter().take(MAX_READERS) {
            let Some((unset, set, all_set)) = self.unset_before(
                next.wrapping_sub(5),
                win64,
                &mut left,
                &mut factory,
                destroys,
            ) else {
                continue;
            };
            found |= unset & wanted;
            halves |= unset & half;
            passed |= set;
            any |= all_set;
        }
        let positions = |mask: Registers| {
            registers
                .iter()
                .enumerate()
                .fold(mask >> 8 & 0xff00, |all, (index, name)| {
                    let has = number(name).is_some_and(|at| mask & (1 << at) != 0);
                    all | u32::from(has) << index
                }) as u16
        };
        let (mut unset, mut disputed) = (positions(found & !passed), positions(found & passed));
        let integers = positions(found) & 0xff;
        if !win64 && integers != 0 {
            // No register is skipped: where one passes nothing, none behind
            // it does.
            let behind = ((1 << registers.len()) - 1) & (!0u16 << integers.trailing_zeros());
            let set = u16::BITS - (positions(passed) & behind).leading_zeros();
            unset = unset & 0xff00 | behind & u16::MAX.checked_shl(set).unwrap_or(0);
            disputed = disputed & 0xff00 | behind & !unset;
        }
        UnsetArguments {
            unset,
            disputed: disputed | positions(halves) & !unset,
            set: positions(passed & GENERAL | any & VECTORS),
            no_stack: found & STACK != 0,
        }
    }

    /// The registers unset at the call at `site`, and those set before it
    /// that no instruction reads in between: with no branch in between either,
    /// and wherever a branch is.
    fn unset_before(
        &self,
        site: u64,
        win64: bool,
        left: &mut u64,
        factory: &mut InstructionInfoFactory,
        destroys: &mut dyn FnMut(Called) -> Registers,
    ) -> Option<(Registers, Registers, Registers)> {
        let owner = self.owner(site)?;
        let rows = self.rows_of.get(&owner)?;
        let mut answer = None;
        let mut frame = if rows.first().is_some_and(|row| row.0 == owner) {
            Frame::Pushing(0, 0)
        } else {
            Frame::Other
        };
        // The XMM registers a call returns in.
        let returned: Registers = if win64 { 1 << 16 } else { 0b11 << 16 };
        for &(start, end) in rows {
            *left = left.checked_sub(end.checked_sub(start)?)?;
            let bytes = self.code_at(start)?;
            let bytes = &bytes[..usize::try_from(end - start).ok()?.min(bytes.len())];
            let mut decoder = Decoder::with_ip(64, bytes, start, DecoderOptions::NONE);
            // Unset for certain; and unset if the last call returned nothing
            // there.
            let (mut unset, mut waiting): (Registers, Registers) = (0, 0);
            let (mut set, mut any): (Registers, Registers) = (0, 0);
            let mut instruction = Instruction::default();
            while decoder.can_decode() {
                let at = decoder.position();
                decoder.decode_out(&mut instruction);
                let here = instruction.ip();
                if instruction.is_invalid() {
                    // Data behind the code; no answer where the call is
                    // behind it.
                    frame = Frame::Other;
                    break;
                }
                if may_dispatch(&instruction, &bytes[at..], win64) {
                    return None;
                }
                if !targeted(&self.jumps, here).is_empty() {
                    (unset, waiting) = (0, 0);
                }
                if here == site {
                    answer = Some((unset, set, any));
                }
                frame = frame.step(&instruction, win64, factory);
                match instruction.flow_control() {
                    FlowControl::Next | FlowControl::ConditionalBranch => {
                        for used in factory.info(&instruction).used_registers() {
                            let bit = bit(used.register());
                            if matches!(
                                used.access(),
                                OpAccess::Write
                                    | OpAccess::ReadWrite
                                    | OpAccess::CondWrite
                                    | OpAccess::ReadCondWrite
                            ) {
                                set |= bit;
                                any |= bit;
                            } else if used.access() == OpAccess::Read {
                                set &= !bit;
                                any &= !bit;
                            }
                            if bit == RAX
                                && matches!(
                                    used.access(),
                                    OpAccess::Read | OpAccess::ReadWrite | OpAccess::CondRead
                                )
                            {
                                unset |= waiting;
                            }
                            if bit == RAX {
                                waiting = 0;
                            }
                            unset &= !bit;
                            waiting &= !bit;
                        }
                        // What was set before a branch may be for the way
                        // that does not come to the call.
                        if instruction.flow_control() == FlowControl::ConditionalBranch {
                            set = 0;
                        }
                    }
                    FlowControl::Call | FlowControl::IndirectCall => {
                        let called = if let Some(target) = near_target(&instruction) {
                            Some(Called::Function(target))
                        } else if instruction.op0_kind() != OpKind::Memory {
                            None
                        } else if instruction.is_ip_rel_memory_operand() {
                            Some(Called::Slot(instruction.ip_rel_memory_address()))
                        } else {
                            Some(Called::Pointer)
                        };
                        let gone = called.map_or(0, &mut *destroys) | unset;
                        unset = gone & GENERAL & !RAX;
                        waiting = gone & returned;
                        unset |= gone & VECTORS & !returned;
                        (set, any) = (0, 0);
                    }
                    _ => (unset, waiting, set, any) = (0, 0, 0, 0),
                }
            }
        }
        let stack = if frame.passes_nothing(win64) {
            STACK
        } else {
            0
        };
        answer.map(|(unset, set, any)| (unset & !STACK | stack, set, any))
    }
}

#[cfg(test)]
#[path = "unset_arguments_tests.rs"]
mod tests;
