//! Argument registers a caller leaves unset (Microsoft x64): the direct calls
//! of a function at which an argument register holds nothing, because an
//! earlier call destroyed it and nothing was written there since.
//!
//! A compiler gives every parameter a call passes a value, and all direct
//! calls of one function pass the same parameters in the same registers. So
//! one such call shows that the register passes none, whatever the function's
//! own code hands on from there. Each register is asked for by itself: an empty
//! class passed by value takes a position, leaves its register unset, and says
//! nothing about the positions behind it.
//!
//! That fails where the linker merged functions of the same code and different
//! parameters (`/OPT:ICF`), so only images that show that it did not are asked
//! ([`keeps_equal_functions`]). It fails as well where the source passes a
//! variable it never set.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use iced_x86::{
    Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory, Mnemonic, OpAccess,
    OpKind, Register,
};

use super::super::register_flow::Registers;
use super::{
    CallerIndex, MAX_UNWIND_ROWS, PeLayout, UNW_FLAG_CHAININFO, UNW_FLAG_HANDLERS, near_target,
    targeted,
};

/// What the direct calls of one function say of its four positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UnsetArguments {
    /// Bit N: some call leaves the integer register of position N unset.
    pub integers: u8,
    /// Bit N: some call leaves XMM N unset.
    pub numbers: u8,
    /// Some caller has no room for a stack argument.
    pub no_stack: bool,
}

impl UnsetArguments {
    /// Whether the callee takes nothing in the positions behind the first
    /// `shown`.
    pub fn nothing_behind(self, shown: usize) -> bool {
        let behind = 0xfu8 & 0xfu8.checked_shl(shown as u32).unwrap_or(0);
        self.integers & self.numbers & behind == behind
    }
}

/// What a call goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Called {
    Function(u64),
    /// The pointer at a fixed address.
    Slot(u64),
    /// Any other pointer.
    Pointer,
}

/// The integer registers of the positions, and XMM0 to XMM3.
const POSITIONS: [u32; 4] = [1, 2, 8, 9];
const NUMBERS: u32 = 16;
const RAX: Registers = 1;

/// The bit of `register`, or of the one it is a part of.
fn bit(register: Register) -> Registers {
    let full = register.full_register();
    if full.is_gpr64() {
        1 << full.number()
    } else if register.is_vector_register() && register.number() < 8 {
        1 << (NUMBERS as usize + register.number())
    } else {
        0
    }
}

/// A call in one function.
#[derive(Debug)]
struct Site {
    at: u64,
    called: Called,
    /// The call before, where nothing but the code in between leads here, the
    /// registers read or written since, and whether the RAX it left is read.
    before: Option<(usize, Registers, bool)>,
}

/// The calls of one function, by address.
#[derive(Debug, Default)]
pub(super) struct CallerFacts {
    sites: Vec<Site>,
    /// The frame has the home space of the registers and no more, so that no
    /// call has a stack argument.
    home_only: bool,
}

/// The [`CallerFacts`] of the functions asked about so far, by entry.
pub(super) type FactsByCaller = HashMap<u64, Option<Arc<CallerFacts>>>;

impl CallerIndex {
    /// What the direct calls of `entry` leave unset, as the module says. `lost`
    /// gives the registers a call destroys for certain.
    pub fn unset_at_a_call(
        &self,
        entry: u64,
        lost: &mut dyn FnMut(Called) -> Registers,
    ) -> UnsetArguments {
        let mut found = UnsetArguments::default();
        if !self.keeps_equal {
            return found;
        }
        let mut unset: Registers = 0;
        for &(_, next) in targeted(&self.calls, entry) {
            let site = next.wrapping_sub(5);
            let Some(facts) = self.owner(site).and_then(|owner| self.caller_facts(owner)) else {
                continue;
            };
            let Ok(at) = facts.sites.binary_search_by_key(&site, |site| site.at) else {
                continue;
            };
            found.no_stack |= facts.home_only;
            let (mut open, mut before) = (!unset, facts.sites[at].before);
            let mut returned = true;
            while let Some((call, touched, read)) = before {
                let site = &facts.sites[call];
                open &= !touched;
                // XMM0, and up to XMM3 under `__vectorcall`, may hold what a
                // call returned, unless that was an integer.
                if !(returned && read) {
                    open &= !(0xf << NUMBERS);
                }
                returned = false;
                unset |= open & lost(site.called);
                before = site.before;
            }
        }
        for (position, register) in POSITIONS.into_iter().enumerate() {
            found.integers |= u8::from(unset & 1 << register != 0) << position;
        }
        found.numbers = (unset >> NUMBERS) as u8 & 0xf;
        found
    }

    /// Whether the code at `entry` runs straight to a jump to another function
    /// through a pointer: a compiler that sees it counts every volatile
    /// register as lost over its calls. MSVC gives such a jump, and no other,
    /// the REX prefix with W set.
    pub fn jumps_away(&self, entry: u64) -> bool {
        const MOST: usize = 64;
        let Some(bytes) = self.code_at(entry) else {
            return false;
        };
        let mut decoder = Decoder::with_ip(64, bytes, entry, DecoderOptions::NONE);
        for _ in 0..MOST {
            let at = decoder.position();
            let instruction = decoder.decode();
            if instruction.is_invalid() || instruction.flow_control() != FlowControl::Next {
                return !instruction.is_invalid()
                    && instruction.flow_control() == FlowControl::IndirectBranch
                    && !instruction.is_ip_rel_memory_operand()
                    && leaves(&bytes[at..]);
            }
        }
        false
    }

    /// What the function at `owner` says at its calls, computed once.
    fn caller_facts(&self, owner: u64) -> Option<Arc<CallerFacts>> {
        let known = || {
            self.caller_facts
                .lock()
                .unwrap_or_else(|error| error.into_inner())
        };
        if let Some(known) = known().get(&owner) {
            return known.clone();
        }
        let found = self.read_caller(owner).map(Arc::new);
        known().insert(owner, found.clone());
        found
    }

    /// `None` where not all of its code decodes, or it has a jump to a place not
    /// known: a label may be reached with a register set.
    fn read_caller(&self, owner: u64) -> Option<CallerFacts> {
        let mut factory = InstructionInfoFactory::new();
        let mut sites: Vec<Site> = Vec::new();
        // Bytes the frame has below the registers saved.
        let mut room = None;
        let rows = self.rows_of.get(&owner)?;
        for &(start, end) in rows {
            let bytes = self.code_at(start)?;
            let bytes = bytes.get(..usize::try_from(end - start).ok()?)?;
            let mut decoder = Decoder::with_ip(64, bytes, start, DecoderOptions::NONE);
            let mut before: Option<(usize, Registers, bool)> = None;
            // RAX is as the call before left it.
            let mut result = false;
            while decoder.can_decode() {
                let at = decoder.position();
                let instruction = decoder.decode();
                if instruction.is_invalid() {
                    return None;
                }
                let here = instruction.ip();
                if !targeted(&self.jumps, here).is_empty()
                    || self.taken.binary_search(&here).is_ok()
                {
                    before = None;
                }
                match instruction.flow_control() {
                    FlowControl::Call | FlowControl::IndirectCall => {
                        let called = if let Some(target) = near_target(&instruction) {
                            Called::Function(target)
                        } else if instruction.is_ip_rel_memory_operand() {
                            Called::Slot(instruction.ip_rel_memory_address())
                        } else {
                            Called::Pointer
                        };
                        sites.push(Site {
                            at: here,
                            called,
                            before,
                        });
                        before = Some((sites.len() - 1, 0, false));
                        result = true;
                        continue;
                    }
                    FlowControl::IndirectBranch if !leaves(&bytes[at..]) => return None,
                    FlowControl::Next | FlowControl::ConditionalBranch => {}
                    _ => {
                        before = None;
                        continue;
                    }
                }
                let (mut read, mut written) = (0, 0);
                for used in factory.info(&instruction).used_registers() {
                    let bit = bit(used.register());
                    match used.access() {
                        OpAccess::Read | OpAccess::CondRead => read |= bit,
                        OpAccess::None | OpAccess::NoMemAccess => {}
                        _ => written |= bit,
                    }
                }
                if written & 1 << 4 != 0 {
                    let size = (instruction.op_count() == 2
                        && instruction.op1_kind() == OpKind::Immediate8to64)
                        .then(|| instruction.immediate(1));
                    room = match (instruction.mnemonic(), room) {
                        (Mnemonic::Push, None) => None,
                        (Mnemonic::Sub, None) => size.or(Some(0)),
                        (Mnemonic::Add, Some(_)) if size == room => room,
                        (Mnemonic::Pop, Some(_)) => room,
                        _ => Some(0),
                    };
                }
                // `or eax, -1` and `sbb eax, eax` need nothing of the RAX they
                // change, and a push may only make room.
                let addressed = [instruction.memory_base(), instruction.memory_index()]
                    .iter()
                    .any(|register| register.full_register() == Register::RAX);
                if let Some((_, touched, reads_result)) = &mut before {
                    *touched |= read | written;
                    *reads_result |= result
                        && read & RAX != 0
                        && (written & RAX == 0 || addressed)
                        && instruction.mnemonic() != Mnemonic::Push;
                }
                result &= written & RAX == 0;
            }
        }
        sites.sort_by_key(|site| site.at);
        Some(CallerFacts {
            sites,
            home_only: room == Some(0x20),
        })
    }
}

/// Whether a jump through a pointer, of the code `bytes`, leaves the function
/// ([`CallerIndex::jumps_away`]).
fn leaves(bytes: &[u8]) -> bool {
    bytes.first().is_some_and(|byte| byte & 0xf8 == 0x48)
}

/// Groups of equal functions that show that none were merged, and the
/// functions in each.
const GROUPS: usize = 8;
const EQUAL: usize = 3;

/// Whether the linker left functions of the same code apart, so that no
/// address stands for two.
///
/// `/OPT:ICF` merges equal functions that the linker may also drop (COMDAT),
/// which with `/Gy-` are not all. The scalar deleting destructor the compiler
/// makes for a class is one always. Classes that add nothing to destroy have
/// the same one: it stores the table of the base, calls `operator delete` if
/// the flag is set, and has no address of the class itself. Merged, one is
/// left in each section of the image; the one of the base stays beside it, as
/// its own table, which names it, cannot be equal to another. So [`EQUAL`] of
/// them, in [`GROUPS`] groups, are in no image linked so. One with a handler
/// has unwind data of its own and is not counted.
pub(super) fn keeps_equal_functions(
    code: &[(u64, Vec<u8>)],
    data: &[(u64, Vec<u8>)],
    pe: &PeLayout,
) -> bool {
    let word = |address: u64| -> Option<u32> {
        let at = data.partition_point(|(start, _)| *start <= address);
        let (start, bytes) = data.get(at.checked_sub(1)?)?;
        let from = usize::try_from(address - start).ok()?;
        let bytes = bytes.get(from..from.checked_add(4)?)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };
    let Some(directory) = pe.exception_directory.clone() else {
        return false;
    };
    let mut groups: HashMap<(usize, Vec<u8>, Vec<u64>), usize> = HashMap::new();
    for row in directory.step_by(12).take(MAX_UNWIND_ROWS) {
        let (Some(begin), Some(end), Some(unwind)) = (word(row), word(row + 4), word(row + 8))
        else {
            break;
        };
        let flags =
            word(pe.image_base.wrapping_add(u64::from(unwind))).unwrap_or(u32::MAX) as u8 >> 3;
        if flags & (UNW_FLAG_CHAININFO | UNW_FLAG_HANDLERS) != 0 {
            continue;
        }
        let start = pe.image_base.wrapping_add(u64::from(begin));
        let Some((section, bytes)) = code.iter().enumerate().find_map(|(at, (base, bytes))| {
            let from = usize::try_from(start.checked_sub(*base)?).ok()?;
            let to = from.checked_add(usize::try_from(end.checked_sub(begin)?).ok()?)?;
            Some((at, bytes.get(from..to)?))
        }) else {
            continue;
        };
        if let Some((shape, targets)) = deleting_destructor(bytes, start, code) {
            *groups.entry((section, shape, targets)).or_default() += 1;
        }
    }
    groups.values().filter(|&&equal| equal >= EQUAL).count() >= GROUPS
}

/// The code of a deleting destructor without the addresses in it, and these:
/// a function that stores a table into an object, tests the lowest bit of a
/// register, calls and returns.
fn deleting_destructor(
    bytes: &[u8],
    start: u64,
    code: &[(u64, Vec<u8>)],
) -> Option<(Vec<u8>, Vec<u64>)> {
    const MOST: usize = 512;
    if bytes.len() > MOST {
        return None;
    }
    let mut decoder = Decoder::with_ip(64, bytes, start, DecoderOptions::NONE);
    let (mut shape, mut targets) = (bytes.to_vec(), Vec::new());
    let (mut tables, mut stored, mut tested, mut calls) = (HashSet::new(), false, false, false);
    let mut last = Instruction::default();
    while decoder.can_decode() {
        let at = decoder.position();
        decoder.decode_out(&mut last);
        if last.is_invalid() {
            return None;
        }
        let constants = decoder.get_constant_offsets(&last);
        let mut out = |address: u64, offset: usize, size: usize| {
            targets.push(address);
            shape[at + offset..at + offset + size].fill(0);
        };
        if last.is_ip_rel_memory_operand() {
            let address = last.ip_rel_memory_address();
            out(
                address,
                constants.displacement_offset(),
                constants.displacement_size(),
            );
            let in_code = code.iter().any(|(base, bytes)| {
                address
                    .checked_sub(*base)
                    .is_some_and(|at| at < bytes.len() as u64)
            });
            if last.mnemonic() == Mnemonic::Lea && !in_code {
                tables.insert(last.op0_register());
                continue;
            }
        } else if let Some(target) = near_target(&last)
            && !(start..start + bytes.len() as u64).contains(&target)
        {
            out(
                target,
                constants.immediate_offset(),
                constants.immediate_size(),
            );
        }
        calls |= matches!(
            last.flow_control(),
            FlowControl::Call | FlowControl::IndirectCall
        );
        stored |= last.mnemonic() == Mnemonic::Mov
            && last.op0_kind() == OpKind::Memory
            && last.op1_kind() == OpKind::Register
            && tables.contains(&last.op1_register())
            && last.memory_base().is_gpr64()
            && last.memory_base() != Register::RSP
            && last.memory_index() == Register::None
            && last.memory_displacement64() == 0;
        tested |= last.mnemonic() == Mnemonic::Test
            && last.op0_kind() == OpKind::Register
            && matches!(last.op1_kind(), OpKind::Immediate8 | OpKind::Immediate32)
            && last.immediate(1) == 1;
    }
    (stored && tested && calls && last.flow_control() == FlowControl::Return)
        .then_some((shape, targets))
}
