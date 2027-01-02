//! Which argument registers a function of the image reads before it writes
//! them: what call recovery may show at a call whose caller hands the
//! callee registers it never set itself (a wrapper that forwards its own
//! arguments, a tail jump).
//!
//! The answer is read from the callee's own instructions. The function at
//! the address is traversed and lifted as any other, and its pruned SSA
//! built without simplification. An argument register counts as read when
//! its entry value is an operand of something the body computes, stores,
//! compares or jumps through; a join of it counts when the join does. A
//! register the body only hands on to another function of the image (as
//! the same argument register of a call under the same convention, or
//! still in place at a direct tail jump) counts when that function reads
//! it, followed a bounded number of steps, and so does one returned in RAX
//! (`mov rax, rdi; ret`), whose value the caller receives. Nothing else
//! counts: another register merely observed at a return, a register handed
//! to an import, or a register the body never mentions.
//!
//! All of it is a lower bound. A traversal or a build stopped by a limit
//! reports what it saw; a callee that cannot be analysed has no answer. A
//! register reported read is read on some path of the callee's own code,
//! so an argument shown from it is never one the callee ignores. Partial
//! register writes (`Insert`) carry the old value only when something
//! reads the merged value, and the low bits of a register (`Extract`) read
//! it only when something reads them.
//!
//! The stack parameters a body reads are the slots above the convention's
//! incoming stack base that it loads and never stores, at addresses
//! computed from its entry stack pointer by constant steps: the same rule
//! that names the `stack_<offset>` parameters of its own header. A direct
//! jump to another function of the image in tail position (the stack
//! pointer as at entry, as a thunk leaves it) hands that function the
//! caller's stack arguments: the slots it reads count, except those the
//! body stored. A jump through a pointer to a destination the body does
//! not know may load any of them ([`BodyReads::unknown_exit`]). Stack
//! slots are not followed into called functions, whose own stack
//! arguments start below the return address the call pushes.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt;
use std::mem::Discriminant;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use crate::analysis::Limits;
use crate::image::{Image, OwnedSnapshot};
use crate::ir::{
    BinaryOp, CallConvention, ControlTarget, Effect, FunctionIr, Location, Value,
    lift_function_for_schema,
};
use crate::ssa::Variable;

use super::argument_losses;
use super::calls::{
    Held, MAX_STACK_ARGUMENTS, PAST_STACK_ARGUMENTS, PartKind, PartOwner, STACK_ARGUMENT_HANDED,
    STACK_ARGUMENTS_BY_ADDRESS, argument_registers, incoming_stack_base, stack_argument_slot_bytes,
    stack_pointer,
};
use super::hir::{ArgLoc, Function, Op, RetLoc, Target, Terminator, ValueId};
use super::library_types::{BodyReturn, BodySignature};
use super::passed_numbers::Passed;
use super::profile::ProfileId;
use super::register_flow::{Late, LateUses, Registers, Writes};
use super::return_uses::{CallerIndex, DirectReads, UnreadResult};
use super::ssa_build::{self, BuildOptions};

/// Bounds of one callee's traversal: wrappers and argument checks are
/// short, and a lower bound is all that is promised.
const LIMITS: Limits = Limits {
    max_instructions: 512,
    max_blocks: 64,
};
/// Construction work for one callee.
const WORK_BUDGET: u64 = 500_000;
/// Functions a chain of forwarding wrappers is followed through.
pub const MAX_DEPTH: usize = 3;
/// Functions a chain of callees is followed through for what they leave in
/// the result registers ([`resolve_float_results`]): any function a callee
/// calls decides that, so the chains are longer than wrapper chains.
pub const MAX_RESULT_DEPTH: usize = 5;
/// Function bodies one answer looks at, the queried one included: each
/// body may forward to many functions, so the depth alone does not bound
/// the work of one query.
pub const MAX_BODIES: usize = 64;
/// As [`MAX_DEPTH`] and [`MAX_BODIES`], for what a register carries
/// ([`StoredReads::number_arguments`]): callees and callers together.
const MAX_NUMBER_DEPTH: usize = 6;
const MAX_NUMBER_BODIES: usize = 512;
/// Calls, and jumps, of a function looked at for what they pass.
const MAX_NUMBER_SITES: usize = 1024;
/// Answers one process keeps per image.
const MAX_CACHED: usize = 1 << 18;

/// What one function's body does with its argument registers, as masks
/// over [`argument_registers`] of the convention (bit `i` for the `i`th
/// register).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BodyReads {
    /// Registers whose entry value the body itself reads.
    pub direct: u32,
    /// Registers handed unchanged to another function of the image, by its
    /// address: the same register of a direct call under the convention,
    /// or the register still in place at a direct jump out of the body.
    pub forwarded: Vec<(u64, u32)>,
    /// Registers handed unchanged to another function of the image in
    /// another argument register, by its address: the entry value of the
    /// register of bit `.1` passed in that of bit `.2` (`rdx` as the third
    /// argument of a call that takes a new second one).
    pub moved: Vec<(u64, u32, u32)>,
    /// Stack parameter slots the body loads and never stores: bit `k` for
    /// the slot `k` words above the convention's incoming stack base.
    /// `calls::STACK_ARGUMENTS_BY_ADDRESS` and `STACK_ARGUMENT_HANDED`: it
    /// also takes slots by their address ([`slots_by_address`]).
    pub stack: u32,
    /// Stack parameter slots the body stores, by the same bits.
    pub stack_stored: u32,
    /// Functions of the image the body jumps to in tail position (its
    /// stack pointer as at entry), by address: their stack parameters are
    /// the slots the body's caller wrote, unless the body stores them.
    pub stack_forwarded: Vec<u64>,
    /// Stack parameter slots the body loads more than their low 32 bits
    /// of, by the same bits: a load wider than 32 bits, or one that does
    /// not start at the slot.
    pub stack_wide: u32,
    /// As [`Self::stack_wide`], for loads past the low 8 and the low 16
    /// bits of a slot.
    pub stack_wide_narrow: [u32; 2],
    /// Stack parameter slots the body computes with as a `float`: scalar
    /// single-precision instructions take each some way, every access of it
    /// reads its low 32 bits into an XMM register, and no address of the
    /// frame that is used as a value reaches it.
    pub stack_single: u32,
    /// Whether some exit jumps through a pointer to a destination the body
    /// does not know, which may load any stack argument the body's caller
    /// wrote (the reads above are a lower bound there).
    pub unknown_exit: bool,
    /// Whether the code found is not all the body has or leads to: the
    /// traversal did not find the whole function, or a jump through a
    /// pointer goes to a place not known (a switch not resolved, a tail
    /// call through a pointer). What was found read is less than what may
    /// be.
    pub unfollowed: bool,
    /// Registers that reach an exit to a destination the body does not
    /// know (a jump through a pointer) still holding their entry value:
    /// that destination may read them as arguments.
    pub handed_unknown: u32,
    /// System V and Microsoft x64: what the body leaves in XMM0 and XMM1
    /// where it returns (`xmm_results::result_paths`); `None` when that is
    /// not known.
    pub results: Option<[super::xmm_results::ResultPaths; 2]>,
    /// Argument registers whose pushes the body was taken to save, on the
    /// condition that a function of the image it calls (by address) does
    /// not read the push as a stack argument: the register's bit, the
    /// destination and the bit of the destination's stack parameter slot
    /// ([`BodyReads::stack`]) the push lies in at the call. The register
    /// is read when the destination reads that slot or its stack reads
    /// are unknown.
    pub stack_handed: Vec<(u64, u32, u32)>,
    /// Microsoft x64: the registers whose home spills for `va_start` the
    /// body was taken not to read ([`super::home_space::variadic_spills`]),
    /// and the functions of the image each handed one of them as a
    /// candidate argument, by address and register bit. The spills are
    /// read after all (the bits join the reads) when one of those
    /// functions reads its register or has no answer.
    pub variadic_registers: u32,
    pub variadic_unless: Vec<(u64, u32)>,
    /// What the other fields leave out, for [`unread_may_take`].
    pub handed_on: HandedOn,
    /// Registers whose entry value the body reads or hands on after calls
    /// that must leave it alone (`register_flow::late_reads`); see
    /// [`StoredReads::argument_reads`].
    pub late: Arc<LateUses>,
    /// Registers the body's own text names in the argument list of a call
    /// (`listed_registers`), a mask over [`argument_registers`]; bit `8 + N`
    /// for XMM N of the first eight where it names a join with it. Bit
    /// `16 + N` for a register of that mask that stands below one the body
    /// set at a call after another call: named there if it was kept.
    pub listed: u32,
    /// System V: XMM N (bit N of the first eight) whose entry value the body
    /// reads above its low 32 bits other than in moving it to such a place
    /// again (`read_pairs`).
    pub pairs: u8,
    /// What the body does with the numbers in the XMM argument registers.
    pub numbers: Numbers,
    /// What those registers hold where the body calls or jumps elsewhere, by
    /// the instruction's address and the register, ascending, without
    /// `Passed::Other` (`passed_numbers::passed_numbers`).
    pub passed: Arc<Vec<(u64, u8, Passed)>>,
    /// The calls of functions by address that hand on what this one
    /// received: how much of that their lists show depends on the callee.
    pub listings: Arc<Vec<Listing>>,
    /// The integer argument registers the prologue of a variadic function
    /// saves for `va_arg` (System V: with AL read at entry; Microsoft x64:
    /// `variadic_registers`): the variable arguments of a call may lie in
    /// any of them, up to the last.
    pub variadic_saves: u32,
    /// The graph holds all the code the function's text shows
    /// ([`leaves_no_code_out`]).
    pub every_path: bool,
    /// The function has no hidden result pointer ([`no_result_pointer`]).
    pub no_result_pointer: bool,
    /// System V and Microsoft x64: what may read the registers, an upper
    /// bound beside the lower one above; `None` when the body does not
    /// give one.
    pub uses: Option<RegisterUses>,
    /// System V and Microsoft x64: the registers the code found writes.
    pub writes: Option<Arc<Writes>>,
    /// System V and Microsoft x64: what becomes of the RAX the body is
    /// called with; `None` where not every path of it is known.
    pub entry_rax: Option<Arc<super::register_flow::EntryRax>>,
}

/// What a body does with the entry values of XMM0 to XMM7, bit N of a mask
/// for XMM N ([`StoredReads::number_arguments`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Numbers {
    /// Each use but a call's or a jump's takes the low 32 bits as a `float`,
    /// and there is one: scalar operations of that width and MOVSS stores.
    pub single: u8,
    /// Those of `single` that only MOVSS stores speak for.
    pub only_stored: u8,
    /// As `single`, for the low 64 bits, a `double`.
    pub double: u8,
    /// Something uses the value in another way, or may.
    pub other: u8,
    /// Some code of the function was not found, or it is a part of another one
    /// and received nothing there: the rest says less than the function does.
    pub unseen: bool,
    /// The calls and the jumps to another function that find an entry value
    /// in an argument register: the callee (`None` for one called through a
    /// pointer), the register the value came in and the one it is handed in.
    pub handed: Vec<(Option<u64>, u8, u8)>,
}

/// What a call's argument list may name of the registers the function
/// received ([`BodyReads::listings`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    /// `None` for a call through a pointer.
    pub callee: Option<u64>,
    /// The registers received that each position holds, as a mask.
    held: [u8; 8],
    /// The positions the function set for the call, and those whose value it
    /// needed for something else too.
    set: u8,
    spare: u8,
    /// The first position a call before leaves unknown, which ends the
    /// list, with the functions called there by address; none where
    /// something else may leave it unknown.
    end: Option<(u8, Vec<u64>)>,
    /// Another call may come before.
    after: bool,
    /// The positions of `set` an XMM register holds.
    numbers: u8,
    /// Who may take the registers after the call
    /// (`register_flow::next_takers`).
    later: Vec<super::register_flow::Taker>,
}

impl Listing {
    /// What the list names, as [`BodyReads::listed`]: the positions up to
    /// the last one set, one of a value also needed elsewhere only where the
    /// callee reads it (`reads`), and none past the `most` its symbols
    /// allow or the position a call before leaves unknown (`alone` tells
    /// whether a function leaves a position as it finds it). A position in
    /// `numbers` shows its XMM register (Microsoft x64), and what the integer
    /// one still holds goes unnamed. `kept` tells whether the callee is proven
    /// not to read a position, and whether what is there is for something
    /// after the call: such a value ends the list (`calls::kept_for_later`).
    fn named(
        &self,
        reads: u32,
        numbers: u32,
        most: Option<u8>,
        mut alone: impl FnMut(u64, u8) -> bool,
        mut kept: impl FnMut(u8) -> (bool, bool),
    ) -> u32 {
        let set = u32::from(self.set) | u32::from(self.spare) & reads;
        let mut whole = (u32::BITS - set.leading_zeros()).min(most.map_or(8, u32::from));
        if !self.later.is_empty() {
            let all = whole;
            for index in (1..all).rev() {
                let mine = set & (1 << index) != 0;
                let (unread, later) = kept(index as u8);
                if !unread
                    || self.numbers & (1 << index) != 0
                    || mine && !later
                    || !mine && whole == all
                {
                    break;
                }
                whole = index;
            }
        }
        let mut last = whole;
        if let Some((end, callees)) = &self.end
            && last > u32::from(*end)
            && (callees.is_empty() || !callees.iter().all(|&callee| alone(callee, *end)))
        {
            last = u32::from(*end);
        }
        self.held
            .iter()
            .enumerate()
            .take(whole as usize)
            .fold(0, |all, (index, &bits)| {
                let below = u32::from(self.after && bits == 0) << (16 + index);
                // What a call before may leave alone (`LateUses`) is looked
                // at on its own.
                all | below
                    | if index < last as usize && numbers & (1 << index) == 0 {
                        u32::from(bits)
                    } else {
                        0
                    }
            })
    }
}

/// Where a call or a jump out of a body goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Destination {
    Function(u64),
    /// Where the pointer at this fixed address points (an import slot).
    Slot(u64),
    Unknown,
}

/// Where the argument registers of a body's caller may go, whether or not
/// the body names them there. The other fields of [`BodyReads`] list what
/// is known to be read or handed on; this lists what cannot be ruled out: a
/// register nothing writes before a call is still there for the callee, and
/// a call may leave every register as it was that it is not known to lose
/// ([`argument_losses`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HandedOn {
    /// Per call and jump to another function: where to, the registers whose entry value may be in the argument
    /// register of the last mask there.
    pub registers: Vec<(Destination, u32, u32)>,
    /// The functions the body leaves to by a jump.
    pub jumps: Vec<Destination>,
    /// Registers whose entry value the body may read after a call that left
    /// it there.
    pub read: u32,
    /// Some exit is no return, no end of the path (a call or an instruction
    /// that does not come back) and no jump to an address the graph names as
    /// another function's or through a pointer; or the body has an instruction that is not
    /// modeled, or takes its caller's registers as `...`.
    pub open: bool,
}

/// What a whole body may do with the integer argument registers it
/// receives: the upper bound that shows a register is never read
/// ([`resolve_argument_uses`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RegisterUses {
    /// Registers whose entry value anything but a function named in
    /// `passed` may use: an instruction (a store of it included), a
    /// callee through a pointer, the caller through a result register.
    pub used: u32,
    /// Those of `used` an instruction with a model does read.
    pub read: u32,
    /// Those of `used` in place at a jump through a pointer: the function
    /// there takes them, if it takes a stack argument of the caller's.
    pub left: u32,
    /// Registers another function of the image may receive, by its
    /// address: the entry value of the register of bit `.1` in that of
    /// bit `.2` at a call or (`.3`) a jump there.
    pub passed: Vec<(u64, u32, u32, bool)>,
    /// Those of `passed` of which every bit goes on, not only a part
    /// (`movzx ecx, cl` before the call), by the address and both bits.
    pub whole: Vec<(u64, u32, u32)>,
    /// Those of whose entry value more than the low 32 bits may be used, an
    /// upper bound ([`wide_registers`]). A register handed on whole to a
    /// function in `passed` is not one for that alone.
    pub wide: u32,
    /// Those of whose entry value the body itself may use one of the bits 16
    /// to 31.
    pub word: u32,
    /// What may read them after a call that may have left them alone.
    pub late: Arc<LateUses>,
    /// System V: RDX is in `used` for this alone: it may stand there at a
    /// return, where the high half of a result may be.
    pub high_result: bool,
}

/// What a function leaves in the floating-point result registers where it
/// returns, as masks with bit 0 for XMM0 and bit 1 for XMM1
/// ([`resolve_float_results`]). A register in neither mask is unknown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FloatResults {
    /// Registers every return holds a value the function, or a callee it
    /// is known to leave its own value from, wrote there: after a call,
    /// the register holds the callee's value.
    pub written: u8,
    /// Registers every return holds unchanged from entry: after a call,
    /// the register holds what it held before.
    pub kept: u8,
    /// The bits, 32 or 64, of the scalar the function's own code leaves in
    /// XMM0 at every return ([`super::xmm_results::ResultPaths::lane`]);
    /// None where that is not known.
    pub lane: Option<u16>,
    /// As `lane`, where nothing is known of other returns: the bits of the
    /// scalar that some return of the function leaves, or some return of a
    /// function whose result it hands on, and no return found leaves one of
    /// the other width. A sign of the type and no proof.
    pub some_lane: Option<u16>,
}

/// System V and Microsoft x64: the bit of [`BodyReads::direct`] for XMM0.
/// XMM N is bit `FLOAT_READS_SHIFT + N`, set when the body reads that
/// register's entry value as a number (`float_reads`): XMM0 to XMM7 under
/// System V, XMM0 to XMM3 (the argument registers) under Microsoft x64.
/// One handed on to a function of the image is read when that function
/// reads it ([`BodyReads::moved`], by the same bits).
pub const FLOAT_READS_SHIFT: u32 = 16;
/// The bit of [`BodyReads::direct`] for XMM0 read as a double: XMM N (N
/// below 4) is bit `FLOAT_DOUBLE_SHIFT + N`, set when its bit at
/// [`FLOAT_READS_SHIFT`] is and every read of its entry value as a number
/// is a scalar double-precision operation (`mulsd`, `ucomisd`,
/// `cvtsd2ss`). Bit `FLOAT_SINGLE_SHIFT + N` says the same of
/// single-precision operations. Neither is set when the reads disagree or
/// one of them has no width (a store, a move, a packed operation).
pub const FLOAT_DOUBLE_SHIFT: u32 = 24;
/// See [`FLOAT_DOUBLE_SHIFT`].
pub const FLOAT_SINGLE_SHIFT: u32 = 28;

impl BodyReads {
    /// The functions whose reads decide what this one reads.
    fn handed_to(&self) -> Vec<u64> {
        let more = |bits: u32| bits & !self.direct != 0;
        let forwarded = self.forwarded.iter().filter(|to| more(to.1)).map(|to| to.0);
        let moved = self.moved.iter().filter(|to| more(to.1)).map(|to| to.0);
        let spilled = self.variadic_unless.iter().map(|to| to.0);
        let pushed = self.stack_handed.iter().map(|to| to.0);
        forwarded
            .chain(moved)
            .chain(spilled)
            .chain(pushed)
            .chain(self.stack_forwarded.iter().copied())
            .collect()
    }

    /// The registers the body reads, with each forwarded register counted
    /// when `reads` says its destination reads it.
    pub fn resolve(&self, reads: impl FnMut(u64) -> Option<u32>) -> u32 {
        self.resolve_with(reads, |_| None)
    }

    /// [`resolve`](Self::resolve), with `stack` saying which stack
    /// parameter slots a destination reads (`None`: unknown) for
    /// [`BodyReads::stack_handed`].
    pub fn resolve_with(
        &self,
        mut reads: impl FnMut(u64) -> Option<u32>,
        mut stack: impl FnMut(u64) -> Option<u32>,
    ) -> u32 {
        let mut mask = self.direct;
        for &(destination, slot, register) in &self.stack_handed {
            let slot = slot | STACK_ARGUMENTS_BY_ADDRESS | STACK_ARGUMENT_HANDED;
            if register & !mask != 0 && stack(destination).is_none_or(|read| read & slot != 0) {
                mask |= register;
            }
        }
        if self.variadic_unless.iter().any(|&(destination, register)| {
            reads(destination).is_none_or(|read| read & register != 0)
        }) {
            mask |= self.variadic_registers;
        }
        for &(destination, handed) in &self.forwarded {
            if handed & !mask == 0 {
                continue;
            }
            if let Some(read) = reads(destination) {
                mask |= handed & read;
            }
        }
        for &(destination, from, to) in &self.moved {
            if from & !mask != 0 && reads(destination).is_some_and(|read| read & to != 0) {
                mask |= from;
            }
        }
        mask
    }
}

/// The argument registers of `convention` that a built (unsimplified)
/// function reads, and those it hands on. See the module documentation.
///
/// `tail_jumps` are the addresses of the jumps the graph names as jumps to
/// another function's start (`GraphSideInfo::tail_jumps`): only through
/// those is a register handed on. Any other exit of the blocks (an edge a
/// traversal limit cut) leads into the same function.
///
/// `lost` says which argument registers a call of an address loses
/// ([`argument_losses::over_call`]); without it, [`BodyReads::handed_on`]
/// is not read and says the least.
pub fn body_reads(
    function: &Function,
    convention: CallConvention,
    tail_jumps: &[u64],
    lost: Option<&dyn Fn(u64) -> u32>,
) -> BodyReads {
    let registers = argument_registers(convention);
    let var_of = |root: &str| {
        function.vars.iter().position(
            |var| matches!(&var.variable, Variable::Register { root: name } if name == root),
        )
    };
    // Bit of each variable that is an argument register.
    let mut bit_of: HashMap<usize, u32> = HashMap::new();
    // Argument registers the body never names: they reach every exit as
    // they came.
    let mut unnamed = 0u32;
    for (index, root) in registers.iter().enumerate().take(32) {
        match var_of(root) {
            Some(var) => {
                bit_of.insert(var, 1 << index);
            }
            None => unnamed |= 1 << index,
        }
    }
    let mut result = BodyReads::default();
    let count = function.values.len();
    let mut used = vec![false; count];
    let mut work: Vec<ValueId> = Vec::new();
    let mark = |id: ValueId, used: &mut Vec<bool>, work: &mut Vec<ValueId>| {
        if let Some(slot) = used.get_mut(id as usize)
            && !std::mem::replace(slot, true)
        {
            work.push(id);
        }
    };
    // The entry value of an argument register, when `id` is one.
    let entry_bit = |id: ValueId| -> u32 {
        match function.values.get(id as usize).map(|value| &value.op) {
            Some(Op::LiveIn(var)) => bit_of.get(&usize::from(*var)).copied().unwrap_or(0),
            _ => 0,
        }
    };
    let mut forwarded: Vec<(u64, u32)> = Vec::new();
    let mut moved: Vec<(u64, u32, u32)> = Vec::new();
    // The entry value of another argument register handed in `var`.
    let mut move_to = |destination: u64, var: usize, value: ValueId| {
        let to = bit_of.get(&var).copied().unwrap_or(0);
        let from = entry_bit(value);
        if to != 0 && from != 0 && from != to && !moved.contains(&(destination, from, to)) {
            moved.push((destination, from, to));
        }
    };
    let forward = |destination: u64, bit: u32, forwarded: &mut Vec<(u64, u32)>| {
        if bit == 0 {
            return;
        }
        match forwarded
            .iter_mut()
            .find(|(known, _)| *known == destination)
        {
            Some((_, mask)) => *mask |= bit,
            None => forwarded.push((destination, bit)),
        }
    };
    // The argument a call or jump hands on in register `var`, when it is
    // that register's own entry value.
    let handed_bit = |var: usize, value: ValueId| -> u32 {
        let bit = bit_of.get(&var).copied().unwrap_or(0);
        if bit != 0 && entry_bit(value) == bit {
            bit
        } else {
            0
        }
    };
    // Whether some exit jumps to a destination the body does not know.
    let mut unknown_exit = false;
    let mut handed_unknown = 0u32;
    let mut operands: Vec<ValueId> = Vec::new();
    // Values the body only stores, decided below.
    let mut stored: Vec<(ValueId, ValueId)> = Vec::new();
    for (index, block) in function.blocks.iter().enumerate() {
        for &id in &block.body {
            let Some(value) = function.values.get(id as usize) else {
                continue;
            };
            operands.clear();
            match &value.op {
                Op::Call(site) => {
                    if let Target::Indirect { value } = site.target {
                        operands.push(value);
                    }
                    if let (Target::Direct { address }, Some(same)) = (site.target, site.convention)
                        && same == convention
                    {
                        for arg in &site.args {
                            let ArgLoc::Register(var) = arg.loc;
                            forward(
                                address,
                                handed_bit(usize::from(var), arg.value),
                                &mut forwarded,
                            );
                            move_to(address, usize::from(var), arg.value);
                        }
                    }
                }
                // The old value of a partial write is read only when the
                // merged value is.
                Op::Insert { v, .. } => operands.push(*v),
                // A join, and the low bits of a register, are read only
                // when something reads them: `xor ecx, ecx` takes ECX out
                // of RCX for an idiom that reads nothing.
                Op::Phi { .. } | Op::Extract { .. } => {}
                // `xor r, r` and `sub r, r` zero a register whatever it
                // held: the idiom reads nothing.
                Op::Bin(BinaryOp::Xor | BinaryOp::Subtract, a, b)
                    if same_bits(function, *a, *b) => {}
                // `or r, -1` and `and r, 0` give every bit, as compilers
                // write those constants.
                Op::Bin(op, a, b) if fixes_every_bit(function, *op, *a, *b) => {}
                Op::Flags {
                    op: BinaryOp::Xor | BinaryOp::Subtract,
                    a,
                    b,
                    prev,
                    ..
                } if same_bits(function, *a, *b) => operands.extend(*prev),
                Op::Flags { op, a, b, prev, .. } if fixes_every_bit(function, *op, *a, *b) => {
                    operands.extend(*prev);
                }
                Op::Store { mem_in, addr, v } => {
                    operands.push(*mem_in);
                    operands.push(*addr);
                    stored.push((id, *v));
                }
                op => op.for_each_operand(|operand| operands.push(operand)),
            }
            for &operand in &operands {
                mark(operand, &mut used, &mut work);
            }
        }
        operands.clear();
        match &block.term {
            Terminator::Branch { cond, .. } => operands.push(*cond),
            Terminator::Switch { sel, .. } => operands.push(*sel),
            Terminator::Unrecovered {
                target: Some(destination),
                targets,
                values,
            } if targets.is_empty()
                && super::calls::exit_insn(function, index, tail_jumps)
                    .is_some_and(|insn| tail_jumps.contains(&insn.address)) =>
            {
                // A register the body never names still holds its entry
                // value at the jump unless a call or an unmodeled
                // instruction on the way may have changed it.
                if !super::calls::unnamed_may_change(function, index) {
                    forward(*destination, unnamed, &mut forwarded);
                }
                for &(loc, value) in values {
                    forward(
                        *destination,
                        handed_bit(usize::from(loc.var()), value),
                        &mut forwarded,
                    );
                    move_to(*destination, usize::from(loc.var()), value);
                }
            }
            // A jump to a destination the body does not know
            // (`BodyReads::unknown_exit`).
            Terminator::IndirectJump {
                target,
                targets,
                values,
            } => {
                operands.push(*target);
                if targets.is_empty() {
                    unknown_exit = true;
                    if !super::calls::unnamed_may_change(function, index) {
                        handed_unknown |= unnamed;
                    }
                    for &(loc, value) in values {
                        handed_unknown |= handed_bit(usize::from(loc.var()), value);
                    }
                }
            }
            Terminator::TailCall { site, .. } => {
                if let Target::Indirect { value } = site.target {
                    operands.push(value);
                    unknown_exit = true;
                    if !super::calls::unnamed_may_change(function, index) {
                        handed_unknown |= unnamed;
                    }
                    for arg in &site.args {
                        let ArgLoc::Register(var) = arg.loc;
                        handed_unknown |= handed_bit(usize::from(var), arg.value);
                    }
                }
            }
            // A return's observed state and the return address are not
            // reads of an argument.
            _ => {}
        }
        for &operand in &operands {
            mark(operand, &mut used, &mut work);
        }
    }
    // A System V function that reads AL at entry is variadic: AL holds the
    // number of vector registers its caller used, and the prologue stores
    // every argument register into its register save area for `va_arg`,
    // whether or not the call passed one. Those stores are no evidence of
    // a parameter; every other use still is. Elsewhere a store of a
    // register (MSVC's home-space spill of a parameter) is a read.
    // AL is read out of RAX's entry value (`test al, al`); the marks above
    // reach the low byte, not yet the value it is taken from.
    let variadic = convention == CallConvention::SysvAmd64
        && var_of("rax").is_some_and(|rax| {
            let entry = |id: ValueId| {
                matches!(
                    function.values.get(id as usize).map(|value| &value.op),
                    Some(Op::LiveIn(var)) if usize::from(*var) == rax
                )
            };
            function.values.iter().enumerate().any(|(id, value)| {
                used[id]
                    && match value.op {
                        Op::LiveIn(var) => usize::from(var) == rax,
                        Op::Extract { v, .. } => entry(v),
                        _ => false,
                    }
            })
        });
    // A System V variadic prologue stores XMM0 to XMM7 into its register
    // save area only when AL, the number of vector registers its caller
    // used, is not zero: those stores are no evidence of a parameter. A
    // fixed floating-point parameter is still read where the body uses it
    // otherwise, and so is a store of it outside that block.
    let save_area = if convention == CallConvention::SysvAmd64 {
        al_gated_vector_stores(function, &stored)
    } else {
        Vec::new()
    };
    // Without floating-point variable arguments GCC saves no XMM register
    // and AL goes unread: `va_start` itself shows the save area.
    let started = va_start_saves(function, convention, &stored);
    if !variadic {
        let (saves, handed) = register_saves(function, convention, &stored, &bit_of);
        result.stack_handed = handed;
        let (spills, unless) = variadic_home_spills(function, convention, &stored);
        for &(store, value) in &stored {
            if !save_area.contains(&store)
                && !saves.contains(&store)
                && !started.iter().any(|&(save, _)| save == store)
                && !spills.stores.contains(&store)
            {
                mark(value, &mut used, &mut work);
            }
        }
        result.variadic_unless = unless;
        result.variadic_registers = spills
            .registers
            .iter()
            .filter_map(|root| registers.iter().position(|name| name == root))
            .fold(0, |mask, bit| mask | 1 << bit);
        result.variadic_saves = started
            .iter()
            .fold(result.variadic_registers, |mask, &(_, bit)| mask | 1 << bit);
    } else {
        result.variadic_saves = stored
            .iter()
            .filter_map(|&(_, value)| match function.value(value).op {
                Op::LiveIn(var) => registers
                    .iter()
                    .position(|name| var_of(name) == Some(usize::from(var))),
                _ => None,
            })
            .fold(0, |mask, bit| mask | 1 << bit);
    }
    result.no_result_pointer = no_result_pointer(function, convention);
    // A return hands RAX back to the caller: an argument register's entry
    // value returned there (`mov rax, rdi; ret`) is read, as the result
    // depends on it. Other observed registers at a return are not.
    if let Some(rax) = var_of("rax") {
        for block in &function.blocks {
            if let Terminator::Return { values, .. } = &block.term {
                for &(loc, value) in values {
                    if usize::from(loc.var()) == rax {
                        mark(value, &mut used, &mut work);
                    }
                }
            }
        }
    }
    while let Some(id) = work.pop() {
        match &function.value(id).op {
            Op::Phi { inputs, .. } => {
                for &(_, input) in inputs.iter() {
                    mark(input, &mut used, &mut work);
                }
            }
            Op::Insert { into, .. } => mark(*into, &mut used, &mut work),
            // Bits that lie within a value inserted into a register come
            // from that value alone (`mov r8b, [m]; test r8b, 1` reads
            // nothing of R8's entry value); the inserted value is read
            // already.
            Op::Extract { lo, v } => {
                let bits = function
                    .values
                    .get(id as usize)
                    .map_or(0, |value| value.bits);
                let within = match function.values.get(*v as usize).map(|value| &value.op) {
                    Some(Op::Insert {
                        lo: at,
                        v: inserted,
                        ..
                    }) => {
                        let width = function
                            .values
                            .get(*inserted as usize)
                            .map_or(0, |value| value.bits);
                        lo >= at
                            && u32::from(*lo) + u32::from(bits) <= u32::from(*at) + u32::from(width)
                    }
                    _ => false,
                };
                if !within {
                    mark(*v, &mut used, &mut work);
                }
            }
            _ => {}
        }
    }
    for (id, used) in used.iter().enumerate() {
        if *used {
            result.direct |= entry_bit(id as ValueId);
        }
    }
    forwarded.sort_unstable();
    result.forwarded = forwarded;
    moved.sort_unstable();
    result.moved = moved;
    (
        result.stack,
        result.stack_stored,
        [
            result.stack_wide_narrow[0],
            result.stack_wide_narrow[1],
            result.stack_wide,
        ],
    ) = stack_reads(function, convention);
    result.handed_on = match lost {
        Some(lost) => handed_on(
            function, convention, tail_jumps, &bit_of, unnamed, &used, lost,
        ),
        None => HandedOn {
            open: true,
            ..HandedOn::default()
        },
    };
    result.handed_on.open |= variadic || result.variadic_registers != 0;
    result.unknown_exit = unknown_exit;
    result.handed_unknown = handed_unknown;
    result.stack_forwarded = stack_forwarded(function, convention, tail_jumps);
    let floats = match convention {
        CallConvention::SysvAmd64 => float_reads(function, &used, &save_area),
        CallConvention::MicrosoftX64 => float_reads(function, &used, &save_area) & 0xf,
        _ => 0,
    };
    result.direct |= u32::from(floats) << FLOAT_READS_SHIFT;
    result.listed = listed_numbers(function, &used) << 8;
    if convention == CallConvention::SysvAmd64 {
        result.pairs = read_pairs(function, &used, &save_area);
    }
    for index in 0..4u8 {
        if floats & (1 << index) == 0 {
            continue;
        }
        let stores = &HashSet::new();
        match float_read_width(function, &format!("xmm{index}"), &save_area, stores, true) {
            Some((64, _)) => result.direct |= 1 << (FLOAT_DOUBLE_SHIFT + u32::from(index)),
            Some((32, _)) => result.direct |= 1 << (FLOAT_SINGLE_SHIFT + u32::from(index)),
            _ => {}
        }
    }
    result
}

/// [`BodyReads::handed_on`] of `function`, built with
/// `BuildOptions::list_unknown_arguments`. `bit_of` and `unnamed` are the
/// argument registers it names, by variable, and those it does not; `used`
/// marks the values it reads.
fn handed_on(
    function: &Function,
    convention: CallConvention,
    tail_jumps: &[u64],
    bit_of: &HashMap<usize, u32>,
    unnamed: u32,
    used: &[bool],
    lost: &dyn Fn(u64) -> u32,
) -> HandedOn {
    let mut found = HandedOn::default();
    let slot = |target| {
        super::calls::loaded_slot(function, target).map_or(Destination::Unknown, Destination::Slot)
    };
    // Each call: its arguments, where it goes, and the argument registers
    // lost over it. What code reached through a pointer leaves is not asked:
    // it may have taken whatever was there.
    let mut calls = std::collections::BTreeMap::new();
    let mut by_instruction = HashMap::new();
    for (id, value) in function.values.iter().enumerate() {
        let Op::Call(site) = &value.op else {
            continue;
        };
        let to = match site.target {
            _ if site.convention != Some(convention) => Destination::Unknown,
            Target::Direct { address } => Destination::Function(address),
            Target::Indirect { value } => slot(value),
        };
        let lost = match to {
            Destination::Function(address) | Destination::Slot(address) => lost(address),
            Destination::Unknown => 0,
        };
        for &instruction in function.origins.members(value.origin) {
            by_instruction.insert(instruction, id as ValueId);
        }
        calls.insert(id as ValueId, (site, to, lost));
    }
    // What a load may give back: an entry value the body stores without
    // reading it (a register saved over a call).
    let mut saved = Vec::new();
    for value in &function.values {
        match value.op {
            Op::Store { v, .. } if !used.get(v as usize).copied().unwrap_or(true) => saved.push(v),
            Op::OpaqueEffect { .. } => found.open = true,
            _ => {}
        }
    }
    let every = bit_of.values().fold(unnamed, |mask, bit| mask | bit);
    let rax = function
        .vars
        .iter()
        .position(|var| matches!(&var.variable, Variable::Register { root } if root == "rax"));
    // Per value, the entry values it may be.
    let origins = |value: ValueId| -> u32 {
        let mut mask = 0;
        let mut seen = BTreeSet::new();
        let mut work = vec![value];
        while let Some(id) = work.pop() {
            if !seen.insert(id) {
                continue;
            }
            // What `var` holds after `call`.
            let after = |call: ValueId, var: usize, work: &mut Vec<ValueId>| -> u32 {
                let (site, _, lost) = &calls[&call];
                let bit = bit_of.get(&var).copied().unwrap_or(0);
                if *lost == argument_losses::ALL || bit != 0 && lost & bit == bit {
                    return 0;
                }
                let before = site.args.iter().find(|arg| {
                    let ArgLoc::Register(at) = arg.loc;
                    usize::from(at) == var
                });
                match before {
                    Some(arg) if bit != 0 || rax == Some(var) => {
                        work.push(arg.value);
                        0
                    }
                    // A register no call lists: what it held is not known.
                    // An XMM register holds no integer argument, and a value
                    // moved into one is read by that.
                    _ => match function.vars.get(var).map(|var| &var.variable) {
                        Some(Variable::Register { root }) if !root.starts_with("xmm") => every,
                        _ => 0,
                    },
                }
            };
            match function.values.get(id as usize).map(|value| &value.op) {
                Some(Op::LiveIn(var)) => {
                    mask |= bit_of.get(&usize::from(*var)).copied().unwrap_or(0);
                }
                Some(Op::Unknown { var, .. }) => {
                    let causes = function
                        .origins
                        .members(function.values[id as usize].origin);
                    // Another instruction than a call may leave the register
                    // it is said to change as it was, and no list says what
                    // it held.
                    if causes.is_empty() {
                        mask |= every;
                    }
                    for cause in causes {
                        mask |= match by_instruction.get(cause) {
                            Some(&call) => after(call, usize::from(*var), &mut work),
                            None => every,
                        };
                    }
                }
                Some(Op::CallResult { call, loc }) if calls.contains_key(call) => {
                    mask |= after(*call, usize::from(loc.var()), &mut work);
                }
                Some(Op::CallResult { .. }) => mask |= every,
                Some(Op::Phi { inputs, .. }) => work.extend(inputs.iter().map(|input| input.1)),
                Some(Op::Insert { into, v, .. }) => work.extend([*into, *v]),
                Some(Op::Extract { v, .. }) => work.push(*v),
                Some(Op::Load { .. }) => work.extend(&saved),
                // Whatever else gives a value reads its operands.
                Some(_) => {}
                None => mask |= every,
            }
        }
        mask
    };
    for (id, value) in function.values.iter().enumerate() {
        if used.get(id).copied().unwrap_or(true)
            && matches!(value.op, Op::Unknown { .. } | Op::CallResult { .. })
        {
            found.read |= origins(id as ValueId);
        }
    }
    // The registers the body never names that may still hold their entry
    // value, at the start of each block and at each call. A block no path
    // is known to holds all of them.
    let losses = |block: usize| {
        let body = &function.blocks[block].body;
        body.iter()
            .filter_map(|id| Some((*id, calls.get(id)?.2)))
            .collect::<Vec<_>>()
    };
    let mut intact: Vec<Option<u32>> = vec![None; function.blocks.len()];
    let mut work = vec![(0, unnamed)];
    while let Some((block, held)) = work.pop() {
        let Some(known) = intact.get_mut(block) else {
            continue;
        };
        if known.is_some_and(|known| held & !known == 0) {
            continue;
        }
        let held = held | known.unwrap_or(0);
        *known = Some(held);
        let left = losses(block)
            .iter()
            .fold(held, |held, (_, lost)| held & !lost);
        let next = function.blocks[block].term.successors();
        work.extend(next.iter().map(|&next| (next as usize, left)));
    }
    let mut at_call = HashMap::new();
    let mut at_end = Vec::new();
    for (block, held) in intact.iter().enumerate() {
        let mut held = held.unwrap_or(unnamed);
        for (call, lost) in losses(block) {
            at_call.insert(call, held);
            held &= !lost;
        }
        at_end.push(held);
    }
    // The entry values in each argument register, where `at` lists what the
    // registers hold and `untouched` those the body never names that hold
    // their own.
    let mut hand =
        |to: Destination, at: &mut dyn Iterator<Item = (usize, ValueId)>, untouched: u32| {
            let listed: HashMap<usize, ValueId> = at.collect();
            for (&var, &bit) in bit_of {
                let from = listed.get(&var).map_or(every, |&value| origins(value));
                if from != 0 {
                    found.registers.push((to, from, bit));
                }
            }
            for bit in (0..32)
                .map(|index| 1 << index)
                .filter(|bit| untouched & bit != 0)
            {
                found.registers.push((to, bit, bit));
            }
        };
    for (id, (site, to, _)) in &calls {
        let mut args = site.args.iter().map(|arg| {
            let ArgLoc::Register(var) = arg.loc;
            (usize::from(var), arg.value)
        });
        let untouched = at_call.get(id).copied().unwrap_or(unnamed);
        hand(*to, &mut args, untouched);
    }
    let mut open = false;
    let mut copies = Vec::new();
    for (index, block) in function.blocks.iter().enumerate() {
        match &block.term {
            Terminator::Jump(_)
            | Terminator::Branch { .. }
            | Terminator::Switch { .. }
            | Terminator::Return { .. }
            | Terminator::NoReturn => {}
            Terminator::IndirectJump {
                target,
                targets,
                values,
            } if targets.is_empty() => {
                let to = slot(*target);
                found.jumps.push(to);
                // The jump may be a switch of this function whose cases are
                // not known: they have every copy the code made.
                if to == Destination::Unknown {
                    let copied = values
                        .iter()
                        .fold(copied_arguments(function, bit_of), |copied, &(_, value)| {
                            copied | origins(value)
                        });
                    for bit in (0..32).map(|index| 1 << index) {
                        if copied & bit != 0 {
                            copies.push((to, bit, bit));
                        }
                    }
                }
                let mut values = values
                    .iter()
                    .map(|&(loc, value)| (usize::from(loc.var()), value));
                hand(to, &mut values, at_end[index]);
            }
            Terminator::IndirectJump { .. } => {}
            Terminator::Unrecovered {
                target: Some(destination),
                targets,
                values,
            } if targets.is_empty()
                && super::calls::exit_insn(function, index, tail_jumps)
                    .is_some_and(|insn| tail_jumps.contains(&insn.address)) =>
            {
                let to = Destination::Function(*destination);
                found.jumps.push(to);
                let mut values = values
                    .iter()
                    .map(|&(loc, value)| (usize::from(loc.var()), value));
                hand(to, &mut values, at_end[index]);
            }
            Terminator::Unrecovered { .. } | Terminator::TailCall { .. } => open = true,
        }
    }
    found.open |= open;
    found.registers.append(&mut copies);
    found.registers.sort_unstable();
    found.registers.dedup();
    found.jumps.sort_unstable();
    found.jumps.dedup();
    found
}

/// The argument registers (`bit_of`) whose entry value an instruction of
/// `function` names, whatever it does with it, also where a call may have
/// left it: another register or a frame slot may hold it from there on.
fn copied_arguments(function: &Function, bit_of: &HashMap<usize, u32>) -> u32 {
    let entry = |value: ValueId| match function.values.get(value as usize).map(|v| &v.op) {
        Some(Op::LiveIn(var) | Op::Unknown { var, .. }) => {
            bit_of.get(&usize::from(*var)).copied().unwrap_or(0)
        }
        Some(Op::CallResult { loc, .. }) => {
            bit_of.get(&usize::from(loc.var())).copied().unwrap_or(0)
        }
        _ => 0,
    };
    let mut copied = 0;
    for value in &function.values {
        value
            .op
            .for_each_operand(|operand| copied |= entry(operand));
    }
    copied
}

/// What the modeled instructions of a built (unsimplified) function may do
/// with the entry values of the integer argument registers of `convention`
/// ([`RegisterUses`]; [`unmodeled_reads`] has the others). Unlike [`body_reads`] nothing is left
/// out: a store of a register is a use whatever becomes of the slot, and a
/// register that merely is in place at a call counts as passed there.
/// `None` for a body with an exit it does not say.
pub fn register_uses(
    function: &Function,
    convention: CallConvention,
    tail_jumps: &[u64],
) -> Option<RegisterUses> {
    let registers = argument_registers(convention);
    let var_of = |root: &str| {
        function.vars.iter().position(
            |var| matches!(&var.variable, Variable::Register { root: name } if name == root),
        )
    };
    let mut bit_of: HashMap<usize, u32> = HashMap::new();
    let mut unnamed = 0u32;
    for (index, root) in registers.iter().enumerate() {
        match var_of(root) {
            Some(var) => {
                bit_of.insert(var, 1 << index);
            }
            None => unnamed |= 1 << index,
        }
    }
    let flow = entry_flow(function, &bit_of);
    let of = |id: ValueId| flow.get(id as usize).copied().unwrap_or(0);
    // The blocks some path reaches without a call before: there a register
    // the body never names may still hold its entry value.
    let mut before_call = vec![false; function.blocks.len()];
    let mut work = vec![0usize];
    while let Some(index) = work.pop() {
        let Some(block) = function.blocks.get(index) else {
            continue;
        };
        if std::mem::replace(&mut before_call[index], true) {
            continue;
        }
        if block
            .body
            .iter()
            .any(|&id| matches!(function.value(id).op, Op::Call(_)))
        {
            continue;
        }
        match &block.term {
            Terminator::Jump(next) => work.push(*next as usize),
            Terminator::Branch { then_, else_, .. } => {
                work.extend([*then_ as usize, *else_ as usize]);
            }
            Terminator::Switch { cases, default, .. } => {
                work.extend(cases.iter().map(|&(_, next)| next as usize));
                work.extend(default.map(|next| next as usize));
            }
            Terminator::IndirectJump { targets, .. } | Terminator::Unrecovered { targets, .. } => {
                work.extend(targets.iter().map(|&next| next as usize));
            }
            Terminator::Return { .. } | Terminator::TailCall { .. } | Terminator::NoReturn => {}
        }
    }
    let mut uses = RegisterUses::default();
    let mut pass = |destination: u64, from: u32, to: u32, jump: bool, whole: bool| {
        if whole && from != 0 && !uses.whole.contains(&(destination, from, to)) {
            uses.whole.push((destination, from, to));
        }
        for bit in (0..registers.len()).map(|index| 1u32 << index) {
            let passed = (destination, bit, to, jump);
            if from & bit != 0 && !uses.passed.contains(&passed) {
                uses.passed.push(passed);
            }
        }
    };
    let mut used = 0u32;
    let mut high_result = false;
    // What a call and a jump through a pointer receive.
    let (mut placed, mut left) = (0u32, 0u32);
    // What a call or a jump to `target` receives: the registers in
    // `values` and, where no call came before, those the body never names.
    let mut receives = |target: Option<u64>,
                        values: &mut dyn Iterator<Item = (usize, ValueId)>,
                        untouched: bool,
                        jump: bool,
                        unknown: &mut u32| {
        for (var, value) in values {
            match (target, bit_of.get(&var)) {
                (Some(address), Some(&to)) => {
                    let whole = matches!(function.value(value).op, Op::LiveIn(_));
                    pass(address, of(value), to, jump, whole);
                }
                _ => *unknown |= of(value),
            }
        }
        if untouched {
            for bit in (0..registers.len()).map(|index| 1u32 << index) {
                if unnamed & bit == 0 {
                    continue;
                }
                match target {
                    Some(address) => pass(address, bit, bit, jump, true),
                    None => *unknown |= bit,
                }
            }
        }
    };
    let destination = |site: &super::hir::CallSite| match site.target {
        Target::Direct { address } if site.convention == Some(convention) => Some(address),
        _ => None,
    };
    let rdx = (convention == CallConvention::SysvAmd64).then(|| var_of("rdx"));
    for (index, block) in function.blocks.iter().enumerate() {
        let mut untouched = before_call[index];
        for &id in &block.body {
            match &function.value(id).op {
                Op::Phi { .. } | Op::Insert { .. } | Op::Extract { .. } => {}
                // What an unmodeled instruction reads is in `unmodeled_reads`.
                Op::OpaqueEffect { .. } => {}
                Op::Bin(BinaryOp::Xor | BinaryOp::Subtract, a, b)
                    if same_bits(function, *a, *b) => {}
                // `or r, -1` and `and r, 0` give every bit, as compilers
                // write those constants.
                Op::Bin(op, a, b) if fixes_every_bit(function, *op, *a, *b) => {}
                Op::Flags {
                    op: BinaryOp::Xor | BinaryOp::Subtract,
                    a,
                    b,
                    prev,
                    ..
                } if same_bits(function, *a, *b) => {
                    used |= prev.map_or(0, of);
                }
                Op::Flags { op, a, b, prev, .. } if fixes_every_bit(function, *op, *a, *b) => {
                    used |= prev.map_or(0, of);
                }
                Op::Call(site) => {
                    if let Target::Indirect { value } = site.target {
                        used |= of(value);
                    }
                    for &value in &site.stack {
                        used |= of(value);
                    }
                    receives(
                        destination(site),
                        &mut site.args.iter().map(|arg| {
                            let ArgLoc::Register(var) = arg.loc;
                            (usize::from(var), arg.value)
                        }),
                        std::mem::replace(&mut untouched, false),
                        false,
                        &mut placed,
                    );
                }
                op => op.for_each_operand(|operand| used |= of(operand)),
            }
        }
        let mut observed = |target: Option<u64>, values: &[(RetLoc, ValueId)]| {
            receives(
                target,
                &mut values
                    .iter()
                    .map(|&(loc, value)| (usize::from(loc.var()), value)),
                untouched,
                true,
                &mut left,
            );
        };
        match &block.term {
            Terminator::Jump(_) | Terminator::NoReturn => {}
            Terminator::Branch { cond, .. } => used |= of(*cond),
            Terminator::Switch { sel, .. } => used |= of(*sel),
            Terminator::TailCall { site, values } => {
                let target = destination(site);
                if let Target::Indirect { value } = site.target {
                    used |= of(value);
                }
                for &value in &site.stack {
                    used |= of(value);
                }
                receives(
                    target,
                    &mut site.args.iter().map(|arg| {
                        let ArgLoc::Register(var) = arg.loc;
                        (usize::from(var), arg.value)
                    }),
                    untouched,
                    true,
                    &mut left,
                );
                // Kept registers alone are no use.
                let _ = values;
            }
            Terminator::IndirectJump {
                target,
                targets,
                values,
            } => {
                if targets.is_empty() {
                    observed(None, values);
                }
                used |= of(*target);
            }
            Terminator::Unrecovered {
                target: Some(address),
                targets,
                values,
            } if targets.is_empty()
                && super::calls::exit_insn(function, index, tail_jumps)
                    .is_some_and(|insn| tail_jumps.contains(&insn.address)) =>
            {
                observed(Some(*address), values);
            }
            Terminator::Unrecovered { .. } => return None,
            Terminator::Return { values, target, .. } => {
                used |= target.map_or(0, of);
                // A result register the caller may read: RAX, and RDX of
                // a System V pair, which the body may leave as it came.
                for &(loc, value) in values {
                    if matches!(loc, RetLoc::Integer(_)) {
                        used |= of(value);
                    }
                }
                match rdx {
                    None => {}
                    Some(None) if untouched => high_result = true,
                    Some(None) => {}
                    // Named: the return does not say what it holds there.
                    Some(Some(_)) => high_result = true,
                }
            }
        }
    }
    uses.high_result = high_result && (used | placed | left) & (1 << 2) == 0;
    uses.used = used | placed | left | u32::from(high_result) << 2;
    uses.read = used;
    uses.left = left;
    uses.passed.sort_unstable();
    let (wide, word) = wide_registers(function, convention, tail_jumps, &bit_of);
    uses.wide = placed | left | u32::from(high_result) << 2 | uses.used & wide;
    // `mov cl, 1` before a call leaves the rest of a register nothing reads.
    uses.word = used & word;
    Some(uses)
}

/// The registers (`bit_of`, by variable) of whose entry value the body may
/// use more than the low 32 bits, or for which that is not settled. The
/// whole entry value of one as an argument of a direct call under
/// `convention`, or in place at a jump to a function, does not count: the
/// function there says what it uses of it ([`RegisterUses::passed`]). Then
/// those of which it may use one of the bits 16 to 31.
fn wide_registers(
    function: &Function,
    convention: CallConvention,
    tail_jumps: &[u64],
    bit_of: &HashMap<usize, u32>,
) -> (u32, u32) {
    let entry = |id: ValueId| match function.value(id).op {
        Op::LiveIn(var) => bit_of.get(&usize::from(var)).copied(),
        _ => None,
    };
    let whole = |value: ValueId| (value, u128::MAX);
    let arguments = |site: &super::hir::CallSite, out: &mut Vec<(ValueId, u128)>| {
        let followed =
            site.convention == Some(convention) && matches!(site.target, Target::Direct { .. });
        if let Target::Indirect { value } = site.target {
            out.push(whole(value));
        }
        out.extend(site.stack.iter().copied().map(whole));
        out.extend(
            site.args
                .iter()
                .map(|arg| arg.value)
                .filter(|&value| !followed || entry(value).is_none())
                .map(whole),
        );
    };
    let reads = |id: ValueId, out: &mut Vec<(ValueId, u128)>| {
        match &function.value(id).op {
            Op::Call(site) => arguments(site, out),
            // `xor ecx, ecx` reads nothing.
            Op::Bin(BinaryOp::Xor | BinaryOp::Subtract, a, b) if same_bits(function, *a, *b) => {}
            Op::Flags { op, a, b, prev, .. }
                if matches!(op, BinaryOp::Xor | BinaryOp::Subtract)
                    && same_bits(function, *a, *b)
                    || fixes_every_bit(function, *op, *a, *b) =>
            {
                out.extend(prev.map(whole));
            }
            // `and ecx, 7` and `test ecx, 7`.
            Op::Flags {
                op: BinaryOp::And,
                a,
                b,
                prev,
                ..
            } => {
                let Op::Const(mask) = function.value(*b).op else {
                    return false;
                };
                out.push((*a, mask.get()));
                out.extend(prev.map(whole));
            }
            _ => return false,
        }
        true
    };
    let exit = |block: super::hir::BlockId, out: &mut Vec<(ValueId, u128)>| {
        let Some(term) = function.blocks.get(block as usize).map(|block| &block.term) else {
            return false;
        };
        match term {
            Terminator::Return { values, target, .. } => {
                out.extend(target.map(whole));
                out.extend(
                    values
                        .iter()
                        .filter(|(loc, _)| matches!(loc, RetLoc::Integer(_)))
                        .map(|&(_, value)| whole(value)),
                );
                true
            }
            Terminator::TailCall { site, .. } => {
                arguments(site, out);
                true
            }
            Terminator::Unrecovered {
                target: Some(_),
                targets,
                values,
            } if targets.is_empty()
                && super::calls::exit_insn(function, block as usize, tail_jumps)
                    .is_some_and(|insn| tail_jumps.contains(&insn.address)) =>
            {
                out.extend(
                    values
                        .iter()
                        .map(|&(_, value)| value)
                        .filter(|&value| entry(value).is_none())
                        .map(whole),
                );
                true
            }
            _ => false,
        }
    };
    let every = bit_of.values().fold(0, |all, bit| all | bit);
    let Some(demand) = super::condense_demand::demands_where(function, &[], &[], &reads, &exit)
    else {
        return (every, 0);
    };
    let (mut wide, mut word) = (0, 0);
    for (value, &demand) in function.values.iter().zip(&demand) {
        if let Op::LiveIn(var) = value.op {
            let bit = bit_of.get(&usize::from(var)).copied().unwrap_or(0);
            if demand > u128::from(u32::MAX) {
                wide |= bit;
            }
            if demand & 0xffff_0000 != 0 {
                word |= bit;
            }
        }
    }
    (wide, word)
}

/// The integer argument registers of whose entry value the function at
/// `entry`, or one it hands them on to, may use more than the low 32 bits:
/// an upper bound. Every register where a body has no answer, past
/// [`MAX_RESULT_DEPTH`] functions or [`MAX_BODIES`] bodies, and those read
/// after a call that is not shown to destroy them (`destroys`, as for
/// [`resolve_argument_uses`]). Then those of which one of these functions may
/// use a bit from 16 to 31, as far as they were read.
pub fn resolve_wide_arguments(
    entry: u64,
    mut body: impl FnMut(u64) -> Option<BodyReads>,
    mut destroys: impl FnMut(u64, u8) -> bool,
) -> (u32, u32) {
    fn visit(
        entry: u64,
        wanted: u32,
        chain: &mut Vec<u64>,
        body: &mut dyn FnMut(u64) -> Option<RegisterUses>,
        destroys: &mut dyn FnMut(u64, u8) -> bool,
    ) -> (u32, u32) {
        if chain.len() >= MAX_RESULT_DEPTH {
            return (wanted, 0);
        }
        let Some(uses) = body(entry) else {
            return (wanted, 0);
        };
        let mut wide = uses.wide & wanted;
        let mut word = uses.word & wanted;
        let mut passed: Vec<(u64, u32, u32, bool)> = uses
            .passed
            .iter()
            .map(|&(destination, from, to, _)| {
                let whole = uses.whole.contains(&(destination, from, to));
                (destination, from, to, whole)
            })
            .collect();
        for &(from, what, way) in &uses.late.facts {
            if from & wanted & !wide == 0
                || uses
                    .late
                    .conditions
                    .iter()
                    .enumerate()
                    .any(|(number, &(callee, register))| {
                        way & (1 << number) != 0 && destroys(callee, register)
                    })
            {
                continue;
            }
            match what {
                Late::Used | Late::Returned | Late::Through(..) => wide |= from & wanted,
                Late::Passed(destination, to) => {
                    // Which bits of it are left there is not told.
                    passed.push((destination, from, to, false));
                }
            }
        }
        chain.push(entry);
        for (destination, from, to, whole) in passed {
            // Back in its own place it is used as here.
            if from & wanted & !wide == 0 || destination == entry && from == to {
                continue;
            }
            let (past, within) = if chain.contains(&destination) {
                (to, 0)
            } else {
                visit(destination, to, chain, body, destroys)
            };
            if past != 0 {
                wide |= from & wanted;
            }
            if within != 0 && whole {
                word |= from & wanted;
            }
        }
        chain.pop();
        (wide, word)
    }
    let mut budget = MAX_BODIES;
    let mut limited = |address: u64| {
        budget = budget.checked_sub(1)?;
        body(address)?.uses
    };
    visit(
        entry,
        u32::MAX,
        &mut Vec::new(),
        &mut limited,
        &mut destroys,
    )
}

/// The registers (`bit_of`, by variable) whose entry value each value of
/// `function` may be, whole or in part: through joins, partial writes and the
/// low bits taken out again.
fn entry_flow(function: &Function, bit_of: &HashMap<usize, u32>) -> Vec<u32> {
    let mut flow = vec![0u32; function.values.len()];
    loop {
        let mut changed = false;
        for (id, value) in function.values.iter().enumerate() {
            let of = |id: ValueId| flow.get(id as usize).copied().unwrap_or(0);
            let bits = match &value.op {
                Op::LiveIn(var) => bit_of.get(&usize::from(*var)).copied().unwrap_or(0),
                Op::Phi { inputs, .. } => {
                    inputs.iter().fold(0, |bits, &(_, input)| bits | of(input))
                }
                Op::Insert { into, v, .. } => of(*into) | of(*v),
                Op::Extract { v, .. } => of(*v),
                _ => 0,
            };
            if bits & !flow[id] != 0 {
                flow[id] |= bits;
                changed = true;
            }
        }
        if !changed {
            return flow;
        }
    }
}

/// The instructions that leave `value` unknown on some path, looking through
/// joins, and whether the function sets it on another: it is neither unknown
/// there nor what `var` held at entry.
fn unknown_causes(function: &Function, var: usize, value: ValueId) -> (Vec<u32>, bool) {
    let mut seen = vec![value];
    let (mut causes, mut set) = (Vec::new(), false);
    let mut at = 0;
    while let Some(&id) = seen.get(at) {
        at += 1;
        match &function.value(id).op {
            Op::Unknown { cause, .. } => causes.push(*cause),
            Op::LiveIn(same) if usize::from(*same) == var => {}
            Op::Phi { inputs, .. } if seen.len() < 64 => {
                for &(_, input) in inputs {
                    if !seen.contains(&input) {
                        seen.push(input);
                    }
                }
            }
            _ => set = true,
        }
    }
    (causes, set)
}

/// The integer argument registers of `convention` whose entry value the
/// argument lists of the text of `function` name, and so its header, whether
/// or not the function called there takes them: the value moved to another
/// register (or away and back: a call before leaves no register in place) or
/// joined with one the function wrote, and the register in its own place
/// below one the function set for the call.
fn listed_registers(
    function: &Function,
    convention: CallConvention,
    later: &dyn Fn(u64) -> Vec<super::register_flow::Taker>,
) -> (u32, Vec<Listing>) {
    let mut place_of: HashMap<usize, u32> = HashMap::new();
    let numbers: &[&str] = match convention {
        CallConvention::MicrosoftX64 => &super::ssa_build::MICROSOFT_X64_FLOAT_ARGUMENTS,
        _ => &[],
    };
    let integers = argument_registers(convention);
    for (var, known) in function.vars.iter().enumerate() {
        let Variable::Register { root } = &known.variable else {
            continue;
        };
        for roots in [integers, numbers] {
            if let Some(index) = roots.iter().position(|name| name == root) {
                place_of.insert(var, index as u32);
            }
        }
    }
    let bit_of: HashMap<usize, u32> = place_of
        .iter()
        .filter(|&(&var, _)| {
            matches!(&function.vars[var].variable, Variable::Register { root }
                if integers.contains(&root.as_str()))
        })
        .map(|(&var, &index)| (var, 1 << index))
        .collect();
    let flow = entry_flow(function, &bit_of);
    let (mut listed, mut moved) = (0, 0);
    // The argument registers the function never names: each still holds what
    // it received until a call.
    let unnamed = (0..integers.len() as u32)
        .filter(|index| !bit_of.values().any(|bit| *bit == 1 << index))
        .fold(0, |bits, index| bits | 1 << index);
    let mut listings: Vec<Listing> = Vec::new();
    // Where each unknown a call leaves comes from.
    let called: HashMap<u32, u64> = function
        .values
        .iter()
        .filter_map(|value| match &value.op {
            Op::Call(site) => Some((
                *function.origins.members(value.origin).first()?,
                super::calls::reads_address(function, site, convention)?,
            )),
            _ => None,
        })
        .collect();
    let end_of = |site: &super::hir::CallSite| {
        let unknown = |root: &str| {
            site.args.iter().find(|arg| {
                let ArgLoc::Register(var) = arg.loc;
                matches!(&function.vars[usize::from(var)].variable, Variable::Register { root: name }
                    if name == root)
                    && super::calls::held(function, arg) == Held::Unknown
            })
        };
        integers.iter().enumerate().find_map(|(index, root)| {
            let arg = unknown(root)?;
            if let Some(number) = numbers.get(index) {
                unknown(number)?;
            }
            let ArgLoc::Register(var) = arg.loc;
            let callees = unknown_causes(function, usize::from(var), arg.value)
                .0
                .iter()
                .map(|cause| called.get(cause).copied())
                .collect::<Option<Vec<u64>>>();
            Some((index as u8, callees.unwrap_or_default()))
        })
    };
    let mut call = |callee: Option<u64>,
                    values: &[(usize, ValueId, bool)],
                    end: Option<(u8, Vec<u64>)>,
                    after: bool,
                    at: Option<u64>| {
        let mut held = [0u32; 8];
        let (mut set, mut needed, mut numbered) = (0u8, 0u8, 0u8);
        for &(var, value, spare) in values {
            let Some(&index) = place_of.get(&var) else {
                continue;
            };
            let bits = flow.get(value as usize).copied().unwrap_or(0);
            if bit_of.contains_key(&var) {
                held[index as usize & 7] = bits;
            }
            match function.value(value).op {
                Op::LiveIn(same) if usize::from(same) == var && !after => {}
                // What a call before left there.
                Op::Unknown { .. } | Op::CallResult { .. } => {}
                Op::Phi { .. }
                    if matches!(unknown_causes(function, var, value), (causes, false)
                        if !causes.is_empty()) => {}
                _ if spare => needed |= 1 << (index & 7),
                _ => {
                    set |= 1 << (index & 7);
                    if !bit_of.contains_key(&var) {
                        numbered |= 1 << (index & 7);
                    }
                }
            }
        }
        if !after {
            for (index, held) in held.iter_mut().enumerate() {
                *held |= unnamed & (1 << index);
            }
        }
        let later = match at {
            Some(at) if callee.is_some() && set & !numbered & !1 != 0 && held != [0; 8] => {
                later(at)
            }
            _ => Vec::new(),
        };
        let listing = Listing {
            numbers: numbered,
            later,
            callee,
            held: held.map(|bits| bits as u8),
            set,
            spare: needed,
            end,
            after,
        };
        if callee.is_none() && listing.end.as_ref().is_none_or(|(_, by)| by.is_empty()) {
            listed |= listing.named(0, 0, None, |_, _| true, |_| (false, false));
        } else if held != [0; 8] && set | needed != 0 && !listings.contains(&listing) {
            listings.push(listing);
        }
    };
    let of_site = |site: &super::hir::CallSite| -> Vec<(usize, ValueId, bool)> {
        site.args
            .iter()
            .map(|arg| {
                let ArgLoc::Register(var) = arg.loc;
                (usize::from(var), arg.value, arg.spare)
            })
            .collect()
    };
    let callee =
        |site: &super::hir::CallSite| super::calls::reads_address(function, site, convention);
    let calls = |block: &super::hir::Block| {
        block
            .body
            .iter()
            .any(|&id| matches!(function.value(id).op, Op::Call(_)))
    };
    // The blocks a call may come before.
    let mut behind = vec![false; function.blocks.len()];
    loop {
        let mut changed = false;
        for (at, block) in function.blocks.iter().enumerate() {
            let after = block
                .preds
                .iter()
                .any(|&before| behind[before as usize] || calls(&function.blocks[before as usize]));
            changed |= after && !behind[at];
            behind[at] |= after;
        }
        if !changed {
            break;
        }
    }
    for (block, mut after) in function.blocks.iter().zip(behind) {
        for &id in &block.body {
            if let Op::Call(site) = &function.value(id).op {
                let at = function
                    .origins
                    .members(function.value(id).origin)
                    .first()
                    .and_then(|&at| function.insns.get(at as usize))
                    .map(|insn| insn.address);
                call(callee(site), &of_site(site), end_of(site), after, at);
                after = true;
            }
        }
        match &block.term {
            Terminator::TailCall { site, .. } => {
                call(callee(site), &of_site(site), end_of(site), after, None)
            }
            // The cases of a switch are blocks of this function: what stays
            // in its own register is named only where one of them does.
            Terminator::IndirectJump {
                values, targets, ..
            } if !targets.is_empty() => {
                for &(loc, value) in values {
                    let var = usize::from(loc.var());
                    if !matches!(function.value(value).op, Op::LiveIn(same) if usize::from(same) == var)
                    {
                        moved |= flow.get(value as usize).copied().unwrap_or(0);
                    }
                }
            }
            // `return r8;`, marked where RAX may not be the result.
            Terminator::Return { values, .. } => {
                for &(loc, value) in values {
                    let var = usize::from(loc.var());
                    if matches!(&function.vars[var].variable, Variable::Register { root } if *root == "rax")
                    {
                        moved |= flow.get(value as usize).copied().unwrap_or(0);
                    }
                }
            }
            Terminator::IndirectJump { values, .. } | Terminator::Unrecovered { values, .. } => {
                let values: Vec<(usize, ValueId, bool)> = values
                    .iter()
                    .map(|&(loc, value)| (usize::from(loc.var()), value, false))
                    .collect();
                call(None, &values, None, after, None);
            }
            _ => {}
        }
    }
    (listed | moved, listings)
}

/// The XMM0 to XMM7 whose entry value a join takes that something reads
/// (`used`), or that a call is handed in another XMM register: the text names
/// the register there, and so its header, whatever is read of it.
fn listed_numbers(function: &Function, used: &[bool]) -> u32 {
    let number = |var: usize| {
        let Variable::Register { root } = &function.vars.get(var)?.variable else {
            return None;
        };
        let number = root.strip_prefix("xmm")?.parse::<u32>().ok()?;
        (number < 8).then_some(number)
    };
    // The register a value is of, or of whose low part it is.
    let entry = |mut value: ValueId| {
        for _ in 0..8 {
            match function.value(value).op {
                Op::LiveIn(var) => return number(usize::from(var)),
                Op::Extract { v, .. } | Op::Insert { lo: 0, v, .. } => value = v,
                _ => break,
            }
        }
        None
    };
    let mut joined = 0;
    let sites = function
        .values
        .iter()
        .filter_map(|value| match &value.op {
            Op::Call(site) => Some(site),
            _ => None,
        })
        .chain(
            function
                .blocks
                .iter()
                .filter_map(|block| match &block.term {
                    Terminator::TailCall { site, .. } => Some(site),
                    _ => None,
                }),
        );
    // A join a call is handed is named there too.
    let mut handed: Vec<ValueId> = Vec::new();
    for arg in sites.flat_map(|site| site.args.iter()) {
        let ArgLoc::Register(var) = arg.loc;
        if number(usize::from(var)).is_some() {
            handed.push(arg.value);
        }
        if let (Some(from), Some(to)) = (entry(arg.value), number(usize::from(var)))
            && from != to
        {
            joined |= 1 << from;
        }
    }
    // So is a join the function returns.
    for block in &function.blocks {
        if let Terminator::Return { values, .. } = &block.term {
            handed.extend(
                values
                    .iter()
                    .filter(|(loc, _)| number(usize::from(loc.var())) == Some(0))
                    .map(|&(_, value)| value),
            );
        }
    }
    let mut named = used.to_vec();
    while let Some(id) = handed.pop() {
        match &function.value(id).op {
            Op::Phi { inputs, .. } => {
                if let Some(named) = named.get_mut(id as usize)
                    && !std::mem::replace(named, true)
                {
                    handed.extend(inputs.iter().map(|&(_, input)| input));
                }
            }
            Op::Extract { v, .. } | Op::Insert { lo: 0, v, .. } => handed.push(*v),
            _ => {}
        }
    }
    for (id, value) in function.values.iter().enumerate() {
        if let Op::Phi { inputs, .. } = &value.op
            && named.get(id).copied().unwrap_or(false)
        {
            joined |= inputs
                .iter()
                .filter_map(|&(_, input)| entry(input))
                .fold(0, |bits, index| bits | 1 << index);
        }
    }
    joined
}

/// The XMM0 to XMM7 that `ir` copies whole to another XMM register while they
/// hold their entry value on every path there (`double second(double a,
/// double b) { return b; }`, `movapd xmm0, xmm1`): it took them, whatever it
/// does with the copy, as no compiler makes one for nothing. The built
/// function has no operation for a copy. A copy to a register at `saved` or
/// past it only keeps the value over a call, which may take it too.
fn copied_floats(ir: &FunctionIr, saved: u8) -> u8 {
    let number = |root: &str| {
        root.strip_prefix("xmm")
            .and_then(|digits| digits.parse::<u8>().ok())
    };
    let whole = |location: &Location| match location {
        Location::Register { slice } if slice.low_bit == 0 && slice.bits == 128 => {
            number(&slice.root)
        }
        _ => None,
    };
    let positions: HashMap<u64, usize> = ir
        .blocks
        .iter()
        .enumerate()
        .map(|(position, block)| (block.start, position))
        .collect();
    let Some(&entry) = positions.get(&ir.entry) else {
        return 0;
    };
    let mut held: Vec<Option<u8>> = vec![None; ir.blocks.len()];
    held[entry] = Some(0xff);
    let mut work = vec![entry];
    // The last visit of a block has the least it holds: only what each of
    // them finds is kept.
    let mut found = vec![0u8; ir.blocks.len()];
    while let Some(position) = work.pop() {
        let mut state = held[position].unwrap_or(0);
        found[position] = 0;
        for instruction in &ir.blocks[position].instructions {
            for effect in &instruction.effects {
                if let Effect::Write {
                    destination,
                    value: Value::Read { location },
                    ..
                } = effect
                    && let (Some(to), Some(from)) = (whole(destination), whole(location))
                    && to != from
                    && to < saved
                    && from < 8
                {
                    found[position] |= state & 1 << from;
                }
            }
            for effect in &instruction.effects {
                match crate::ssa::effect_variables(effect, ir.schema_version) {
                    _ if matches!(effect, Effect::Call { .. } | Effect::AbiCall { .. }) => {
                        state = 0;
                    }
                    Some((_, written)) => {
                        for variable in &written {
                            if let Variable::Register { root } = variable
                                && let Some(number) = number(root).filter(|&number| number < 8)
                            {
                                state &= !(1 << number);
                            }
                        }
                    }
                    None => state = 0,
                }
            }
        }
        for next in &ir.blocks[position].successors {
            let Some(&next) = positions.get(next) else {
                continue;
            };
            let joined = held[next].map_or(state, |held| held & state);
            if held[next] != Some(joined) {
                held[next] = Some(joined);
                work.push(next);
            }
        }
    }
    found.into_iter().fold(0, |all, mask| all | mask)
}

/// The XMM0 to XMM7 whose entry value the body reads as a number
/// (`read_as_number`), among the values `used` marks.
fn float_reads(function: &Function, used: &[bool], ignored: &[ValueId]) -> u8 {
    let mut mask = 0u8;
    for index in 0..8u8 {
        let root = format!("xmm{index}");
        let Some(var) = function.vars.iter().position(
            |var| matches!(&var.variable, Variable::Register { root: name } if *name == root),
        ) else {
            continue;
        };
        let read = function.values.iter().enumerate().any(|(id, value)| {
            matches!(value.op, Op::LiveIn(same) if usize::from(same) == var)
                && used.get(id).copied().unwrap_or(false)
                && read_as_number(function, id as ValueId, &root, used, ignored, 0)
        });
        if read {
            mask |= 1 << index;
        }
    }
    mask
}

/// The XMM0 to XMM7 whose entry value `function` reads above the low 32
/// bits as a number of its own or as an integer (`movq rax, xmm0`, or
/// `shufps xmm0, xmm0, 0x55` before a scalar operation): the second `float`
/// of a structure of two, which one register passes. An upper lane that a
/// vector operation takes along to an upper lane (`unpcklps xmm0, xmm0`) is
/// no evidence, nor is what a packed operation computes there.
fn read_pairs(function: &Function, used: &[bool], ignored: &[ValueId]) -> u8 {
    let mut found = 0;
    // The entry value itself, through joins.
    let mut whole: HashMap<ValueId, u8> = HashMap::new();
    for (id, value) in function.values.iter().enumerate() {
        if let Op::LiveIn(var) = value.op
            && let Some(Variable::Register { root }) =
                function.vars.get(usize::from(var)).map(|var| &var.variable)
            && let Some(index) = (0..8u8).find(|index| *root == format!("xmm{index}"))
        {
            whole.insert(id as ValueId, 1 << index);
        }
    }
    if whole.is_empty() {
        return 0;
    }
    for _ in 0..4 {
        let known = whole.len();
        for (id, value) in function.values.iter().enumerate() {
            if let Op::Phi { inputs, .. } = &value.op {
                let mask = inputs
                    .iter()
                    .filter_map(|(_, input)| whole.get(input))
                    .fold(0, |all, mask| all | mask);
                if mask != 0 {
                    *whole.entry(id as ValueId).or_insert(0) |= mask;
                }
            }
        }
        if whole.len() == known {
            break;
        }
    }
    // Parts of it that reach above the low 32 bits.
    let mut upper: HashMap<ValueId, u8> = HashMap::new();
    for (id, value) in function.values.iter().enumerate() {
        if let Op::Extract { lo, v } = value.op
            && let Some(&mask) = whole.get(&v)
            && u32::from(lo) + u32::from(value.bits) > 32
            && value.bits <= 64
            && used.get(id).copied().unwrap_or(false)
        {
            upper.insert(id as ValueId, mask);
        }
    }
    // Values that something takes without moving them up a lane or more.
    let mut lowest = vec![false; function.values.len()];
    for (id, value) in function.values.iter().enumerate() {
        if !used.get(id).copied().unwrap_or(false) {
            continue;
        }
        let raised = match value.op {
            Op::Bin(BinaryOp::ShiftLeft, moved, by) => match function.value(by).op {
                Op::Const(by) if by.get() as u64 >= 32 => Some(moved),
                _ => None,
            },
            _ => None,
        };
        value.op.for_each_operand(|operand| {
            if raised != Some(operand) {
                lowest[operand as usize] = true;
            }
        });
    }
    for (id, value) in function.values.iter().enumerate() {
        if ignored.contains(&(id as ValueId)) || !used.get(id).copied().unwrap_or(false) {
            continue;
        }
        value.op.for_each_operand(|operand| {
            let Some(&mask) = upper.get(&operand) else {
                return;
            };
            let moved = match &value.op {
                // `movq xmm1, xmm0`, and a lane put above the lowest one. The
                // second lane put lowest (`shufps xmm1, xmm1, 0x55`) is read,
                // but not where it goes up (`unpcklps xmm0, xmm1`), and the
                // third one (`movsldup`) belongs to a vector.
                Op::Ext { .. } => {
                    value.bits == 128
                        && (!lowest[id]
                            || !matches!(function.value(operand).op, Op::Extract { lo: 1..64, .. }))
                }
                Op::Insert { lo, v, .. } => {
                    *v != operand
                        || *lo != 0
                        || matches!(function.value(operand).op, Op::Extract { lo: 0, .. })
                }
                _ => false,
            };
            if !moved {
                found |= mask;
            }
        });
    }
    found
}

/// Whether `function` opens with the register save area of a System V
/// variadic function: a branch on AL as the caller left it, the low byte
/// of RAX's entry value and nothing else (`test al, al`), alone enters a
/// block that stores the entry values of XMM0 (or of the first XMM
/// register after the named float parameters) to XMM7, each 16 bytes
/// above the one before, in its own frame. AL is then what the convention passes
/// a variadic function there. An AL the function wrote itself (`setp al`)
/// or a store of one XMM register elsewhere is no such prologue.
pub(crate) fn variadic_prologue(function: &Function) -> bool {
    let var = |root: &str| {
        function.vars.iter().position(
            |var| matches!(&var.variable, Variable::Register { root: name } if name == root),
        )
    };
    let (Some(rax), Some(sp)) = (var("rax"), var("rsp")) else {
        return false;
    };
    let entry_al = |id: ValueId| {
        let value = function.value(id);
        value.bits == 8
            && matches!(value.op, Op::Extract { lo: 0, v }
                if matches!(function.value(v).op, Op::LiveIn(var) if usize::from(var) == rax))
    };
    // Whether `cond` is computed from entry AL and constants alone.
    let on_entry_al = |cond: ValueId| {
        let mut pending = vec![(cond, 0u8)];
        let mut seen = false;
        while let Some((id, depth)) = pending.pop() {
            if entry_al(id) {
                seen = true;
                continue;
            }
            let op = &function.value(id).op;
            if matches!(op, Op::Const(_)) {
                continue;
            }
            if depth >= 6 || matches!(op, Op::Phi { .. } | Op::Load { .. } | Op::LiveIn(_)) {
                return false;
            }
            let mut leaves = 0;
            op.for_each_operand(|operand| {
                leaves += 1;
                pending.push((operand, depth + 1));
            });
            if leaves == 0 {
                return false;
            }
        }
        seen
    };
    // The XMM register whose entry value (or its low part) `value` is.
    let entry_xmm = |value: ValueId| {
        let value = match function.value(value).op {
            Op::Extract { lo: 0, v } => v,
            _ => value,
        };
        match function.value(value).op {
            Op::LiveIn(var) => match &function.vars.get(usize::from(var))?.variable {
                Variable::Register { root } => root
                    .strip_prefix("xmm")
                    .and_then(|index| index.parse::<i64>().ok())
                    .filter(|index| (0..8).contains(index)),
                _ => None,
            },
            _ => None,
        }
    };
    function.blocks.iter().any(|block| {
        let [pred] = block.preds.as_slice() else {
            return false;
        };
        if !matches!(function.blocks.get(*pred as usize).map(|pred| &pred.term),
            Some(Terminator::Branch { cond, .. }) if on_entry_al(*cond))
        {
            return false;
        }
        // Register index to the slot it is stored at, less 16 per index.
        let mut base = None;
        let mut saved = 0u8;
        for &id in &block.body {
            let Op::Store { addr, v, .. } = function.value(id).op else {
                continue;
            };
            let Some(index) = entry_xmm(v) else {
                continue;
            };
            let Some(offset) =
                super::calls::entry_stack_offset(function, addr, sp as super::hir::VarId)
            else {
                return false;
            };
            let start = offset - 16 * index;
            if *base.get_or_insert(start) != start {
                return false;
            }
            saved |= 1 << index;
        }
        // Those from the first an unnamed argument may be in (XMM0 when
        // no named parameter is a float) to XMM7.
        saved != 0 && saved == 0xff << saved.trailing_zeros()
    })
}

/// The stores among `stored` (store, stored value) that a System V
/// variadic prologue makes into its register save area: a store of the
/// entry value of an XMM register in a block that only a branch on AL
/// enters. GCC and clang guard the vector half of the save area so
/// (`test al, al; je`); AL is the number of vector registers the caller
/// used, which the convention passes in RAX's low byte.
fn al_gated_vector_stores(function: &Function, stored: &[(ValueId, ValueId)]) -> Vec<ValueId> {
    let Some(rax) = function
        .vars
        .iter()
        .position(|var| matches!(&var.variable, Variable::Register { root } if root == "rax"))
    else {
        return Vec::new();
    };
    // Whether `value` is computed from the entry value of RAX, within a
    // few operations (the flags of `test al, al` read AL, a part of it).
    let from_rax = |value: ValueId| {
        let mut pending = vec![(value, 0u8)];
        let mut seen = Vec::new();
        while let Some((id, depth)) = pending.pop() {
            if seen.contains(&id) {
                continue;
            }
            seen.push(id);
            let op = &function.value(id).op;
            if matches!(op, Op::LiveIn(var) if usize::from(*var) == rax) {
                return true;
            }
            if depth < 6 && !matches!(op, Op::Phi { .. } | Op::Load { .. }) {
                op.for_each_operand(|operand| pending.push((operand, depth + 1)));
            }
        }
        false
    };
    let gated: Vec<bool> = function
        .blocks
        .iter()
        .map(|block| {
            let [pred] = block.preds.as_slice() else {
                return false;
            };
            matches!(function.blocks.get(*pred as usize).map(|pred| &pred.term),
                Some(Terminator::Branch { cond, .. }) if from_rax(*cond))
        })
        .collect();
    let vector_entry = |value: ValueId| match function.value(value).op {
        Op::Extract { v, .. } => matches!(function.value(v).op, Op::LiveIn(var)
        if function.vars.get(usize::from(var)).is_some_and(|info| {
            matches!(&info.variable, Variable::Register { root } if root.starts_with("xmm"))
        })),
        Op::LiveIn(var) => function.vars.get(usize::from(var)).is_some_and(
            |info| matches!(&info.variable, Variable::Register { root } if root.starts_with("xmm")),
        ),
        _ => false,
    };
    let mut found = Vec::new();
    let mut parts = Vec::new();
    for (index, block) in function.blocks.iter().enumerate() {
        if !gated[index] {
            continue;
        }
        for &id in &block.body {
            if let Some(&(store, value)) = stored.iter().find(|(store, _)| *store == id)
                && vector_entry(value)
            {
                found.push(store);
                if matches!(function.value(value).op, Op::Extract { .. }) {
                    parts.push(value);
                }
            }
        }
    }
    // A part of a register stored there is ignored with the stores when
    // they are all that use it.
    for part in parts {
        let only_stored = function.values.iter().enumerate().all(|(id, value)| {
            let mut uses = false;
            value.op.for_each_operand(|operand| uses |= operand == part);
            !uses || found.contains(&(id as ValueId))
        });
        if only_stored && !found.contains(&part) {
            found.push(part);
        }
    }
    found
}

/// The one width (32 or 64) at which the body reads the entry value of
/// `root` as a number, when every such read is a scalar operation of that
/// width: arithmetic, a comparison, a conversion from it, a store by MOVSS or
/// MOVSD (`scalar_stores`, by address). `None` when the reads disagree or one
/// of them has no width. The uses [`read_as_number`] does not count as reads
/// are skipped. With `calls`, what a call is given is such a read; without,
/// it is skipped too, and so is a read of the bits of the number, or of some
/// of them. With the width, whether anything but those stores reads it.
fn float_read_width(
    function: &Function,
    root: &str,
    ignored: &[ValueId],
    scalar_stores: &HashSet<u64>,
    calls: bool,
) -> Option<(u16, bool)> {
    use crate::ir::{Location, Value, X86FloatOp};
    let var = function.vars.iter().position(
        |var| matches!(&var.variable, Variable::Register { root: name } if name == root),
    )?;
    let (mut width, mut part, mut computed) = (None, 0, false);
    let mut pending: Vec<(ValueId, u8)> = function
        .values
        .iter()
        .enumerate()
        .filter(|(_, value)| matches!(value.op, Op::LiveIn(same) if usize::from(same) == var))
        .map(|(id, _)| (id as ValueId, 0))
        .collect();
    let mut seen = Vec::new();
    while let Some((entry, depth)) = pending.pop() {
        if seen.contains(&entry) {
            continue;
        }
        seen.push(entry);
        for (id, value) in function.values.iter().enumerate() {
            if ignored.contains(&(id as ValueId)) {
                continue;
            }
            let mut reads = false;
            value
                .op
                .for_each_operand(|operand| reads |= operand == entry);
            if !reads {
                continue;
            }
            let mut only_store = false;
            let here = match &value.op {
                Op::Phi { .. } if depth < 4 => {
                    pending.push((id as ValueId, depth + 1));
                    continue;
                }
                Op::Call(_) if !calls => continue,
                Op::Extract { lo: 0, .. }
                    if matches!(value.bits, 32 | 64)
                        && only_stored(function, id as ValueId, scalar_stores) =>
                {
                    only_store = true;
                    value.bits
                }
                Op::Extract { lo, .. }
                    if !calls && u32::from(*lo) + u32::from(value.bits) <= 64 =>
                {
                    part = part.max(u32::from(*lo) + u32::from(value.bits));
                    continue;
                }
                // Some of the low bits, `movd eax, xmm0; and eax, mask`.
                Op::Bin(BinaryOp::And, a, b) if !calls => {
                    let mask = [a, b].into_iter().find_map(|&side| {
                        match function.values.get(side as usize)?.op {
                            Op::Const(mask) => Some(u128::from(mask)),
                            _ => None,
                        }
                    });
                    match mask.map(|mask| u128::BITS - mask.leading_zeros()) {
                        Some(bits) if bits <= 64 => part = part.max(bits),
                        _ => return None,
                    }
                    continue;
                }
                // The old value under a partial write of the low lane.
                Op::Insert { lo: 0, into, v } if *into == entry && *v != entry => continue,
                Op::Intrinsic { name, .. } => {
                    let Some(super::hir::IntrinsicDef::Effect { effect, .. }) =
                        function.intrinsics.get(*name as usize)
                    else {
                        return None;
                    };
                    let crate::ir::Effect::X86Float {
                        op,
                        bits,
                        register,
                        source,
                        first,
                        ..
                    } = effect.as_ref()
                    else {
                        return None;
                    };
                    let from_itself = matches!(source, Value::Read { location }
                        if matches!(location.as_ref(), Location::Register { slice } if slice.root.as_str() == root));
                    let kept = first.as_deref().unwrap_or(register);
                    let operand = kept.root.as_str() == root;
                    match op {
                        X86FloatOp::Add
                        | X86FloatOp::Subtract
                        | X86FloatOp::Multiply
                        | X86FloatOp::Divide
                        | X86FloatOp::Minimum
                        | X86FloatOp::Maximum
                        | X86FloatOp::CompareOrdered
                        | X86FloatOp::CompareUnordered => *bits,
                        X86FloatOp::SquareRoot
                        | X86FloatOp::ToSigned
                        | X86FloatOp::ToSignedTruncate => {
                            if !from_itself && operand {
                                continue;
                            }
                            *bits
                        }
                        X86FloatOp::Widen if from_itself || !operand => 32,
                        X86FloatOp::Narrow if from_itself || !operand => 64,
                        X86FloatOp::Widen | X86FloatOp::Narrow | X86FloatOp::FromSigned
                            if operand && !from_itself =>
                        {
                            continue;
                        }
                        _ => return None,
                    }
                }
                _ => return None,
            };
            if !matches!(here, 32 | 64) || width.is_some_and(|width| width != here) {
                return None;
            }
            width = Some(here);
            computed |= !only_store;
        }
    }
    width
        .filter(|&width| part <= u32::from(width))
        .map(|width| (width, computed))
}

/// What the body does with the numbers in the XMM argument registers, but for
/// what calls and jumps hand on ([`Numbers`]). `joined` are the registers a
/// call finds with their entry value on some paths only.
fn numbers(
    ir: &FunctionIr,
    function: &Function,
    convention: CallConvention,
    joined: u8,
) -> Numbers {
    let mut result = Numbers::default();
    let stores = scalar_stores(ir);
    let mut stored: Vec<(ValueId, ValueId)> = Vec::new();
    for (id, value) in function.values.iter().enumerate() {
        if let Op::Store { v, .. } = value.op {
            stored.push((id as ValueId, v));
        }
    }
    let ignored = match convention {
        CallConvention::SysvAmd64 => al_gated_vector_stores(function, &stored),
        _ => Vec::new(),
    };
    for index in 0..8u8 {
        let root = format!("xmm{index}");
        let Some(var) = function.vars.iter().position(
            |var| matches!(&var.variable, Variable::Register { root: name } if *name == root),
        ) else {
            continue;
        };
        let used = function.values.iter().enumerate().any(|(id, value)| {
            matches!(value.op, Op::LiveIn(same) if usize::from(same) == var)
                && used_by_the_body(function, id as ValueId, &ignored, &mut Vec::new())
        });
        let bit = 1 << index;
        match float_read_width(function, &root, &ignored, &stores, false) {
            Some((32, computed)) => {
                result.single |= bit;
                if !computed {
                    result.only_stored |= bit;
                }
            }
            Some((64, _)) => result.double |= bit,
            _ if used => result.other |= bit,
            _ => {}
        }
    }
    // A vector read by an instruction without a model is not seen here.
    let modeled = ir.blocks.iter().all(|block| {
        block.instructions.iter().all(|instruction| {
            instruction.status == crate::ir::LiftStatus::Exact
                || (instruction.effects.iter())
                    .any(|effect| matches!(effect, Effect::AbiCall { .. } | Effect::Call { .. }))
                || !names_a_vector(instruction)
        })
    });
    result.other |= if modeled { joined } else { u8::MAX };
    result
}

/// Whether `instruction` may name a vector register.
fn names_a_vector(instruction: &crate::ir::InstructionIr) -> bool {
    use iced_x86::{Decoder, DecoderOptions, InstructionInfoFactory};
    let Some(bytes) = crate::ir::decode_hex(instruction.bytes.as_str()) else {
        return true;
    };
    let decoded = Decoder::with_ip(64, &bytes, instruction.address, DecoderOptions::NONE).decode();
    decoded.is_invalid()
        || (InstructionInfoFactory::new()
            .info(&decoded)
            .used_registers()
            .iter())
        .any(|used| used.register().is_vector_register())
}

/// Whether anything but a call's list takes `entry`, alone or joined.
fn used_by_the_body(
    function: &Function,
    entry: ValueId,
    ignored: &[ValueId],
    seen: &mut Vec<ValueId>,
) -> bool {
    if seen.contains(&entry) {
        return false;
    }
    seen.push(entry);
    function.values.iter().enumerate().any(|(id, value)| {
        let id = id as ValueId;
        let mut uses = false;
        value
            .op
            .for_each_operand(|operand| uses |= operand == entry);
        uses && !ignored.contains(&id)
            && match value.op {
                Op::Call(_) => false,
                Op::Phi { .. } => used_by_the_body(function, id, ignored, seen),
                _ => true,
            }
    })
}

/// Whether the instructions at `stores` alone use `part`, each to store it.
fn only_stored(function: &Function, part: ValueId, stores: &HashSet<u64>) -> bool {
    let mut stored = false;
    let values = function.values.iter().all(|value| {
        let mut uses = false;
        value.op.for_each_operand(|operand| uses |= operand == part);
        let store = || {
            let origins = function.origins.members(value.origin);
            matches!(value.op, Op::Store { v, addr, .. } if v == part && addr != part)
                && !origins.is_empty()
                && origins.iter().all(|&at| {
                    (function.insns.get(at as usize))
                        .is_some_and(|insn| stores.contains(&insn.address))
                })
        };
        if uses && !store() {
            return false;
        }
        stored |= uses;
        true
    });
    let mut ends = false;
    for block in &function.blocks {
        block
            .term
            .for_each_operand(|operand| ends |= operand == part);
    }
    values && stored && !ends
}

/// The addresses of the instructions of `ir` that store the low lane of an XMM
/// register by MOVSS or MOVSD.
fn scalar_stores(ir: &FunctionIr) -> HashSet<u64> {
    use iced_x86::{Decoder, DecoderOptions, Mnemonic, OpKind};
    ir.blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter(|instruction| {
            crate::ir::decode_hex(instruction.bytes.as_str()).is_some_and(|bytes| {
                let decoded =
                    Decoder::with_ip(64, &bytes, instruction.address, DecoderOptions::NONE)
                        .decode();
                matches!(decoded.mnemonic(), Mnemonic::Movss | Mnemonic::Movsd)
                    && decoded.op0_kind() == OpKind::Memory
                    && decoded.op1_kind() == OpKind::Register
            })
        })
        .map(|instruction| instruction.address)
        .collect()
}

/// Whether some use of `entry`, the entry value of `root`, reads it as a
/// number. Two uses keep only the register's upper lanes and are no such
/// read: a partial write of its low lane (`movss xmm0, xmm1` merges into
/// the old value), and the old value of the destination of a one-operand
/// scalar operation from another source (`cvtsi2ss xmm0, eax`).
/// A join of it counts when the join is used and read so.
fn read_as_number(
    function: &Function,
    entry: ValueId,
    root: &str,
    used: &[bool],
    ignored: &[ValueId],
    depth: usize,
) -> bool {
    use crate::ir::{Location, Value, X86FloatOp};
    function.values.iter().enumerate().any(|(id, value)| {
        if ignored.contains(&(id as ValueId)) {
            return false;
        }
        let mut reads = false;
        value.op.for_each_operand(|operand| reads |= operand == entry);
        if !reads {
            return false;
        }
        let name = match &value.op {
            Op::Phi { .. } => {
                return depth < 4
                    && used.get(id).copied().unwrap_or(false)
                    && read_as_number(function, id as ValueId, root, used, ignored, depth + 1);
            }
            Op::Insert { lo: 0, into, v } => return *into != entry || *v == entry,
            Op::Intrinsic { name, .. } => name,
            _ => return true,
        };
        let Some(super::hir::IntrinsicDef::Effect { effect, .. }) =
            function.intrinsics.get(*name as usize)
        else {
            return true;
        };
        let crate::ir::Effect::X86Float {
            op,
            register,
            source,
            first,
            ..
        } = effect.as_ref()
        else {
            return true;
        };
        let unary = matches!(
            op,
            X86FloatOp::FromSigned
                | X86FloatOp::Widen
                | X86FloatOp::Narrow
                | X86FloatOp::SquareRoot
                | X86FloatOp::RoundToIntegral { .. }
                | X86FloatOp::PackedSquareRoot
        ) || op.is_approximation();
        let from_itself = matches!(source, Value::Read { location }
            if matches!(location.as_ref(), Location::Register { slice } if slice.root.as_str() == root));
        let kept = first.as_deref().unwrap_or(register);
        !(unary && kept.root.as_str() == root && !from_itself)
    })
}

/// The destinations of the direct jumps out of a built function, among
/// `tail_jumps`, that leave it in tail position under `convention`
/// ([`BodyReads::stack_forwarded`]).
fn stack_forwarded(
    function: &Function,
    convention: CallConvention,
    tail_jumps: &[u64],
) -> Vec<u64> {
    if incoming_stack_base(convention).is_none() {
        return Vec::new();
    }
    // A body that never names the stack pointer leaves it as it came,
    // unless a call or an unmodeled instruction on the way may move it.
    let named = stack_pointer(convention).is_some_and(|root| {
        function
            .vars
            .iter()
            .any(|var| matches!(&var.variable, Variable::Register { root: name } if name == root))
    });
    let mut destinations: Vec<u64> = function
        .blocks
        .iter()
        .enumerate()
        .filter_map(|(index, block)| match &block.term {
            Terminator::Unrecovered {
                target: Some(destination),
                targets,
                values,
            } if targets.is_empty()
                && super::calls::exit_insn(function, index, tail_jumps)
                    .is_some_and(|insn| tail_jumps.contains(&insn.address))
                && (named || !super::calls::unnamed_may_change(function, index))
                && super::calls::in_tail_position(function, values, convention) =>
            {
                Some(*destination)
            }
            _ => None,
        })
        .collect();
    destinations.sort_unstable();
    destinations.dedup();
    destinations
}

/// The stack parameter slots of `convention` a built function loads and
/// never stores (see [`BodyReads::stack`]), with those a structure passed by
/// value holds and it reads a part of, and those it stores.
fn stack_reads(function: &Function, convention: CallConvention) -> (u32, u32, [u32; 3]) {
    let (Some(base), Some(root)) = (incoming_stack_base(convention), stack_pointer(convention))
    else {
        return (0, 0, [0; 3]);
    };
    let Some(sp) = function
        .vars
        .iter()
        .position(|var| matches!(&var.variable, Variable::Register { root: name } if name == root))
    else {
        return (0, 0, [0; 3]);
    };
    let offsets = entry_offsets(function, sp);
    let word = stack_argument_slot_bytes(convention);
    let mut loaded = 0u32;
    let mut stored = 0u32;
    // Slots a load reads before the function stores to them: the memory
    // it reads goes back to the entry through stores that write other
    // bytes only.
    let mut fresh = 0u32;
    // Slots a load reads more than the low 8, 16 and 32 bits of.
    let mut wide = [0u32; 3];
    let slot_of = |addr: ValueId| {
        let relative = offsets
            .get(addr as usize)
            .copied()
            .flatten()?
            .checked_sub(base)?;
        (relative >= 0 && relative % word == 0 && relative / word < MAX_STACK_ARGUMENTS as i64)
            .then_some(relative / word)
    };
    // The slots a load takes that starts inside one (a member of a structure
    // passed by value) or adds an index that is not negative to one (an array
    // in it): parameters where they are read as they came.
    let mut parts = 0u32;
    let offset_of = |id: ValueId| offsets.get(id as usize).copied().flatten();
    let constant = |id: ValueId| match function.value(id).op {
        Op::Const(constant) => Some(constant.get() as u64 as i64),
        _ => None,
    };
    let start_of = |addr: ValueId| {
        if let Some(at) = offset_of(addr) {
            return Some((at, false));
        }
        // `[rsp + rax*4 + 8]` adds the constant last.
        let (sum, step) = match function.value(addr).op {
            Op::Bin(BinaryOp::Add, a, b) if constant(b).is_some() => (a, constant(b)?),
            Op::Bin(BinaryOp::Add, a, b) if constant(a).is_some() => (b, constant(a)?),
            _ => (addr, 0),
        };
        let Op::Bin(BinaryOp::Add, a, b) = function.value(sum).op else {
            return None;
        };
        [(a, b), (b, a)]
            .into_iter()
            .find_map(|(at, index)| Some((offset_of(at)?, index)))
            .filter(|&(_, index)| super::inferred_types::never_negative(function, index))
            .and_then(|(at, _)| Some((at.checked_add(step)?, true)))
    };
    for value in &function.values {
        let Op::Load { mem, addr } = value.op else {
            continue;
        };
        let Some((relative, indexed)) =
            start_of(addr).and_then(|(at, indexed)| Some((at.checked_sub(base)?, indexed)))
        else {
            continue;
        };
        if relative >= 0
            && relative / word < MAX_STACK_ARGUMENTS as i64
            && (indexed || relative % word != 0)
            && reads_entry_memory(
                function,
                &offsets,
                mem,
                base + relative,
                i64::from(value.bits.div_ceil(8)),
            )
        {
            parts |= 1 << (relative / word);
        }
        // Past the slots of the mask.
        if relative / word >= MAX_STACK_ARGUMENTS as i64
            && reads_entry_memory(
                function,
                &offsets,
                mem,
                base + relative,
                i64::from(value.bits.div_ceil(8)),
            )
        {
            fresh |= PAST_STACK_ARGUMENTS;
        }
    }
    for value in &function.values {
        if let Op::Load { addr, .. } = &value.op
            && let Some(relative) = offsets
                .get(*addr as usize)
                .copied()
                .flatten()
                .and_then(|offset| offset.checked_sub(base))
        {
            let bytes = i64::from(value.bits.div_ceil(8)).max(1);
            for (wide, low) in wide.iter_mut().zip([1, 2, 4]) {
                if relative % word != 0 || bytes > low {
                    let first = relative.div_euclid(word).max(0);
                    let last = (relative + bytes - 1)
                        .div_euclid(word)
                        .min(MAX_STACK_ARGUMENTS as i64 - 1);
                    for slot in first..=last {
                        *wide |= 1 << slot;
                    }
                }
            }
        }
        let (addr, mask) = match &value.op {
            Op::Load { addr, .. } => (*addr, &mut loaded),
            Op::Store { addr, .. } => (*addr, &mut stored),
            _ => continue,
        };
        if offset_of(addr)
            .and_then(|at| at.checked_sub(base))
            .is_some_and(|relative| relative / word >= MAX_STACK_ARGUMENTS as i64)
        {
            *mask |= PAST_STACK_ARGUMENTS;
        }
        let Some(slot) = slot_of(addr) else {
            continue;
        };
        *mask |= 1 << slot;
        if let Op::Load { mem, .. } = value.op
            && reads_entry_memory(function, &offsets, mem, base + slot * word, word)
        {
            fresh |= 1 << slot;
        }
    }
    ((loaded & !stored) | fresh | parts, stored, wide)
}

/// Adds to `reads` the stack parameters that vector instructions read whose
/// memory operand the built function has no load for (`comisd xmm0, [rsp +
/// 0x30]`: the build lifts no floating-point arithmetic). As for a load, a
/// slot the function also stores to is left out.
fn unlifted_stack_reads(
    reads: &mut BodyReads,
    build: &ssa_build::Build,
    convention: CallConvention,
    vector_reads: &[super::register_flow::VectorRead],
) {
    let function = &build.function;
    let (Some(bindings), Some(base), Some(root)) = (
        &build.bindings,
        incoming_stack_base(convention),
        stack_pointer(convention),
    ) else {
        return;
    };
    let register = |name: &str| {
        function
            .vars
            .iter()
            .position(|var| matches!(&var.variable, Variable::Register { root } if root == name))
    };
    let Some(sp) = register(root) else {
        return;
    };
    let offsets = entry_offsets(function, sp);
    let word = stack_argument_slot_bytes(convention);
    for &(instruction, var, reach) in &bindings.reads {
        let ssa_build::Reach::Value(value) = reach else {
            continue;
        };
        let Some(offset) = offsets.get(value as usize).copied().flatten() else {
            continue;
        };
        let Some(address) = function
            .insns
            .get(instruction as usize)
            .map(|insn| insn.address)
        else {
            continue;
        };
        let first = vector_reads.partition_point(|read| read.address < address);
        for read in vector_reads[first..]
            .iter()
            .take_while(|read| read.address == address)
            .filter(|read| register(read.base) == Some(usize::from(var)))
        {
            let Some(relative) = offset
                .checked_add(read.offset)
                .and_then(|at| at.checked_sub(base))
                .filter(|relative| *relative >= 0)
            else {
                continue;
            };
            let bytes = i64::from(read.bytes).max(1);
            let last = (relative + bytes - 1) / word;
            if last >= MAX_STACK_ARGUMENTS as i64 {
                reads.stack |= PAST_STACK_ARGUMENTS & !reads.stack_stored;
            }
            for slot in relative / word..=last.min(MAX_STACK_ARGUMENTS as i64 - 1) {
                let bit = 1 << slot;
                if reads.stack_stored & bit != 0 {
                    continue;
                }
                reads.stack |= bit;
                for (wide, low) in reads
                    .stack_wide_narrow
                    .iter_mut()
                    .chain([&mut reads.stack_wide])
                    .zip([1, 2, 4])
                {
                    if relative % word != 0 || bytes > low {
                        *wide |= bit;
                    }
                }
            }
        }
    }
}

/// How the function takes stack parameters other than by a load at a fixed
/// offset (System V, where a structure passed by value lies in the slots
/// themselves), as a bit of [`BodyReads::stack`], or 0. It adds an index to an
/// address in the slots or steps one through a loop and loads or stores there,
/// or it hands or keeps such an address: `STACK_ARGUMENTS_BY_ADDRESS`. Where it
/// only hands or keeps addresses of slots it also loads (`loaded`, a mask):
/// `STACK_ARGUMENT_HANDED`. [`stack_reads`] has the loads at a fixed offset,
/// and an index known not to be negative.
///
/// Not a variadic function, whose `va_list` holds the address of the slots. An
/// address that is only kept is none either in a function that aligns its own
/// stack pointer (`lea r10, [rsp + 8]`, pushed to find the caller's frame
/// again), and one that is kept or handed on none in a function that hands on
/// its return address: an unwinder starts from both (`__builtin_dwarf_cfa`).
///
/// `indexed` are the operands of instructions the build has no load for, by
/// instruction address ([`super::register_flow::indexed_reads`]).
fn slots_by_address(
    build: &ssa_build::Build,
    convention: CallConvention,
    vector_reads: &[super::register_flow::VectorRead],
    indexed: &[super::register_flow::IndexedRead],
    loaded: u32,
) -> u32 {
    let function = &build.function;
    if convention != CallConvention::SysvAmd64 {
        return 0;
    }
    let (Some(base), Some(root)) = (incoming_stack_base(convention), stack_pointer(convention))
    else {
        return 0;
    };
    let register = |name: &str| {
        (function.vars.iter())
            .position(|var| matches!(&var.variable, Variable::Register { root } if root == name))
    };
    let Some(sp) = register(root) else {
        return 0;
    };
    let offsets = entry_offsets(function, sp);
    let word = stack_argument_slot_bytes(convention);
    let known = |id: ValueId| offsets.get(id as usize).copied().flatten();
    let constant = |id: ValueId| match function.value(id).op {
        Op::Const(constant) => Some(constant.get() as u64 as i64),
        _ => None,
    };
    // Whether each value is an address in the slots with something added that
    // the function does not fix.
    let mut derived = vec![false; function.values.len()];
    let at = |id: ValueId, derived: &[bool]| match known(id) {
        Some(offset) => offset >= base,
        None => derived.get(id as usize).copied().unwrap_or(false),
    };
    // Each pass marks more values, so the passes end.
    loop {
        let mut changed = false;
        for (id, value) in function.values.iter().enumerate() {
            if derived[id] || known(id as ValueId).is_some() {
                continue;
            }
            derived[id] = match &value.op {
                Op::Phi { inputs, .. } => inputs.iter().any(|&(_, input)| at(input, &derived)),
                Op::Select { t, f, .. } => at(*t, &derived) || at(*f, &derived),
                Op::Bin(BinaryOp::Subtract, a, _) => at(*a, &derived),
                Op::Bin(BinaryOp::Add, a, b) => {
                    // `[rsp + rax*4 + 8]` adds the constant last.
                    let last = |sum: ValueId, step: ValueId| {
                        let Op::Bin(BinaryOp::Add, c, d) = function.value(sum).op else {
                            return false;
                        };
                        constant(step).is_some_and(|step| {
                            [c, d].into_iter().any(|part| {
                                known(part)
                                    .and_then(|part| part.checked_add(step))
                                    .is_some_and(|offset| offset >= base)
                            })
                        })
                    };
                    at(*a, &derived) || at(*b, &derived) || last(*a, *b) || last(*b, *a)
                }
                _ => false,
            };
            changed |= derived[id];
        }
        if !changed {
            break;
        }
    }
    // `va_start` where the compiler dropped the saves of the XMM registers: the
    // address of the slots, and behind it that of the registers it saved.
    let addresses: Vec<(i64, i64)> = (function.values.iter())
        .filter_map(|value| match value.op {
            Op::Store { addr, v, .. } => Some((known(addr)?, known(v)?)),
            _ => None,
        })
        .collect();
    if addresses.iter().any(|&(at, held)| {
        held >= base && (addresses.iter()).any(|&(next, held)| next == at + word && held < 0)
    }) {
        return 0;
    }
    let sites = || {
        let calls = function.values.iter().filter_map(|value| match &value.op {
            Op::Call(site) => Some(&**site),
            _ => None,
        });
        calls.chain(
            function
                .blocks
                .iter()
                .filter_map(|block| match &block.term {
                    Terminator::TailCall { site, .. } => Some(&**site),
                    _ => None,
                }),
        )
    };
    let aligns = function.values.iter().any(|value| {
        matches!(value.op, Op::Bin(BinaryOp::And, a, b)
            if known(a).is_some() && constant(b).is_some())
    });
    let unwinds = sites().flat_map(|site| &site.args).any(|arg| {
        matches!(function.value(arg.value).op, Op::Load { addr, .. } if known(addr) == Some(0))
    });
    let through = function.values.iter().any(|value| match &value.op {
        Op::Load { addr, .. } | Op::Store { addr, .. } => {
            known(*addr).is_none() && at(*addr, &derived)
        }
        Op::Intrinsic { args, .. } => args.iter().any(|&arg| at(arg, &derived)),
        _ => false,
    });
    if through || steps_unlifted(build, vector_reads, indexed, base, &known, &derived) {
        return STACK_ARGUMENTS_BY_ADDRESS;
    }
    if unwinds {
        return 0;
    }
    // A call also reads R10, a nested function's frame, which holds the address
    // of the slots in a function that aligns its own stack pointer.
    let registers: Vec<usize> = (argument_registers(convention).iter())
        .filter_map(|root| register(root))
        .collect();
    let handed = sites().flat_map(|site| &site.args).filter_map(|arg| {
        let ArgLoc::Register(var) = arg.loc;
        registers.contains(&usize::from(var)).then_some(arg.value)
    });
    let kept = (function.values.iter()).filter_map(|value| match value.op {
        Op::Store { v, .. } if !aligns => Some(v),
        _ => None,
    });
    handed
        .chain(kept)
        .filter(|&value| at(value, &derived))
        .fold(0, |found, value| {
            let slot = known(value).and_then(|offset| u32::try_from((offset - base) / word).ok());
            found
                | match slot {
                    Some(slot) if slot < 32 && loaded & (1 << slot) != 0 => STACK_ARGUMENT_HANDED,
                    _ => STACK_ARGUMENTS_BY_ADDRESS,
                }
        })
}

/// Whether an instruction `build` has no load for reads the stack parameters of
/// a function through an address with an index in it, or one a loop steps
/// ([`slots_by_address`], whose `known` and `derived` these are).
fn steps_unlifted(
    build: &ssa_build::Build,
    vector_reads: &[super::register_flow::VectorRead],
    indexed: &[super::register_flow::IndexedRead],
    base: i64,
    known: &dyn Fn(ValueId) -> Option<i64>,
    derived: &[bool],
) -> bool {
    let function = &build.function;
    let register = |name: &str| {
        (function.vars.iter())
            .position(|var| matches!(&var.variable, Variable::Register { root } if root == name))
    };
    let at = |id: ValueId| match known(id) {
        Some(offset) => offset >= base,
        None => derived.get(id as usize).copied().unwrap_or(false),
    };
    let Some(bindings) = &build.bindings else {
        return false;
    };
    bindings.reads.iter().any(|&(instruction, var, reach)| {
        let ssa_build::Reach::Value(value) = reach else {
            return false;
        };
        let Some(address) = (function.insns.get(instruction as usize)).map(|insn| insn.address)
        else {
            return false;
        };
        let names = |base: &str| register(base) == Some(usize::from(var));
        let first = vector_reads.partition_point(|read| read.address < address);
        let stepped = known(value).is_none()
            && at(value)
            && (vector_reads[first..].iter())
                .take_while(|read| read.address == address)
                .any(|read| names(read.base));
        let first = indexed.partition_point(|read| read.address < address);
        stepped
            || (indexed[first..].iter())
                .take_while(|read| read.address == address)
                .filter(|read| read.registers.into_iter().any(names))
                .any(|read| match known(value) {
                    Some(offset) => (offset.checked_add(read.offset)).is_some_and(|at| at >= base),
                    None => at(value),
                })
    })
}

/// The stack parameters of [`BodyReads::stack_single`].
fn single_stack_reads(
    reads: &BodyReads,
    ir: &crate::ir::FunctionIr,
    build: &ssa_build::Build,
    convention: CallConvention,
    vector_reads: &[super::register_flow::VectorRead],
) -> u32 {
    let candidates = reads.stack & !reads.stack_stored & !reads.stack_wide;
    let function = &build.function;
    let (Some(bindings), Some(base), Some(root)) = (
        &build.bindings,
        incoming_stack_base(convention),
        stack_pointer(convention),
    ) else {
        return 0;
    };
    if candidates == 0 || reads.unknown_exit || !reads.stack_forwarded.is_empty() {
        return 0;
    }
    let register = |name: &str| {
        function
            .vars
            .iter()
            .position(|var| matches!(&var.variable, Variable::Register { root } if root == name))
    };
    let Some(sp) = register(root) else {
        return 0;
    };
    let offsets = entry_offsets(function, sp);
    let word = stack_argument_slot_bytes(convention);
    // The bases of each instruction's operands, from the entry stack pointer.
    let mut bases: HashMap<(u64, usize), i64> = HashMap::new();
    for &(instruction, var, reach) in &bindings.reads {
        if let ssa_build::Reach::Value(value) = reach
            && let Some(offset) = offsets.get(value as usize).copied().flatten()
            && let Some(insn) = function.insns.get(instruction as usize)
        {
            bases.insert((insn.address, usize::from(var)), offset);
        }
    }
    let (mut single, mut other) = (0u32, 0u32);
    for read in super::register_flow::operand_reads(ir) {
        let Some(relative) = register(read.base)
            .and_then(|var| bases.get(&(read.address, var)))
            .and_then(|offset| offset.checked_add(read.offset)?.checked_sub(base))
            .filter(|relative| *relative >= 0)
        else {
            continue;
        };
        let last = (relative + i64::from(read.bytes).max(1) - 1) / word;
        let slots = (relative / word..=last.min(MAX_STACK_ARGUMENTS as i64 - 1))
            .fold(0, |mask, slot| mask | 1 << slot);
        let lane = relative % word == 0
            && read.bytes == 4
            && vector_reads
                .binary_search_by_key(&read.address, |vector| vector.address)
                .is_ok();
        if !lane {
            other |= slots;
        } else if read.single {
            single |= slots;
        }
    }
    let mut found = candidates & single & !other;
    // The text keeps a slot memory that an address the function uses as a
    // value may reach (`home_space::stack_parameters`).
    let mut reached = |id: ValueId| {
        if let Some(at) = offsets.get(id as usize).copied().flatten()
            && !matches!(function.value(id).op, Op::LiveIn(_))
        {
            for slot in 0..MAX_STACK_ARGUMENTS as i64 {
                if (0..=base + (slot + 1) * word).contains(&at) {
                    found &= !(1 << slot);
                }
            }
        }
    };
    for value in &function.values {
        match &value.op {
            Op::Load { .. } => {}
            Op::Store { v, .. } => reached(*v),
            Op::Call(site) => {
                for arg in &site.args {
                    if !matches!(arg.loc, super::hir::ArgLoc::Register(var) if usize::from(var) == sp)
                    {
                        reached(arg.value);
                    }
                }
            }
            Op::Bin(BinaryOp::Add | BinaryOp::Subtract, a, b)
                if matches!(function.value(*a).op, Op::Const(_))
                    || matches!(function.value(*b).op, Op::Const(_)) => {}
            // An index may lead anywhere.
            Op::Bin(BinaryOp::Add | BinaryOp::Subtract, a, b)
                if [a, b]
                    .iter()
                    .any(|&&id| offsets.get(id as usize).copied().flatten().is_some()) =>
            {
                return 0;
            }
            op => op.for_each_operand(&mut reached),
        }
    }
    found
}

/// The stores among `stored` that spill the variable arguments of a
/// Microsoft x64 variadic function into the home space for `va_start`
/// ([`super::home_space::variadic_spills`]): the registers are then what a
/// caller passes or not, and the spills are no evidence that the function
/// reads them.
fn variadic_home_spills(
    function: &Function,
    convention: CallConvention,
    stored: &[(ValueId, ValueId)],
) -> (super::home_space::VariadicSpills, Vec<(u64, u32)>) {
    let none = (super::home_space::VariadicSpills::default(), Vec::new());
    if convention != CallConvention::MicrosoftX64 || stored.is_empty() {
        return none;
    }
    let Some(sp) = stack_pointer(convention).and_then(|root| {
        function.vars.iter().position(
            |var| matches!(&var.variable, Variable::Register { root: name } if name == root),
        )
    }) else {
        return none;
    };
    // A register handed as a candidate argument to a function of the
    // image is taken for unread here, on the condition, checked when the
    // reads are resolved, that the function does not read it. Any other
    // callee may read it.
    let registers = argument_registers(convention);
    let mut unless: Vec<(u64, u32)> = Vec::new();
    let mut may_read =
        |site: &super::hir::CallSite, _: super::home_space::CallAt, root: &str| match site.target {
            Target::Direct { address } => {
                match registers.iter().position(|name| *name == root) {
                    Some(bit) => unless.push((address, 1 << bit)),
                    None => {}
                }
                false
            }
            Target::Indirect { .. } => true,
        };
    let spills =
        super::home_space::variadic_spills(function, sp as super::hir::VarId, &mut may_read);
    if spills.stores.is_empty() {
        return none;
    }
    (spills, unless)
}

/// Whether a return of the function shows that it takes no hidden pointer
/// to a result in memory: one that has it returns that pointer, its first
/// argument, in RAX (System V x86-64 ABI, 3.2.3), so one that returns
/// anything else on some path does not have it.
fn no_result_pointer(function: &Function, convention: CallConvention) -> bool {
    if convention != CallConvention::SysvAmd64 {
        return false;
    }
    let var = |root: &str| {
        function
            .vars
            .iter()
            .position(
                |var| matches!(&var.variable, Variable::Register { root: name } if name == root),
            )
            .map(|var| var as super::hir::VarId)
    };
    let (rax, rdi, rsp) = (var("rax"), var("rdi"), var("rsp"));
    let mut other = OtherPointer {
        function,
        rdi,
        rsp,
        open: Vec::new(),
        steps: MAX_RESULT_STEPS,
    };
    function.blocks.iter().any(|block| match &block.term {
        Terminator::Return { values, .. } => values
            .iter()
            .any(|&(loc, value)| Some(loc.var()) == rax && other.proven(value)),
        // What a pointer's function returns, handed another pointer.
        Terminator::TailCall { site, .. } if matches!(site.target, Target::Indirect { .. }) => {
            other.handed(site)
        }
        _ => false,
    })
}

/// Values [`OtherPointer`] looks at for one function.
const MAX_RESULT_STEPS: usize = 512;

/// Tells values that are not the function's entry RDI apart from those
/// that may be.
struct OtherPointer<'a> {
    function: &'a Function,
    rdi: Option<super::hir::VarId>,
    rsp: Option<super::hir::VarId>,
    /// The joins being looked through.
    open: Vec<ValueId>,
    steps: usize,
}

impl OtherPointer<'_> {
    /// Whether the call finds something else than the entry RDI in RDI: what
    /// it returns is then no pointer this function got there.
    fn handed(&mut self, site: &super::hir::CallSite) -> bool {
        site.args
            .iter()
            .find(|arg| {
                let ArgLoc::Register(var) = arg.loc;
                Some(var) == self.rdi
            })
            .is_some_and(|arg| self.proven(arg.value))
    }

    /// Whether `id` is not the entry RDI, on one path at least where paths
    /// meet: it holds fewer bits than a pointer, or comes from somewhere
    /// the compiler keeps no copy of a parameter (not the stack).
    fn proven(&mut self, id: ValueId) -> bool {
        let Some(steps) = self.steps.checked_sub(1) else {
            return false;
        };
        self.steps = steps;
        let function = self.function;
        let value = function.value(id);
        if value.bits < 64 {
            return !matches!(value.op, Op::Unknown { .. });
        }
        match &value.op {
            Op::Const(_) => true,
            Op::LiveIn(var) => Some(*var) != self.rdi && Some(*var) != self.rsp,
            Op::Ext { v, .. } => self.proven(*v),
            Op::Insert { v, .. } => function.value(*v).bits < 64 && self.proven(*v),
            Op::Bin(_, a, b) => self.proven(*a) && self.proven(*b),
            Op::Load { addr, .. } => self.off_stack(*addr),
            Op::CallResult {
                call,
                loc: RetLoc::Integer(_),
            } => match &function.value(*call).op {
                Op::Call(site) => self.handed(site),
                _ => false,
            },
            Op::Select { t, f, .. } => self.proven(*t) || self.proven(*f),
            Op::Phi { inputs, .. } => {
                if self.open.contains(&id) {
                    return false;
                }
                self.open.push(id);
                let found = inputs.iter().any(|&(_, input)| self.proven(input));
                self.open.pop();
                found
            }
            _ => false,
        }
    }

    /// Whether the address `id` is none of the function's own frame.
    fn off_stack(&mut self, id: ValueId) -> bool {
        let Some(steps) = self.steps.checked_sub(1) else {
            return false;
        };
        self.steps = steps;
        match &self.function.value(id).op {
            Op::Const(_) | Op::Load { .. } | Op::CallResult { .. } => true,
            Op::LiveIn(var) => Some(*var) != self.rsp,
            Op::Ext { v, .. } => self.off_stack(*v),
            Op::Bin(_, a, b) => self.off_stack(*a) && self.off_stack(*b),
            _ => false,
        }
    }
}

/// The stores among `stored` (store, stored value) that save the argument
/// registers of a System V variadic function for `va_arg`, each with its
/// register's position. `va_start` fills a `va_list` in the function's own
/// frame (System V x86-64 ABI, 3.5.7): `gp_offset`, 8 times the number of
/// named parameters, `overflow_arg_area`, an address among the stack
/// arguments, 8 bytes on, and `reg_save_area` after it, where register
/// `i` lies at `8 * i`. All of them, and every register from the first
/// unnamed one, or none.
fn va_start_saves(
    function: &Function,
    convention: CallConvention,
    stored: &[(ValueId, ValueId)],
) -> Vec<(ValueId, usize)> {
    if convention != CallConvention::SysvAmd64 || stored.is_empty() {
        return Vec::new();
    }
    let var = |root: &str| {
        function.vars.iter().position(
            |var| matches!(&var.variable, Variable::Register { root: name } if name == root),
        )
    };
    let (Some(sp), Some(incoming)) = (var("rsp"), incoming_stack_base(convention)) else {
        return Vec::new();
    };
    let offsets = entry_offsets(function, sp);
    let offset_of = |id: ValueId| offsets.get(id as usize).copied().flatten();
    let slots: Vec<(i64, ValueId, ValueId)> = stored
        .iter()
        .filter_map(|&(store, value)| match function.value(store).op {
            Op::Store { addr, .. } => Some((offset_of(addr)?, store, value)),
            _ => None,
        })
        .collect();
    // The stores at `offset` below the entry stack pointer.
    let at = |offset: i64| {
        slots
            .iter()
            .filter(move |slot| slot.0 == offset && offset < 0)
            .map(|&(_, store, value)| (store, value))
    };
    let registers = argument_registers(convention);
    for &(list, _, value) in &slots {
        let value = function.value(value);
        let Op::Const(constant) = &value.op else {
            continue;
        };
        let Some(named) = u64::try_from(constant.get())
            .ok()
            .filter(|bytes| value.bits == 32 && bytes % 8 == 0 && bytes / 8 < 6)
            .map(|bytes| (bytes / 8) as usize)
        else {
            continue;
        };
        if !at(list + 8).any(|(_, area)| offset_of(area).is_some_and(|area| area >= incoming)) {
            continue;
        }
        for area in at(list + 16).filter_map(|(_, area)| offset_of(area)) {
            let saves: Vec<(ValueId, usize)> = (named..registers.len())
                .filter_map(|index| {
                    let root = var(registers[index])?;
                    at(area + 8 * index as i64)
                        .find(|&(_, value)| {
                            matches!(function.value(value).op,
                                Op::LiveIn(var) if usize::from(var) == root)
                        })
                        .map(|(store, _)| (store, index))
                })
                .collect();
            if saves.len() == registers.len() - named {
                return saves;
            }
        }
    }
    Vec::new()
}

/// The stores among `stored` that save an argument register's entry value
/// below the entry stack pointer only to restore it: every load of the
/// slot (one at least) is used nowhere, or only as that same register's
/// value at an exit (`push rdx` ... `mov rdx, [rbp - 0x30]; ret` of a
/// function that preserves RDX for `__builtin_eh_return`; a return does
/// not observe RDX, so the reload has no use). Such a store is no read of
/// the register; a spill reloaded for any use, or never reloaded, or one
/// whose address the function lets go of, still is.
fn register_saves(
    function: &Function,
    convention: CallConvention,
    stored: &[(ValueId, ValueId)],
    bit_of: &HashMap<usize, u32>,
) -> (Vec<ValueId>, Vec<(u64, u32, u32)>) {
    let candidates: Vec<(ValueId, usize)> = stored
        .iter()
        .filter_map(
            |&(store, value)| match function.values.get(value as usize)?.op {
                Op::LiveIn(var) if bit_of.contains_key(&usize::from(var)) => {
                    Some((store, usize::from(var)))
                }
                _ => None,
            },
        )
        .collect();
    if candidates.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let (Some(sp), Some(base)) = (
        stack_pointer(convention).and_then(|root| {
            function.vars.iter().position(
                |var| matches!(&var.variable, Variable::Register { root: name } if name == root),
            )
        }),
        incoming_stack_base(convention),
    ) else {
        return (Vec::new(), Vec::new());
    };
    let offsets = entry_offsets(function, sp);
    let offset_of = |addr: ValueId| offsets.get(addr as usize).copied().flatten();
    // Frame addresses used as values (stored, passed to a call, handed on
    // at an exit, anything but the address of an access or a step to
    // another): what is at them may be read through the pointer.
    let mut escaped: Vec<i64> = Vec::new();
    let mut escape = |id: ValueId| {
        if let Some(offset) = offset_of(id) {
            escaped.push(offset);
        }
    };
    // The stack pointer a call or an exit carries as itself is no pointer
    // handed on; the same value in an argument register is.
    let is_sp = |var: super::hir::VarId| usize::from(var) == sp;
    let site_escapes = |site: &super::hir::CallSite, escape: &mut dyn FnMut(ValueId)| {
        if let Target::Indirect { value } = site.target {
            escape(value);
        }
        for arg in &site.args {
            let ArgLoc::Register(var) = arg.loc;
            if !is_sp(var) {
                escape(arg.value);
            }
        }
        site.stack.iter().for_each(|&value| escape(value));
    };
    for (id, value) in function.values.iter().enumerate() {
        match &value.op {
            Op::Load { .. } => {}
            Op::Store { v, .. } => escape(*v),
            Op::Bin(..) | Op::Phi { .. } if offset_of(id as ValueId).is_some() => {}
            Op::Call(site) => site_escapes(site, &mut escape),
            // The flags of `sub rsp, N` compare the address; they hand
            // nothing on.
            Op::Flags { .. } => {}
            op => op.for_each_operand(&mut escape),
        }
    }
    for block in &function.blocks {
        let values = match &block.term {
            Terminator::Return { values, target, .. } => {
                target.iter().for_each(|&value| escape(value));
                values
            }
            Terminator::TailCall { site, values } => {
                site_escapes(site, &mut escape);
                values
            }
            Terminator::IndirectJump { target, values, .. } => {
                escape(*target);
                values
            }
            Terminator::Unrecovered { values, .. } => values,
            term => {
                term.for_each_operand(&mut escape);
                continue;
            }
        };
        for &(loc, value) in values {
            if !is_sp(loc.var()) {
                escape(value);
            }
        }
    }
    // Uses of each value, and those that are a register's value at an exit
    // (only ever as the same register).
    let mut uses = vec![0u32; function.values.len()];
    let mut at_exit: Vec<(u32, Option<usize>)> = vec![(0, None); function.values.len()];
    let count = |id: ValueId, uses: &mut Vec<u32>| {
        if let Some(slot) = uses.get_mut(id as usize) {
            *slot += 1;
        }
    };
    for value in &function.values {
        value
            .op
            .for_each_operand(|operand| count(operand, &mut uses));
    }
    for block in &function.blocks {
        block
            .term
            .for_each_operand(|operand| count(operand, &mut uses));
        let values = match &block.term {
            Terminator::Return { values, .. }
            | Terminator::TailCall { values, .. }
            | Terminator::IndirectJump { values, .. }
            | Terminator::Unrecovered { values, .. } => values,
            _ => continue,
        };
        for &(loc, value) in values {
            if let Some((times, var)) = at_exit.get_mut(value as usize) {
                *times += 1;
                *var = match *var {
                    None if *times == 1 => Some(usize::from(loc.var())),
                    Some(known) if known == usize::from(loc.var()) => Some(known),
                    _ => Some(usize::MAX),
                };
            }
        }
    }
    // Every call and tail call, with whether it pushes a return address.
    let sites: Vec<(&super::hir::CallSite, bool)> = function
        .values
        .iter()
        .filter_map(|value| match &value.op {
            Op::Call(site) => Some((&**site, true)),
            _ => None,
        })
        .chain(
            function
                .blocks
                .iter()
                .filter_map(|block| match &block.term {
                    Terminator::TailCall { site, .. } => Some((&**site, false)),
                    _ => None,
                }),
        )
        .collect();
    let mut handed: Vec<(u64, u32, u32)> = Vec::new();
    let saves = candidates
        .into_iter()
        .filter(|&(store, var)| {
            let Some(Op::Store { addr, .. }) = function.values.get(store as usize).map(|v| &v.op)
            else {
                return false;
            };
            let Some(slot) = offset_of(*addr).filter(|offset| *offset < 0) else {
                return false;
            };
            // Any frame address the function lets go of may reach the
            // slot: one at or above it (a pointer into it, or the frame's
            // CFA, from which code locates saves as the unwinder does
            // through its CFI), and one below it through whatever lies
            // between (a block of pushes, a pad, a pushed value). The save
            // is then read through it. Not the stack pointer as itself.
            if !escaped.is_empty() {
                return false;
            }
            let mut restores = 0usize;
            for (id, value) in function.values.iter().enumerate() {
                let Op::Load { addr, .. } = &value.op else {
                    continue;
                };
                if offset_of(*addr) != Some(slot) {
                    continue;
                }
                let (times, exit_var) = at_exit[id];
                if uses[id] != times || (times > 0 && exit_var != Some(var)) {
                    return false;
                }
                restores += 1;
            }
            if restores == 0 {
                return false;
            }
            // A push at or above the stack pointer a call (or tail call)
            // carries lies in the callee's stack arguments
            // (`push rsi; call g; pop rsi`, `g` reading `[rsp + 8]`): it
            // is read unless the callee is a function of the image that
            // does not read that slot, which the reads resolve. A callee
            // through a pointer, a stack pointer at the call that is no
            // known offset, or a slot outside the stack parameters the
            // callee's reads name (home space, past the last) reads it.
            let register = bit_of.get(&var).copied().unwrap_or(0);
            let mut conditions = Vec::new();
            for &(site, pushes_return) in &sites {
                let Some(at) = site
                    .args
                    .iter()
                    .find(|arg| matches!(arg.loc, ArgLoc::Register(var) if is_sp(var)))
                    .map(|arg| offset_of(arg.value))
                else {
                    return false;
                };
                let Some(at) = at else {
                    return false;
                };
                if slot < at {
                    continue;
                }
                let relative = slot - at + if pushes_return { 8 } else { 0 } - base;
                let index = (relative >= 0
                    && relative % 8 == 0
                    && relative / 8 < MAX_STACK_ARGUMENTS as i64)
                    .then_some(relative / 8);
                match (site.target, index) {
                    (Target::Direct { address }, Some(index)) => {
                        conditions.push((address, 1u32 << index, register));
                    }
                    _ => return false,
                }
            }
            handed.extend(conditions);
            true
        })
        .map(|(store, _)| store)
        .collect();
    (saves, handed)
}

/// Whether memory state `mem` is the entry's as far as the `bytes` bytes
/// at entry offset `offset` go: back from it every state is a store whose
/// address is a known entry offset whose bytes do not overlap them, up to
/// the function's entry memory. Anything else (a call, a join, a store
/// through another address) is no proof.
fn reads_entry_memory(
    function: &Function,
    offsets: &[Option<i64>],
    mut mem: ValueId,
    offset: i64,
    bytes: i64,
) -> bool {
    const MAX_STORES: usize = 256;
    for _ in 0..MAX_STORES {
        let Some(value) = function.values.get(mem as usize) else {
            return false;
        };
        match &value.op {
            Op::LiveIn(var) => {
                return matches!(
                    function
                        .vars
                        .get(usize::from(*var))
                        .map(|var| &var.variable),
                    Some(Variable::Memory)
                );
            }
            Op::Store { mem_in, addr, v } => {
                let Some(start) = offsets.get(*addr as usize).copied().flatten() else {
                    return false;
                };
                let width = i64::from(function.value(*v).bits.div_ceil(8));
                if start < offset + bytes && offset < start + width {
                    return false;
                }
                mem = *mem_in;
            }
            _ => return false,
        }
    }
    false
}

/// The offset from the entry stack pointer of each value that is one: the
/// entry value of `sp`, a constant added to or subtracted from one, or a
/// join of equal ones.
pub(super) fn entry_offsets(function: &Function, sp: usize) -> Vec<Option<i64>> {
    /// Passes over the values; a join waits for its inputs.
    const MAX_PASSES: usize = 8;
    let mut offsets: Vec<Option<i64>> = vec![None; function.values.len()];
    let constant = |id: ValueId| {
        let value = function.values.get(id as usize)?;
        let Op::Const(constant) = value.op else {
            return None;
        };
        match value.bits {
            64 => Some(constant.get() as u64 as i64),
            32 => Some(i64::from(constant.get() as u32 as i32)),
            _ => None,
        }
    };
    for _ in 0..MAX_PASSES {
        let mut changed = false;
        for (id, value) in function.values.iter().enumerate() {
            if offsets[id].is_some() {
                continue;
            }
            let at = |id: ValueId| offsets.get(id as usize).copied().flatten();
            let found = match &value.op {
                Op::LiveIn(var) if usize::from(*var) == sp => Some(0),
                Op::Bin(BinaryOp::Add, a, b) => match (at(*a), at(*b)) {
                    (Some(offset), None) => constant(*b).and_then(|c| offset.checked_add(c)),
                    (None, Some(offset)) => constant(*a).and_then(|c| offset.checked_add(c)),
                    _ => None,
                },
                Op::Bin(BinaryOp::Subtract, a, b) => {
                    at(*a).and_then(|offset| offset.checked_sub(constant(*b)?))
                }
                Op::Phi { inputs, .. } => {
                    let mut known = inputs.iter().map(|&(_, input)| at(input));
                    let first = known.next().flatten();
                    first.filter(|first| known.all(|other| other == Some(*first)))
                }
                _ => None,
            };
            if found.is_some() {
                offsets[id] = found;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    offsets
}

/// Whether two values are the same bits of one value: the same value, or
/// the same low-aligned slice of it (`xor ecx, ecx` reads ECX twice).
fn same_bits(function: &Function, a: ValueId, b: ValueId) -> bool {
    let slice = |mut id: ValueId| {
        let mut lo = 0u32;
        for _ in 0..8 {
            match function.values.get(id as usize).map(|value| &value.op) {
                Some(Op::Extract { lo: low, v }) => {
                    lo += u32::from(*low);
                    id = *v;
                }
                _ => break,
            }
        }
        (id, lo)
    };
    let bits = |id: ValueId| function.values.get(id as usize).map(|value| value.bits);
    a == b || (bits(a) == bits(b) && slice(a) == slice(b))
}

/// Whether `a op b` is the same number whatever `a` is: `a | -1` and
/// `a & 0`, at the width of `a`.
fn fixes_every_bit(function: &Function, op: BinaryOp, a: ValueId, b: ValueId) -> bool {
    let value = |id: ValueId| function.values.get(id as usize);
    let (Some(a), Some(b)) = (value(a), value(b)) else {
        return false;
    };
    let Op::Const(constant) = b.op else {
        return false;
    };
    let every = u128::MAX >> (128 - u32::from(a.bits.clamp(1, 128)));
    a.bits == b.bits
        && match op {
            BinaryOp::Or => constant.get() & every == every,
            BinaryOp::And => constant.get() & every == 0,
            _ => false,
        }
}

/// Bounds of the graph of a callee whose own signature the callee-types
/// layer reads: larger than a wrapper's, so most callees are read whole;
/// a callee past them has no signature.
pub(crate) const SIGNATURE_LIMITS: Limits = Limits {
    max_instructions: 4096,
    max_blocks: 512,
};

/// The signature the text of the function at `entry` gives itself when it
/// is decompiled on its own under `profile` (the callee-types layer, see
/// `library_types::BodySignature`). Only a whole graph whose text is
/// complete answers: a text with a part left out may type what it shows
/// otherwise than the whole function would. `None` when there is no
/// answer or it says nothing.
pub fn body_signature(
    image: &Image,
    entry: u64,
    profile: &'static super::profile::SemanticProfile,
    callees: &dyn super::calls::CalleeSource,
) -> Option<BodySignature> {
    let graph = crate::analysis::analyze_function(image, entry, SIGNATURE_LIMITS).ok()?;
    if graph.status != crate::analysis::AnalysisStatus::Complete {
        return None;
    }
    let format = graph.format.clone();
    let architecture = graph.architecture.clone();
    let output = super::pipeline::run_owned_with(
        graph,
        &super::pipeline::Context::for_profile(profile),
        callees,
    );
    signature_of_output(&output, entry, &format, &architecture)
}

/// What the complete text `output` of the function at `entry` says of its
/// own signature (see [`body_signature`]).
pub(crate) fn signature_of_output(
    output: &super::pipeline::Output,
    entry: u64,
    format: &str,
    architecture: &str,
) -> Option<BodySignature> {
    if output.decompilation.status != crate::decompile::DecompilationStatus::Complete {
        return None;
    }
    let emitted = output.emitted.as_ref()?;
    let typing = emitted.types.as_ref()?;
    let function = output.ssa.hir()?;
    let convention = super::calls::convention_for_image(format, architecture)?;
    let (params, typed) = typing.body_types(function, convention);
    // A return that shows XMM0 leaves a floating-point result, whatever
    // the summary of the integer registers says.
    let float_result = function.blocks.iter().any(|block| {
        matches!(&block.term, super::hir::Terminator::Return { values, .. }
            if super::emit::float_returned_lane(function, values).is_some())
    });
    let void = !float_result
        && (matches!(emitted.summary.returns, super::summary::Returns::Nothing)
            || output
                .decompilation
                .library_types
                .as_ref()
                .and_then(|types| types.returns.as_ref())
                .is_some_and(|returns| returns.ty == "void"));
    let returns = match typed {
        Some(ty) if !void => BodyReturn::Typed(ty),
        None if void => BodyReturn::Void,
        _ => BodyReturn::Unknown,
    };
    let name = emitted
        .summary
        .name
        .clone()
        .unwrap_or_else(|| format!("sub_{entry:x}"));
    let signature = BodySignature {
        name,
        params,
        returns,
    };
    (!signature.is_empty()).then_some(signature)
}

/// The argument reads of the function at `entry` of `image`, under
/// `convention`, without following what it forwards. `None` when the
/// function cannot be traversed, lifted or built.
pub fn analyze(image: &Image, entry: u64, convention: CallConvention) -> Option<BodyReads> {
    analyze_within(image, entry, convention, LIMITS, WORK_BUDGET, false).map(|(reads, _)| reads)
}

/// [`analyze`], and whether the graph holds all of the function's code (an
/// indirect call or jump without a known target aside: what reaches one is
/// in [`BodyReads::handed_unknown`] and [`BodyReads::unknown_exit`]). A body
/// that is not whole may read more. With `large`, within the bounds a
/// callee's signature is read with, many times the usual ones.
pub(crate) fn analyze_whole(
    image: &Image,
    entry: u64,
    convention: CallConvention,
    large: bool,
) -> Option<(BodyReads, bool)> {
    let (limits, work) = if large {
        (SIGNATURE_LIMITS, WORK_BUDGET * WHOLE_WORK)
    } else {
        (LIMITS, WORK_BUDGET)
    };
    analyze_within(image, entry, convention, limits, work, true)
}

/// Whether `graph` holds all of the function's code, as [`analyze_whole`]
/// says it: complete, or partial for nothing but calls and jumps without a
/// known target and `__fastfail` (`int 29h`), which does not come back. The
/// other warnings it may have are evidence, which a complete graph has too.
/// Another trap may be one a debugger goes on from (`__debugbreak`).
pub(crate) fn holds_all_code(graph: &crate::analysis::FunctionGraph) -> bool {
    holds_all_code_with(graph, &["cd29"])
}

/// [`holds_all_code`], or all but what comes after a breakpoint (`int3`).
pub(crate) fn holds_all_code_but_traps(graph: &crate::analysis::FunctionGraph) -> bool {
    holds_all_code_with(graph, &["cd29", "cc"])
}

/// [`holds_all_code`] with the traps, by their bytes, that do not come back.
fn holds_all_code_with(graph: &crate::analysis::FunctionGraph, traps: &[&str]) -> bool {
    use crate::{analysis, callee_effects};
    if graph.status == analysis::AnalysisStatus::Complete {
        return true;
    }
    let gap = |warning: &str| {
        warning.starts_with("unresolved indirect call at ")
            || warning.starts_with("unresolved indirect branch at ")
            || warning
                .strip_prefix("interrupt or exception at 0x")
                .and_then(|address| u64::from_str_radix(address, 16).ok())
                .is_some_and(|address| {
                    graph
                        .blocks
                        .iter()
                        .flat_map(|block| &block.instructions)
                        .any(|instruction| {
                            instruction.address == address
                                && traps.contains(&instruction.bytes.as_str())
                        })
                })
    };
    let evidence = |warning: &str| {
        [
            callee_effects::CALLEE_PRESERVES_WARNING_PREFIX,
            callee_effects::CALLEE_WRITES_WARNING_PREFIX,
            callee_effects::CALLEE_OVERWRITES_PRESERVED_WARNING_PREFIX,
            analysis::STACK_PROBE_WARNING_PREFIX,
            analysis::RETURNS_TWICE_WARNING_PREFIX,
            analysis::HANDLER_PROVENANCE_PREFIX,
            analysis::TAIL_JUMP_WARNING_PREFIX,
        ]
        .iter()
        .any(|prefix| warning.starts_with(prefix))
            || warning.starts_with(analysis::NORETURN_WARNING_PREFIX)
                && !analysis::layout_only_noreturn(warning)
    };
    graph.warnings.iter().any(|warning| gap(warning))
        && graph
            .warnings
            .iter()
            .all(|warning| gap(warning) || evidence(warning))
}

/// How much more work a `large` [`analyze_whole`] may do than [`analyze`].
const WHOLE_WORK: u64 = 8;

fn analyze_within(
    image: &Image,
    entry: u64,
    convention: CallConvention,
    limits: Limits,
    work_budget: u64,
    handed: bool,
) -> Option<(BodyReads, bool)> {
    let profile = super::profile::profile(super::profile::NATIVE_HIR_PROFILE)?;
    let graph = crate::analysis::analyze_function(image, entry, limits).ok()?;
    let whole = holds_all_code(&graph);
    // The schema the text of this function is built under: a VEX or packed
    // SSE instruction the older one leaves opaque reads its registers.
    let native = super::profile::native();
    let schema = match super::profile::with_x86_vex_extract(native, &graph) {
        same if same == native => profile.ir_schema,
        row => row.ir_schema,
    };
    let mut ir = lift_function_for_schema(&graph, schema);
    // A stack probe hands back every register (the pipeline's contract):
    // `sub rsp, rax` after it lowers the stack by the size the function
    // put in RAX, and the frame keeps its offsets.
    crate::callee_effects::keep_across_calls(&mut ir, &crate::analysis::stack_probes(&graph));
    let tail_jumps = super::pipeline::GraphSideInfo::from_graph(&graph).tail_jumps;
    // A call through a pointer at a fixed address (an import slot) leaves
    // the graph partial, but the path goes on after it, and the result
    // registers after it are what the slot's import leaves
    // (`xmm_results::result_paths` takes them `via` the slot).
    let graph_complete = graph.status == crate::analysis::AnalysisStatus::Complete
        || (!graph.warnings.is_empty()
            && graph.warnings.iter().all(|warning| {
                warning
                    .strip_prefix("unresolved indirect call at 0x")
                    .and_then(|address| u64::from_str_radix(address, 16).ok())
                    .is_some_and(|address| {
                        ir.blocks
                            .iter()
                            .flat_map(|block| &block.instructions)
                            .any(|instruction| {
                                instruction.address == address
                                    && super::xmm_results::call_slot(instruction).is_some()
                            })
                    })
            }));
    let graph_whole = graph.status == crate::analysis::AnalysisStatus::Complete
        || (!graph.warnings.is_empty()
            && graph
                .warnings
                .iter()
                .all(|warning| says_every_path(warning)));
    let text_whole = graph_whole
        || graph
            .warnings
            .iter()
            .all(|warning| leaves_no_code_out(warning));
    let handler_gap = graph
        .warnings
        .iter()
        .any(|warning| warning.starts_with("Windows exception metadata: "));
    // The landing pads: code of the function too, lifted on their own.
    let pads = graph.exception_cleanup.as_ref().map(|cleanup| {
        let complete = cleanup.evidence.status == crate::analysis::AnalysisStatus::Complete;
        let pads = crate::analysis::FunctionGraph {
            schema_version: graph.schema_version,
            stage: graph.stage.clone(),
            format: graph.format.clone(),
            architecture: graph.architecture.clone(),
            arm_mode: graph.arm_mode,
            entry: graph.entry,
            limits: graph.limits,
            status: cleanup.evidence.status,
            boundary_confidence: graph.boundary_confidence,
            instruction_count: cleanup
                .blocks
                .iter()
                .map(|block| block.instructions.len())
                .sum(),
            blocks: cleanup.blocks.clone(),
            exception_cleanup: None,
            call_targets: Vec::new(),
            warnings: Vec::new(),
        };
        (lift_function_for_schema(&pads, profile.ir_schema), complete)
    });
    let handles = pads.is_some()
        || graph.warnings.iter().any(|warning| {
            warning.starts_with(crate::analysis::HANDLER_PROVENANCE_PREFIX)
                || warning.starts_with(crate::analysis::LANDING_PAD_WARNING_PREFIX)
        });
    drop(graph);
    let vector_reads = super::register_flow::vector_reads(&ir);
    let indexed_reads = match convention {
        CallConvention::SysvAmd64 => super::register_flow::indexed_reads(&ir),
        _ => Vec::new(),
    };
    let options = BuildOptions {
        work_budget,
        call_results: true,
        list_unknown_arguments: handed,
        // For `unlifted_stack_reads` and `slots_by_address` alone.
        record_bindings: !vector_reads.is_empty() || !indexed_reads.is_empty(),
        ..BuildOptions::default()
    };
    let abi = match convention {
        CallConvention::SysvAmd64 => Some(super::xmm_results::Abi::SystemV),
        CallConvention::MicrosoftX64 => Some(super::xmm_results::Abi::Microsoft),
        _ => None,
    };
    let build = ssa_build::build(&ir, &options).ok()?;
    // A part of another function starts in that function's frame.
    let part = image.pe_x64_chained_owner(entry).is_some()
        || image.elf_x64_cold_part_owner(entry).is_some();
    let moved = if part {
        Default::default()
    } else {
        super::xmm_results::moved_returns(&build.function)
    };
    let pops = abi.map_or_else(Default::default, |_| pops_to_caller(image, &ir));
    let paths = abi.map(|abi| {
        super::xmm_results::result_paths(
            &ir,
            graph_complete,
            pads.as_ref().map(|(pads, complete)| (pads, *complete)),
            abi,
            &moved,
            &pops,
        )
    });
    let lost = |address| argument_losses::over_call(image, address, convention);
    let lost = handed.then_some(&lost as &dyn Fn(u64) -> u32);
    let mut reads = body_reads(&build.function, convention, &tail_jumps, lost);
    reads.direct |= match convention {
        CallConvention::SysvAmd64 => u32::from(copied_floats(&ir, u8::MAX)) << FLOAT_READS_SHIFT,
        CallConvention::MicrosoftX64 => u32::from(copied_floats(&ir, 6) & 0xf) << FLOAT_READS_SHIFT,
        _ => 0,
    };
    // Code that only an exception reaches finds what the function kept in a
    // saved register or in its frame, and is not part of `ir`.
    if handles && handed {
        let registers = argument_registers(convention);
        for value in &build.function.values {
            if let Op::LiveIn(var) = value.op
                && let Some(Variable::Register { root }) = build
                    .function
                    .vars
                    .get(usize::from(var))
                    .map(|var| &var.variable)
                && let Some(index) = registers.iter().position(|name| name == root)
            {
                reads.handed_on.read |= 1 << index;
            }
        }
    }
    if let Some(abi) = abi {
        let (handed, joined) = super::xmm_results::entries_handed_on(&ir, abi, &tail_jumps);
        reads.numbers = numbers(&ir, &build.function, convention, joined);
        reads.numbers.handed.extend(&handed);
        // Code that is not found may read anything, and lead back here with
        // other values. A jump through a pointer out of the function hands on
        // what `handed` says.
        let unseen = !text_whole
            || build.function.blocks.iter().any(|block| match &block.term {
                Terminator::IndirectJump { targets, .. } => targets.is_empty(),
                Terminator::Unrecovered {
                    target, targets, ..
                } => {
                    !targets.is_empty()
                        || target.is_none_or(|target| !reads.stack_forwarded.contains(&target))
                }
                _ => false,
            });
        reads.numbers.unseen = part || unseen;
        if !unseen && !handler_gap {
            let resumed: Vec<u64> = (pads.iter())
                .flat_map(|(pads, _)| &pads.blocks)
                .flat_map(|block| block.successors.iter().copied())
                .collect();
            let passed = super::passed_numbers::passed_numbers(&ir, abi, part, &resumed);
            reads.passed = Arc::new(
                (passed.into_iter())
                    .flat_map(|(site, held)| {
                        (0u8..).zip(held).map(move |(at, held)| (site, at, held))
                    })
                    .filter(|&(_, at, held)| {
                        usize::from(at) < abi.arguments() && held != Passed::Other
                    })
                    .collect(),
            );
        }
        reads.listed |= u32::from(joined) << 8;
        // A result some paths compute and the others leave as it came in is
        // a variable of the text both assign.
        // The paths through a switch are not followed there.
        let switches = build.function.blocks.iter().any(|block| {
            matches!(&block.term, Terminator::IndirectJump { targets, .. } if !targets.is_empty())
        });
        if paths.as_ref().is_some_and(|[number, _]| {
            number.written && number.entry || switches && number.unknown && number.writes
        }) {
            reads.listed |= 1 << 8;
        }
        for (callee, from, to) in handed {
            let bit = |register: u8| 1 << (FLOAT_READS_SHIFT + u32::from(register));
            if let Some(callee) = callee {
                reads.moved.push((callee, bit(from), bit(to)));
            }
            if from != to {
                reads.listed |= 1 << (8 + from);
            }
        }
    }
    if abi.is_some()
        && let Some(late) = super::register_flow::late_reads(&ir, convention)
    {
        reads.late = Arc::new(late);
    }
    unlifted_stack_reads(&mut reads, &build, convention, &vector_reads);
    if !part && reads.variadic_saves == 0 && !variadic_prologue(&build.function) {
        reads.stack |= slots_by_address(
            &build,
            convention,
            &vector_reads,
            &indexed_reads,
            reads.stack,
        );
    }
    if convention == CallConvention::MicrosoftX64 && !vector_reads.is_empty() {
        reads.stack_single = single_stack_reads(&reads, &ir, &build, convention, &vector_reads);
    }
    reads.unfollowed = !graph_whole
        || build.function.blocks.iter().any(|block| match &block.term {
            Terminator::IndirectJump { targets, .. } => targets.is_empty(),
            Terminator::TailCall { site, .. } => {
                matches!(site.target, Target::Indirect { .. })
            }
            // A tail jump to a function the walk goes on to
            // ([`resolve_unfollowed`]).
            Terminator::Unrecovered {
                target, targets, ..
            } => {
                !targets.is_empty()
                    || target.is_none_or(|target| !reads.stack_forwarded.contains(&target))
            }
            _ => false,
        });
    if abi.is_some() {
        // Code a traversal found past the function's end, or before it gave
        // up, may be another's: only what lies inside the declared range
        // counts then.
        let end = (!graph_whole).then(|| declared_end(image, entry));
        let mut writes = super::register_flow::writes(&ir, |address| {
            end.is_none_or(|end| end.is_some_and(|end| (entry..end).contains(&address)))
        });
        // A handler that takes an exception over returns with registers
        // the unwinder left, and a callee that returns to this function's
        // caller is no ordinary call. A return through an address the
        // function put in place of its own goes to other code.
        writes.whole &= graph_whole
            && pads.is_none()
            && !handler_gap
            && pops.is_empty()
            && !part
            && moved.is_empty()
            && !retpoline(&ir, &pops);
        reads.writes = Some(Arc::new(writes));
    }
    // A function that starts with a call into a speculation trap whose
    // callee does not return to this function's caller is a retpoline:
    // that callee returns through the pointer it stored, a jump through a
    // pointer with every register this function received.
    if abi.is_some() && retpoline(&ir, &pops) {
        reads.handed_unknown = (1 << argument_registers(convention).len()) - 1;
        reads.handed_on.open = true;
    }
    if abi.is_some() {
        let takers = std::cell::OnceCell::new();
        let (listed, listings) = listed_registers(&build.function, convention, &|at| {
            takers
                .get_or_init(|| super::register_flow::next_takers(&ir, convention))
                .get(&at)
                .cloned()
                .unwrap_or_default()
        });
        reads.listed |= if text_whole { listed } else { u32::MAX };
        reads.listings = Arc::new(listings);
    }
    reads.every_path = text_whole;
    reads.results = paths;
    if abi.is_some() && graph_whole && !part && !retpoline(&ir, &pops) {
        reads.entry_rax = Some(Arc::new(super::register_flow::entry_rax(&ir)));
    }
    // The upper bound needs every path and what every instruction of the
    // body reads: a call through a pointer stops neither. What a landing
    // pad reads of these registers it reads from memory, and a store of
    // one is a use.
    if abi.is_some()
        && graph_whole
        && !retpoline(&ir, &pops)
        && let Some(unmodeled) = unmodeled_reads(&ir, convention)
        && let Some(late) = super::register_flow::late_uses(&ir, convention)
    {
        reads.uses = register_uses(&build.function, convention, &tail_jumps).map(|mut uses| {
            uses.used |= unmodeled;
            uses.wide |= unmodeled;
            uses.late = Arc::new(late);
            uses
        });
    }
    Some((reads, whole))
}

/// See [`StoredReads::declared_end`].
fn declared_end(image: &Image, entry: u64) -> Option<u64> {
    image
        .function_extents()
        .get(&entry)
        .copied()
        .flatten()
        .or_else(|| image.unwind_facts().ranges.get(&entry).copied())
}

/// The integer argument registers of `convention` (System V or Microsoft
/// x64) whose entry value an instruction of `ir` without a model (a vector
/// move) may read, in the register itself or in one it was copied to. The
/// instruction decoder says what each instruction reads and writes, and
/// whatever an instruction writes may hold what it read. `None` when the
/// registers one of them reads are not known.
fn unmodeled_reads(ir: &crate::ir::FunctionIr, convention: CallConvention) -> Option<u32> {
    use iced_x86::{
        Decoder, DecoderOptions, FlowControl, InstructionInfoFactory, OpAccess, Register,
    };
    const REGISTERS: usize = 256;
    let is_call = |effects: &[Effect]| {
        matches!(effects, [Effect::AbiCall { .. } | Effect::Call { .. }, rest @ ..]
            if rest.iter().all(|effect| matches!(effect, Effect::Write { .. })))
    };
    // The effect of a call is the callee's; the writes beside it are the
    // registers the callee is known to hand back.
    let unmodeled = |instruction: &crate::ir::InstructionIr| {
        instruction.status != crate::ir::LiftStatus::Exact && !is_call(&instruction.effects)
    };
    if !ir
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .any(unmodeled)
    {
        return Some(0);
    }
    let mut factory = InstructionInfoFactory::new();
    // Per instruction: what it reads, what it writes whole, what it writes
    // in part or perhaps, and whether it is one without a model.
    struct Access {
        reads: Vec<usize>,
        writes: Vec<usize>,
        partial: Vec<usize>,
        unmodeled: bool,
    }
    let mut code: Vec<Vec<Access>> = Vec::with_capacity(ir.blocks.len());
    for block in &ir.blocks {
        let mut accesses = Vec::with_capacity(block.instructions.len());
        for instruction in &block.instructions {
            let unmodeled = unmodeled(instruction);
            if unmodeled
                && instruction
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::Opaque { .. }))
            {
                return None;
            }
            let bytes = crate::ir::decode_hex(instruction.bytes.as_str())?;
            let decoded =
                Decoder::with_ip(64, &bytes, instruction.address, DecoderOptions::NONE).decode();
            if decoded.is_invalid() || (unmodeled && decoded.flow_control() != FlowControl::Next) {
                return None;
            }
            let mut access = Access {
                reads: Vec::new(),
                writes: Vec::new(),
                partial: Vec::new(),
                unmodeled,
            };
            for used in factory.info(&decoded).used_registers() {
                let register = used.register();
                let full = register.full_register();
                let index = full as usize;
                if index >= REGISTERS {
                    return None;
                }
                if matches!(full, Register::RSP | Register::RIP) {
                    continue;
                }
                let whole = !register.is_gpr() || register.size() >= 4;
                match used.access() {
                    OpAccess::None | OpAccess::NoMemAccess => {}
                    OpAccess::Read | OpAccess::CondRead => access.reads.push(index),
                    OpAccess::Write if whole => access.writes.push(index),
                    OpAccess::Write | OpAccess::CondWrite => access.partial.push(index),
                    OpAccess::ReadWrite | OpAccess::ReadCondWrite => {
                        access.reads.push(index);
                        access.partial.push(index);
                    }
                }
            }
            accesses.push(access);
        }
        code.push(accesses);
    }
    let index_of: HashMap<u64, usize> = ir
        .blocks
        .iter()
        .enumerate()
        .map(|(index, block)| (block.start, index))
        .collect();
    let mut start = [0u8; REGISTERS];
    for (bit, root) in argument_registers(convention).iter().enumerate() {
        let register = [
            Register::RCX,
            Register::RDX,
            Register::R8,
            Register::R9,
            Register::RSI,
            Register::RDI,
        ]
        .into_iter()
        .find(|register| format!("{register:?}").eq_ignore_ascii_case(root))?;
        start[register as usize] = 1 << bit;
    }
    let mut states = vec![[0u8; REGISTERS]; ir.blocks.len()];
    let entry = *index_of.get(&ir.entry)?;
    states[entry] = start;
    let mut work: Vec<usize> = (0..ir.blocks.len()).rev().collect();
    let mut read = 0u32;
    while let Some(index) = work.pop() {
        let mut state = states[index];
        for access in &code[index] {
            let held = access
                .reads
                .iter()
                .fold(0, |bits, &register| bits | state[register]);
            if access.unmodeled {
                read |= u32::from(held);
            }
            for &register in &access.writes {
                state[register] = held;
            }
            for &register in &access.partial {
                state[register] |= held;
            }
        }
        for next in &ir.blocks[index].successors {
            let Some(&next) = index_of.get(next) else {
                continue;
            };
            let mut changed = false;
            for (into, from) in states[next].iter_mut().zip(state) {
                changed |= from & !*into != 0;
                *into |= from;
            }
            if changed {
                work.push(next);
            }
        }
    }
    Some(read)
}

/// Whether a graph with this warning still holds every path from the entry
/// up to where the function's registers are handed on ([`register_uses`]):
/// a call through a pointer returns, a jump through one is an exit that
/// receives every register, and the others only report what was found.
fn says_every_path(warning: &str) -> bool {
    [
        "unresolved indirect call at 0x",
        "unresolved indirect branch at 0x",
        crate::analysis::TAIL_JUMP_WARNING_PREFIX,
        crate::analysis::NORETURN_WARNING_PREFIX,
        crate::analysis::STACK_PROBE_WARNING_PREFIX,
        crate::analysis::RETURNS_TWICE_WARNING_PREFIX,
        crate::callee_effects::CALLEE_PRESERVES_WARNING_PREFIX,
        "Windows exception metadata: ",
    ]
    .iter()
    .any(|prefix| warning.starts_with(prefix))
}

/// Whether a warning of the control-flow graph names no code the text of the
/// function shows beyond the graph: [`says_every_path`], or an exception
/// path or a trap that both leave out the same way.
fn leaves_no_code_out(warning: &str) -> bool {
    says_every_path(warning)
        || [
            "callee writes: ",
            "interrupt or exception at 0x",
            "Windows language handler provenance: ",
            "Windows exception callback at 0x",
        ]
        .iter()
        .any(|prefix| warning.starts_with(prefix))
        || warning
            .strip_prefix("landing pad: ")
            .is_some_and(leaves_no_code_out)
}

/// Whether `ir` starts (after an `endbr64`) with a call into a
/// speculation trap whose callee is no return thunk (`pops`, the callees
/// that return to the caller's caller): a retpoline.
fn retpoline(ir: &crate::ir::FunctionIr, pops: &BTreeSet<u64>) -> bool {
    let Some(first) = ir.blocks.iter().find(|block| block.start == ir.entry) else {
        return false;
    };
    let mut instructions = first.instructions.iter();
    let Some(mut call) = instructions.next() else {
        return false;
    };
    if call.bytes == "f30f1efa" {
        let Some(next) = instructions.next() else {
            return false;
        };
        call = next;
    }
    trap_targets(ir)
        .iter()
        .any(|&(at, target)| at == call.address && !pops.contains(&target))
}

/// The functions `ir` calls directly into a speculation trap
/// ([`xmm_results::calls_into_traps`]), with the address of each call.
fn trap_targets(ir: &crate::ir::FunctionIr) -> Vec<(u64, u64)> {
    let traps = super::xmm_results::calls_into_traps(ir);
    ir.blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter(|instruction| traps.contains(&instruction.address))
        .filter_map(|instruction| {
            instruction.effects.iter().find_map(|effect| match effect {
                Effect::Call {
                    target: ControlTarget::Direct { address },
                }
                | Effect::AbiCall {
                    target: ControlTarget::Direct { address },
                    ..
                } => Some((instruction.address, *address)),
                _ => None,
            })
        })
        .collect()
}

/// The functions `ir` calls into a speculation trap
/// ([`xmm_results::calls_into_traps`]) that return through the return
/// address of their caller ([`xmm_results::pops_to_caller`]): each such
/// call is `ir`'s own return (a return thunk).
fn pops_to_caller(image: &Image, ir: &crate::ir::FunctionIr) -> BTreeSet<u64> {
    let profile = super::profile::profile(super::profile::NATIVE_HIR_PROFILE);
    let mut found = BTreeSet::new();
    for (_, target) in trap_targets(ir) {
        let Some(profile) = profile else {
            continue;
        };
        if found.contains(&target) {
            continue;
        }
        let Ok(graph) = crate::analysis::analyze_function(image, target, LIMITS) else {
            continue;
        };
        if graph.status != crate::analysis::AnalysisStatus::Complete {
            continue;
        }
        let routine = lift_function_for_schema(&graph, profile.ir_schema);
        let options = BuildOptions {
            work_budget: WORK_BUDGET,
            ..BuildOptions::default()
        };
        if let Ok(build) = ssa_build::build(&routine, &options)
            && super::xmm_results::pops_to_caller(&build.function, &routine)
        {
            found.insert(target);
        }
    }
    found
}

/// By function and convention; see [`StoredReads::argument_reads`].
type KnownReads = HashMap<(u64, Discriminant<CallConvention>), Option<u32>>;

/// The argument registers the functions of one stored binary read, opened
/// lazily from the store and remembered for the process.
pub struct StoredReads {
    root: PathBuf,
    binary_id: String,
    snapshot: Option<OwnedSnapshot>,
    image: OnceLock<Option<Box<Image>>>,
    bodies: Mutex<HashMap<(u64, Discriminant<CallConvention>), Option<BodyReads>>>,
    /// Answers of [`Self::number_arguments`], by entry.
    number_arguments: Mutex<HashMap<(u64, Discriminant<CallConvention>), u32>>,
    /// Answers of [`Self::argument_reads`]: a call list asks for those of
    /// every function its callee's text hands a register to.
    argument_reads: Mutex<KnownReads>,
    /// Callee signatures (the callee-types layer), by entry and profile.
    signatures: Mutex<HashMap<(u64, ProfileId), Option<Arc<BodySignature>>>>,
    /// The image's caller index (the return-types layer), built on first
    /// use; `Some(None)` when the image has none.
    callers: Mutex<Option<Option<Arc<CallerIndex>>>>,
    /// The C runtime's registration routines the caller index reads
    /// (`CallerIndex::build_with`).
    registrars: super::return_uses::Registrars,
    /// Unread-result answers (the return-types layer), by entry.
    unread: Mutex<HashMap<u64, Option<Arc<UnreadResult>>>>,
    /// The answers of [`Self::direct_reads`], by entry.
    direct_reads: Mutex<HashMap<u64, DirectReads>>,
    /// The chained parts each owner's graph reaches, by owner entry
    /// ([`Self::part_owner`]); `None` when the owner has no graph.
    covered_parts: Mutex<HashMap<u64, Option<Arc<Vec<u64>>>>>,
}

impl fmt::Debug for StoredReads {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredReads")
            .field("binary_id", &self.binary_id)
            .finish_non_exhaustive()
    }
}

/// What is known of a register a function receives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Received {
    Number(Number),
    /// Nothing says what it is.
    Nothing,
    /// Something reads it as more than one number, or as another one.
    Other,
}

/// A number a function receives in an XMM register.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Number {
    bits: u16,
    /// Something computes with it as a number of that width, or stores all 64
    /// bits of it; otherwise MOVSS stores alone say that it is a `float`.
    computed: bool,
    /// It may be the low half of a `double` otherwise: nothing but the low 32
    /// bits is read, and that is all that is known.
    proven: bool,
}

/// One search of [`StoredReads::number_arguments`].
struct NumberSearch<'a> {
    reads: &'a StoredReads,
    convention: CallConvention,
    import: &'a dyn Fn(u64) -> bool,
    /// The bodies that may still be looked at.
    budget: usize,
    /// The functions and registers being looked at: those that led here.
    chain: Vec<(u64, u8)>,
    /// A callee was taken to find the register in place by chance
    /// ([`NumberSearch::leaves_alone`]).
    by_chance: bool,
}

impl NumberSearch<'_> {
    /// The body of `entry`, where the search may go on to it.
    fn body(&mut self, entry: u64) -> Option<BodyReads> {
        if self.chain.len() >= MAX_NUMBER_DEPTH || (self.import)(entry) {
            return None;
        }
        self.budget = self.budget.checked_sub(1)?;
        self.reads.body(entry, self.convention)
    }

    /// What the function at `entry` receives in XMM `register`
    /// ([`StoredReads::number_arguments`]). A function of `chain` is taken to
    /// receive the same there, and says nothing more.
    fn received(&mut self, entry: u64, register: u8) -> Received {
        let Some(reads) = self.body(entry) else {
            return Received::Nothing;
        };
        self.chain.push((entry, register));
        let found = self.received_by(&reads, entry, register);
        self.chain.pop();
        found
    }

    fn received_by(&mut self, reads: &BodyReads, entry: u64, register: u8) -> Received {
        let numbers = &reads.numbers;
        let bit = 1 << register;
        if numbers.other & bit != 0 {
            return Received::Other;
        }
        let computed = numbers.only_stored & bit == 0;
        let mut number = match (numbers.single & bit != 0, numbers.double & bit != 0) {
            (true, _) => Some(Number {
                bits: 32,
                computed,
                proven: computed,
            }),
            (_, true) => Some(Number {
                bits: 64,
                computed: true,
                proven: true,
            }),
            _ => None,
        };
        let (mut handed_on, mut unknown) = (false, numbers.unseen);
        for &(callee, from, to) in &numbers.handed {
            if from != register || (callee, to) == (Some(entry), register) {
                continue;
            }
            let Some(callee) = callee.filter(|&callee| !(self.import)(callee)) else {
                unknown = true;
                continue;
            };
            if self.chain.contains(&(callee, to)) {
                handed_on = true;
                continue;
            }
            match (self.received(callee, to), number) {
                (Received::Other, _) => return Received::Other,
                (Received::Number(there), here) => {
                    handed_on = true;
                    match here {
                        // The low half of a `double`, or a `float`.
                        Some(_) if !there.proven => {}
                        Some(here) if there.bits == here.bits => {
                            number = Some(Number {
                                bits: there.bits,
                                computed: there.computed || here.computed,
                                proven: true,
                            });
                        }
                        Some(here) if here.proven => return Received::Other,
                        _ => number = Some(there),
                    }
                }
                (Received::Nothing, _) => {
                    unknown |= !self.leaves_alone(callee, to, from == to);
                }
            }
        }
        let Some(mut number) = number else {
            return Received::Nothing;
        };
        if self.other_left(entry, register, number.bits) {
            return if number.proven {
                Received::Other
            } else {
                Received::Number(number)
            };
        }
        if unknown {
            match self.left_by_callers(entry, register, number.bits, true) {
                Some(1..) => number.proven = true,
                _ => return Received::Nothing,
            }
        } else if number.bits == 32 && number.computed {
            number.proven = !self.doubted(entry, register, &mut Vec::new());
        } else if number.bits == 32 {
            number.proven = match self.left_by_callers(entry, register, 32, false) {
                Some(1..) => true,
                Some(0) => !handed_on,
                None => false,
            };
        }
        // A caller may find it in place. Microsoft x64 has no whole register to
        // hand back but the vectors of `__vectorcall`.
        let kept = |at: usize| {
            (reads.results.as_ref()).is_none_or(|paths| paths[at].entry || paths[at].unknown)
        };
        let handed_back = match (register, self.convention) {
            (0, CallConvention::SysvAmd64) => {
                kept(0) && self.reads.xmm0_vector_possible(entry, number.bits)
            }
            (0, _) => kept(0) && self.reads.xmm0_vector_read(entry, number.bits),
            (1, CallConvention::SysvAmd64) => {
                number.bits == 32 && kept(1) && self.reads.xmm1_read(entry)
            }
            _ => false,
        };
        if handed_back {
            return Received::Nothing;
        }
        Received::Number(number)
    }

    /// Whether `callee`, of which nothing else is known, does not take what it
    /// finds in XMM `register`: it leaves the register alone, or, for one the
    /// caller received there and did not move (`in_place`), it reads the integer
    /// register of the same position (Microsoft x64, `__vectorcall` too).
    fn leaves_alone(&mut self, callee: u64, register: u8, in_place: bool) -> bool {
        let untouched = 1 << (super::register_flow::UNTOUCHED_SHIFT + u32::from(register));
        let import = |address| (self.import)(address);
        if self.reads.left_alone(callee, self.convention, import) & untouched != 0 {
            return true;
        }
        let by_chance = in_place
            && self.convention == CallConvention::MicrosoftX64
            && (self.reads.argument_reads(callee, self.convention))
                .is_some_and(|reads| reads & 1 << register != 0);
        self.by_chance |= by_chance;
        by_chance
    }

    /// Whether each direct call of `entry`, and each jump to it, leaves a
    /// `float` in XMM `register`, and there is one: by its own code, or as what
    /// its function received from such calls. Zeros do not count. With `alone`,
    /// nothing of another value may stand above it. What a function does with
    /// the register says nothing here: that may be the low half of a `double`.
    fn float_left(&self, entry: u64, register: u8, alone: bool) -> bool {
        let import = |address| (self.import)(address).then_some(Import::Convention);
        let (mut seen, mut work) = (Vec::new(), vec![(entry, register)]);
        let mut found = false;
        while let Some(at) = work.pop() {
            if seen.contains(&at) {
                continue;
            }
            if seen.len() >= MAX_NUMBER_BODIES {
                return false;
            }
            seen.push(at);
            let Some(sites) = self.left(at.0, at.1) else {
                return false;
            };
            let mut sites = sites.peekable();
            if sites.peek().is_none() {
                return false;
            }
            for site in sites {
                match site {
                    Some((_, Passed::Zero)) => {}
                    Some((_, Passed::Single)) => found = true,
                    Some((_, Passed::LowSingle)) if !alone => found = true,
                    Some((owner, Passed::Received(from))) => work.push((owner, from)),
                    Some((_, Passed::Result(callee)))
                        if !alone
                            && (self.reads.float_results(callee, self.convention, import))
                                .is_some_and(|left| left.lane == Some(32)) =>
                    {
                        found = true;
                    }
                    _ => return false,
                }
            }
        }
        found
    }

    /// What each direct call of `entry`, and each jump to it, leaves in XMM
    /// `register`, and the function it stands in. `None` past
    /// [`MAX_NUMBER_SITES`].
    fn left(
        &self,
        entry: u64,
        register: u8,
    ) -> Option<impl Iterator<Item = Option<(u64, Passed)>> + use<'_>> {
        let index = self.reads.caller_index()?;
        let (calls, jumps) = index.sites_of(entry, MAX_NUMBER_SITES)?;
        let calls = calls.into_iter().map(|site| (site, false));
        let jumps = jumps.into_iter().map(|site| (site, true));
        Some(calls.chain(jumps).filter_map(move |(site, jump)| {
            let found = index.owner(site).and_then(|owner| {
                let passed = self.reads.body(owner, self.convention)?.passed;
                let at = passed
                    .binary_search_by_key(&(site, register), |&(site, at, _)| (site, at))
                    .ok()?;
                Some((owner, passed[at].2))
            });
            let none = found.is_none() && jump && index.instruction_starts(site) == Some(false);
            (!none).then_some(found)
        }))
    }

    /// Whether some direct call of `entry`, or jump to it, leaves a number of
    /// the other width than `bits` in XMM `register`. MOVSD may have loaded two
    /// `float`s: no `float` either.
    fn other_left(&self, entry: u64, register: u8, bits: u16) -> bool {
        let import = |address| (self.import)(address).then_some(Import::Convention);
        (self.left(entry, register).into_iter().flatten()).any(|found| match found {
            Some((_, Passed::Double | Passed::Loaded)) => bits == 32,
            Some((_, Passed::Single | Passed::LowSingle)) => bits == 64,
            Some((_, Passed::Result(callee))) => {
                (self.reads.float_results(callee, self.convention, import))
                    .and_then(|left| left.lane)
                    .is_some_and(|lane| lane != bits)
            }
            _ => false,
        })
    }

    /// Whether some direct call of `entry`, or jump to it, leaves in XMM
    /// `register` what is not known to be a `float`, a function that received
    /// it there from such a caller included: the low half of a `double` can be
    /// computed with too. What a function without such callers received is no
    /// sign against the `float` its callee computes with.
    fn doubted(&self, entry: u64, register: u8, seen: &mut Vec<(u64, u8)>) -> bool {
        if seen.contains(&(entry, register)) {
            return false;
        }
        if seen.len() >= MAX_NUMBER_BODIES {
            return true;
        }
        seen.push((entry, register));
        let import = |address| (self.import)(address).then_some(Import::Convention);
        let Some(mut sites) = self.left(entry, register) else {
            return true;
        };
        sites.any(|site| match site {
            Some((_, Passed::Zero | Passed::Single | Passed::LowSingle)) => false,
            Some((owner, Passed::Received(from))) => self.doubted(owner, from, seen),
            Some((_, Passed::Result(callee))) => {
                (self.reads.float_results(callee, self.convention, import))
                    .is_none_or(|left| left.lane != Some(32))
            }
            Some((_, Passed::Double | Passed::Loaded | Passed::Other)) | None => true,
        })
    }

    /// How many direct calls of `entry`, and jumps to it, leave a number of
    /// `bits` in XMM `register`. `None` where one leaves something else or
    /// something not known; a zero and what a function of `chain` hands on are
    /// not counted. With `alone`, nothing of another value may stand above the
    /// number.
    fn left_by_callers(
        &mut self,
        entry: u64,
        register: u8,
        bits: u16,
        alone: bool,
    ) -> Option<usize> {
        let sites: Vec<Option<(u64, Passed)>> = self.left(entry, register)?.collect();
        let mut count = 0;
        for site in sites {
            let (owner, held) = site?;
            let proven = match held {
                Passed::Zero => continue,
                Passed::Single => bits == 32,
                Passed::LowSingle => bits == 32 && !alone,
                Passed::Double => bits == 64,
                Passed::Received(from) => {
                    if self.chain.contains(&(owner, from)) {
                        continue;
                    }
                    self.handed_by(owner, from, bits, alone)
                }
                Passed::Result(callee) => {
                    let import = |address| (self.import)(address).then_some(Import::Convention);
                    !alone
                        && (self.reads.float_results(callee, self.convention, import))
                            .is_some_and(|left| left.lane == Some(bits))
                }
                Passed::Loaded | Passed::Other => false,
            };
            if !proven {
                return None;
            }
            count += 1;
        }
        Some(count)
    }

    /// Whether what `owner` received in XMM `register` is a number of `bits`:
    /// by what is done with it, or as each of its own direct calls leaves one.
    fn handed_by(&mut self, owner: u64, register: u8, bits: u16, alone: bool) -> bool {
        if !alone {
            return matches!(self.received(owner, register),
                Received::Number(number) if number.bits == bits && number.proven);
        }
        if self.body(owner).is_none() {
            return false;
        }
        self.chain.push((owner, register));
        let left = self.left_by_callers(owner, register, bits, true);
        self.chain.pop();
        left.is_some_and(|count| count > 0)
    }
}

impl StoredReads {
    pub fn new(root: PathBuf, binary_id: String) -> Self {
        Self {
            root,
            binary_id,
            snapshot: None,
            image: OnceLock::new(),
            bodies: Mutex::new(HashMap::new()),
            number_arguments: Mutex::new(HashMap::new()),
            argument_reads: Mutex::new(HashMap::new()),
            signatures: Mutex::new(HashMap::new()),
            callers: Mutex::new(None),
            registrars: Default::default(),
            unread: Mutex::new(HashMap::new()),
            direct_reads: Mutex::new(HashMap::new()),
            covered_parts: Mutex::new(HashMap::new()),
        }
    }

    /// The C runtime's registration routines the image's names give.
    pub(super) fn with_registrars(mut self, registrars: super::return_uses::Registrars) -> Self {
        self.registrars = registrars;
        self
    }

    /// Set the input before publishing this private reader to sweep workers.
    pub(super) fn use_owned_snapshot(&mut self, snapshot: OwnedSnapshot) {
        self.snapshot = Some(snapshot);
    }

    /// The byte of code at `address`, from the image.
    pub(super) fn code_byte(&self, address: u64) -> Option<u8> {
        self.image()?.read_code(address, 1).ok()?.first().copied()
    }

    /// The end the image's tables declare for the function at `entry`: a
    /// sized symbol or unwind row, else the range of its ELF frame
    /// description.
    pub(super) fn declared_end(&self, entry: u64) -> Option<u64> {
        declared_end(self.image()?, entry)
    }

    /// [`analyze_whole`] with the image this reader has open; `None` when
    /// it has opened none.
    pub(super) fn analyze_opened(
        &self,
        entry: u64,
        convention: CallConvention,
        large: bool,
    ) -> Option<Option<(BodyReads, bool)>> {
        let image = self.image.get()?.as_deref()?;
        let found = analyze_whole(image, entry, convention, large);
        image.capture_failure().is_none().then_some(found)
    }

    fn image(&self) -> Option<&Image> {
        self.image
            .get_or_init(|| {
                if let Some(snapshot) = &self.snapshot {
                    return snapshot.open().ok().map(Box::new);
                }
                match crate::lookup::open_image_in_store(&self.root, &self.binary_id) {
                    Ok(crate::lookup::OpenedImage::Image(image)) => Some(image),
                    _ => None,
                }
            })
            .as_deref()
    }

    fn body(&self, entry: u64, convention: CallConvention) -> Option<BodyReads> {
        let key = (entry, std::mem::discriminant(&convention));
        if let Some(known) = self
            .bodies
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&key)
        {
            return known.clone();
        }
        let image = self.image()?;
        // A function past the usual bounds may read a register where they
        // end the walk: it is read again within the larger ones, and what
        // those do not reach either may take any of them.
        let found = match analyze_whole(image, entry, convention, false) {
            Some((reads, false)) if !reads.every_path && image.capture_failure().is_none() => {
                analyze_whole(image, entry, convention, true)
            }
            found => found,
        };
        let found = found.map(|(reads, _)| reads);
        if image.capture_failure().is_some() {
            // `found` may be "no answer" only because a read of the verified
            // capture failed. It is not remembered, and the sweep records
            // nothing computed after that read.
            return found;
        }
        let mut bodies = self
            .bodies
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if bodies.len() < MAX_CACHED {
            bodies.insert(key, found.clone());
        }
        found
    }

    /// The signature the text of the function at `entry` gives itself under
    /// `profile` (see [`body_signature`]), read once per process. `callees`
    /// are the names this reader belongs to.
    pub fn body_signature(
        &self,
        entry: u64,
        profile: &'static super::profile::SemanticProfile,
        callees: &dyn super::calls::CalleeSource,
    ) -> Option<Arc<BodySignature>> {
        let key = (entry, profile.id);
        if let Some(known) = self
            .signatures
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&key)
        {
            return known.clone();
        }
        let image = self.image()?;
        // Not held while the callee is decompiled: that may ask this
        // reader again.
        let found = body_signature(image, entry, profile, callees).map(Arc::new);
        if image.capture_failure().is_some() || super::cancel::requested() {
            // An answer cut short by a failed read of the verified capture
            // or by cancellation is not remembered; the output it went
            // into is not kept either.
            return found;
        }
        let mut signatures = self
            .signatures
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if signatures.len() < MAX_CACHED {
            signatures.insert(key, found.clone());
        }
        found
    }

    /// Whether some direct caller of `entry` reads more of XMM0 than its
    /// low lane of `lane_bits` (`CallerIndex::xmm0_vector_read`).
    pub fn xmm0_vector_read(&self, entry: u64, lane_bits: u16) -> bool {
        self.caller_index()
            .is_some_and(|index| index.xmm0_vector_read(entry, lane_bits))
    }

    /// The XMM registers in which the function at `entry` receives a `float`
    /// (bit N for XMM N) or a `double` (bit `8 + N`), and no more of the
    /// register. Bit `16 + N` says that it computes with the low 32 bits as a
    /// `float`, and no more, where one of its direct calls leaves something not
    /// known to be one: a `float` a call is known to leave is that there. Both conventions may pass more there (System V vectors and
    /// structures, Microsoft x64 the vectors of `__vectorcall`), so:
    ///
    /// - every use of it in the function's own code reads that number
    ///   ([`Numbers`]), and a caller does not read above it in an XMM0 or XMM1
    ///   handed back;
    /// - no direct call of it leaves a number of the other width there;
    /// - each function of the image it is handed on to leaves it alone or
    ///   receives the same number there. One that reads the integer register of
    ///   the position instead (Microsoft x64) is taken to find the number there
    ///   by chance, if the function did not move it;
    /// - where it is handed on to code that is not known (an import, a pointer),
    ///   the image calls the function directly, and each of these calls leaves
    ///   such a number and nothing above it;
    /// - 32 bits may be the low half of a `double`: each direct call has to
    ///   leave a `float`, or what its function received without a call that
    ///   leaves something else. What is stored and never computed with has to
    ///   be known for a `float` at each call; of a function without one that
    ///   does not hand the number on, that it is a `float` is an assumption.
    ///
    /// Bit `24 + N` tells whether each direct call leaves a `float` in XMM N,
    /// and one does ([`NumberSearch::float_left`]). The declaration marks a
    /// `float` without it (`Printer::assumed_float`).
    pub fn number_arguments(
        &self,
        entry: u64,
        convention: CallConvention,
        import: &dyn Fn(u64) -> bool,
    ) -> u32 {
        let count = match convention {
            CallConvention::SysvAmd64 => 8,
            CallConvention::MicrosoftX64 => 4,
            _ => return 0,
        };
        let key = (entry, std::mem::discriminant(&convention));
        let known = |answers: &Mutex<HashMap<_, u32>>| {
            (answers.lock().unwrap_or_else(|error| error.into_inner()))
                .get(&key)
                .copied()
        };
        if let Some(known) = known(&self.number_arguments) {
            return known;
        }
        let mut search = NumberSearch {
            reads: self,
            convention,
            import,
            budget: MAX_NUMBER_BODIES,
            chain: Vec::new(),
            by_chance: false,
        };
        let found = (0..count).fold(0, |all, register| {
            search.budget = MAX_NUMBER_BODIES;
            search.by_chance = false;
            let received = search.received(entry, register);
            let all = if search.float_left(entry, register, search.by_chance) {
                all | 1 << (24 + register)
            } else {
                all
            };
            match received {
                Received::Number(Number {
                    bits: 32,
                    proven: true,
                    ..
                }) => all | 1 << register,
                Received::Number(Number {
                    bits: 64,
                    proven: true,
                    ..
                }) => all | 1 << (8 + register),
                Received::Number(Number {
                    bits: 32,
                    computed: true,
                    ..
                }) => all | 1 << (16 + register),
                _ => all,
            }
        });
        if (self.image()).is_none_or(|image| image.capture_failure().is_some()) {
            return found;
        }
        let mut answers = (self.number_arguments.lock()).unwrap_or_else(|error| error.into_inner());
        if answers.len() < MAX_CACHED {
            answers.insert(key, found);
        }
        found
    }

    /// Whether some direct caller of `entry` reads the XMM1 it leaves
    /// (`CallerIndex::xmm1_read`).
    pub fn xmm1_read(&self, entry: u64) -> bool {
        self.caller_index()
            .is_some_and(|index| index.xmm1_read(entry))
    }

    /// Whether some caller of `entry` the image shows is not proven to use
    /// only the low lane of `lane_bits` of XMM0
    /// (`CallerIndex::xmm0_vector_possible`).
    pub fn xmm0_vector_possible(&self, entry: u64, lane_bits: u16) -> bool {
        self.caller_index()
            .is_some_and(|index| index.xmm0_vector_possible(entry, lane_bits))
    }

    /// Whether the image's code clears call-used registers before its
    /// returns (`CallerIndex::clears_call_used`).
    pub fn clears_call_used(&self) -> bool {
        self.caller_index()
            .is_some_and(|index| index.clears_call_used())
    }

    /// Whether every caller in the image ignores the result of the function
    /// at `entry` (the return-types layer, see `return_uses`), read once per
    /// process from the image's caller index, itself built once.
    pub fn unread_result(&self, entry: u64) -> Option<Arc<UnreadResult>> {
        if let Some(known) = self
            .unread
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&entry)
        {
            return known.clone();
        }
        let index = self.caller_index()?;
        let found = index.result_use(entry).map(Arc::new);
        let mut unread = self
            .unread
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if unread.len() < MAX_CACHED {
            unread.insert(entry, found.clone());
        }
        found
    }

    /// What the direct calls of the function at `entry` do with its result
    /// (`CallerIndex::direct_reads`). For a function that is only a jump,
    /// the calls of the function it jumps to count as well, but do not make
    /// up for calls of its own.
    pub fn direct_reads(&self, entry: u64) -> DirectReads {
        if let Some(known) = self
            .direct_reads
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&entry)
        {
            return *known;
        }
        let Some(index) = self.caller_index() else {
            return DirectReads::Unknown;
        };
        let mut found = index.direct_reads(entry);
        let further = index.jumped_to(entry);
        if further != entry {
            found = match (found, index.direct_reads(further)) {
                (DirectReads::NoCall, other) if other != DirectReads::Read => found,
                (_, other) => found.with(other),
            };
        }
        let mut known = self
            .direct_reads
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if known.len() < MAX_CACHED {
            known.insert(entry, found);
        }
        found
    }

    fn caller_index(&self) -> Option<Arc<CallerIndex>> {
        let mut callers = self
            .callers
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(known) = &*callers {
            return known.clone();
        }
        let image = self.image()?;
        let built = CallerIndex::build_with(image, &self.registrars).map(Arc::new);
        if image.capture_failure().is_some() {
            // An index cut short by a failed read of the verified capture
            // is not kept, and the sweep keeps nothing computed after it.
            return None;
        }
        *callers = Some(built.clone());
        built
    }

    /// See [`crate::entered_by_call::never_resumed`].
    pub fn never_resumed(&self, entry: u64, code: &[(u64, u64)]) -> bool {
        (self.image())
            .is_some_and(|image| crate::entered_by_call::never_resumed(image, entry, code))
    }

    /// The function the code at `entry` is a part of, when the image's
    /// unwind table chains its row to another function's
    /// (`Image::pe_x64_chained_owner`) or makes it a cold part of one
    /// (`Image::elf_x64_cold_part_owner`), and whether that function's
    /// graph reaches `entry`. Each owner's graph is traversed once per
    /// process, under the bounds a sweep gives that function
    /// ([`owner_limits`]). A cold part that neither the owner's graph nor
    /// one of its landing pads enters has no owner.
    pub fn part_owner(&self, entry: u64) -> Option<PartOwner> {
        let image = self.image()?;
        let (owner, kind) = match image.pe_x64_chained_owner(entry) {
            Some(owner) => (owner, PartKind::ChainedUnwind),
            None => {
                let cold = image.elf_x64_cold_part_owner(entry)?;
                (
                    cold.owner,
                    PartKind::ColdPart {
                        landing_pad: cold.from_landing_pad,
                    },
                )
            }
        };
        let known = self
            .covered_parts
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&owner)
            .cloned();
        let parts = match known {
            Some(parts) => parts,
            None => {
                let found = covered_parts(image, owner).map(Arc::new);
                if image.capture_failure().is_some() {
                    return None;
                }
                let mut cache = self
                    .covered_parts
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                if cache.len() < MAX_CACHED {
                    cache.insert(owner, found.clone());
                }
                found
            }
        };
        let covered = parts.is_some_and(|parts| parts.binary_search(&entry).is_ok());
        if !covered && kind == (PartKind::ColdPart { landing_pad: false }) {
            return None;
        }
        Some(PartOwner {
            owner,
            covered,
            kind,
        })
    }

    /// The argument registers of `convention` that the function at `entry`
    /// reads, as a mask over [`argument_registers`]; see
    /// [`resolve_reads`]. A register a body reads only after calls counts
    /// where each of them is shown to leave it alone (GCC's `-fipa-ra`,
    /// MSVC's reckoning of a callee it has compiled).
    pub fn argument_reads(&self, entry: u64, convention: CallConvention) -> Option<u32> {
        let key = (entry, std::mem::discriminant(&convention));
        if let Some(&known) = self
            .argument_reads
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&key)
        {
            return known;
        }
        let found = self.resolve_argument_reads(entry, convention);
        // As for a body: an answer after a failed read of the verified
        // capture is not remembered.
        if self.image()?.capture_failure().is_none() && !super::cancel::requested() {
            let mut known = self
                .argument_reads
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if known.len() < MAX_CACHED {
                known.insert(key, found);
            }
        }
        found
    }

    fn resolve_argument_reads(&self, entry: u64, convention: CallConvention) -> Option<u32> {
        let mut alone: HashMap<u64, Registers> = HashMap::new();
        resolve_reads(entry, |address| {
            let mut reads = self.body(address, convention)?;
            let late = Arc::clone(&reads.late);
            for &(from, what, way) in &late.facts {
                let kept = late
                    .conditions
                    .iter()
                    .enumerate()
                    .filter(|(number, _)| way & (1 << number) != 0)
                    .all(|(_, &(callee, register))| {
                        *alone
                            .entry(callee)
                            .or_insert_with(|| self.left_alone(callee, convention, |_| false))
                            & (1 << register)
                            != 0
                    });
                match what {
                    _ if !kept => {}
                    Late::Used => reads.direct |= from,
                    // Not among the facts of a proof.
                    Late::Returned | Late::Through(..) => {}
                    Late::Passed(callee, to) => reads.moved.push((callee, from, to)),
                }
            }
            Some(reads)
        })
    }

    /// What the function at `entry` leaves in XMM0 and XMM1 under
    /// `convention`; see [`resolve_float_results`]. `import` says which
    /// addresses reach an import.
    pub fn float_results(
        &self,
        entry: u64,
        convention: CallConvention,
        import: impl Fn(u64) -> Option<Import>,
    ) -> Option<FloatResults> {
        resolve_float_results(entry, |address| self.body(address, convention), import)
    }

    /// The stack parameter slots of `convention` that the function at
    /// `entry` loads and never stores ([`BodyReads::stack`]), and those the
    /// functions it jumps to in tail position load; see
    /// [`resolve_stack_reads`].
    pub fn stack_argument_reads(&self, entry: u64, convention: CallConvention) -> Option<u32> {
        resolve_stack_reads(entry, |address| self.body(address, convention))
    }

    /// The stack parameter slots of `convention` the function at `entry`
    /// may load past their low bits; see [`resolve_stack_widths`].
    pub fn stack_argument_widths(&self, entry: u64, convention: CallConvention) -> Option<u64> {
        resolve_stack_widths(entry, |address| self.body(address, convention))
    }

    /// The integer argument registers of `convention` the function at
    /// `entry` may use past their low 32 bits, and those it may use a bit
    /// from 16 to 31 of; see [`resolve_wide_arguments`].
    pub fn wide_arguments(
        &self,
        entry: u64,
        convention: CallConvention,
        import: &dyn Fn(u64) -> Option<Import>,
    ) -> (u32, u32) {
        let mut known: HashMap<u64, Registers> = HashMap::new();
        resolve_wide_arguments(
            entry,
            |address| self.body(address, convention),
            |address, register| {
                *known
                    .entry(address)
                    .or_insert_with(|| self.overwritten(address, convention, import))
                    & (1 << register)
                    != 0
            },
        )
    }

    /// The argument registers the function at `entry` hands on unchanged
    /// to a destination whose reads are not known; see
    /// [`resolve_handed_unknown`].
    pub fn handed_unknown(&self, entry: u64, convention: CallConvention) -> Option<u32> {
        resolve_handed_unknown(entry, |address| self.body(address, convention))
    }

    /// The volatile registers a call of the function at `entry` leaves as
    /// they are (`register_flow::left_alone`). `import` says whether an
    /// address is a binding to another module's code.
    pub fn left_alone(
        &self,
        entry: u64,
        convention: CallConvention,
        import: impl Fn(u64) -> bool,
    ) -> Registers {
        super::register_flow::left_alone(
            entry,
            convention,
            &mut |address| self.body(address, convention)?.writes,
            &import,
            MAX_BODIES,
        )
    }

    /// Whether neither the function at `entry` nor any it reaches with RAX as
    /// it was at the call reads it there: every path of all of them known.
    pub fn ignores_rax(&self, entry: u64, convention: CallConvention) -> bool {
        let mut seen = std::collections::BTreeSet::new();
        let mut work = vec![entry];
        while let Some(address) = work.pop() {
            if !seen.insert(address) {
                continue;
            }
            let rax = (seen.len() <= MAX_BODIES)
                .then(|| self.body(address, convention)?.entry_rax)
                .flatten();
            let Some(rax) = rax.filter(|rax| !rax.used) else {
                return false;
            };
            work.extend(&rax.passed);
        }
        true
    }

    /// What is known of the integer argument registers of the function at
    /// `entry`; see [`resolve_argument_uses`]. `declared` gives the most
    /// parameters the declaration of another module's function has, zero for
    /// one without a declaration. `import` as for
    /// [`resolve_float_results`].
    pub fn argument_uses(
        &self,
        entry: u64,
        convention: CallConvention,
        import: impl Fn(u64) -> Option<Import>,
        declared: impl Fn(u64) -> Option<u32>,
        most: impl Fn(u64) -> Option<u8>,
    ) -> ArgumentUses {
        let registers = (1 << argument_registers(convention).len()) - 1;
        let found = self.followed_uses(entry, convention, &import);
        let mut alone: HashMap<u64, Registers> = HashMap::new();
        // Whether the text ends the list of a call of the function at an
        // address before a register only an earlier call left there.
        let mut ended: HashMap<(u64, u32), bool> = HashMap::new();
        let mut ends = |callee: u64, to: u32| {
            *ended.entry((callee, to)).or_insert_with(|| {
                let uses = self.followed_uses(callee, convention, &import);
                let unread = uses.unread | u32::from(uses.high_result && to == 1 << 1) << 2;
                registers & !(to - 1) & !unread == 0
            })
        };
        let body = self.body(entry, convention);
        // What the text of a body names in its argument lists.
        let lists = |body: Option<&BodyReads>| {
            let mut listed = body.map_or(u32::MAX, |reads| reads.listed);
            for listing in body.iter().flat_map(|body| body.listings.iter()) {
                let whole = listing.named(u32::MAX, 0, None, |_, _| true, |_| (false, false));
                if whole & registers & !listed != 0 || whole >> 16 & !(listed >> 16) != 0 {
                    let reads = listing
                        .callee
                        .and_then(|callee| self.argument_reads(callee, convention))
                        .unwrap_or(0);
                    let numbers = match convention {
                        CallConvention::MicrosoftX64 => reads >> FLOAT_READS_SHIFT & 0xf,
                        _ => 0,
                    };
                    // What the callee neither reads nor writes. What its
                    // symbols say it takes stands in the list all the same.
                    let mut free = None;
                    let most_of = listing.callee.and_then(&most);
                    let mut free_of = |callee: u64| {
                        *free.get_or_insert_with(|| {
                            if most_of.is_some() {
                                return (0, 0);
                            }
                            let uses = self.followed_uses(callee, convention, &import);
                            let unread = uses.unread | u32::from(uses.high_result) << 2;
                            let left =
                                self.left_alone(callee, convention, |at| import(at).is_some());
                            let left = argument_registers(convention)
                                .iter()
                                .enumerate()
                                .filter(|(_, name)| {
                                    super::register_flow::number(name)
                                        .is_some_and(|number| left & (1 << number) != 0)
                                })
                                .fold(0, |all, (index, _)| all | 1 << index);
                            (unread, unread & left)
                        })
                    };
                    // Compiled code reads only the register its parameter of
                    // a position is passed in.
                    listed |= listing.named(
                        reads | numbers,
                        numbers & !reads,
                        most_of,
                        |callee, register| {
                            self.left_alone(callee, convention, |callee| import(callee).is_some())
                                & (1 << register)
                                != 0
                        },
                        |index| {
                            let Some(callee) = listing.callee else {
                                return (false, false);
                            };
                            let (unread, free) = free_of(callee);
                            let later = free & (1 << index) != 0
                                && listing.later.iter().any(|&(bit, to)| {
                                    bit == index
                                        && to.is_none_or(|to| {
                                            self.argument_reads(to, convention).unwrap_or(0)
                                                & (1 << index)
                                                != 0
                                        })
                                });
                            (unread & (1 << index) != 0, later)
                        },
                    );
                }
            }
            listed
        };
        let mut listed = lists(body.as_ref());
        // What the body hands on after calls that leave it alone stands in
        // the argument list there, unless that callee is proven to use
        // neither this position nor a later one.
        let below = listed >> 16 & 0xff;
        let stands = |declared: Option<u32>, to: u32| {
            declared.is_none_or(|parameters| (1u32 << parameters.min(8)) > to || below & to != 0)
        };
        // Nothing is known of what a body not read whole hands on.
        if body.as_ref().is_some_and(|reads| reads.uses.is_none()) {
            listed |= registers;
        }
        if let Some(late) = body.and_then(|reads| reads.uses).map(|uses| uses.late) {
            for &(from, what, way) in &late.facts {
                let mut named = || match what {
                    Late::Used => true,
                    Late::Returned => false,
                    // The text of a call into another module lists what is
                    // declared, and what the body set there.
                    Late::Through(slot, to) => stands(declared(slot), to),
                    Late::Passed(callee, to)
                        if most(callee).is_some_and(|most| to >= 1 << most.min(8)) =>
                    {
                        false
                    }
                    Late::Passed(callee, to) => {
                        if let Some(parameters) = declared(callee) {
                            return stands(Some(parameters), to);
                        }
                        let body = self.body(callee, convention);
                        let last = self.argument_reads(callee, convention).unwrap_or(0)
                            | body.as_ref().map_or(u32::MAX, |reads| reads.listed);
                        (last & registers) >= to || !ends(callee, to)
                    }
                };
                let mut kept = |&(callee, register): &(u64, u8)| {
                    *alone.entry(callee).or_insert_with(|| {
                        self.left_alone(callee, convention, |callee| import(callee).is_some())
                            & !self.overwritten(callee, convention, &import)
                    }) & (1 << register)
                        != 0
                };
                if from & registers & !listed != 0
                    && late
                        .conditions
                        .iter()
                        .enumerate()
                        .filter(|(number, _)| way & (1 << number) != 0)
                        .all(|(_, condition)| kept(condition))
                    && named()
                {
                    listed |= from;
                }
            }
        }
        ArgumentUses {
            listed: listed & (registers | 0xff00),
            unfollowed: resolve_unfollowed(entry, |address| self.body(address, convention)),
            pairs: self.pairs(entry, convention, MAX_DEPTH),
            ..found
        }
    }

    /// The parts of [`ArgumentUses`] that follow the registers through the
    /// functions the one at `entry` calls: all but `listed`, `unfollowed`
    /// and `pairs`.
    fn followed_uses(
        &self,
        entry: u64,
        convention: CallConvention,
        import: &dyn Fn(u64) -> Option<Import>,
    ) -> ArgumentUses {
        let registers = (1 << argument_registers(convention).len()) - 1;
        // One query's callees, each looked at once.
        let mut known: HashMap<u64, Registers> = HashMap::new();
        let mut alone: HashMap<u64, Registers> = HashMap::new();
        let mut written = |entry: u64| {
            *known
                .entry(entry)
                .or_insert_with(|| self.overwritten(entry, convention, import))
        };
        let uses = resolve_argument_uses(
            entry,
            |address| self.body(address, convention),
            |address, register| written(address) & (1 << register) != 0,
            |address, register| {
                *alone.entry(address).or_insert_with(|| {
                    self.left_alone(address, convention, |callee| import(callee).is_some())
                }) & (1 << register)
                    != 0
            },
        );
        ArgumentUses {
            unread: uses.unread & registers,
            used: uses.used & registers,
            late: uses.late & registers,
            destroyed: destroyed_arguments(written(entry), convention),
            high_result: convention == CallConvention::SysvAmd64
                && uses.unread & (1 << 2) == 0
                && self.left_alone(entry, convention, |callee| import(callee).is_some()) & (1 << 2)
                    != 0
                && self.returns_third(entry, convention, MAX_DEPTH),
            ..ArgumentUses::default()
        }
    }

    /// The registers the function at `entry` does not hand back as it found
    /// them. What a compiler counts as lost over the call is as good as
    /// destroyed: nobody relies on it after.
    fn overwritten(
        &self,
        entry: u64,
        convention: CallConvention,
        import: &dyn Fn(u64) -> Option<Import>,
    ) -> Registers {
        let mut budget = MAX_BODIES;
        let lost = self.image().map_or(0, |image| {
            argument_losses::over_call(image, entry, convention)
        });
        let lost = argument_registers(convention)
            .iter()
            .enumerate()
            .filter(|(index, _)| lost & (1 << index) != 0)
            .filter_map(|(_, name)| super::register_flow::number(name))
            .fold(0, |all, number| all | 1 << number);
        lost | super::register_flow::written(
            entry,
            convention,
            &mut |address| {
                budget = budget.checked_sub(1)?;
                let writes = self.body(address, convention)?.writes?;
                Some(Writes::clone(&writes))
            },
            import,
        )
    }

    /// Whether the function at `entry` only leaves RDX in place for its
    /// caller ([`ArgumentUses::high_result`]), through `depth` functions
    /// that receive it in its own place.
    fn returns_third(&self, entry: u64, convention: CallConvention, depth: usize) -> bool {
        const THIRD: u32 = 1 << 2;
        let Some(uses) = self.body(entry, convention).and_then(|reads| reads.uses) else {
            return false;
        };
        (uses.used & THIRD == 0 || uses.high_result)
            && uses
                .late
                .facts
                .iter()
                .all(|&(from, what, _)| from & THIRD == 0 || what == Late::Returned)
            && uses.passed.iter().all(|&(callee, from, to, _)| {
                from & THIRD == 0
                    || to == THIRD && depth > 0 && self.returns_third(callee, convention, depth - 1)
            })
    }

    /// [`ArgumentUses::pairs`], through `depth` functions that hand a
    /// register on.
    fn pairs(&self, entry: u64, convention: CallConvention, depth: usize) -> u8 {
        if convention != CallConvention::SysvAmd64 {
            return 0;
        }
        let Some(reads) = self.body(entry, convention) else {
            return 0;
        };
        let mut found = reads.pairs;
        if depth == 0 {
            return found;
        }
        for &(callee, from, to) in &reads.moved {
            let numbers = |mask: u32| (mask >> FLOAT_READS_SHIFT) as u8;
            if numbers(from) & !found != 0
                && callee != entry
                && numbers(to) & self.pairs(callee, convention, depth - 1) != 0
            {
                found |= numbers(from);
            }
        }
        found
    }

    /// The integer argument registers the variadic function at `entry`
    /// saves for `va_arg` ([`BodyReads::variadic_saves`]); 0 for any other,
    /// `None` when its body is not known.
    pub fn variadic_saves(&self, entry: u64, convention: CallConvention) -> Option<u32> {
        self.body(entry, convention).map(|body| body.variadic_saves)
    }

    /// [`BodyReads::no_result_pointer`] of the function at `entry`.
    pub fn returns_no_pointer(&self, entry: u64, convention: CallConvention) -> bool {
        self.body(entry, convention)
            .is_some_and(|body| body.no_result_pointer)
    }

    /// Whether the function at `entry`, or a function it jumps to in tail
    /// position, jumps to a destination it does not know with its caller's
    /// stack arguments in place; see [`resolve_unknown_exit`].
    pub fn hands_on_stack(&self, entry: u64, convention: CallConvention) -> bool {
        resolve_unknown_exit(entry, |address| self.body(address, convention))
    }
}

/// The bounds a sweep traverses the function at `owner` with: those of
/// every function, or the larger ones of an AMD64 PE function whose unwind
/// row is longer than the instruction bound.
fn owner_limits(image: &Image, owner: u64) -> Limits {
    const FUNCTION: Limits = Limits {
        max_instructions: 8192,
        max_blocks: 2048,
    };
    let large = image
        .pe_x64_unwind_owner_extent(owner)
        .is_some_and(|extent| extent.end - extent.start > FUNCTION.max_instructions as u64);
    if large {
        Limits {
            max_instructions: 16384,
            ..FUNCTION
        }
    } else {
        FUNCTION
    }
}

/// The starts of the parts of `owner` whose first instruction the
/// owner's text shows, ascending: its ordinary graph holds it, or the
/// routine of one of its landing pads that the owner's text renders
/// (`pe_catch::elf_sections`). An x86-64 ELF part that starts with `nop`
/// padding before such an instruction (a compiler keeps a landing pad off
/// its part's first byte, whose offset 0 would mean "no pad") is covered
/// too. A part that holds a landing pad whose routine is not rendered is
/// not covered. `None` when the owner cannot be traversed.
fn covered_parts(image: &Image, owner: u64) -> Option<Vec<u64>> {
    let graph = crate::analysis::analyze_function(image, owner, owner_limits(image, owner)).ok()?;
    let pads = super::pe_catch::elf_sections(&graph);
    let shown: std::collections::BTreeSet<u64> = graph
        .blocks
        .iter()
        .chain(
            pads.iter()
                .filter_map(|section| section.graph.as_ref().ok())
                .flat_map(|routine| &routine.blocks),
        )
        .flat_map(|block| &block.instructions)
        .map(|record| record.address)
        .collect();
    let mut parts: Vec<u64> = shown
        .iter()
        .copied()
        .filter(|&address| {
            image.pe_x64_chained_owner(address) == Some(owner)
                || image
                    .elf_x64_cold_part_owner(address)
                    .is_some_and(|cold| cold.owner == owner)
        })
        .collect();
    for (start, _) in crate::elf_cold_parts::parts_of(image, owner) {
        if after_padding(image, start).is_some_and(|first| shown.contains(&first)) {
            parts.push(start);
        }
    }
    // A part that holds a landing pad the owner's text does not render is
    // not shown whole.
    let unrendered: Vec<u64> = pads
        .iter()
        .filter(|section| section.graph.is_err())
        .map(|section| section.address)
        .collect();
    let ranges = &image.unwind_facts().ranges;
    parts.retain(|start| {
        let end = ranges.get(start).copied().unwrap_or(*start);
        !unrendered.iter().any(|pad| (*start..end).contains(pad))
    });
    parts.sort_unstable();
    parts.dedup();
    Some(parts)
}

/// The first instruction at or after `start` that is not a `nop`, within
/// the first 16 bytes.
fn after_padding(image: &Image, start: u64) -> Option<u64> {
    use iced_x86::{Decoder, DecoderOptions, Mnemonic};
    let bytes = image.read_code(start, 32).ok()?;
    let mut decoder = Decoder::with_ip(64, &bytes, start, DecoderOptions::NONE);
    while decoder.can_decode() && decoder.ip() < start + 16 {
        let instruction = decoder.decode();
        if instruction.is_invalid() {
            return None;
        }
        if instruction.mnemonic() != Mnemonic::Nop {
            return Some(instruction.ip());
        }
    }
    None
}

/// The argument registers the function at `entry` reads, itself or through
/// the functions it hands them on to, however far that goes: the caller's
/// list and the callee's own header then agree on them. A register is
/// followed only where it is not known to be read already, and at most
/// [`MAX_BODIES`] bodies are looked at, the nearest first; one past that
/// and one without an answer read nothing. `None` when the function at
/// `entry` itself has no answer.
pub fn resolve_reads(entry: u64, mut body: impl FnMut(u64) -> Option<BodyReads>) -> Option<u32> {
    let mut bodies: HashMap<u64, Option<BodyReads>> = HashMap::from([(entry, Some(body(entry)?))]);
    let mut order = vec![entry];
    let mut followed: HashMap<u64, u32> = HashMap::new();
    let mut work = std::collections::VecDeque::from([(entry, u32::MAX)]);
    while let Some((at, registers)) = work.pop_front() {
        let known = followed.entry(at).or_insert(0);
        let new = registers & !*known;
        if new == 0 {
            continue;
        }
        *known |= new;
        if !bodies.contains_key(&at) {
            if bodies.len() == MAX_BODIES {
                continue;
            }
            bodies.insert(at, body(at));
            order.push(at);
        }
        let Some(reads) = &bodies[&at] else {
            continue;
        };
        let open = new & !reads.direct;
        let forwarded = reads.forwarded.iter().map(|&(to, mask)| (to, mask & open));
        let moved = reads
            .moved
            .iter()
            .filter(|(_, from, _)| from & open != 0)
            .map(|&(to, _, register)| (to, register));
        let next: Vec<(u64, u32)> = forwarded
            .chain(moved)
            .chain(reads.variadic_unless.iter().copied())
            .filter(|(_, registers)| *registers != 0)
            .collect();
        let handed: Vec<u64> = reads.stack_handed.iter().map(|handed| handed.0).collect();
        work.extend(next);
        // A pushed register is read where the destination's own body reads
        // its slot.
        for destination in handed {
            if !bodies.contains_key(&destination) && bodies.len() < MAX_BODIES {
                bodies.insert(destination, body(destination));
                order.push(destination);
            }
        }
    }
    // The least registers that agree with every body: a function that hands
    // an argument round to itself does not read it by that.
    let mut found: HashMap<u64, u32> = order
        .iter()
        .filter(|at| bodies[*at].is_some())
        .map(|&at| (at, 0))
        .collect();
    loop {
        let mut changed = false;
        // The last found first: a chain settles in one round.
        for at in order.iter().rev() {
            let Some(reads) = &bodies[at] else {
                continue;
            };
            let registers = reads.resolve_with(
                |destination| found.get(&destination).copied(),
                |destination| {
                    // Unknown when it hands its stack arguments on or leaves
                    // through an unknown exit.
                    let callee = bodies.get(&destination)?.as_ref()?;
                    (callee.stack_forwarded.is_empty() && !callee.unknown_exit)
                        .then_some(callee.stack)
                },
            );
            changed |= found.insert(*at, registers) != Some(registers);
        }
        if !changed {
            break;
        }
    }
    found.get(&entry).copied()
}

/// What is known of a callee's integer argument registers, as masks over
/// [`argument_registers`]; a register in neither is not known.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ArgumentUses {
    /// No code reached from a call reads the register as an argument.
    pub unread: u32,
    /// Code reached from a call reads the register, or the register is in
    /// place where that code jumps through a pointer: a function there that
    /// takes a stack argument of the call takes the register too.
    pub used: u32,
    /// Code reached from a call reads the register, or has it in place at a
    /// jump through a pointer, only after calls that are all shown to leave
    /// it alone.
    pub late: u32,
    /// A call destroys the register, as a compiler that sees the callee
    /// reckons it (`register_flow::written`): bit N for the Nth integer
    /// argument register, bit `8 + N` for XMM N of the first eight.
    pub destroyed: u32,
    /// The function has code its analysis did not find, or leads to a place
    /// not known ([`BodyReads::unfollowed`]), itself or where it jumps in
    /// tail position: a register nothing found reads may be read all the
    /// same (the XMM registers, which the masks do not speak of).
    pub unfollowed: bool,
    /// The function's own text names the entry value of the register in a
    /// call's argument list, or of XMM N (bit `8 + N`) in a join
    /// ([`BodyReads::listed`]): whether or not anything takes it there, it
    /// is among the parameters of its header.
    pub listed: u32,
    /// System V: the XMM registers the function, or one it hands them on to,
    /// reads above their low 32 bits ([`BodyReads::pairs`]).
    pub pairs: u8,
    /// System V: RDX is not in `unread` only because it may still hold what
    /// the caller left there when the function returns, where the high half
    /// of a result may be: no code of the function takes it. A caller that
    /// reads RDX afterwards reads its own value.
    pub high_result: bool,
}

/// [`ArgumentUses::destroyed`] of the registers `written`.
pub fn destroyed_arguments(written: Registers, convention: CallConvention) -> u32 {
    let integers = argument_registers(convention)
        .iter()
        .enumerate()
        .filter(|(_, name)| {
            super::register_flow::number(name).is_some_and(|number| written & (1 << number) != 0)
        })
        .fold(0, |mask, (index, _)| mask | 1 << index);
    integers | (written >> 16 & 0xff) << 8
}

/// The [`ArgumentUses`] of the function at `entry`: what its own body and
/// any function it may pass the registers to do with them
/// ([`RegisterUses`], an upper bound of what is read). A destination
/// without a body, one past the depth or the body budget, and a register
/// passed around a chain of calls in another register's place count as
/// reads that are not known, so each bit is a proof. `destroys` says whether
/// a call of the function at an address is shown to destroy a register
/// (`register_flow::written`): without that a value is still there after it.
/// `keeps` says whether a call is shown to leave it alone
/// (`register_flow::left_alone`).
pub fn resolve_argument_uses(
    entry: u64,
    mut body: impl FnMut(u64) -> Option<BodyReads>,
    mut destroys: impl FnMut(u64, u8) -> bool,
    mut keeps: impl FnMut(u64, u8) -> bool,
) -> ArgumentUses {
    let mut budget = MAX_BODIES;
    let mut limited = |address: u64| {
        budget = budget.checked_sub(1)?;
        body(address)?.uses
    };
    /// The registers of `wanted` the function at `entry` may use, those it
    /// reads, those left in place at a jump through a pointer, and those
    /// it reads after calls that keep them.
    fn visit(
        entry: u64,
        wanted: u32,
        chain: &mut Vec<u64>,
        body: &mut dyn FnMut(u64) -> Option<RegisterUses>,
        destroys: &mut dyn FnMut(u64, u8) -> bool,
        keeps: &mut dyn FnMut(u64, u8) -> bool,
    ) -> [u32; 4] {
        if chain.len() >= MAX_RESULT_DEPTH {
            return [wanted, 0, 0, 0];
        }
        let Some(uses) = body(entry) else {
            return [wanted, 0, 0, 0];
        };
        let mut maybe = uses.used & wanted;
        let mut read = uses.read & wanted;
        let mut left = uses.left & wanted;
        let mut kept = 0;
        // What a call that may leave the register alone comes before: a
        // proof that the register is read only where the call is shown to
        // leave it alone.
        let conditions = |way: u128| {
            uses.late
                .conditions
                .iter()
                .enumerate()
                .filter(move |(number, _)| way & (1 << number) != 0)
                .map(|(_, &condition)| condition)
        };
        // Destination, from, to, a jump, and whether the register is known
        // to hold the value there: `None` before any call.
        let mut passed: Vec<(u64, u32, u32, bool, Option<bool>)> = uses
            .passed
            .iter()
            .map(|&(destination, from, to, jump)| (destination, from, to, jump, None))
            .collect();
        for &(from, what, way) in &uses.late.facts {
            if from & wanted == 0
                || from & maybe != 0 && from & (read | kept) != 0
                || conditions(way).any(|(callee, register)| destroys(callee, register))
            {
                continue;
            }
            let sure = conditions(way).all(|(callee, register)| keeps(callee, register));
            match what {
                Late::Used | Late::Returned | Late::Through(..) => {
                    maybe |= from;
                    if sure {
                        kept |= from;
                    }
                }
                Late::Passed(destination, to) => {
                    passed.push((destination, from, to, false, Some(sure)));
                }
            }
        }
        chain.push(entry);
        for (destination, from, to, jump, late) in passed {
            if from & wanted == 0
                || from & read != 0
                || (late.is_some()
                    && from & maybe != 0
                    && (late == Some(false) || from & kept != 0))
            {
                continue;
            }
            // Passed to itself in its own place, a register is read there
            // only where it is read here.
            if destination == entry && from == to {
                continue;
            }
            if chain.contains(&destination) {
                maybe |= from;
                continue;
            }
            let [there, reads, leaves, lates] =
                visit(destination, to, chain, body, destroys, keeps);
            if there != 0 {
                maybe |= from;
            }
            if reads != 0 && late.is_none() {
                read |= from;
            }
            if lates != 0 && late.is_none() || (reads | lates) != 0 && late == Some(true) {
                kept |= from;
            }
            if leaves != 0 && jump {
                left |= from;
            }
        }
        chain.pop();
        [maybe, read, left, kept]
    }
    let [maybe, read, left, kept] = visit(
        entry,
        u32::MAX,
        &mut Vec::new(),
        &mut limited,
        &mut destroys,
        &mut keeps,
    );
    ArgumentUses {
        unread: !maybe & 0xff,
        used: (read | left) & 0xff,
        late: kept & 0xff,
        destroyed: 0,
        unfollowed: false,
        listed: 0,
        pairs: 0,
        high_result: false,
    }
}

/// [`ArgumentUses::unfollowed`] of the function at `entry`. A function
/// without a body, and more tail jumps than the body budget, count as not
/// followed.
pub fn resolve_unfollowed(entry: u64, mut body: impl FnMut(u64) -> Option<BodyReads>) -> bool {
    let mut seen = vec![entry];
    let mut at = 0;
    while at < seen.len() {
        if seen.len() > MAX_BODIES {
            return true;
        }
        let Some(reads) = body(seen[at]) else {
            return true;
        };
        if reads.unfollowed {
            return true;
        }
        for &next in &reads.stack_forwarded {
            if !seen.contains(&next) {
                seen.push(next);
            }
        }
        at += 1;
    }
    false
}

/// A call target that is no code of the image's own ([`resolve_float_results`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Import {
    /// An import, a PLT entry or an import's stub: no compiler sees into
    /// it, so it leaves what the convention says, and uses every result
    /// register.
    Convention,
    /// An import of a stack probe under one of its documented names
    /// ([`is_stack_probe`]): the compiler emits the call itself and relies
    /// on its contract, which preserves every register but R10 and R11
    /// (and RAX for some), wherever the probe is linked from.
    StackProbe,
}

/// The names under which compilers call a stack probe whose contract
/// preserves the XMM registers: MSVC's and clang-cl's `__chkstk` (also
/// exported by ntdll.dll and ntoskrnl.exe) and `_alloca_probe` forms, and
/// MinGW's `___chkstk_ms`. An import name may carry a `__imp_` prefix or a
/// `module!` qualifier.
pub fn is_stack_probe(name: &str) -> bool {
    let name = name.rsplit('!').next().unwrap_or(name);
    let name = name.strip_prefix("__imp_").unwrap_or(name);
    matches!(
        name,
        "__chkstk"
            | "_chkstk"
            | "__chkstk_ms"
            | "___chkstk_ms"
            | "__alloca_probe"
            | "_alloca_probe"
            | "_alloca_probe_8"
            | "_alloca_probe_16"
    )
}

/// Functions [`FloatResults::some_lane`] looks at: the one asked about and
/// those whose results it hands on.
const MAX_HANDED_ON: usize = 8;

/// What the function at `entry` leaves in XMM0 and XMM1 where it returns,
/// from [`BodyReads::results`], as a compiler that sees its code reckons
/// it. A compiler keeps its own value in a call-clobbered register across
/// a call only when the callee does not use the register at all (GCC's
/// `-fipa-ra`: "registers not used by any called function"; LLVM's IPRA
/// likewise; MSVC and clang rely on it only for the stack probe). So a
/// register is written (after a call it holds the callee's result) when
/// the function writes it anywhere, calls through a pointer, or calls or
/// jumps to a function that writes it or that `import` says reaches an
/// import, which no compiler sees into (a stack probe's import keeps it). It is kept (after a call it holds
/// the caller's value) when the function writes it nowhere, every path
/// that returns leaves the entry value or what a callee that keeps it
/// left, and every function it calls keeps it. Otherwise it is unknown: an
/// instruction of unknown effect, code not found, a callee without an
/// answer, beyond [`MAX_RESULT_DEPTH`] steps or [`MAX_BODIES`] bodies. `None`
/// when `entry` has no answer.
pub fn resolve_float_results(
    entry: u64,
    mut body: impl FnMut(u64) -> Option<BodyReads>,
    import: impl Fn(u64) -> Option<Import>,
) -> Option<FloatResults> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Fact {
        Written,
        Kept,
        NoReturn,
        Unknown,
    }
    let mut budget = MAX_BODIES;
    let mut limited = |address: u64| {
        budget = budget.checked_sub(1)?;
        body(address)
    };
    fn visit(
        entry: u64,
        register: usize,
        chain: &mut Vec<u64>,
        body: &mut dyn FnMut(u64) -> Option<BodyReads>,
        import: &dyn Fn(u64) -> Option<Import>,
    ) -> Option<Fact> {
        let paths = body(entry)?.results?[register].clone();
        // The function uses the register: it writes it itself, or calls
        // through a pointer, somewhere.
        if paths.writes || paths.written {
            return Some(Fact::Written);
        }
        let mut unknown = paths.unknown;
        let mut kept = paths.entry;
        // A call or jump through an import slot: the import's name says
        // what it leaves (a stack probe keeps the register); any other
        // slot's is the convention's.
        for &slot in &paths.slots {
            if !matches!(import(slot), Some(Import::StackProbe)) {
                return Some(Fact::Written);
            }
            kept |= paths.via.contains(&slot);
        }
        // Every function it calls or jumps to: one that uses the register
        // makes it use the register; where none does, what a path holds
        // after such a call is what it held before, the entry value.
        let mut others: Vec<u64> = paths
            .via
            .iter()
            .copied()
            .filter(|address| !paths.slots.contains(address))
            .collect();
        for &callee in &paths.callees {
            if !others.contains(&callee) {
                others.push(callee);
            }
        }
        for destination in others {
            match import(destination) {
                Some(Import::Convention) => return Some(Fact::Written),
                Some(Import::StackProbe) => {
                    kept |= paths.via.contains(&destination);
                    continue;
                }
                None => {}
            }
            // A path back into a function being resolved: it uses the
            // register only if another of its paths does.
            if chain.contains(&destination) || destination == entry {
                kept |= paths.via.contains(&destination);
                continue;
            }
            if chain.len() >= MAX_RESULT_DEPTH {
                unknown = true;
                continue;
            }
            chain.push(entry);
            let fact = visit(destination, register, chain, body, import);
            chain.pop();
            match fact {
                Some(Fact::Written) => return Some(Fact::Written),
                Some(Fact::Kept) => kept |= paths.via.contains(&destination),
                Some(Fact::NoReturn) => {}
                Some(Fact::Unknown) | None => unknown = true,
            }
        }
        Some(if unknown {
            Fact::Unknown
        } else if kept {
            Fact::Kept
        } else {
            Fact::NoReturn
        })
    }
    let mut results = FloatResults::default();
    let mut answered = false;
    for register in 0..2 {
        let Some(fact) = visit(entry, register, &mut Vec::new(), &mut limited, &import) else {
            continue;
        };
        answered = true;
        match fact {
            Fact::Written => results.written |= 1 << register,
            Fact::Kept => results.kept |= 1 << register,
            Fact::NoReturn | Fact::Unknown => {}
        }
    }
    if results.written & 1 != 0 {
        results.lane = (limited(entry))
            .and_then(|body| body.results)
            .and_then(|[xmm0, _]| xmm0.lane);
        let (mut seen, mut next) = (Vec::new(), vec![entry]);
        let mut found = Vec::new();
        while let Some(address) = next.pop().filter(|_| seen.len() < MAX_HANDED_ON) {
            if seen.contains(&address) {
                continue;
            }
            seen.push(address);
            if let Some([xmm0, _]) = limited(address).and_then(|body| body.results) {
                found.extend(xmm0.some_lane);
                next.extend(xmm0.via);
            }
        }
        results.some_lane =
            (found.first().copied()).filter(|first| found.iter().all(|lane| lane == first));
    }
    answered.then_some(results)
}

/// What the function at `entry` reads of its arguments, with the functions
/// it hands them on to: the registers as [`resolve_reads`] gives them, the
/// stack slots as [`resolve_stack_reads`] does, and whether the bodies of all
/// those functions were asked and had an answer. Where one had none, or lies
/// further away than `depth` steps or past [`MAX_BODIES`] bodies, the reads
/// are a lower bound. `None` when `entry` itself has no answer.
pub(crate) fn resolve_all_reads(
    entry: u64,
    depth: usize,
    mut body: impl FnMut(u64) -> Option<BodyReads>,
) -> Option<(u32, u32, bool)> {
    let mut bodies = std::collections::BTreeMap::from([(entry, body(entry)?)]);
    let mut asked = BTreeSet::from([entry]);
    let mut all = true;
    let mut level = vec![entry];
    for step in 0.. {
        let next: BTreeSet<u64> = level
            .iter()
            .filter_map(|at| bodies.get(at))
            .flat_map(BodyReads::handed_to)
            .filter(|destination| !asked.contains(destination))
            .collect();
        if next.is_empty() {
            break;
        }
        if step == depth || asked.len() + next.len() > MAX_BODIES {
            all = false;
            break;
        }
        asked.extend(&next);
        level.clear();
        for destination in next {
            match body(destination) {
                Some(found) => {
                    bodies.insert(destination, found);
                    level.push(destination);
                }
                None => all = false,
            }
        }
    }
    // The least registers and slots that agree with every body: a function
    // that hands an argument round to itself does not read it by that.
    let mut found: HashMap<u64, (u32, u32)> = bodies.keys().map(|&at| (at, (0, 0))).collect();
    loop {
        let mut changed = false;
        for (at, reads) in &bodies {
            let registers = reads.resolve_with(
                |destination| found.get(&destination).map(|known| known.0),
                |destination| {
                    bodies.get(&destination).and_then(|callee| {
                        (callee.stack_forwarded.is_empty() && !callee.unknown_exit)
                            .then_some(callee.stack)
                    })
                },
            );
            let slots = reads
                .stack_forwarded
                .iter()
                .filter_map(|destination| found.get(destination))
                .fold(reads.stack, |slots, known| {
                    slots | known.1 & !reads.stack_stored
                });
            if found.insert(*at, (registers, slots)) != Some((registers, slots)) {
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let (registers, slots) = found[&entry];
    Some((registers, slots, all))
}

/// Whether code that was not read may take one of the argument registers
/// `registers` (or, with `stack`, a stack argument) from the caller of the
/// function at `entry`, or code that was read takes one of them. False only where every
/// way out of the function, and of every function it jumps to, is a return,
/// an end that does not come back or a jump to a function whose code `body`
/// has whole, and no call on the way can hand one of the registers to
/// anything else ([`BodyReads::handed_on`]); or, without `stack`, a jump
/// through a pointer that finds none of the registers' values anywhere. `slot` answers for the function
/// a fixed slot points to, `None` where that is not known. `body` is asked at most
/// [`MAX_BODIES`] times, at most `depth` steps away; what lies further is
/// not read.
pub(crate) fn unread_may_take(
    entry: u64,
    (registers, stack): (u32, bool),
    depth: usize,
    mut body: impl FnMut(u64) -> Option<BodyReads>,
    slot: impl Fn(u64) -> Option<Bound>,
) -> bool {
    let mut bodies: HashMap<u64, (BodyReads, u32)> = HashMap::new();
    let mut work = std::collections::VecDeque::from([(entry, registers, 0)]);
    while let Some((at, registers, step)) = work.pop_front() {
        let new = match bodies.get_mut(&at) {
            Some((_, known)) if registers & !*known == 0 => continue,
            Some((_, known)) => {
                let new = registers & !*known;
                *known |= new;
                new
            }
            None => {
                if step > depth || bodies.len() == MAX_BODIES {
                    return true;
                }
                let Some(reads) = body(at) else {
                    return true;
                };
                if reads.handed_on.open {
                    return true;
                }
                for &to in &reads.handed_on.jumps {
                    match to {
                        Destination::Function(to) => work.push_back((to, 0, step + 1)),
                        Destination::Slot(at) => match slot(at) {
                            Some(Bound::Function(to)) => work.push_back((to, 0, step + 1)),
                            Some(Bound::Takes(_)) => {}
                            None if stack => return true,
                            None => {}
                        },
                        Destination::Unknown if stack => return true,
                        Destination::Unknown => {}
                    }
                }
                bodies.insert(at, (reads, registers));
                registers
            }
        };
        let reads = &bodies[&at].0;
        if (reads.direct | reads.handed_on.read) & new != 0 {
            return true;
        }
        for &(to, from, bit) in &reads.handed_on.registers {
            if from & new == 0 {
                continue;
            }
            match to {
                Destination::Function(to) => work.push_back((to, bit, step + 1)),
                Destination::Slot(at) => match slot(at) {
                    Some(Bound::Function(to)) => work.push_back((to, bit, step + 1)),
                    Some(Bound::Takes(taken)) if taken & bit == 0 => {}
                    _ => return true,
                },
                Destination::Unknown => return true,
            }
        }
    }
    false
}

/// Whether the function at `entry` may take an argument from position `first`
/// on, under Microsoft x64: its code, or that of a function it hands one on to,
/// reads its register or stack slot before anything is written there, or is not
/// known. A function called or jumped to on the way may be answered for by its
/// prototype, `stated`: how many arguments it takes. A jump through a pointer
/// with the register as it came hands it to nobody knows whom. What a call
/// leaves in an argument register is no argument of the caller's any more.
///
/// [`unread_may_take`] asks more: that nothing can see what is there at all.
pub(crate) fn takes_past(
    entry: u64,
    first: usize,
    body: impl Fn(u64) -> Option<BodyReads>,
    stated: &dyn Fn(u64) -> Option<usize>,
) -> bool {
    const REGISTERS: usize = 4;
    let both = |mask: u32| mask | mask << FLOAT_READS_SHIFT;
    let registers = (first..REGISTERS).fold(0u32, |mask, at| mask | 1 << at);
    // Slot `k` is the argument at position `4 + k`.
    let slots = u32::MAX
        .checked_shl(first.saturating_sub(REGISTERS) as u32)
        .unwrap_or(0);
    let mut seen: HashMap<u64, (u32, u32)> = HashMap::new();
    let mut work = vec![(entry, registers, slots)];
    while let Some((at, registers, slots)) = work.pop() {
        let known = seen.get(&at).copied().unwrap_or((0, 0));
        if registers & !known.0 == 0 && slots & !known.1 == 0 && seen.contains_key(&at) {
            continue;
        }
        if !seen.contains_key(&at) && seen.len() == MAX_BODIES {
            return true;
        }
        let (registers, slots) = (registers | known.0, slots | known.1);
        seen.insert(at, (registers, slots));
        let Some(reads) = body(at) else {
            return true;
        };
        if reads.direct & both(registers) != 0
            || reads.stack & slots != 0
            || reads.variadic_registers != 0
            || reads.variadic_saves != 0
            || reads.handed_unknown & registers != 0
            || reads.stack_handed.iter().any(|&(_, bit, _)| bit & registers != 0)
            // The destination may load a stack argument, where the function
            // has some of its own.
            || reads.unknown_exit && first >= REGISTERS
        {
            return true;
        }
        let handed = (reads.forwarded.iter().map(|&(to, bits)| (to, bits, bits)))
            .chain(reads.moved.iter().copied());
        for (to, from, bits) in handed {
            for index in 0..REGISTERS {
                let bit = 1u32 << index;
                // The register of the entry value goes in that of `bits`:
                // where the two are masks, each in its own.
                let taken = if from == bits {
                    from & both(bit & registers) != 0
                } else {
                    bits & both(bit) != 0 && from & both(registers) != 0
                };
                if taken && stated(to).is_none_or(|count| index < count) {
                    work.push((to, bit, 0));
                }
            }
        }
        // A function that takes stack arguments finds this one's there.
        for &to in &reads.stack_forwarded {
            if stated(to).is_none_or(|count| count > REGISTERS) {
                work.push((to, 0, !reads.stack_stored));
            }
        }
    }
    false
}

/// What a fixed slot points to, for [`unread_may_take`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bound {
    /// A function of the image.
    Function(u64),
    /// Another image's, which by its declaration takes at most these
    /// argument registers and nothing on the stack.
    Takes(u32),
}

/// The import the loader binds to `slot`, where its declaration is known: a
/// row of the library prototype database, for a function proven to be the
/// system library's own ([`Image::system_import`]), or the parameters its
/// Itanium C++ symbol encodes. None for a variadic one.
pub(crate) fn declared_import(
    image: &Image,
    slot: u64,
    convention: CallConvention,
) -> Option<Bound> {
    use super::{callees, protos};
    let format = image.info.format.as_str();
    let registers = argument_registers(convention).len();
    let known = image.system_import(slot).and_then(|(library, name)| {
        let found = protos::lookup(protos::Family::for_format(format)?, Some(library), name)?;
        (found.name.stack_bytes_agree != Some(false))
            .then(|| callees::convert(found.prototype, format, &image.info.architecture))?
    });
    let parameters = match known {
        Some(known) if known.variadic => return None,
        Some(known) => usize::from(known.parameters),
        None if convention == CallConvention::SysvAmd64 => {
            let name = image.import_slots().get(&slot)?.name.as_ref()?.0.as_str();
            let symbol = name.split_once('@').map_or(name, |(base, _)| base);
            let shape = crate::classes::demangle::itanium_call_shape(symbol)?;
            if shape.variadic {
                return None;
            }
            // Whatever the symbol leaves open may be there.
            shape.parameters
                + usize::from(shape.this != Some(false))
                + usize::from(shape.hidden_result != Some(false))
                + usize::from(shape.in_charge)
                + usize::from(shape.vtt != Some(false))
        }
        None => return None,
    };
    (parameters <= registers).then(|| Bound::Takes((1 << parameters) - 1))
}

/// The stack parameter slots the function at `entry` reads: those its
/// body loads and never stores, and those each function it jumps to in
/// tail position reads (followed [`MAX_DEPTH`] steps), less the slots the
/// body stores. `None` when `entry` itself has no answer; a destination
/// without one adds nothing (a lower bound, as for registers). At most
/// [`MAX_BODIES`] bodies are asked.
pub fn resolve_stack_reads(
    entry: u64,
    mut body: impl FnMut(u64) -> Option<BodyReads>,
) -> Option<u32> {
    let mut budget = MAX_BODIES;
    let mut limited = |address: u64| {
        budget = budget.checked_sub(1)?;
        body(address)
    };
    fn visit(
        entry: u64,
        chain: &mut Vec<u64>,
        body: &mut dyn FnMut(u64) -> Option<BodyReads>,
    ) -> Option<u32> {
        let reads = body(entry)?;
        let mut mask = reads.stack;
        if chain.len() >= MAX_DEPTH {
            return Some(mask);
        }
        chain.push(entry);
        for &destination in &reads.stack_forwarded {
            if chain.contains(&destination) {
                continue;
            }
            if let Some(read) = visit(destination, chain, body) {
                mask |= read & !reads.stack_stored;
            }
        }
        chain.pop();
        Some(mask)
    }
    visit(entry, &mut Vec::new(), &mut limited)
}

/// The stack parameter slots the function at `entry` may load more than
/// the low 32 bits of ([`BodyReads::stack_wide`]), and those each function
/// it jumps to in tail position may (followed [`MAX_DEPTH`] steps), less
/// the slots the body stores. Every slot the body does not store where it
/// has an exit to a destination it does not know, or where a function it
/// jumps to has no answer or lies past the depth: an upper bound, unlike
/// the reads. `None` when `entry` itself has no answer. At most
/// [`MAX_BODIES`] bodies are asked for each width.
///
/// Packed as [`pack_stack_widths`]: the slots past the low 32 bits in bits
/// 0 to 31, and, from bit 32 and bit 48, the slots known to be loaded
/// within their low 16 and low 8 bits ([`BodyReads::stack_wide_narrow`]
/// inverted), so that an answer that knows only the 32-bit mask says no
/// narrower slot is known. From bit 16, the slots `entry` itself computes
/// with as a `float` ([`BodyReads::stack_single`]).
///
/// A slot with both its bits from bit 0 and from bit 16 set is past the low
/// 32 bits only as that upper bound: every load seen, of `entry` and of the
/// functions it jumps to, stays within them, and its bits from bit 32 and
/// bit 48 say so of the low 16 and 8 bits ([`stack_slot_seen_within`]).
pub fn resolve_stack_widths(
    entry: u64,
    mut body: impl FnMut(u64) -> Option<BodyReads>,
) -> Option<u64> {
    const ALL: u32 = (1 << MAX_STACK_ARGUMENTS) - 1;
    // With `seen`, what is not known adds nothing: a lower bound.
    fn visit(
        entry: u64,
        seen: bool,
        pick: fn(&BodyReads) -> u32,
        chain: &mut Vec<u64>,
        body: &mut dyn FnMut(u64) -> Option<BodyReads>,
    ) -> Option<u32> {
        let reads = body(entry)?;
        let own = ALL & !reads.stack_stored;
        let unknown = if seen { 0 } else { own };
        if reads.unknown_exit && !seen {
            return Some(own | pick(&reads));
        }
        let mut mask = pick(&reads);
        if reads.stack_forwarded.is_empty() {
            return Some(mask);
        }
        if chain.len() >= MAX_DEPTH {
            return Some(unknown | mask);
        }
        chain.push(entry);
        for &destination in &reads.stack_forwarded {
            if chain.contains(&destination) {
                continue;
            }
            mask |= visit(destination, seen, pick, chain, body).unwrap_or(unknown) & own;
        }
        chain.pop();
        Some(mask)
    }
    let mut resolve = |seen: bool, pick: fn(&BodyReads) -> u32| {
        let mut budget = MAX_BODIES;
        let mut limited = |address: u64| {
            budget = budget.checked_sub(1)?;
            body(address)
        };
        visit(entry, seen, pick, &mut Vec::new(), &mut limited)
    };
    let past_32: fn(&BodyReads) -> u32 = |reads| reads.stack_wide;
    let past_16: fn(&BodyReads) -> u32 = |reads| reads.stack_wide_narrow[1];
    let past_8: fn(&BodyReads) -> u32 = |reads| reads.stack_wide_narrow[0];
    let wide = resolve(false, past_32)?;
    let mut wide16 = resolve(false, past_16).unwrap_or(ALL);
    let mut wide8 = resolve(false, past_8).unwrap_or(ALL);
    // Slots past the low 32 bits only for what is not known.
    let bound = wide & ALL & !resolve(true, past_32).unwrap_or(ALL);
    if bound != 0 {
        wide16 = wide16 & !bound | resolve(true, past_16).unwrap_or(ALL) & bound;
        wide8 = wide8 & !bound | resolve(true, past_8).unwrap_or(ALL) & bound;
    }
    let single = body(entry).map_or(0, |reads| reads.stack_single & ALL & !wide);
    Some(pack_stack_widths(wide, wide16, wide8) | u64::from(single | bound) << 16)
}

/// An answer of [`resolve_stack_widths`] from the slots loaded past their
/// low 32, 16 and 8 bits.
pub fn pack_stack_widths(wide32: u32, wide16: u32, wide8: u32) -> u64 {
    const ALL: u32 = (1 << MAX_STACK_ARGUMENTS) - 1;
    u64::from(wide32) | u64::from(!wide16 & ALL) << 32 | u64::from(!wide8 & ALL) << 48
}

/// Whether an answer of [`resolve_stack_widths`] says every load of stack
/// parameter `slot` reads only within its low `bits` (8, 16 or 32) bits.
pub fn stack_slot_within(widths: u64, slot: usize, bits: u32) -> bool {
    slot < MAX_STACK_ARGUMENTS
        && widths & (1 << slot) == 0
        && match bits {
            32 => true,
            16 => widths >> 32 & (1 << slot) != 0,
            8 => widths >> 48 & (1 << slot) != 0,
            _ => false,
        }
}

/// Whether an answer of [`resolve_stack_widths`] says that a load of stack
/// parameter `slot` past its low `bits` (8, 16 or 32) bits is possible only
/// in code that is not known, and every load seen stays within them.
pub fn stack_slot_seen_within(widths: u64, slot: usize, bits: u32) -> bool {
    let only_bound = 1 | 1 << 16;
    slot < MAX_STACK_ARGUMENTS
        && widths >> slot & only_bound == only_bound
        && stack_slot_within(widths & !(1 << slot), slot, bits)
}

/// Whether an answer of [`resolve_stack_widths`] says the function computes
/// with stack parameter `slot` as a `float`.
pub fn stack_slot_single(widths: u64, slot: usize) -> bool {
    slot < MAX_STACK_ARGUMENTS && widths >> slot & (1 | 1 << 16) == 1 << 16
}

/// Whether the function at `entry`, or one it jumps to in tail position
/// (followed [`MAX_DEPTH`] steps, as for [`resolve_stack_reads`]), has an
/// exit to a destination it does not know ([`BodyReads::unknown_exit`]).
/// A function without an answer has none. At most [`MAX_BODIES`] bodies
/// are asked.
pub fn resolve_unknown_exit(entry: u64, mut body: impl FnMut(u64) -> Option<BodyReads>) -> bool {
    let mut budget = MAX_BODIES;
    let mut limited = |address: u64| {
        budget = budget.checked_sub(1)?;
        body(address)
    };
    fn visit(
        entry: u64,
        chain: &mut Vec<u64>,
        body: &mut dyn FnMut(u64) -> Option<BodyReads>,
    ) -> bool {
        let Some(reads) = body(entry) else {
            return false;
        };
        if reads.unknown_exit {
            return true;
        }
        if chain.len() >= MAX_DEPTH {
            return false;
        }
        chain.push(entry);
        let found = reads
            .stack_forwarded
            .iter()
            .any(|&destination| !chain.contains(&destination) && visit(destination, chain, body));
        chain.pop();
        found
    }
    visit(entry, &mut Vec::new(), &mut limited)
}

/// The argument registers the function at `entry` hands on, still
/// holding their entry value, to a destination whose reads are not known:
/// through a jump to a pointer ([`BodyReads::handed_unknown`]), or a jump
/// in tail position to an address with no body (an import's entry), and
/// so through the functions it jumps to in tail position, at most
/// [`MAX_DEPTH`] deep and [`MAX_BODIES`] bodies in all. `None` when the
/// function at `entry` itself has no answer.
pub fn resolve_handed_unknown(
    entry: u64,
    mut body: impl FnMut(u64) -> Option<BodyReads>,
) -> Option<u32> {
    let mut budget = MAX_BODIES;
    let mut limited = |address: u64| {
        budget = budget.checked_sub(1)?;
        body(address)
    };
    fn visit(
        entry: u64,
        chain: &mut Vec<u64>,
        body: &mut dyn FnMut(u64) -> Option<BodyReads>,
    ) -> Option<u32> {
        let reads = body(entry)?;
        let mut mask = reads.handed_unknown;
        if chain.len() >= MAX_DEPTH {
            return Some(mask);
        }
        chain.push(entry);
        for &(destination, handed) in &reads.forwarded {
            if handed & !mask == 0
                || chain.contains(&destination)
                || !reads.stack_forwarded.contains(&destination)
            {
                continue;
            }
            mask |= handed & visit(destination, chain, body).unwrap_or(u32::MAX);
        }
        chain.pop();
        Some(mask)
    }
    visit(entry, &mut Vec::new(), &mut limited)
}

#[cfg(test)]
#[path = "callee_reads_tests.rs"]
mod tests;
