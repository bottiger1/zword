//! Floating-point results the pseudocode of a Microsoft x64 function does
//! not show.
//!
//! The native pipeline observes the integer return register at a return and
//! the integer argument registers at a call. It observes no XMM register
//! there, so a value a function leaves in XMM0 when it returns, or in XMM0
//! to XMM3 when it calls, is dead to the pipeline and absent from the text
//! unless something else the text shows reads it. A function whose text
//! leaves such a value out must not be reported complete.
//!
//! This pass works on the lifted IR alone. A definition of an XMM register
//! is *shown* when, before the register is overwritten on some path, an
//! instruction reads it and writes memory, a general register, a segment
//! base or the flags, or reads it into another XMM definition that is
//! shown. A call shows none of its XMM inputs. A definition of XMM0 to XMM3
//! that is not shown and reaches a call or a jump out of the function is
//! reported as a floating-point call argument; one of XMM0 that reaches a
//! return is reported as a floating-point return value. A call ends the
//! volatile registers XMM0 to XMM5: what they hold afterwards is the
//! callee's, and the text shows the call.
//!
//! Semantic row 74 renders such a value where it is needed: the builder
//! lists the register among a call's candidate arguments, or observes XMM0
//! at a return, at exactly the places [`sites`] gives, and call recovery
//! and the printer show it under the convention's positional rule (the
//! Nth argument is in the Nth integer register or in XMM N). [`discharge`]
//! then runs the analysis again with the places the text shows counted as
//! readers, and keeps the issue only for a value the text still leaves
//! out: an argument register the integer register of the same position
//! contends with, a value unknown on some path, a vector, a return that
//! also sets RAX for nothing else.
//!
//! A value that reaches a call in XMM0 to XMM3 is the argument of that
//! position when nothing read the register since it was written: the
//! function wrote it for the call. When an instruction did read it (into a
//! value that itself reaches the call), the register may equally hold a
//! temporary of that computation. [`Sites`] keeps the two apart, call
//! recovery shows the second kind only as an argument the callee may not
//! take, and only inside the argument list the first kind establishes;
//! otherwise it is shown where the value it fed is.
//!
//! Under System V ([`Abi::SystemV`]) the same analysis covers XMM0 to
//! XMM7, every XMM register is volatile, and call recovery lists the
//! floating-point arguments after the integer ones
//! (`calls::sysv_float_arguments`): there is no position to share.
//!
//! The rule errs toward reporting. It reports a value the function leaves
//! in such a register without the convention requiring one there (a dead
//! temporary). It does not report a value the text shows for another reason
//! (a result that is also stored to memory), and it treats a write to a
//! general register or the flags as shown although the pipeline may drop it
//! when nothing reads it.

use std::collections::{BTreeMap, BTreeSet};

use super::calls::{ArgPlace, CallTable};
use super::hir::{Function, Issue, IssueKind, MAX_ISSUES, Op, RetLoc, Terminator};
use crate::callee_effects::pointer_slot;
use crate::ir::{ControlTarget, Effect, FunctionIr, InstructionIr, LiftStatus};
use crate::ssa::{Variable, effect_variables};

/// XMM0 to XMM3: the floating-point argument registers. XMM0 also returns.
const ARGUMENTS: usize = 4;
/// XMM0 to XMM7: the floating-point argument registers of System V.
const MAX_ARGUMENTS: usize = 8;
/// Passes over the blocks before a fixed point is given up.
const MAX_PASSES: usize = 64;

/// The convention whose XMM registers the analysis follows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Abi {
    /// Microsoft x64: XMM0 to XMM3 pass arguments by position, XMM0 to
    /// XMM5 are volatile across a call.
    #[default]
    Microsoft,
    /// System V AMD64: XMM0 to XMM7 pass arguments, every XMM register is
    /// volatile across a call.
    SystemV,
}

impl Abi {
    /// How many XMM registers pass arguments.
    pub(crate) fn arguments(self) -> usize {
        match self {
            Self::Microsoft => ARGUMENTS,
            Self::SystemV => MAX_ARGUMENTS,
        }
    }

    /// The XMM registers a call leaves undefined.
    fn volatile(self) -> u16 {
        match self {
            Self::Microsoft => 0x3f,
            Self::SystemV => 0xffff,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    /// XMM roots read and written, and whether the instruction also writes
    /// state the text shows.
    Plain {
        reads: u16,
        writes: u16,
        shown: bool,
    },
    /// A call, with the XMM registers the text shows as its arguments.
    /// `kept`: those its callee is known to leave as they were.
    Call { shown: u16, kept: u16 },
    /// An instruction whose effect is unknown: nothing is said about it.
    Unknown,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Exit {
    Return,
    /// An unconditional jump out of the recovered blocks.
    Leave,
    Other,
}

fn xmm(variable: &Variable) -> Option<u16> {
    let Variable::Register { root } = variable else {
        return None;
    };
    xmm_number(root)
}

fn xmm_number(root: &str) -> Option<u16> {
    let index: u16 = root.strip_prefix("xmm")?.parse().ok()?;
    (index < 16).then_some(1 << index)
}

/// MXCSR is not shown state: an operation that only updates its status
/// flags shows nothing.
fn control_state(variable: &Variable) -> bool {
    matches!(variable, Variable::Register { root } if root == "mxcsr" || root == "mxcsr_status")
}

fn step(instruction: &InstructionIr, schema_version: u32, rendered: &Sites) -> Step {
    let (mut reads, mut writes, mut shown) = (0, 0, false);
    for effect in &instruction.effects {
        match effect {
            Effect::Call { .. } | Effect::AbiCall { .. } => {
                // What the callee leaves alone the caller still has.
                let kept = crate::callee_effects::kept_call(&instruction.effects).map_or(0, |_| {
                    crate::callee_effects::handed_back(&instruction.effects)
                        .filter_map(xmm_number)
                        .fold(0, |all, bit| all | bit)
                });
                return Step::Call {
                    shown: u16::from(rendered.shown(instruction.address)),
                    kept,
                };
            }
            Effect::Opaque { .. } => return Step::Unknown,
            Effect::BoundedOpaque { registers, .. } => {
                // The text shows `__opaque` and none of what it reads.
                for root in registers {
                    writes |= xmm(&Variable::Register { root: root.clone() }).unwrap_or(0);
                }
            }
            _ => {
                let Some((read, written)) = effect_variables(effect, schema_version) else {
                    return Step::Unknown;
                };
                reads |= read.iter().filter_map(xmm).fold(0, |all, bit| all | bit);
                for variable in &written {
                    match xmm(variable) {
                        Some(bit) => writes |= bit,
                        None => shown |= !control_state(variable),
                    }
                }
            }
        }
    }
    Step::Plain {
        reads,
        writes,
        shown,
    }
}

/// The registers whose current value something the text shows will read,
/// before the instruction, given those after it.
fn live_before(step: Step, after: u16, abi: Abi) -> u16 {
    match step {
        Step::Plain {
            reads,
            writes,
            shown,
        } => {
            let result_shown = shown || writes & after != 0;
            (after & !writes) | if result_shown { reads } else { 0 }
        }
        Step::Call { shown, kept } => (after & (!abi.volatile() | kept)) | shown,
        Step::Unknown => after,
    }
}

/// One place that needs a value the text does not show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Hidden {
    pub kind: IssueKind,
    /// The instruction that left the value (the earliest, where paths
    /// with different ones meet).
    pub definition: u64,
    /// The call, the jump out of the function or the return.
    pub site: u64,
    /// The XMM register's number, below `Abi::arguments`.
    pub register: u8,
    /// An instruction read the register between the one that left the
    /// value and the place: the value may be a temporary of a computation.
    pub read: bool,
}

/// The places of a function that need a floating-point value its text
/// would not show: what the builder observes there under semantic row 74.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sites {
    /// A call or a jump out of the function, by its address, with the
    /// XMM registers (bit N for XMM N, N below `Abi::arguments`) that
    /// hold such a value
    /// nothing has read since it was written: written for the call.
    pub arguments: BTreeMap<u64, u8>,
    /// The same for a value an instruction has read since: an argument or
    /// a temporary.
    pub spare: BTreeMap<u64, u8>,
    /// Microsoft x64: the registers of a call that hold one number loaded
    /// for it and copied between them ([`copied_numbers`]).
    pub copied: BTreeMap<u64, u8>,
    /// The return instructions XMM0 reaches with such a value.
    pub returns: BTreeSet<u64>,
    /// The prototype states a `float` or `double` result: XMM0 is observed at
    /// every return, also where no instruction names it.
    pub stated: bool,
    /// A direct call, by its address, with the result registers of the
    /// convention (XMM0, and XMM1 under System V) that hold what an earlier
    /// call left there, nothing having written them since: that call's
    /// result handed on, if it returned one there. The builder lists them
    /// among the call's candidate arguments as registers that may hold
    /// anything (`Arg::spare`); call recovery takes one only where the
    /// callee's own reads show it takes the register
    /// (`calls::callee_takes_float`). No issue is reported for them.
    pub results: BTreeMap<u64, u8>,
    /// System V: XMM0 is observed at every return whatever it holds, and
    /// a return shows what may be a floating-point result
    /// (`emit::returned_at`). A function may only be `void` where XMM0 is
    /// known to carry no result.
    pub sysv: bool,
    /// System V: no value XMM0 holds at a return is a certain result. A
    /// value that reaches a return also reaches a call or a jump out of
    /// the function in XMM0, where it may be an argument (`void f(T *p,
    /// float x) { if (p) p->g(x); }` leaves `x` in XMM0 at the return as
    /// well), or a value the function wrote to XMM0 reaches a return after
    /// something the text shows read it (a zero compared with and left
    /// there).
    pub shared: bool,
    /// System V: the function's result is proven to span two registers
    /// (`return_uses::result_pair`): every return also observes the
    /// second one (RDX or XMM1), so the text shows what it holds.
    pub pair: Option<super::return_uses::PairProof>,
    /// A call or a jump out of the function, by its address, with the
    /// integer argument registers of the convention (bit N for the Nth)
    /// that no path reaches it with a value written and not read since
    /// ([`read_integers`]).
    pub read_integers: BTreeMap<u64, u8>,
    /// The same with the registers that no path reaches it with a value
    /// written for that place alone: an instruction reads each value on
    /// some way from where it was written, not always the way to the call
    /// ([`read_elsewhere`]).
    pub read_elsewhere: BTreeMap<u64, u8>,
    /// The integer argument registers of [`Self::read_elsewhere`] that are
    /// left when a test against zero and a copy into another argument
    /// register do not count as reads: something else on some path has a use
    /// of its own for the value ([`read_for_more`]).
    pub read_for_more: BTreeMap<u64, u8>,
    /// The registers of [`Self::read_integers`] that hold a value written for
    /// that place alone after all, before calls that leave it alone
    /// ([`carried`]).
    pub carried: BTreeMap<u64, u8>,
    /// Microsoft x64: at a call or a jump out whose callee may hand its
    /// stack arguments on, what the calls since each argument register was
    /// last written may have done to it
    /// ([`super::register_flow::since_written`]).
    pub since_written: BTreeMap<u64, [[super::register_flow::Since; 2]; 4]>,
}

impl Sites {
    pub const NONE: Self = Self {
        arguments: BTreeMap::new(),
        spare: BTreeMap::new(),
        copied: BTreeMap::new(),
        results: BTreeMap::new(),
        returns: BTreeSet::new(),
        stated: false,
        sysv: false,
        shared: false,
        pair: None,
        read_integers: BTreeMap::new(),
        read_elsewhere: BTreeMap::new(),
        read_for_more: BTreeMap::new(),
        carried: BTreeMap::new(),
        since_written: BTreeMap::new(),
    };

    /// The XMM registers listed for the call or jump at `address`, of
    /// either kind.
    pub fn shown(&self, address: u64) -> u8 {
        self.arguments.get(&address).copied().unwrap_or(0)
            | self.spare.get(&address).copied().unwrap_or(0)
    }

    /// The XMM registers a call or jump at `address` may pass: those
    /// listed ([`Sites::shown`]) and, under System V, every one below the
    /// highest listed with nothing having read it since it was written.
    /// The convention assigns the registers in order, so each one below
    /// such an argument carries an argument too, whatever it holds (the
    /// function's own parameter, handed on, say).
    pub fn candidates(&self, address: u64) -> u8 {
        let shown = self.shown(address);
        let written = self.arguments.get(&address).copied().unwrap_or(0);
        if !self.sysv || written == 0 {
            return shown;
        }
        let below = (1u16 << (8 - written.leading_zeros())) - 1;
        shown | below as u8
    }

    fn insert(&mut self, hidden: &Hidden) {
        match hidden.kind {
            IssueKind::FloatReturnNotRendered => {
                self.returns.insert(hidden.site);
            }
            _ if hidden.read => *self.spare.entry(hidden.site).or_default() |= 1 << hidden.register,
            _ => *self.arguments.entry(hidden.site).or_default() |= 1 << hidden.register,
        }
    }
}

/// [`hidden`] by place. A register that some path brings to a call unread
/// and another read is listed as read.
pub(crate) fn sites(ir: &FunctionIr) -> Sites {
    sites_for(ir, Abi::Microsoft)
}

/// The addresses of the returns of `ir`.
pub(crate) fn returns_of(ir: &FunctionIr) -> impl Iterator<Item = u64> + '_ {
    ir.blocks
        .iter()
        .filter_map(|block| block.instructions.last())
        .filter(|last| {
            last.effects
                .iter()
                .any(|effect| matches!(effect, Effect::Return { .. }))
        })
        .map(|last| last.address)
}

/// [`sites`] under `abi`. Under System V the masks cover XMM0 to XMM7,
/// and XMM0 is observed at every return (`Sites::sysv`).
pub(crate) fn sites_for(ir: &FunctionIr, abi: Abi) -> Sites {
    let mut sites = Sites {
        sysv: abi == Abi::SystemV,
        ..Sites::default()
    };
    let all = hidden(ir, &Sites::NONE, abi);
    if abi == Abi::SystemV {
        let handed: BTreeSet<u64> = all
            .iter()
            .filter(|entry| {
                entry.kind == IssueKind::FloatCallArgumentNotRendered && entry.register == 0
            })
            .map(|entry| entry.definition)
            .collect();
        let unshown: BTreeSet<u64> = all
            .iter()
            .filter(|entry| entry.kind == IssueKind::FloatReturnNotRendered)
            .map(|entry| entry.site)
            .collect();
        sites.shared = all.iter().any(|entry| {
            entry.kind == IssueKind::FloatReturnNotRendered && handed.contains(&entry.definition)
        }) || !written_at_returns(ir).is_subset(&unshown);
    }
    // The function returns a value in XMM0 on every path, whatever the
    // register holds there.
    if abi == Abi::Microsoft && written_for_return(ir, abi, 0, &BTreeSet::new()).is_some() {
        sites.returns.extend(returns_of(ir));
    }
    for entry in all {
        sites.insert(&entry);
    }
    for (address, read) in &sites.spare {
        if let Some(unread) = sites.arguments.get_mut(address) {
            *unread &= !read;
        }
    }
    sites.arguments.retain(|_, mask| *mask != 0);
    if abi == Abi::Microsoft {
        list_below_arguments(ir, &mut sites);
        sites.copied = copied_numbers(ir);
    }
    let mut results = handed_results(ir, abi);
    for (address, mask) in &mut results {
        *mask &= !sites.shown(*address);
    }
    results.retain(|_, mask| *mask != 0);
    sites.results = results;
    sites
}

/// Microsoft x64: list the XMM registers below an argument written for a call
/// as ones that may pass their position's argument (`Sites::spare`), where
/// every path to the call wrote them since the last call and the integer
/// register of the position holds nothing written for this call alone. That
/// something the text shows also read the number, a compare or a store say,
/// tells no more than that it had another use: one of the two registers
/// passes the argument.
///
/// Below a number (`Sites::arguments`) that holds for every call. Below an
/// integer it holds only for a call through a register, `call [r8 + 0x80]`,
/// whose callee nothing here can tell; what the target is loaded from is no
/// argument for certain.
fn list_below_arguments(ir: &FunctionIr, sites: &mut Sites) {
    const ALL: u8 = (1 << ARGUMENTS) - 1;
    let read = read_integers_by(ir, Abi::Microsoft, false);
    let read_at_all = read_integers(ir, Abi::Microsoft);
    let targets = target_integers(ir);
    for (address, written) in written_numbers(ir) {
        let of = |found: &BTreeMap<u64, u8>| found.get(&address).copied().unwrap_or(0);
        // The positions below the last of `certain`.
        let below = |certain: u8| match certain.checked_ilog2() {
            Some(last) => (1_u8 << last) - 1,
            None => 0,
        };
        let numbers = of(&sites.arguments) & ALL;
        let mut more = below(numbers) & of(&read_at_all);
        if let Some(target) = targets.get(&address) {
            let read = of(&read) | target;
            more |= below(numbers | (ALL & !read)) & read;
        }
        more &= written & !numbers;
        if more != 0 {
            *sites.spare.entry(address).or_default() |= more;
        }
    }
}

/// Microsoft x64: the calls whose target is found through a register, and the
/// integer argument registers among those, `call [r8 + 0x80]`: what they hold
/// was written for that.
fn target_integers(ir: &FunctionIr) -> BTreeMap<u64, u8> {
    let registers = super::calls::argument_registers(crate::ir::CallConvention::MicrosoftX64);
    let bit = |variable: &Variable| match variable {
        Variable::Register { root } => {
            (registers.iter().position(|name| root == name)).map_or(0u8, |index| 1 << index)
        }
        _ => 0,
    };
    let mut found = BTreeMap::new();
    for instruction in ir.blocks.iter().flat_map(|block| &block.instructions) {
        for effect in &instruction.effects {
            let (Effect::Call { target } | Effect::AbiCall { target, .. }) = effect else {
                continue;
            };
            let target = Effect::Call {
                target: target.clone(),
            };
            if let Some((read, _)) = effect_variables(&target, ir.schema_version)
                && read.iter().any(|variable| *variable != Variable::Memory)
            {
                let read = read.iter().map(bit).fold(0, |mask, bit| mask | bit);
                found.insert(instruction.address, read);
            }
        }
    }
    found
}

/// At each call and each jump out of the blocks, the XMM argument registers
/// of Microsoft x64 that hold one number loaded in the block of the call and
/// copied from one of them to another, where no instruction did anything
/// else with it: `f(p, 1.0f, 1.0f)` loads one register and copies it to the
/// next. A number that is compared, stored or computed with was loaded for
/// that, and one loaded in an earlier block may have been for another call:
/// a copy then says nothing of the register it was loaded into.
fn copied_numbers(ir: &FunctionIr) -> BTreeMap<u64, u8> {
    const ALL: u16 = (1 << ARGUMENTS) - 1;
    let mut found = BTreeMap::new();
    for block in &ir.blocks {
        // The registers that hold each such number.
        let mut numbers: Vec<u16> = Vec::new();
        let several = |numbers: &[u16]| {
            numbers
                .iter()
                .filter(|held| held.count_ones() > 1)
                .fold(0, |all, held| all | held) as u8
        };
        for instruction in &block.instructions {
            let partly = instruction
                .effects
                .iter()
                .any(|effect| matches!(effect, Effect::BoundedOpaque { .. }));
            match step(instruction, ir.schema_version, &Sites::NONE) {
                Step::Plain { reads, writes, .. } if !partly => {
                    let copy = writes.count_ones() == 1
                        && writes & ALL != 0
                        && reads.count_ones() == 1
                        && copies(instruction);
                    if copy {
                        for held in &mut numbers {
                            if *held & reads != 0 {
                                *held |= writes;
                            } else {
                                *held &= !writes;
                            }
                        }
                        continue;
                    }
                    numbers.retain(|held| held & reads == 0);
                    for held in &mut numbers {
                        *held &= !writes;
                    }
                    if writes.count_ones() == 1
                        && writes & ALL != 0
                        && reads == 0
                        && !computes(instruction, ir.schema_version)
                    {
                        numbers.push(writes);
                    }
                }
                // A call, or a jump that may be one.
                _ => {
                    found.insert(instruction.address, several(&numbers));
                    numbers.clear();
                }
            }
        }
    }
    found.retain(|_, held| *held != 0);
    found
}

/// Whether the instruction does nothing but give a register the value of
/// another.
fn copies(instruction: &InstructionIr) -> bool {
    matches!(
        instruction.effects.as_slice(),
        [Effect::Write {
            value: crate::ir::Value::Read { location },
            ..
        }] if matches!(**location, crate::ir::Location::Register { .. })
    )
}

/// At each call and each jump out of the blocks, the XMM argument registers
/// of Microsoft x64 that every path to it wrote since the entry or the last
/// call. Empty when the analysis does not settle.
fn written_numbers(ir: &FunctionIr) -> BTreeMap<u64, u8> {
    const ALL: u16 = (1 << ARGUMENTS) - 1;
    let index: BTreeMap<u64, usize> = ir
        .blocks
        .iter()
        .enumerate()
        .map(|(position, block)| (block.start, position))
        .collect();
    let entry = entry_block(ir);
    // What every path wrote: shrinks to the fixed point.
    let mut written_in: Vec<Option<u16>> = vec![None; ir.blocks.len()];
    if let Some(first) = written_in.get_mut(entry) {
        *first = Some(0);
    }
    let mut found = BTreeMap::new();
    for _ in 0..MAX_PASSES {
        let mut changed = false;
        found.clear();
        for (position, block) in ir.blocks.iter().enumerate() {
            let Some(mut written) = written_in[position] else {
                continue;
            };
            for instruction in &block.instructions {
                match step(instruction, ir.schema_version, &Sites::NONE) {
                    Step::Plain { writes, .. } => written |= writes & ALL,
                    Step::Call { .. } => {
                        found.insert(instruction.address, written as u8);
                        written = 0;
                    }
                    Step::Unknown => written = 0,
                }
            }
            if let Some(last) = block.instructions.last() {
                found.entry(last.address).or_insert(written as u8);
            }
            for next in block
                .successors
                .iter()
                .filter_map(|start| index.get(start).copied())
            {
                let met = written_in[next].map_or(written, |before| before & written);
                if written_in[next] != Some(met) {
                    written_in[next] = Some(met);
                    changed = true;
                }
            }
        }
        if !changed {
            return found;
        }
    }
    BTreeMap::new()
}

/// [`Sites::read_integers`]: at each call and each jump out of the blocks,
/// the integer argument registers of `abi` that hold nothing written for
/// that place alone. On every path from the last write of such a register
/// an instruction read it (the base of a load, an operand, a compare), or
/// nothing wrote it since the entry or the last call. A read says no more
/// than that the value had another use: it may be an argument as well.
/// The register a call finds its target through (`call [rdx + 0x10]`) is
/// read there. The high half of a product (`mul`) is read with the low one:
/// the instruction writes RDX whether or not anything wants it.
/// Empty when the analysis does not settle.
pub(crate) fn read_integers(ir: &FunctionIr, abi: Abi) -> BTreeMap<u64, u8> {
    read_integers_by(ir, abi, true)
}

/// [`read_integers`], where a register read only to compute another argument
/// register from it (`lea r8d, [rdx+2]`) counts as read if `copies`: what was
/// wanted there alone would have been computed there.
fn read_integers_by(ir: &FunctionIr, abi: Abi, copies: bool) -> BTreeMap<u64, u8> {
    let registers = super::calls::argument_registers(match abi {
        Abi::Microsoft => crate::ir::CallConvention::MicrosoftX64,
        Abi::SystemV => crate::ir::CallConvention::SysvAmd64,
    });
    let bit = |variable: &Variable| {
        let Variable::Register { root } = variable else {
            return 0;
        };
        registers
            .iter()
            .position(|name| root == name)
            .map_or(0u8, |index| 1 << index)
    };
    let all = ((1u16 << registers.len()) - 1) as u8;
    let index: BTreeMap<u64, usize> = ir
        .blocks
        .iter()
        .enumerate()
        .map(|(position, block)| (block.start, position))
        .collect();
    // The registers some path reaches a place with a value written and not
    // read since: grows to the fixed point.
    let mut unread_in = vec![0u8; ir.blocks.len()];
    // The same for RDX with the high half of a product, until something
    // reads RDX or RAX.
    let mut half_in = vec![false; ir.blocks.len()];
    let third = registers
        .iter()
        .position(|&name| name == "rdx")
        .map_or(0u8, |index| 1 << index);
    let mut found = BTreeMap::new();
    let mut settled = false;
    for _ in 0..=MAX_PASSES {
        let report = settled;
        let mut changed = false;
        for (position, block) in ir.blocks.iter().enumerate() {
            let mut unread = unread_in[position];
            let mut half = half_in[position];
            for instruction in &block.instructions {
                let (mut reads, mut writes) = (0u8, 0u8);
                let mut low = false;
                let mut call = false;
                let mut unknown = false;
                let mut computes = !copies;
                for effect in &instruction.effects {
                    if matches!(effect, Effect::Call { .. } | Effect::AbiCall { .. }) {
                        call = true;
                    }
                    match effect_variables(effect, ir.schema_version) {
                        Some((read, written)) => {
                            computes &= !read.contains(&Variable::Memory)
                                && written.iter().all(|variable| bit(variable) != 0);
                            low |= read.iter().any(|variable| {
                                matches!(variable, Variable::Register { root } if root == "rax")
                            });
                            reads |= read.iter().map(bit).fold(0, |mask, bit| mask | bit);
                            writes |= written.iter().map(bit).fold(0, |mask, bit| mask | bit);
                        }
                        None => unknown = !call,
                    }
                }
                if computes && reads & writes == 0 {
                    reads = 0;
                }
                // A call's target is read before the call.
                if report {
                    let held = unread | if half { third } else { 0 };
                    let target = instruction
                        .effects
                        .iter()
                        .flat_map(|effect| target_reads(effect, ir.schema_version))
                        .fold(0, |mask, variable| mask | bit(&variable));
                    found.insert(instruction.address, all & (!held | target));
                }
                let product = is_product(instruction);
                half =
                    !call && (product || half && !low && !unknown && (reads | writes) & third == 0);
                if product {
                    writes &= !third;
                    unread &= !third;
                }
                unread = if call {
                    0
                } else if unknown {
                    // An unmodeled instruction may have written any.
                    all
                } else {
                    (unread & !reads) | writes
                };
            }
            for next in block
                .successors
                .iter()
                .filter_map(|start| index.get(start).copied())
            {
                let merged = unread_in[next] | unread;
                if merged != unread_in[next] || half && !half_in[next] {
                    unread_in[next] = merged;
                    half_in[next] |= half;
                    changed = true;
                }
            }
        }
        if report {
            break;
        }
        settled = !changed;
    }
    let places = call_places(ir);
    found.retain(|address, mask| *mask != 0 && places.contains(address));
    found
}

/// [`Sites::carried`]: at each call and each jump out of the blocks, the
/// integer argument registers of `abi` among those `spare` names for it that
/// every path reaches with a value written and not read since, where each
/// call on the way neither takes the register nor destroys it: `passes` gives
/// those registers for the call at an address (0 for one not known). No
/// earlier call wanted such a value, and a compiler that keeps one in a
/// register a call may destroy knows that callee and has a use for the value
/// after it. Empty when the analysis does not settle.
pub(crate) fn carried(
    ir: &FunctionIr,
    abi: Abi,
    spare: &BTreeMap<u64, u8>,
    passes: impl Fn(u64) -> u8,
) -> BTreeMap<u64, u8> {
    let registers = super::calls::argument_registers(match abi {
        Abi::Microsoft => crate::ir::CallConvention::MicrosoftX64,
        Abi::SystemV => crate::ir::CallConvention::SysvAmd64,
    });
    let bit = |variable: &Variable| {
        let Variable::Register { root } = variable else {
            return 0;
        };
        registers
            .iter()
            .position(|name| root == name)
            .map_or(0u8, |index| 1 << index)
    };
    let index: BTreeMap<u64, usize> = ir
        .blocks
        .iter()
        .enumerate()
        .map(|(position, block)| (block.start, position))
        .collect();
    // The registers every path seen so far reaches a block with such a value
    // in: shrinks to the fixed point.
    let mut made_in: Vec<Option<u8>> = ir
        .blocks
        .iter()
        .map(|block| (block.start == ir.entry).then_some(0))
        .collect();
    let mut found = BTreeMap::new();
    let mut settled = false;
    for _ in 0..=MAX_PASSES {
        let report = settled;
        let mut changed = false;
        for (position, block) in ir.blocks.iter().enumerate() {
            let Some(mut made) = made_in[position] else {
                continue;
            };
            for instruction in &block.instructions {
                let (mut reads, mut writes) = (0, 0);
                let (mut call, mut unknown) = (false, false);
                for effect in &instruction.effects {
                    call |= matches!(effect, Effect::Call { .. } | Effect::AbiCall { .. });
                    match effect_variables(effect, ir.schema_version) {
                        Some((read, written)) => {
                            reads |= read.iter().map(bit).fold(0, |mask, bit| mask | bit);
                            writes |= written.iter().map(bit).fold(0, |mask, bit| mask | bit);
                        }
                        None => unknown = true,
                    }
                }
                if report {
                    let target = instruction
                        .effects
                        .iter()
                        .flat_map(|effect| target_reads(effect, ir.schema_version))
                        .fold(0, |mask, variable| mask | bit(&variable));
                    let spare = spare.get(&instruction.address).copied().unwrap_or(0);
                    if made & spare & !target != 0 {
                        found.insert(instruction.address, made & spare & !target);
                    }
                }
                made = if call {
                    if made == 0 {
                        0
                    } else {
                        made & passes(instruction.address)
                    }
                } else if unknown || is_product(instruction) {
                    0
                } else {
                    made & !reads | writes
                };
            }
            for next in block
                .successors
                .iter()
                .filter_map(|start| index.get(start).copied())
            {
                let met = made_in[next].map_or(made, |before| before & made);
                if made_in[next] != Some(met) {
                    made_in[next] = Some(met);
                    changed = true;
                }
            }
        }
        if report {
            return found;
        }
        settled = !changed;
    }
    BTreeMap::new()
}

/// What a call or jump through a pointer reads to find where it goes.
fn target_reads(effect: &Effect, schema_version: u32) -> BTreeSet<Variable> {
    let target = match effect {
        Effect::Call { target } | Effect::AbiCall { target, .. } => Effect::Call {
            target: target.clone(),
        },
        Effect::Branch {
            condition: None, ..
        } => effect.clone(),
        _ => return BTreeSet::new(),
    };
    effect_variables(&target, schema_version).map_or(BTreeSet::new(), |(read, _)| read)
}

/// Whether an x86-64 instruction is `mul` or the one-operand `imul`, which
/// write a product to RDX and RAX.
fn is_product(instruction: &crate::ir::InstructionIr) -> bool {
    let Some(bytes) = crate::ir::decode_hex(&instruction.bytes) else {
        return false;
    };
    let code = match bytes.as_slice() {
        [0x40..=0x4f, code @ ..] => code,
        code => code,
    };
    matches!(code, [0xf7, form, ..] if matches!(form >> 3 & 7, 4 | 5))
}

/// Every call and every last instruction of a block.
fn call_places(ir: &FunctionIr) -> BTreeSet<u64> {
    let mut places: BTreeSet<u64> = BTreeSet::new();
    for block in &ir.blocks {
        for instruction in &block.instructions {
            if instruction
                .effects
                .iter()
                .any(|effect| matches!(effect, Effect::Call { .. } | Effect::AbiCall { .. }))
            {
                places.insert(instruction.address);
            }
        }
        if let Some(last) = block.instructions.last() {
            places.insert(last.address);
        }
    }
    places
}

/// [`Sites::read_elsewhere`]. Empty when the analysis does not settle.
pub(crate) fn read_elsewhere(ir: &FunctionIr, abi: Abi) -> BTreeMap<u64, u8> {
    read_elsewhere_by(ir, abi, false)
}

/// [`Sites::read_for_more`]. `if (p) o->grow(p, size); else o->make(size);`
/// tests one argument and moves the other into its new place: both are
/// arguments all the same. Empty when the analysis does not settle.
pub(crate) fn read_for_more(ir: &FunctionIr, abi: Abi) -> BTreeMap<u64, u8> {
    read_elsewhere_by(ir, abi, true)
}

/// Whether an instruction only tests a value against zero.
fn tests_for_zero(instruction: &crate::ir::InstructionIr) -> bool {
    let zero =
        |value: &crate::ir::Value| matches!(value, crate::ir::Value::Constant { value: 0, .. });
    !instruction.effects.is_empty()
        && instruction.effects.iter().all(|effect| {
            matches!(effect, Effect::Flags { left, right, .. }
                if left == right || zero(left) || zero(right))
        })
}

fn read_elsewhere_by(ir: &FunctionIr, abi: Abi, for_more: bool) -> BTreeMap<u64, u8> {
    /// What an instruction does with the argument registers.
    #[derive(Clone, Copy)]
    struct Step {
        address: u64,
        reads: u8,
        writes: u8,
        call: bool,
        unknown: bool,
    }
    let registers = super::calls::argument_registers(match abi {
        Abi::Microsoft => crate::ir::CallConvention::MicrosoftX64,
        Abi::SystemV => crate::ir::CallConvention::SysvAmd64,
    });
    let bit = |variable: &Variable| {
        let Variable::Register { root } = variable else {
            return 0;
        };
        registers
            .iter()
            .position(|name| root == name)
            .map_or(0u8, |index| 1 << index)
    };
    let all = ((1u16 << registers.len()) - 1) as u8;
    let index: BTreeMap<u64, usize> = ir
        .blocks
        .iter()
        .enumerate()
        .map(|(position, block)| (block.start, position))
        .collect();
    let steps: Vec<Vec<Step>> = ir
        .blocks
        .iter()
        .map(|block| {
            block
                .instructions
                .iter()
                .map(|instruction| {
                    let mut step = Step {
                        address: instruction.address,
                        reads: 0,
                        writes: 0,
                        call: false,
                        unknown: false,
                    };
                    // Whether it only puts registers into argument registers.
                    let mut copies = !instruction.effects.is_empty();
                    for effect in &instruction.effects {
                        step.call |= matches!(effect, Effect::Call { .. } | Effect::AbiCall { .. });
                        match effect_variables(effect, ir.schema_version) {
                            Some((read, written)) => {
                                step.reads |= read.iter().map(bit).fold(0, |mask, bit| mask | bit);
                                step.writes |=
                                    written.iter().map(bit).fold(0, |mask, bit| mask | bit);
                                copies &= !read.contains(&Variable::Memory)
                                    && !written.is_empty()
                                    && written.iter().all(|variable| bit(variable) != 0);
                            }
                            None => {
                                step.unknown = !step.call;
                                copies = false;
                            }
                        }
                    }
                    if for_more && (copies || tests_for_zero(instruction)) {
                        step.reads &= step.writes;
                    }
                    step
                })
                .collect()
        })
        .collect();
    let next: Vec<Vec<usize>> = ir
        .blocks
        .iter()
        .map(|block| {
            block
                .successors
                .iter()
                .filter_map(|start| index.get(start).copied())
                .collect()
        })
        .collect();
    // The registers an instruction reads on some way from a place, before a
    // call or another write.
    let above = |step: &Step, below: u8| {
        let after = if step.call || step.unknown {
            0
        } else {
            below & !step.writes
        };
        // What a call reads of them is what it is handed.
        if step.call { after } else { after | step.reads }
    };
    let mut wanted = vec![0u8; steps.len()];
    let mut settled = false;
    for _ in 0..=MAX_PASSES {
        let mut changed = false;
        for position in (0..steps.len()).rev() {
            let below = next[position]
                .iter()
                .fold(0, |mask, &next| mask | wanted[next]);
            let top = steps[position].iter().rev().fold(below, |b, s| above(s, b));
            changed |= top != wanted[position];
            wanted[position] = top;
        }
        if !changed {
            settled = true;
            break;
        }
    }
    if !settled {
        return BTreeMap::new();
    }
    // The registers some path reaches a place with a value written for
    // nothing but a call.
    let mut alone_in = vec![0u8; steps.len()];
    let mut found = BTreeMap::new();
    let mut settled = false;
    for _ in 0..=MAX_PASSES {
        let report = settled;
        let mut changed = false;
        for position in 0..steps.len() {
            let mut below = next[position]
                .iter()
                .fold(0, |mask, &next| mask | wanted[next]);
            let after: Vec<u8> = steps[position]
                .iter()
                .rev()
                .map(|step| {
                    let here = below;
                    below = above(step, below);
                    here
                })
                .collect();
            let mut alone = alone_in[position];
            for (step, &read) in steps[position].iter().zip(after.iter().rev()) {
                if report {
                    found.insert(step.address, all & !alone);
                }
                alone = if step.call {
                    0
                } else if step.unknown {
                    all
                } else {
                    (alone & !step.writes) | (step.writes & !read)
                };
            }
            for &next in &next[position] {
                changed |= alone & !alone_in[next] != 0;
                alone_in[next] |= alone;
            }
        }
        if report {
            let places = call_places(ir);
            found.retain(|address, mask| *mask != 0 && places.contains(address));
            return found;
        }
        settled = !changed;
    }
    BTreeMap::new()
}

/// [`Sites::results`]: at each direct call, the result registers of `abi`
/// that every path reaches with what one earlier call left there, nothing
/// having written them since. A register that another path writes, or
/// that different calls left, is not listed: its value at the call is not
/// one call's result.
fn handed_results(ir: &FunctionIr, abi: Abi) -> BTreeMap<u64, u8> {
    /// Per result register: the call that left its value, or none.
    const UNSEEN: u64 = u64::MAX;
    const NONE: u64 = 0;
    let registers: usize = match abi {
        Abi::Microsoft => 1,
        Abi::SystemV => 2,
    };
    let index: BTreeMap<u64, usize> = ir
        .blocks
        .iter()
        .enumerate()
        .map(|(position, block)| (block.start, position))
        .collect();
    let direct = |instruction: &InstructionIr| {
        instruction.effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::Call {
                    target: ControlTarget::Direct { .. }
                } | Effect::AbiCall {
                    target: ControlTarget::Direct { .. },
                    ..
                }
            )
        })
    };
    let entry = Some(ir.entry);
    let mut held_in: Vec<[u64; 2]> = ir
        .blocks
        .iter()
        .map(|block| {
            if Some(block.start) == entry {
                [NONE; 2]
            } else {
                [UNSEEN; 2]
            }
        })
        .collect();
    let mut results = BTreeMap::new();
    // One more pass after the fixed point reports. Without a fixed point
    // within the limit nothing is reported: a state that may still drop
    // proves nothing.
    let mut settled = false;
    for _ in 0..=MAX_PASSES {
        let report = settled;
        let mut changed = false;
        for (position, block) in ir.blocks.iter().enumerate() {
            let mut held = held_in[position];
            for instruction in &block.instructions {
                match step(instruction, ir.schema_version, &Sites::NONE) {
                    Step::Plain { writes, .. } => {
                        for (register, slot) in held.iter_mut().enumerate() {
                            if writes & (1 << register) != 0 {
                                *slot = NONE;
                            }
                        }
                    }
                    Step::Call { .. } => {
                        if report && direct(instruction) {
                            let mask = (0..registers)
                                .filter(|&register| {
                                    held[register] != NONE && held[register] != UNSEEN
                                })
                                .fold(0u8, |mask, register| mask | 1 << register);
                            if mask != 0 {
                                results.insert(instruction.address, mask);
                            }
                        }
                        held = [NONE; 2];
                        for slot in held.iter_mut().take(registers) {
                            *slot = instruction.address;
                        }
                    }
                    Step::Unknown => held = [NONE; 2],
                }
            }
            for next in block
                .successors
                .iter()
                .filter_map(|start| index.get(start).copied())
            {
                for (register, slot) in held_in[next].iter_mut().enumerate() {
                    let merged = match (*slot, held[register]) {
                        (UNSEEN, value) | (value, UNSEEN) => value,
                        (a, b) if a == b => a,
                        _ => NONE,
                    };
                    if merged != *slot {
                        *slot = merged;
                        changed = true;
                    }
                }
            }
        }
        if report {
            break;
        }
        settled = !changed;
    }
    results
}

/// The position of the block `ir` starts with. The blocks are in address
/// order, and a jump may lead to code before the entry (a function in tail
/// position, a part of its own).
fn entry_block(ir: &FunctionIr) -> usize {
    ir.blocks
        .iter()
        .position(|block| block.start == ir.entry)
        .unwrap_or(0)
}

/// The XMM argument registers of `abi` that a call of `ir`, or a jump of
/// `tail_jumps` (by address, to another function), finds with an entry value
/// of one of them moved there on every path (`movapd xmm1, xmm0`) or still in
/// its own register: the callee (`None` for one called through a pointer),
/// the register that held the value at entry and the one it is handed in.
/// With them the argument registers (bit N of XMM N) whose entry value one of
/// these calls finds in an argument register on some paths only: the text
/// names a variable both paths assign, and none where a call on one of them
/// leaves the register unknown. An argument moved to XMM0 for the caller
/// (`movaps xmm0, xmm1; ret`) is one of these too.
pub(crate) fn entries_handed_on(
    ir: &FunctionIr,
    abi: Abi,
    tail_jumps: &[u64],
) -> (BTreeSet<(Option<u64>, u8, u8)>, u8) {
    use crate::ir::{Location, Value};
    /// Per XMM register: the argument register whose entry value it holds.
    type Held = [Option<u8>; 16];
    let whole = |slice: &crate::ir::RegisterSlice| {
        (slice.low_bit == 0 && slice.bits == 128)
            .then(|| slice.root.strip_prefix("xmm")?.parse::<usize>().ok())
            .flatten()
            .filter(|&index| index < 16)
    };
    // A move of a whole register: from, to.
    let copy = |instruction: &InstructionIr| {
        instruction.effects.iter().find_map(|effect| match effect {
            Effect::Write {
                destination: Location::Register { slice: to },
                value: Value::Read { location },
                ..
            } => match location.as_ref() {
                Location::Register { slice: from } => Some((whole(from)?, whole(to)?)),
                _ => None,
            },
            _ => None,
        })
    };
    let index: BTreeMap<u64, usize> = ir
        .blocks
        .iter()
        .enumerate()
        .map(|(position, block)| (block.start, position))
        .collect();
    let mut entry: Held = [None; 16];
    for (register, held) in entry.iter_mut().enumerate().take(abi.arguments()) {
        *held = Some(register as u8);
    }
    // Per XMM register: the entry values some path leaves in it.
    let some: [u8; 16] = entry.map(|held| held.map_or(0, |register| 1 << register));
    // And the XMM registers a call left unknown on some path.
    let mut held_in: Vec<Option<(Held, [u8; 16], u16)>> = vec![None; ir.blocks.len()];
    if let Some(first) = held_in.get_mut(entry_block(ir)) {
        *first = Some((entry, some, 0));
    }
    let mut found = BTreeSet::new();
    let mut joined = 0;
    let mut settled = false;
    for _ in 0..=MAX_PASSES {
        let report = settled;
        let mut changed = false;
        for (position, block) in ir.blocks.iter().enumerate() {
            let Some((mut held, mut some, mut lost)) = held_in[position] else {
                continue;
            };
            for instruction in &block.instructions {
                let step = step(instruction, ir.schema_version, &Sites::NONE);
                let tail = tail_jumps.contains(&instruction.address);
                let target = instruction.effects.iter().find_map(|effect| match effect {
                    Effect::Call {
                        target: ControlTarget::Direct { address },
                    }
                    | Effect::AbiCall {
                        target: ControlTarget::Direct { address },
                        ..
                    } => Some(Some(*address)),
                    Effect::Branch {
                        target: ControlTarget::Direct { address },
                        ..
                    } if tail => Some(Some(*address)),
                    Effect::Call { .. } | Effect::AbiCall { .. } => Some(None),
                    Effect::Branch {
                        target: ControlTarget::Indirect { .. },
                        ..
                    } => Some(None),
                    _ => None,
                });
                if report && let Some(target) = target {
                    found.extend(
                        (0..abi.arguments()).filter_map(|to| Some((target, held[to]?, to as u8))),
                    );
                    joined |= (0..abi.arguments())
                        .filter(|&to| held[to].is_none() && lost & (1 << to) == 0)
                        .fold(0, |all, to| all | some[to]);
                }
                let returns = instruction
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::Return { .. }));
                if report && returns && some[0] & !1 != 0 {
                    joined |= some[0];
                }
                match step {
                    Step::Plain { writes, .. } => {
                        let moved = copy(instruction)
                            .map(|(from, to)| (to, held[from], some[from], lost >> from & 1));
                        for register in 0..16 {
                            if writes & (1 << register) != 0 {
                                (held[register], some[register]) = (None, 0);
                            }
                        }
                        lost &= !writes;
                        if let Some((to, value, values, gone)) = moved
                            && writes == 1 << to
                        {
                            (held[to], some[to]) = (value, values);
                            lost |= gone << to;
                        }
                    }
                    Step::Call { kept, .. } => {
                        for register in 0..16 {
                            if abi.volatile() & !kept & (1 << register) != 0 {
                                (held[register], some[register]) = (None, 0);
                                lost |= 1 << register;
                            }
                        }
                    }
                    Step::Unknown => held = [None; 16],
                }
            }
            for next in block
                .successors
                .iter()
                .filter_map(|start| index.get(start).copied())
            {
                let merged = match held_in[next] {
                    None => (held, some, lost),
                    Some((mut known, mut any, gone)) => {
                        for (known, here) in known.iter_mut().zip(&held) {
                            if known != here {
                                *known = None;
                            }
                        }
                        for (any, here) in any.iter_mut().zip(&some) {
                            *any |= here;
                        }
                        (known, any, gone | lost)
                    }
                };
                if held_in[next] != Some(merged) {
                    held_in[next] = Some(merged);
                    changed = true;
                }
            }
        }
        if report {
            break;
        }
        settled = !changed;
    }
    // Nothing was collected without a fixed point.
    (found, if settled { joined } else { u8::MAX })
}

/// At each call of `ir`, and at each jump of `tail_jumps` (by jump
/// address, the start of the function it enters), by the instruction's
/// address: the callee, where a constant names it, and the XMM argument registers of `abi` that hold
/// the function's entry value on every path to it, nothing having written
/// them since the entry and no call that may having come between; and those
/// that hold that or a value the function wrote, on every path.
pub(crate) fn entry_held_at_calls(
    ir: &FunctionIr,
    abi: Abi,
    tail_jumps: &BTreeMap<u64, u64>,
) -> BTreeMap<u64, (Option<u64>, u8, u8)> {
    let all: u8 = ((1u16 << abi.arguments()) - 1) as u8;
    let index: BTreeMap<u64, usize> = ir
        .blocks
        .iter()
        .enumerate()
        .map(|(position, block)| (block.start, position))
        .collect();
    let mut held_in: Vec<Option<(u8, u8)>> = vec![None; ir.blocks.len()];
    if let Some(first) = held_in.get_mut(entry_block(ir)) {
        *first = Some((all, all));
    }
    let mut found = BTreeMap::new();
    let mut settled = false;
    for _ in 0..=MAX_PASSES {
        let report = settled;
        let mut changed = false;
        for (position, block) in ir.blocks.iter().enumerate() {
            let Some((mut held, mut known)) = held_in[position] else {
                continue;
            };
            for instruction in &block.instructions {
                if report
                    && known != 0
                    && let Some(&target) = tail_jumps.get(&instruction.address)
                {
                    found.insert(instruction.address, (Some(target), held, known));
                }
                match step(instruction, ir.schema_version, &Sites::NONE) {
                    Step::Plain { writes, .. } => {
                        held &= !(writes as u8);
                        known |= writes as u8 & all;
                    }
                    Step::Call { kept, .. } => {
                        let target = instruction.effects.iter().find_map(|effect| match effect {
                            Effect::Call {
                                target: ControlTarget::Direct { address },
                            }
                            | Effect::AbiCall {
                                target: ControlTarget::Direct { address },
                                ..
                            } => Some(*address),
                            _ => None,
                        });
                        if report && known != 0 {
                            found
                                .entry(instruction.address)
                                .or_insert((target, held, known));
                        }
                        held &= kept as u8;
                        known &= kept as u8;
                    }
                    Step::Unknown => (held, known) = (0, 0),
                }
            }
            for next in block
                .successors
                .iter()
                .filter_map(|start| index.get(start).copied())
            {
                let merged =
                    Some(held_in[next].map_or((held, known), |(a, b)| (a & held, b & known)));
                if merged != held_in[next] {
                    held_in[next] = merged;
                    changed = true;
                }
            }
        }
        if report {
            break;
        }
        if !changed {
            settled = true;
        }
    }
    if !settled {
        found.clear();
    }
    found
}

/// Before each instruction of `ir`, by its address: the XMM argument
/// registers of `abi` that hold the function's entry value on every path
/// to it, nothing having written them since the entry and every call
/// between being one whose callee leaves them as they were (`kept`: by
/// callee, or by the import slot a call goes through, the registers it
/// keeps). Empty when the analysis does not settle.
pub(crate) fn entry_held_before(
    ir: &FunctionIr,
    abi: Abi,
    kept: &BTreeMap<u64, u8>,
) -> BTreeMap<u64, u8> {
    let all: u8 = ((1u16 << abi.arguments()) - 1) as u8;
    let index: BTreeMap<u64, usize> = ir
        .blocks
        .iter()
        .enumerate()
        .map(|(position, block)| (block.start, position))
        .collect();
    let mut held_in: Vec<Option<u8>> = vec![None; ir.blocks.len()];
    if let Some(first) = held_in.get_mut(entry_block(ir)) {
        *first = Some(all);
    }
    let mut found = BTreeMap::new();
    let mut settled = false;
    for _ in 0..=MAX_PASSES {
        let report = settled;
        let mut changed = false;
        for (position, block) in ir.blocks.iter().enumerate() {
            let Some(mut held) = held_in[position] else {
                continue;
            };
            for instruction in &block.instructions {
                if report {
                    found.insert(instruction.address, held);
                }
                match step(instruction, ir.schema_version, &Sites::NONE) {
                    Step::Plain { writes, .. } => held &= !(writes as u8),
                    Step::Call { .. } => {
                        let target = instruction
                            .effects
                            .iter()
                            .find_map(|effect| match effect {
                                Effect::Call {
                                    target: ControlTarget::Direct { address },
                                }
                                | Effect::AbiCall {
                                    target: ControlTarget::Direct { address },
                                    ..
                                } => Some(*address),
                                _ => None,
                            })
                            .or_else(|| call_slot(instruction));
                        held &= target
                            .and_then(|target| kept.get(&target))
                            .copied()
                            .unwrap_or(0);
                    }
                    Step::Unknown => held = 0,
                }
            }
            for next in block
                .successors
                .iter()
                .filter_map(|start| index.get(start).copied())
            {
                let merged = Some(held_in[next].map_or(held, |known| known & held));
                if merged != held_in[next] {
                    held_in[next] = merged;
                    changed = true;
                }
            }
        }
        if report {
            break;
        }
        if !changed {
            settled = true;
        }
    }
    if !settled {
        found.clear();
    }
    found
}

/// At each call, by its address: the XMM argument registers of `abi` that hold
/// on some path a number the function works with, made by an instruction that
/// computes (`addss`, `cvtsi2sd`), or loaded or returned by a call and read by
/// one that does. Nothing says whether it lies there for the call as well:
/// `g = t * 2; (*p)(s, t);` and `g = t * 2; (*p)(s);` compile alike. Not one: a
/// zero, a vector, and a value only stored, which is how a structure is copied.
pub(crate) fn numbers_at_calls(ir: &FunctionIr, abi: Abi) -> BTreeMap<u64, u8> {
    /// Loaded, or left by a call: a number if code computes with it.
    const MAYBE: u8 = 1;
    const NUMBER: u8 = 2;
    let index: BTreeMap<u64, usize> = (ir.blocks.iter().enumerate())
        .map(|(position, block)| (block.start, position))
        .collect();
    let mut held_in = vec![[0_u8; 16]; ir.blocks.len()];
    let mut found = BTreeMap::new();
    let numbers = |held: &[u8; 16]| {
        (held.iter().enumerate())
            .take(abi.arguments())
            .filter(|&(_, &state)| state == NUMBER)
            .fold(0_u8, |mask, (register, _)| mask | 1 << register)
    };
    for _ in 0..MAX_PASSES {
        let mut changed = false;
        for (position, block) in ir.blocks.iter().enumerate() {
            let mut held = held_in[position];
            for instruction in &block.instructions {
                match step(instruction, ir.schema_version, &Sites::NONE) {
                    Step::Plain { reads, writes, .. } => {
                        let copy = copies(instruction);
                        // What a store or a copy reads may be any data.
                        let computes = !copy && reads != 0 && !moves_to_memory(instruction);
                        if computes {
                            for (register, slot) in held.iter_mut().enumerate() {
                                if reads & (1 << register) != 0 && *slot == MAYBE {
                                    *slot = NUMBER;
                                }
                            }
                        }
                        if writes == 0 {
                            continue;
                        }
                        // A zero is no evidence of a number.
                        let lane = scalar_lane(
                            instruction,
                            writes,
                            &held.map(|state| if state == 0 { NO_LANE } else { FLOAT_LANE }),
                        );
                        let made = if lane == NO_LANE || lane == 0 {
                            0
                        } else if copy {
                            (held.iter().enumerate())
                                .filter(|(register, _)| reads & (1 << register) != 0)
                                .map(|(_, &state)| state)
                                .max()
                                .unwrap_or(0)
                        } else if reads == 0 && loads_scalar(instruction) {
                            MAYBE
                        } else {
                            NUMBER
                        };
                        for (register, slot) in held.iter_mut().enumerate() {
                            if writes & (1 << register) != 0 {
                                *slot = made;
                            }
                        }
                    }
                    Step::Call { kept, .. } => {
                        if numbers(&held) != 0 {
                            found.insert(instruction.address, numbers(&held));
                        }
                        let lost = abi.volatile() & !kept;
                        for (register, slot) in held.iter_mut().enumerate() {
                            if lost & (1 << register) != 0 {
                                *slot = if register == 0 { MAYBE } else { 0 };
                            }
                        }
                    }
                    Step::Unknown => held = [0; 16],
                }
            }
            // A jump out of the function is a call too.
            if let Some(last) = block.instructions.last()
                && block.successors.is_empty()
                && numbers(&held) != 0
            {
                found.insert(last.address, numbers(&held));
            }
            for next in (block.successors.iter()).filter_map(|start| index.get(start).copied()) {
                for (into, from) in held_in[next].iter_mut().zip(held) {
                    if *into < from {
                        *into = from;
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    found
}

/// The mnemonic of an x86-64 instruction and the kind of its first operand.
fn mnemonic_of(instruction: &InstructionIr) -> Option<(iced_x86::Mnemonic, iced_x86::OpKind)> {
    use iced_x86::{Decoder, DecoderOptions};
    let bytes = crate::ir::decode_hex(&instruction.bytes)?;
    let decoded = Decoder::with_ip(64, &bytes, instruction.address, DecoderOptions::NONE).decode();
    Some((decoded.mnemonic(), decoded.op0_kind()))
}

/// Whether the instruction writes memory: it stores what it reads of a register.
fn moves_to_memory(instruction: &InstructionIr) -> bool {
    use iced_x86::Mnemonic::*;
    mnemonic_of(instruction).is_some_and(|(mnemonic, first)| {
        first == iced_x86::OpKind::Memory
            && !matches!(mnemonic, Comiss | Ucomiss | Comisd | Ucomisd)
    })
}

/// Whether the instruction is a scalar load: `movss`, `movsd`.
fn loads_scalar(instruction: &InstructionIr) -> bool {
    use iced_x86::Mnemonic::*;
    mnemonic_of(instruction)
        .is_some_and(|(mnemonic, _)| matches!(mnemonic, Movss | Movsd | Vmovss | Vmovsd))
}

/// List among `sites.returns` the returns that some path reaches with a
/// value the function wrote to XMM0 before a direct call to one of `kept`,
/// the callees known to leave XMM0 as it was: the register still holds
/// that value there, and the builder observes it (Microsoft x64, where a
/// return observes XMM0 only where it is listed).
pub(crate) fn returns_across_kept_calls(ir: &FunctionIr, kept: &BTreeSet<u64>, sites: &mut Sites) {
    if kept.is_empty() {
        return;
    }
    let index: BTreeMap<u64, usize> = ir
        .blocks
        .iter()
        .enumerate()
        .map(|(position, block)| (block.start, position))
        .collect();
    // (written by the function, and carried across such a call since).
    let mut state_in: Vec<(bool, bool)> = vec![(false, false); ir.blocks.len()];
    let mut carried_out = vec![false; ir.blocks.len()];
    let mut settled = false;
    for _ in 0..MAX_PASSES {
        let mut changed = false;
        for (position, block) in ir.blocks.iter().enumerate() {
            let (mut written, mut carried) = state_in[position];
            for instruction in &block.instructions {
                match step(instruction, ir.schema_version, &Sites::NONE) {
                    Step::Plain { writes, .. } => {
                        if writes & 1 != 0 {
                            (written, carried) = (true, false);
                        }
                    }
                    Step::Call { .. } => {
                        let target = instruction.effects.iter().find_map(|effect| match effect {
                            Effect::Call {
                                target: ControlTarget::Direct { address },
                            }
                            | Effect::AbiCall {
                                target: ControlTarget::Direct { address },
                                ..
                            } => Some(*address),
                            _ => None,
                        });
                        if target.is_some_and(|target| kept.contains(&target)) {
                            carried = written;
                        } else {
                            (written, carried) = (false, false);
                        }
                    }
                    Step::Unknown => (written, carried) = (false, false),
                }
            }
            carried_out[position] = carried;
            for next in block
                .successors
                .iter()
                .filter_map(|start| index.get(start).copied())
            {
                let merged = (state_in[next].0 || written, state_in[next].1 || carried);
                if merged != state_in[next] {
                    state_in[next] = merged;
                    changed = true;
                }
            }
        }
        if !changed {
            settled = true;
            break;
        }
    }
    // Without a fixed point, every return may be reached so.
    for (position, block) in ir.blocks.iter().enumerate() {
        if let Some(last) = block.instructions.last()
            && (carried_out[position] || !settled)
            && last
                .effects
                .iter()
                .any(|effect| matches!(effect, Effect::Return { .. }))
        {
            sites.returns.insert(last.address);
        }
    }
}

/// What a call leaves in XMM0, for [`xmm0_at_exits`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CallXmm0 {
    /// The callee's value: its result, if it returns one there.
    Callee,
    /// What XMM0 held before the call (a callee shown to keep it).
    Kept,
    /// Nothing that may be a result (a callee whose prototype is known).
    Nothing,
}

/// What XMM0 may hold where a function leaves, on some path: the value it
/// had at the entry, one an instruction of the function wrote, what calls
/// left, or something unknown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Xmm0Origins {
    pub entry: bool,
    pub written: bool,
    pub unknown: bool,
    /// The addresses of the calls whose callee's value it may be.
    pub calls: BTreeSet<u64>,
}

impl Xmm0Origins {
    fn merge(&mut self, other: &Self) -> bool {
        let before = (self.entry, self.written, self.unknown, self.calls.len());
        self.entry |= other.entry;
        self.written |= other.written;
        self.unknown |= other.unknown;
        self.calls.extend(other.calls.iter().copied());
        before != (self.entry, self.written, self.unknown, self.calls.len())
    }
}

/// At each place a function leaves (a return, or a jump out of its blocks),
/// by the address of that instruction: what XMM0 may hold there
/// ([`Xmm0Origins`]). `call` says what a call instruction leaves in XMM0.
/// `None` without a fixed point.
pub(crate) fn xmm0_at_exits(
    ir: &FunctionIr,
    call: &mut dyn FnMut(&InstructionIr) -> CallXmm0,
) -> Option<BTreeMap<u64, Xmm0Origins>> {
    let index: BTreeMap<u64, usize> = ir
        .blocks
        .iter()
        .enumerate()
        .map(|(position, block)| (block.start, position))
        .collect();
    let mut calls: BTreeMap<u64, CallXmm0> = BTreeMap::new();
    let mut state_in: Vec<Option<Xmm0Origins>> = vec![None; ir.blocks.len()];
    if let Some(first) = state_in.get_mut(entry_block(ir)) {
        *first = Some(Xmm0Origins {
            entry: true,
            ..Xmm0Origins::default()
        });
    }
    let leaves = |block: &crate::ir::IrBlock, instruction: &InstructionIr| {
        instruction.effects.iter().any(|effect| match effect {
            Effect::Return { .. } => true,
            Effect::Branch { target, .. } => match target {
                ControlTarget::Direct { address } => !index.contains_key(address),
                _ => block.successors.is_empty(),
            },
            _ => false,
        })
    };
    // A tail jump shown as a call (`tail_results`) calls and returns in one
    // instruction: what the callee leaves is what the function leaves.
    let returns_after_call = |instruction: &InstructionIr| {
        crate::callee_effects::kept_call(&instruction.effects).is_some()
            && instruction
                .effects
                .iter()
                .any(|effect| matches!(effect, Effect::Return { .. }))
    };
    let mut exits: BTreeMap<u64, Xmm0Origins> = BTreeMap::new();
    for pass in 0..=MAX_PASSES {
        let report = pass == MAX_PASSES;
        let mut changed = false;
        for (position, block) in ir.blocks.iter().enumerate() {
            let Some(mut held) = state_in[position].clone() else {
                continue;
            };
            for instruction in &block.instructions {
                if leaves(block, instruction) && !returns_after_call(instruction) {
                    changed |= exits.entry(instruction.address).or_default().merge(&held);
                }
                match step(instruction, ir.schema_version, &Sites::NONE) {
                    Step::Plain { writes, .. } => {
                        if writes & 1 != 0 {
                            held = Xmm0Origins {
                                written: true,
                                ..Xmm0Origins::default()
                            };
                        }
                    }
                    Step::Call { .. } => {
                        match *calls
                            .entry(instruction.address)
                            .or_insert_with(|| call(instruction))
                        {
                            CallXmm0::Callee => {
                                held = Xmm0Origins::default();
                                held.calls.insert(instruction.address);
                            }
                            CallXmm0::Kept => {}
                            CallXmm0::Nothing => held = Xmm0Origins::default(),
                        }
                        if returns_after_call(instruction) {
                            changed |= exits.entry(instruction.address).or_default().merge(&held);
                        }
                    }
                    Step::Unknown => {
                        held = Xmm0Origins {
                            unknown: true,
                            ..Xmm0Origins::default()
                        }
                    }
                }
            }
            for next in block
                .successors
                .iter()
                .filter_map(|start| index.get(start).copied())
            {
                match &mut state_in[next] {
                    Some(known) => changed |= known.merge(&held),
                    slot => {
                        *slot = Some(held.clone());
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            return Some(exits);
        }
        if report {
            break;
        }
    }
    None
}

/// At each direct call of `ir`, by target, and each call through an import
/// slot, by slot ([`call_slot`]), the result registers (bit 0 for XMM0, bit
/// 1 for XMM1 under System V) whose value after the call some path may
/// read before writing it: an instruction reads it, a later call may take
/// it as an argument, a return or a jump out of the function may hand it
/// on, or an instruction of unknown effect follows.
pub(crate) fn results_read_after_calls(ir: &FunctionIr, abi: Abi) -> BTreeMap<u64, u8> {
    let registers: u16 = match abi {
        Abi::Microsoft => 0b01,
        Abi::SystemV => 0b11,
    };
    let arguments: u16 = (1u16 << abi.arguments()) - 1;
    let index: BTreeMap<u64, usize> = ir
        .blocks
        .iter()
        .enumerate()
        .map(|(position, block)| (block.start, position))
        .collect();
    let calls = |instruction: &InstructionIr| {
        instruction
            .effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Call {
                    target: ControlTarget::Direct { address },
                }
                | Effect::AbiCall {
                    target: ControlTarget::Direct { address },
                    ..
                } => Some(*address),
                _ => None,
            })
            .or_else(|| call_slot(instruction))
    };
    // Live result registers at each block's start, grown to a fixed point.
    let mut live_in = vec![0u16; ir.blocks.len()];
    let mut found = BTreeMap::new();
    let mut settled = false;
    for _ in 0..=MAX_PASSES {
        let report = settled;
        let mut changed = false;
        for (position, block) in ir.blocks.iter().enumerate().rev() {
            let mut live = block
                .successors
                .iter()
                .filter_map(|start| index.get(start))
                .fold(0u16, |live, &next| live | live_in[next]);
            if block
                .successors
                .iter()
                .any(|start| !index.contains_key(start))
                || block.successors.is_empty()
            {
                // A return or a jump out may hand any of them on.
                live |= registers;
            }
            for instruction in block.instructions.iter().rev() {
                match step(instruction, ir.schema_version, &Sites::NONE) {
                    Step::Plain { reads, writes, .. } => live = (live & !writes) | reads,
                    Step::Call { .. } => {
                        if report
                            && let Some(address) = calls(instruction)
                            && live & registers != 0
                        {
                            let mask = (live & registers) as u8;
                            *found.entry(address).or_insert(0u8) |= mask;
                        }
                        live = arguments;
                    }
                    Step::Unknown => live = registers | arguments,
                }
            }
            let live = live & (registers | arguments);
            if live & !live_in[position] != 0 {
                live_in[position] |= live;
                changed = true;
            }
        }
        if report {
            break;
        }
        if !changed {
            settled = true;
        }
    }
    if !settled {
        // Without a fixed point every direct call is listed.
        found.clear();
        for instruction in ir.blocks.iter().flat_map(|block| &block.instructions) {
            if matches!(
                step(instruction, ir.schema_version, &Sites::NONE),
                Step::Call { .. }
            ) && let Some(address) = calls(instruction)
            {
                *found.entry(address).or_insert(0u8) |= registers as u8;
            }
        }
    }
    found
}

/// What a function leaves in one floating-point result register (XMM0,
/// and XMM1 under System V) where it returns, over all its paths: each
/// field says that some path returns so.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResultPaths {
    /// A value an instruction of the function wrote, or one a call through
    /// a pointer left (the convention's: no compiler knows what such a
    /// callee preserves).
    pub written: bool,
    /// The value the register held at entry.
    pub entry: bool,
    /// What a direct call or a direct jump out of the function, to these
    /// functions, left there.
    pub via: Vec<u64>,
    /// Anything else: an instruction whose effect is not modeled, too many
    /// callees to follow.
    pub unknown: bool,
    /// Of the whole function, not of a path: some instruction of the code
    /// found writes the register, or a call through a pointer (which may
    /// write it) is made, wherever it stands. Such a function uses the
    /// register, so no compiler keeps a value there across a call to it.
    pub writes: bool,
    /// Of the whole function: the targets of its direct calls and of its
    /// direct jumps out of its code, wherever they stand. The first
    /// [`MAX_CALLEES`] of them, with `unknown` set, when there are more.
    pub callees: Vec<u64>,
    /// Of the whole function: the pointer slots at fixed addresses (import
    /// slots) it calls or jumps through. What such a call leaves is the
    /// import's, which only the import's name tells.
    pub slots: Vec<u64>,
    /// Of XMM0 and the whole function: the bits of the scalar every return
    /// leaves there ([`returned_lanes`]).
    pub lane: Option<u16>,
    /// As `lane`, where nothing is known of other returns: the bits of the
    /// scalar some return leaves and none leaves one of the other width.
    pub some_lane: Option<u16>,
}

/// Distinct functions one [`ResultPaths`] names in `via` at most.
const MAX_VIA: usize = 8;
/// Distinct functions one [`ResultPaths`] names in `callees` at most.
const MAX_CALLEES: usize = 32;

impl ResultPaths {
    const WRITTEN: Self = Self {
        written: true,
        entry: false,
        via: Vec::new(),
        unknown: false,
        writes: false,
        callees: Vec::new(),
        slots: Vec::new(),
        lane: None,
        some_lane: None,
    };
    const ENTRY: Self = Self {
        written: false,
        entry: true,
        via: Vec::new(),
        unknown: false,
        writes: false,
        callees: Vec::new(),
        slots: Vec::new(),
        lane: None,
        some_lane: None,
    };
    const UNKNOWN: Self = Self {
        written: false,
        entry: false,
        via: Vec::new(),
        unknown: true,
        writes: false,
        callees: Vec::new(),
        slots: Vec::new(),
        lane: None,
        some_lane: None,
    };

    fn via(address: u64) -> Self {
        Self {
            via: vec![address],
            ..Self::default()
        }
    }

    /// After an instruction that may write the register without saying
    /// so: a path the function wrote stays written (it used the register
    /// whatever the instruction does); any other is unknown.
    fn touched(&self) -> Self {
        Self {
            written: self.written,
            entry: false,
            via: Vec::new(),
            unknown: self.unknown || self.entry || !self.via.is_empty(),
            ..Self::default()
        }
    }

    /// Add the paths of `other`; whether anything changed.
    fn join(&mut self, other: &Self) -> bool {
        let before = self.clone();
        self.written |= other.written;
        self.entry |= other.entry;
        self.unknown |= other.unknown;
        for &address in &other.via {
            if !self.via.contains(&address) {
                self.via.push(address);
            }
        }
        if self.via.len() > MAX_VIA {
            self.via.clear();
            self.unknown = true;
        }
        self.via.sort_unstable();
        *self != before
    }
}

/// [`ResultPaths`] of XMM0 and XMM1 at the returns of `ir` (XMM1 is
/// followed under System V only; under Microsoft x64 it is unknown). A
/// direct jump out of the function hands on what its destination leaves;
/// a call or jump through an import slot what the import leaves (`via` the
/// slot); a jump through another pointer out of it, or a return through a
/// return address the function overwrote (a retpoline, or a return
/// `moved` onto a slot the function stores into, [`moved_returns`]), is
/// the convention's: the registers are written. A return moved onto a slot
/// it does not store into goes where nothing in the function says: its
/// paths are unknown. A call of one of `pops` (a routine that returns
/// through its caller's return address, [`pops_to_caller`]) is the
/// function's own return, with the registers as they are. Paths that do
/// not return (a call that does not, a trap) add nothing. A graph that is not complete, or a fixed point not reached
/// within the pass limit, gives unknown paths; [`ResultPaths::writes`] is
/// still read from the code found.
///
/// `pads` is the function's exception-only code (landing pads), with
/// whether its traversal is complete: it is the function's code too, and
/// a pad may continue into the body and return. What it writes and calls
/// counts as the function's; an instruction of unknown effect there, or a
/// traversal that is not complete, leaves the paths unknown.
pub(crate) fn result_paths(
    ir: &FunctionIr,
    graph_complete: bool,
    pads: Option<(&FunctionIr, bool)>,
    abi: Abi,
    moved: &BTreeMap<u64, bool>,
    pops: &BTreeSet<u64>,
) -> [ResultPaths; 2] {
    let registers = match abi {
        Abi::Microsoft => 1,
        Abi::SystemV => 2,
    };
    let mut writes = 0u16;
    let mut callees: Vec<u64> = Vec::new();
    let mut slots: Vec<u64> = Vec::new();
    let mut pads_unknown = pads.is_some_and(|(_, complete)| !complete);
    let body: BTreeSet<u64> = ir
        .blocks
        .iter()
        .chain(pads.iter().flat_map(|(pads, _)| &pads.blocks))
        .map(|block| block.start)
        .collect();
    let blocks = ir.blocks.iter().map(|block| (block, false)).chain(
        pads.iter()
            .flat_map(|(pads, _)| pads.blocks.iter().map(|block| (block, true))),
    );
    for (block, pad) in blocks {
        if overwrites_return_address(&block.instructions)
            || block
                .instructions
                .last()
                .is_some_and(|last| jumps_through_pointer(last) && block.successors.is_empty())
        {
            writes |= 0b11;
        }
        if let Some(slot) = block.instructions.last().and_then(jump_slot)
            && block.successors.is_empty()
            && !slots.contains(&slot)
        {
            slots.push(slot);
        }
        for instruction in &block.instructions {
            match step(instruction, ir.schema_version, &Sites::NONE) {
                Step::Plain {
                    writes: written, ..
                } => writes |= written,
                Step::Call { .. } => {
                    let direct = instruction.effects.iter().find_map(|effect| match effect {
                        Effect::Call {
                            target: ControlTarget::Direct { address },
                        }
                        | Effect::AbiCall {
                            target: ControlTarget::Direct { address },
                            ..
                        } => Some(*address),
                        _ => None,
                    });
                    match (direct, call_slot(instruction)) {
                        // The function's own return: the routine writes
                        // nothing.
                        (Some(address), _) if pops.contains(&address) => {}
                        (Some(address), _) => {
                            if !callees.contains(&address) {
                                callees.push(address);
                            }
                        }
                        (None, Some(slot)) => {
                            if !slots.contains(&slot) {
                                slots.push(slot);
                            }
                        }
                        (None, None) => writes |= 0b11,
                    }
                }
                Step::Unknown => pads_unknown |= pad,
            }
            // Jumps out of the function's code (tail calls), which a graph
            // that is not complete does not follow as paths.
            for effect in &instruction.effects {
                if let Effect::Branch { target, .. } = effect {
                    match target {
                        ControlTarget::Direct { address } if !body.contains(address) => {
                            if !callees.contains(address) {
                                callees.push(*address);
                            }
                        }
                        ControlTarget::Direct { .. } => {}
                        _ => pads_unknown |= pad,
                    }
                }
            }
        }
    }
    callees.sort_unstable();
    // Past the bound the callees listed may still show a use; that they
    // all keep the register says nothing.
    let too_many = callees.len() > MAX_CALLEES;
    callees.truncate(MAX_CALLEES);
    slots.sort_unstable();
    let too_many = too_many || slots.len() > MAX_CALLEES;
    slots.truncate(MAX_CALLEES);
    let with_writes = |mut paths: [ResultPaths; 2]| {
        for (register, slot) in paths.iter_mut().enumerate().take(registers) {
            slot.writes = writes & (1 << register) != 0;
            slot.unknown |= pads_unknown || too_many;
            slot.callees = callees.clone();
            slot.slots = slots.clone();
        }
        if registers < 2 {
            paths[1] = ResultPaths::UNKNOWN;
        }
        paths
    };
    let unknown = [ResultPaths::UNKNOWN, ResultPaths::UNKNOWN];
    if !graph_complete || ir.blocks.is_empty() {
        return with_writes(unknown);
    }
    let index: BTreeMap<u64, usize> = ir
        .blocks
        .iter()
        .enumerate()
        .map(|(position, block)| (block.start, position))
        .collect();
    let mut held_in: Vec<Option<[ResultPaths; 2]>> = vec![None; ir.blocks.len()];
    held_in[entry_block(ir)] = Some([ResultPaths::ENTRY, ResultPaths::ENTRY]);
    let mut out: [ResultPaths; 2] = Default::default();
    let mut settled = false;
    for _ in 0..MAX_PASSES {
        let mut changed = false;
        out = Default::default();
        for (position, block) in ir.blocks.iter().enumerate() {
            let Some(mut held) = held_in[position].clone() else {
                continue;
            };
            for instruction in &block.instructions {
                match step(instruction, ir.schema_version, &Sites::NONE) {
                    // An instruction lifted in part may write a register
                    // its effects do not list. (A call is lifted in part
                    // too: what it leaves is its target's.)
                    Step::Plain { writes, .. } => {
                        let exact = instruction.status == LiftStatus::Exact;
                        for (register, slot) in held.iter_mut().enumerate() {
                            if writes & (1 << register) != 0 {
                                *slot = ResultPaths::WRITTEN;
                            } else if !exact {
                                *slot = slot.touched();
                            }
                        }
                    }
                    Step::Call { .. } => {
                        let target = instruction.effects.iter().find_map(|effect| match effect {
                            Effect::Call { target } | Effect::AbiCall { target, .. } => {
                                Some(target)
                            }
                            _ => None,
                        });
                        held = match (target, call_slot(instruction)) {
                            // The function's own return, through a routine
                            // that pops the address this call pushed.
                            (Some(ControlTarget::Direct { address }), _)
                                if pops.contains(address) =>
                            {
                                for (slot, value) in out.iter_mut().zip(&held) {
                                    slot.join(value);
                                }
                                held
                            }
                            (Some(ControlTarget::Direct { address }), _) => {
                                let left = ResultPaths::via(*address);
                                [left.clone(), left]
                            }
                            (_, Some(slot)) => {
                                let left = ResultPaths::via(slot);
                                [left.clone(), left]
                            }
                            _ => [ResultPaths::WRITTEN, ResultPaths::WRITTEN],
                        };
                    }
                    Step::Unknown => {
                        for slot in &mut held {
                            *slot = slot.touched();
                        }
                    }
                }
            }
            let last = block.instructions.last();
            let returns = last.is_some_and(|last| {
                last.effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::Return { .. }))
            });
            // A return through an overwritten return address is a jump
            // through a pointer; one through a slot the function does not
            // store into goes where nothing here says.
            let moved_to = last.and_then(|last| moved.get(&last.address).copied());
            let (returns, through_pointer, elsewhere) = if returns
                && (overwrites_return_address(&block.instructions) || moved_to == Some(true))
            {
                (false, true, false)
            } else if returns && moved_to == Some(false) {
                (false, false, true)
            } else {
                (returns, false, false)
            };
            // Jumps out of the function, conditional ones included.
            let pointer = [ResultPaths::WRITTEN, ResultPaths::WRITTEN];
            let nowhere = [ResultPaths::UNKNOWN, ResultPaths::UNKNOWN];
            let leaves: Vec<[ResultPaths; 2]> = last
                .map(|last| {
                    last.effects
                        .iter()
                        .filter_map(|effect| match effect {
                            Effect::Branch { target, condition } => match target {
                                ControlTarget::Direct { address }
                                    if !index.contains_key(address) =>
                                {
                                    let left = ResultPaths::via(*address);
                                    Some([left.clone(), left])
                                }
                                ControlTarget::Indirect { .. }
                                    if condition.is_none() && block.successors.is_empty() =>
                                {
                                    Some(match jump_slot(last) {
                                        Some(slot) => {
                                            let left = ResultPaths::via(slot);
                                            [left.clone(), left]
                                        }
                                        None => pointer.clone(),
                                    })
                                }
                                _ => None,
                            },
                            _ => None,
                        })
                        .collect()
                })
                .unwrap_or_default();
            if returns {
                for (slot, value) in out.iter_mut().zip(&held) {
                    slot.join(value);
                }
            }
            for left in leaves
                .iter()
                .chain(through_pointer.then_some(&pointer))
                .chain(elsewhere.then_some(&nowhere))
            {
                for (slot, value) in out.iter_mut().zip(left) {
                    slot.join(value);
                }
            }
            for next in block
                .successors
                .iter()
                .filter_map(|start| index.get(start).copied())
            {
                match &mut held_in[next] {
                    Some(state) => {
                        for (slot, value) in state.iter_mut().zip(&held) {
                            changed |= slot.join(value);
                        }
                    }
                    slot @ None => {
                        *slot = Some(held.clone());
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            settled = true;
            break;
        }
    }
    if !settled {
        return with_writes(unknown);
    }
    let mut paths = with_writes(out);
    let lanes = returned_lanes(ir, abi, &index, moved);
    paths[0].some_lane = match lanes & (FLOAT_LANE | DOUBLE_LANE) {
        FLOAT_LANE => Some(32),
        DOUBLE_LANE => Some(64),
        _ => None,
    };
    paths[0].lane = (paths[0].some_lane).filter(|_| lanes & NO_LANE == 0);
    paths
}

const FLOAT_LANE: u8 = 1;
const DOUBLE_LANE: u8 = 1 << 1;
/// No scalar is known to be in the register.
const NO_LANE: u8 = 1 << 2;

/// The scalars the instructions of `ir` leave in XMM0 at its returns:
/// [`FLOAT_LANE`] for `addss`, `movss` and their like, [`DOUBLE_LANE`] for
/// `cvtss2sd`, `movsd`, through copies between the registers. A zero is
/// either and adds nothing. [`NO_LANE`] where a call or anything else wrote
/// the register on some path, or the function also leaves by a jump. `index`
/// gives the blocks by address, `moved` the returns that go elsewhere.
fn returned_lanes(
    ir: &FunctionIr,
    abi: Abi,
    index: &BTreeMap<u64, usize>,
    moved: &BTreeMap<u64, bool>,
) -> u8 {
    let mut held_in: Vec<Option<[u8; 16]>> = vec![None; ir.blocks.len()];
    held_in[entry_block(ir)] = Some([NO_LANE; 16]);
    let mut work = vec![entry_block(ir)];
    let mut out = 0;
    let mut steps = 0;
    while let Some(position) = work.pop() {
        steps += 1;
        if steps > MAX_PASSES * ir.blocks.len() {
            return out | NO_LANE;
        }
        let block = &ir.blocks[position];
        let mut held = held_in[position].unwrap_or([NO_LANE; 16]);
        for instruction in &block.instructions {
            match step(instruction, ir.schema_version, &Sites::NONE) {
                Step::Plain { writes, .. } if instruction.status == LiftStatus::Exact => {
                    if writes != 0 {
                        let lane = scalar_lane(instruction, writes, &held);
                        for (register, slot) in held.iter_mut().enumerate() {
                            if writes & (1 << register) != 0 {
                                *slot = lane;
                            }
                        }
                    }
                }
                Step::Call { .. } => {
                    for (register, slot) in held.iter_mut().enumerate() {
                        if abi.volatile() & (1 << register) != 0 {
                            *slot = NO_LANE;
                        }
                    }
                }
                _ => held = [NO_LANE; 16],
            }
        }
        if let Some(last) = block.instructions.last() {
            for effect in &last.effects {
                match effect {
                    Effect::Return { .. } => {
                        let elsewhere = moved.contains_key(&last.address)
                            || overwrites_return_address(&block.instructions);
                        out |= if elsewhere { NO_LANE } else { held[0] };
                    }
                    Effect::Branch {
                        target: ControlTarget::Direct { address },
                        ..
                    } if !index.contains_key(address) => out |= NO_LANE,
                    Effect::Branch {
                        target: ControlTarget::Indirect { .. },
                        ..
                    } if block.successors.is_empty() => out |= NO_LANE,
                    _ => {}
                }
            }
        }
        for next in (block.successors.iter()).filter_map(|start| index.get(start).copied()) {
            let before = held_in[next];
            let mut joined = before.unwrap_or_default();
            for (slot, value) in joined.iter_mut().zip(&held) {
                *slot |= value;
            }
            if before != Some(joined) {
                held_in[next] = Some(joined);
                work.push(next);
            }
        }
    }
    out
}

/// What `instruction`, which writes the XMM registers `writes`, leaves in
/// them; 0 is a zero.
/// `held` is what the registers hold before it.
fn scalar_lane(instruction: &InstructionIr, writes: u16, held: &[u8; 16]) -> u8 {
    use iced_x86::{Decoder, DecoderOptions, OpKind, Register};
    let Some(bytes) = (0..instruction.bytes.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(instruction.bytes.get(at..at + 2)?, 16).ok())
        .collect::<Option<Vec<u8>>>()
    else {
        return NO_LANE;
    };
    if writes.count_ones() != 1 {
        return NO_LANE;
    }
    let decoded = Decoder::with_ip(64, &bytes, instruction.address, DecoderOptions::NONE).decode();
    let register = |operand: u32| {
        let register = (operand < decoded.op_count()
            && decoded.op_kind(operand) == OpKind::Register)
            .then(|| decoded.op_register(operand))?;
        register
            .is_xmm()
            .then(|| register as usize - Register::XMM0 as usize)
            .filter(|&number| number < 16)
    };
    let last = decoded.op_count().saturating_sub(1);
    use iced_x86::Mnemonic::*;
    match decoded.mnemonic() {
        // The bits above the one written stay, or come from a third register.
        Movss | Movsd | Vmovss | Vmovsd if register(last).is_some() => {
            match (register(0), register(last)) {
                (Some(own), Some(from)) if last == 1 && held[own] == held[from] => held[own],
                _ => NO_LANE,
            }
        }
        Movaps | Movapd | Movups | Movupd | Movdqa | Movdqu | Vmovaps | Vmovapd | Vmovups
        | Vmovupd | Vmovdqa | Vmovdqu => register(last).map_or(NO_LANE, |from| held[from]),
        Xorps | Xorpd | Pxor if register(0) == register(1) && register(1).is_some() => 0,
        Vxorps | Vxorpd | Vpxor if register(1) == register(2) && register(1).is_some() => 0,
        // `fabs` and a change of the sign.
        Andps | Andpd | Xorps | Xorpd if register(1).is_none() => {
            register(0).map_or(NO_LANE, |own| held[own])
        }
        Movss | Vmovss | Addss | Subss | Mulss | Divss | Sqrtss | Minss | Maxss | Cvtsd2ss
        | Cvtpd2ps | Cvtsi2ss | Vaddss | Vsubss | Vmulss | Vdivss | Vsqrtss | Vminss | Vmaxss
        | Vcvtsd2ss | Vcvtsi2ss => FLOAT_LANE,
        Movsd | Vmovsd | Addsd | Subsd | Mulsd | Divsd | Sqrtsd | Minsd | Maxsd | Cvtss2sd
        | Cvtsi2sd | Cvtps2pd | Vaddsd | Vsubsd | Vmulsd | Vdivsd | Vsqrtsd | Vminsd | Vmaxsd
        | Vcvtss2sd | Vcvtsi2sd => DOUBLE_LANE,
        _ => NO_LANE,
    }
}

/// The returns of `ir` that go through a return address their block
/// overwrote ([`overwrites_return_address`]): jumps through a pointer the
/// text does not show.
pub(crate) fn returns_through_stored_addresses(ir: &FunctionIr) -> Vec<u64> {
    ir.blocks
        .iter()
        .filter(|block| overwrites_return_address(&block.instructions))
        .filter_map(|block| block.instructions.last().map(|last| last.address))
        .collect()
}

/// The calls of `ir` whose return goes into a speculation trap: a block
/// of only `pause` and `lfence` that jumps to itself. A return thunk and a
/// retpoline make such a call, and their callee returns elsewhere (through
/// the address the call pushed popped, or one it stored): the call is
/// `ir`'s own return, or a jump through a pointer. By instruction address.
pub(crate) fn calls_into_traps(ir: &FunctionIr) -> Vec<u64> {
    let trap = |start: u64| {
        ir.blocks
            .iter()
            .find(|block| block.start == start)
            .is_some_and(|block| {
                block.successors == [start]
                    && block.instructions.split_last().is_some_and(|(last, rest)| {
                        last.effects.iter().any(|effect| {
                            matches!(
                                effect,
                                Effect::Branch {
                                    target: ControlTarget::Direct { address },
                                    condition: None,
                                } if *address == start
                            )
                        }) && rest.iter().all(|instruction| {
                            matches!(instruction.bytes.as_str(), "f390" | "0faee8")
                        })
                    })
            })
    };
    ir.blocks
        .iter()
        .filter_map(|block| {
            let last = block.instructions.last()?;
            let calls = last
                .effects
                .iter()
                .any(|effect| matches!(effect, Effect::Call { .. } | Effect::AbiCall { .. }));
            (calls && matches!(block.successors[..], [next] if trap(next))).then_some(last.address)
        })
        .collect()
}

/// Whether `instruction` jumps, unconditionally, through a pointer it
/// loads from `[base + displacement]` (no index): a call through a pointer
/// in tail position, such as a virtual call. A jump table's dispatch
/// scales an index, or adds a table entry to its base first.
fn jumps_through_pointer(instruction: &InstructionIr) -> bool {
    use crate::ir::{Location, Value};
    instruction.effects.iter().any(|effect| {
        matches!(
            effect,
            Effect::Branch {
                target: ControlTarget::Indirect {
                    value: Value::Read { location },
                },
                condition: None,
            } if matches!(
                location.as_ref(),
                Location::Memory { address, bits: 64 }
                    if address.base.is_some()
                        && address.index.is_none()
                        && address.segment.is_none()
                        && address.absolute.is_none()
            )
        )
    })
}

/// The slot a call through a pointer at a fixed address loads its target
/// from ([`pointer_slot`]).
pub(crate) fn call_slot(instruction: &InstructionIr) -> Option<u64> {
    instruction.effects.iter().find_map(|effect| match effect {
        Effect::Call { target } | Effect::AbiCall { target, .. } => pointer_slot(target),
        _ => None,
    })
}

/// By the address of each call (or jump) through a pointer in memory: the
/// register the address of the pointer is in, `r8` for `call [r8 + 0x80]` and
/// for `mov rax, [r8 + 0x80]; call rax` in one block.
pub(crate) fn table_registers(ir: &FunctionIr) -> BTreeMap<u64, String> {
    use crate::ir::{Location, Value};
    let through = |value: &Value| match value {
        Value::Read { location } => match location.as_ref() {
            Location::Memory { address, .. } if address.index.is_none() => {
                address.base.as_ref().map(|base| base.root.to_string())
            }
            _ => None,
        },
        _ => None,
    };
    let mut out = BTreeMap::new();
    for block in &ir.blocks {
        for (index, instruction) in block.instructions.iter().enumerate() {
            let target = instruction.effects.iter().find_map(|effect| match effect {
                Effect::Call {
                    target: ControlTarget::Indirect { value },
                }
                | Effect::AbiCall {
                    target: ControlTarget::Indirect { value },
                    ..
                }
                | Effect::Branch {
                    target: ControlTarget::Indirect { value },
                    condition: None,
                } => Some(value),
                _ => None,
            });
            let Some(target) = target else {
                continue;
            };
            let table = through(target).or_else(|| {
                let Value::Read { location } = target else {
                    return None;
                };
                let Location::Register { slice } = location.as_ref() else {
                    return None;
                };
                block.instructions[..index]
                    .iter()
                    .rev()
                    .find_map(|earlier| {
                        earlier.effects.iter().find_map(|effect| match effect {
                            Effect::Write {
                                destination: Location::Register { slice: written },
                                value,
                                ..
                            } if written.root == slice.root => Some(through(value)),
                            _ => None,
                        })
                    })?
            });
            if let Some(table) = table {
                out.insert(instruction.address, table);
            }
        }
    }
    out
}

/// The slot an unconditional jump through a pointer at a fixed address
/// loads its target from ([`pointer_slot`]).
fn jump_slot(instruction: &InstructionIr) -> Option<u64> {
    instruction.effects.iter().find_map(|effect| match effect {
        Effect::Branch {
            target,
            condition: None,
        } => pointer_slot(target),
        _ => None,
    })
}

/// Whether `instruction` may change what a System V call left in the
/// result registers (RAX, RDX, XMM0, XMM1): it writes one of them, calls,
/// or has an effect whose writes are not listed.
pub(crate) fn may_change_results(instruction: &InstructionIr, schema_version: u32) -> bool {
    const RESULTS: [&str; 4] = ["rax", "rdx", "xmm0", "xmm1"];
    let result = |name: &str| RESULTS.contains(&name);
    instruction.status != LiftStatus::Exact
        || instruction.effects.iter().any(|effect| match effect {
            Effect::Call { .. } | Effect::AbiCall { .. } | Effect::Opaque { .. } => true,
            Effect::BoundedOpaque { registers, .. } => registers.iter().any(|name| result(name)),
            _ => effect_variables(effect, schema_version).is_none_or(|(_, written)| {
                written
                    .iter()
                    .any(|variable| matches!(variable, Variable::Register { root } if result(root)))
            }),
        })
}

/// The returns of `function` (x86-64) that may go through a return address
/// other than the one the caller pushed, each with whether something the
/// function stores may be that address: the function stores into the
/// eight bytes of its return address (at the entry stack pointer, as an
/// offset of it however it is computed), anywhere, so each of its returns
/// may read what it stored (a retpoline does so, a jump through a pointer
/// the text does not show); or the stack pointer at the return is a known
/// offset from the entry one other than 0, so the return reads another
/// slot: one the function stores into, or one it does not (a return
/// thunk's frame pop, whose return is its caller's). A store of the
/// slot's own value back (`lock or [rsp], 0`) changes nothing.
pub(crate) fn moved_returns(function: &Function) -> BTreeMap<u64, bool> {
    let mut found = BTreeMap::new();
    let Some(sp) = function
        .vars
        .iter()
        .position(|var| matches!(&var.variable, Variable::Register { root } if root == "rsp"))
    else {
        return found;
    };
    let sp = sp as super::hir::VarId;
    // Read before the passes that fold `lea rdx, [rsp + 16]` into
    // `[rdx - 16]`: sums and differences are followed to the stack pointer.
    let offset = |value| super::calls::entry_stack_offset_through(function, value, sp);
    // The bytes each store writes, as offsets of the entry stack pointer.
    let stores: Vec<(i64, i64)> = function
        .blocks
        .iter()
        .flat_map(|block| &block.body)
        .filter_map(|&id| {
            let Op::Store { addr, v, .. } = &function.value(id).op else {
                return None;
            };
            let bytes = i64::from(function.value(*v).bits.div_ceil(8)).max(1);
            let start = offset(*addr)?;
            // The slot's own value written back (`lock or [rsp], 0`, the
            // barrier for a sequentially consistent fence) changes nothing.
            let reloaded = |value: super::hir::ValueId| {
                let value = function.value(value);
                matches!(value.op, Op::Load { addr: from, .. }
                    if offset(from) == Some(start) && value.bits == function.value(*v).bits)
            };
            let zero = |value: super::hir::ValueId| {
                matches!(function.value(value).op, Op::Const(constant) if constant.get() == 0)
            };
            let own = reloaded(*v)
                || matches!(function.value(*v).op,
                    Op::Bin(crate::ir::BinaryOp::Or | crate::ir::BinaryOp::Add | crate::ir::BinaryOp::Xor, a, b)
                        if (reloaded(a) && zero(b)) || (zero(a) && reloaded(b)))
                || matches!(function.value(*v).op,
                    Op::Bin(crate::ir::BinaryOp::Subtract, a, b) if reloaded(a) && zero(b));
            (!own).then(|| (start, start.saturating_add(bytes)))
        })
        .collect();
    let stored = |slot: i64| {
        stores
            .iter()
            .any(|&(start, end)| start < slot.saturating_add(8) && end > slot)
    };
    let entry_slot = stored(0);
    for block in &function.blocks {
        let Terminator::Return {
            values,
            target: None,
            ..
        } = &block.term
        else {
            continue;
        };
        let moved = values.iter().find_map(|&(loc, value)| {
            (loc == RetLoc::Preserved(sp))
                .then(|| offset(value))
                .flatten()
                .filter(|&offset| offset != 0)
        });
        let address = block
            .insn_count
            .checked_sub(1)
            .and_then(|last| function.insns.get((block.first_insn + last) as usize))
            .map(|insn| insn.address);
        let Some(address) = address else {
            continue;
        };
        if entry_slot {
            found.insert(address, true);
        } else if let Some(moved) = moved {
            found.insert(address, stored(moved));
        }
    }
    found
}

/// Whether `function` (x86-64) only discards the return address its
/// caller's call pushed and returns through the one above it: one block,
/// no store, no call, no register written but RSP, and a return with the
/// stack pointer eight bytes above the entry one. A return thunk calls
/// such a routine (`call L; pause; lfence; jmp; L: lea rsp, [rsp + 8];
/// ret`): the call is the thunk's own return, with every register as it
/// was.
pub(crate) fn pops_to_caller(function: &Function, ir: &FunctionIr) -> bool {
    let Some(sp) = function
        .vars
        .iter()
        .position(|var| matches!(&var.variable, Variable::Register { root } if root == "rsp"))
    else {
        return false;
    };
    let sp = sp as super::hir::VarId;
    let [block] = &function.blocks[..] else {
        return false;
    };
    let Terminator::Return {
        values,
        target: None,
        ..
    } = &block.term
    else {
        return false;
    };
    let quiet = block.body.iter().all(|&id| {
        !matches!(
            function.value(id).op,
            Op::Store { .. } | Op::Call(_) | Op::OpaqueEffect { .. } | Op::Intrinsic { .. }
        )
    }) && ir
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .all(|instruction| {
            instruction.status == LiftStatus::Exact
                && instruction.effects.iter().all(|effect| match effect {
                    Effect::Call { .. }
                    | Effect::AbiCall { .. }
                    | Effect::Opaque { .. }
                    | Effect::BoundedOpaque { .. } => false,
                    _ => effect_variables(effect, ir.schema_version).is_some_and(|(_, written)| {
                        written.iter().all(|variable| match variable {
                            Variable::Register { root } => root == "rsp",
                            Variable::Flags => true,
                            _ => false,
                        })
                    }),
                })
        });
    quiet
        && values.iter().any(|&(loc, value)| {
            loc == RetLoc::Preserved(sp)
                && super::calls::entry_stack_offset(function, value, sp) == Some(8)
        })
}

/// Whether the block's last instruction returns through a return address
/// the block itself overwrote, as a retpoline does (`mov [rsp], reg; ret`,
/// or `push reg; ret`): the return is then a jump through a pointer. The
/// block is read back from its return until the stack pointer changes
/// otherwise.
fn overwrites_return_address(instructions: &[InstructionIr]) -> bool {
    use crate::ir::Location;
    let Some((last, before)) = instructions.split_last() else {
        return false;
    };
    if !last
        .effects
        .iter()
        .any(|effect| matches!(effect, Effect::Return { .. }))
    {
        return false;
    }
    let stack = |slice: &crate::ir::RegisterSlice| &*slice.root == "rsp";
    for instruction in before.iter().rev() {
        let mut stored: Option<(i64, i64)> = None;
        let mut moves_stack = false;
        // The constant the instruction adds to the stack pointer, where
        // that is all it does to it (`pop`: 8).
        let mut raised: Option<i64> = None;
        for effect in &instruction.effects {
            match effect {
                // The slot's own value written back (`lock or [rsp], 0`,
                // the barrier compilers emit for a sequentially consistent
                // fence) leaves the return address as it was.
                Effect::Write {
                    destination, value, ..
                } if keeps_own_value(destination, value) => {}
                Effect::Write {
                    destination: Location::Memory { address, bits },
                    ..
                } if address.base.as_ref().is_some_and(stack) && address.index.is_none() => {
                    let start = address.displacement;
                    stored = Some((start, start.saturating_add(i64::from(*bits) / 8)));
                }
                Effect::Write {
                    destination: Location::Register { slice },
                    value,
                    ..
                } if stack(slice) => {
                    moves_stack = true;
                    raised = match value {
                        crate::ir::Value::Binary {
                            op: crate::ir::BinaryOp::Add,
                            left,
                            right,
                            ..
                        } if matches!(&**left, crate::ir::Value::Read { location }
                                if matches!(&**location, Location::Register { slice } if stack(slice))) =>
                        {
                            match **right {
                                crate::ir::Value::Constant { value, .. } => Some(value as i64),
                                _ => None,
                            }
                        }
                        _ => None,
                    };
                }
                Effect::Write { .. } => {}
                // Anything else that may store or move the stack: stop.
                _ if instruction.status != LiftStatus::Exact => return false,
                _ => {}
            }
        }
        match (stored, moves_stack) {
            // A store whose bytes overlap the return address.
            (Some((start, end)), false) if start < 8 && end > 0 => return true,
            // A push: the stack pointer moves onto what it stored.
            (Some((-8, 0)), true) => return true,
            // A pop into memory addressed by the stack pointer: its
            // address is the old pointer's, the return's is the raised
            // one (`push rdi; pop qword ptr [rsp]` writes RDI over the
            // return address).
            (Some((start, end)), true)
                if raised.is_some_and(|by| by > 0 && start - by < 8 && end - by > 0) =>
            {
                return true;
            }
            (_, true) => return false,
            _ => {}
        }
    }
    false
}

/// Whether writing `value` to `destination` leaves it as it was: the
/// destination's own value read, or it ORed, added, XORed or subtracted
/// with zero.
fn keeps_own_value(destination: &crate::ir::Location, value: &crate::ir::Value) -> bool {
    use crate::ir::{BinaryOp, Value};
    let own =
        |value: &Value| matches!(value, Value::Read { location } if **location == *destination);
    let zero =
        |value: &crate::ir::Value| matches!(value, crate::ir::Value::Constant { value: 0, .. });
    match value {
        Value::Read { .. } => own(value),
        Value::Binary {
            op: BinaryOp::Or | BinaryOp::Add | BinaryOp::Xor,
            left,
            right,
            ..
        } => (own(left) && zero(right)) || (zero(left) && own(right)),
        Value::Binary {
            op: BinaryOp::Subtract,
            left,
            right,
            ..
        } => own(left) && zero(right),
        _ => false,
    }
}

/// The return instructions that some path reaches with a value the
/// function wrote to XMM0 since its entry or its last call.
pub(crate) fn written_at_returns(ir: &FunctionIr) -> BTreeSet<u64> {
    let index: BTreeMap<u64, usize> = ir
        .blocks
        .iter()
        .enumerate()
        .map(|(position, block)| (block.start, position))
        .collect();
    let mut written_in = vec![false; ir.blocks.len()];
    let mut returns = BTreeSet::new();
    for _ in 0..MAX_PASSES {
        let mut changed = false;
        for (position, block) in ir.blocks.iter().enumerate() {
            let mut written = written_in[position];
            for instruction in &block.instructions {
                match step(instruction, ir.schema_version, &Sites::NONE) {
                    Step::Plain { writes, .. } => written |= writes & 1 != 0,
                    Step::Call { .. } | Step::Unknown => written = false,
                }
            }
            if let Some(last) = block.instructions.last()
                && written
                && last
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::Return { .. }))
            {
                returns.insert(last.address);
            }
            for next in block
                .successors
                .iter()
                .filter_map(|start| index.get(start).copied())
            {
                if written && !written_in[next] {
                    written_in[next] = true;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    returns
}

/// A value written for a return alone ([`written_for_return`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Written {
    /// It is more than a load, which a volatile read makes as well.
    pub computed: bool,
    /// The function returns it. Not where only its own loop reads it, under
    /// Microsoft x64: cl.exe keeps such a loop also for a variable nothing
    /// uses after it (`for (...) { float w = x; g(s); x = y * 0.5f; y = w; }`).
    pub sure: bool,
}

/// Whether an instruction writes a value to the XMM register `register`
/// that reaches a return and that nothing else needs on any path: the
/// function returns it, since a compiler makes no value nothing uses. An
/// instruction that computes only such a value needs nothing itself (a
/// loop's running sum reads itself). `fixed` names the instructions that
/// load what the image holds in a read-only section, a number of the source.
pub(crate) fn written_for_return(
    ir: &FunctionIr,
    abi: Abi,
    register: u8,
    fixed: &BTreeSet<u64>,
) -> Option<Written> {
    let unread = || written_unread(ir, register, fixed, Reads::Every);
    if abi == Abi::Microsoft
        && let Some(computed) = unread()
    {
        return Some(Written {
            computed,
            sure: true,
        });
    }
    written_unread(ir, register, fixed, Reads::Needed).map(|computed| Written {
        computed,
        sure: abi == Abi::SystemV,
    })
}

/// What counts as a need of a register's value ([`written_unread`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reads {
    /// Every read, that of an instruction whose own result nothing needs too.
    Every,
    /// The reads of instructions whose result something needs.
    Needed,
}

/// [`written_for_return`]: whether the value is computed.
fn written_unread(
    ir: &FunctionIr,
    register: u8,
    fixed: &BTreeSet<u64>,
    count: Reads,
) -> Option<bool> {
    let own = 1u16 << register;
    let index: BTreeMap<u64, usize> = ir
        .blocks
        .iter()
        .enumerate()
        .map(|(position, block)| (block.start, position))
        .collect();
    // Before `instruction`, the registers something other than a return's
    // `register` needs, given those after it.
    let before = |instruction: &InstructionIr, after: u16| {
        // An instruction lifted in part may read what it does not say.
        let partly = instruction
            .effects
            .iter()
            .any(|effect| matches!(effect, Effect::BoundedOpaque { .. }));
        match step(instruction, ir.schema_version, &Sites::NONE) {
            plain @ Step::Plain { reads, .. } if !partly => {
                live_before(plain, after, Abi::SystemV)
                    | if count == Reads::Every { reads } else { 0 }
            }
            _ => u16::MAX,
        }
    };
    let after_block = |block: &crate::ir::IrBlock, needed: &[u16]| {
        let last = block
            .instructions
            .last()
            .map_or(&[][..], |last| &last.effects);
        if last
            .iter()
            .any(|effect| matches!(effect, Effect::Return { .. }))
        {
            return !own;
        }
        let leaves = block.successors.is_empty()
            || last.iter().any(|effect| {
                matches!(
                    effect,
                    Effect::Branch { target: ControlTarget::Direct { address }, .. }
                        if !index.contains_key(address)
                )
            });
        // Code that is not here may read the register.
        block
            .successors
            .iter()
            .map(|start| index.get(start).map_or(u16::MAX, |&next| needed[next]))
            .fold(if leaves { u16::MAX } else { 0 }, |all, one| all | one)
    };
    let mut needed = vec![0u16; ir.blocks.len()];
    settle(|| {
        let mut changed = false;
        for (position, block) in ir.blocks.iter().enumerate().rev() {
            let entry = block
                .instructions
                .iter()
                .rev()
                .fold(after_block(block, &needed), |after, instruction| {
                    before(instruction, after)
                });
            changed |= needed[position] != entry;
            needed[position] = entry;
        }
        changed
    })?;
    // Whether the block starts with a value written for a return alone, by
    // whether it is computed.
    let mut held_at = vec![[false; 2]; ir.blocks.len()];
    let mut returned = [false; 2];
    settle(|| {
        let mut changed = false;
        for (position, block) in ir.blocks.iter().enumerate() {
            let mut after = vec![after_block(block, &needed)];
            for instruction in block.instructions.iter().rev() {
                after.push(before(instruction, after[after.len() - 1]));
            }
            after.pop();
            let mut held = held_at[position];
            for (instruction, after) in block.instructions.iter().zip(after.into_iter().rev()) {
                match step(instruction, ir.schema_version, &Sites::NONE) {
                    Step::Plain { writes, .. } if writes & own != 0 => {
                        held = [false; 2];
                        if after & own == 0 {
                            let made = fixed.contains(&instruction.address)
                                || computes(instruction, ir.schema_version);
                            held[usize::from(made)] = true;
                        }
                    }
                    Step::Plain { .. } => {}
                    _ => held = [false; 2],
                }
            }
            if (block.instructions.last()).is_some_and(|last| {
                (last.effects.iter()).any(|effect| matches!(effect, Effect::Return { .. }))
            }) {
                returned = [returned[0] | held[0], returned[1] | held[1]];
                continue;
            }
            for next in (block.successors.iter()).filter_map(|start| index.get(start).copied()) {
                for (into, from) in held_at[next].iter_mut().zip(held) {
                    changed |= from && !*into;
                    *into |= from;
                }
            }
        }
        changed
    })?;
    (returned != [false; 2]).then_some(returned[1])
}

/// Run `pass` until it changes nothing; `None` where [`MAX_PASSES`] are too
/// few.
fn settle(mut pass: impl FnMut() -> bool) -> Option<()> {
    (0..MAX_PASSES).any(|_| !pass()).then_some(())
}

/// Whether XMM1 may hold the second part of a structure at the returns: a
/// value the function wrote reaches one, or the argument it received there
/// and reads (`return {sum, b};`), and none is reached with an entry value
/// nothing reads. What a call left there is no sign of either.
pub(crate) fn second_held(ir: &FunctionIr) -> bool {
    const WRITTEN: u8 = 1;
    const ENTRY: u8 = 2;
    let own = 1u16 << 1;
    let index: BTreeMap<u64, usize> = (ir.blocks.iter().enumerate())
        .map(|(position, block)| (block.start, position))
        .collect();
    let mut held_at = vec![0u8; ir.blocks.len()];
    if let Some(&first) = index.get(&ir.entry) {
        held_at[first] = ENTRY;
    }
    let (mut returned, mut read) = (0, false);
    let settled = settle(|| {
        let mut changed = false;
        for (position, block) in ir.blocks.iter().enumerate() {
            let mut held = held_at[position];
            for instruction in &block.instructions {
                match step(instruction, ir.schema_version, &Sites::NONE) {
                    Step::Plain { reads, writes, .. } => {
                        read |= held & ENTRY != 0 && reads & own != 0;
                        if writes & own != 0 {
                            held = WRITTEN;
                        }
                    }
                    _ => held = 0,
                }
            }
            if (block.instructions.last()).is_some_and(|last| {
                (last.effects.iter()).any(|effect| matches!(effect, Effect::Return { .. }))
            }) {
                returned |= held;
            }
            for next in (block.successors.iter()).filter_map(|start| index.get(start).copied()) {
                changed |= held & !held_at[next] != 0;
                held_at[next] |= held;
            }
        }
        changed
    });
    // Too many passes: the note names it rather than say nothing.
    settled.is_none() || returned != 0 && (returned & ENTRY == 0 || read)
}

/// Whether no path leaves in RAX, at a return, a value made for it: every
/// instruction whose write of RAX reaches a return has a reader on some
/// path, of RAX or of the flags the instruction set (`mov eax, 0x100; test
/// [rcx], ax`, a loop's counter, `and eax, 1; jne`), or is a call. Such a
/// value was made for that reader, so it says nothing of the result. An
/// instruction not lifted whole leaves the question open: no.
pub(crate) fn rax_spent(ir: &FunctionIr) -> bool {
    let rax = Variable::Register { root: "rax".into() };
    let index: BTreeMap<u64, usize> = (ir.blocks.iter().enumerate())
        .map(|(position, block)| (block.start, position))
        .collect();
    // The writes of RAX it holds, and those whose flags still stand.
    let mut reaching: Vec<[BTreeSet<u64>; 2]> = vec![Default::default(); ir.blocks.len()];
    let (mut read, mut returned) = (BTreeSet::new(), BTreeSet::new());
    for _ in 0..MAX_PASSES {
        let mut changed = false;
        for (position, block) in ir.blocks.iter().enumerate() {
            let [mut held, mut flags] = reaching[position].clone();
            for instruction in &block.instructions {
                let call = (instruction.effects.iter())
                    .any(|effect| matches!(effect, Effect::Call { .. } | Effect::AbiCall { .. }));
                let (mut reads, mut writes) = (BTreeSet::new(), Vec::new());
                for effect in &instruction.effects {
                    match effect_variables(effect, ir.schema_version) {
                        Some((one, other)) => {
                            reads.extend(one);
                            writes.extend(other);
                        }
                        None if call => {}
                        None => return false,
                    }
                }
                if reads.contains(&rax) {
                    read.extend(held.iter().copied());
                }
                if reads.contains(&Variable::Flags) {
                    read.extend(flags.iter().copied());
                }
                if call {
                    held.clear();
                    flags.clear();
                    continue;
                }
                if instruction.status != LiftStatus::Exact {
                    return false;
                }
                let made = BTreeSet::from([instruction.address]);
                let own = writes.contains(&rax);
                if writes.contains(&Variable::Flags) {
                    flags = if own { made.clone() } else { BTreeSet::new() };
                }
                if own {
                    held = made;
                }
            }
            if (block.instructions.last()).is_some_and(|last| {
                (last.effects.iter()).any(|effect| matches!(effect, Effect::Return { .. }))
            }) {
                returned.extend(held.iter().copied());
            }
            for next in (block.successors.iter()).filter_map(|start| index.get(start).copied()) {
                for (into, from) in reaching[next].iter_mut().zip([&held, &flags]) {
                    let before = into.len();
                    into.extend(from.iter().copied());
                    changed |= into.len() != before;
                }
            }
        }
        if !changed {
            return returned.is_subset(&read);
        }
    }
    false
}

/// Whether `instruction` computes what it writes from registers.
fn computes(instruction: &InstructionIr, schema_version: u32) -> bool {
    let mut read = false;
    for effect in &instruction.effects {
        // The value of an instruction lifted in part is not known.
        let Some((reads, _)) = effect_variables(effect, schema_version) else {
            return false;
        };
        if reads.iter().any(|variable| *variable == Variable::Memory)
            && !reads.iter().any(|variable| xmm(variable).is_some())
        {
            return false;
        }
        read |= !reads.is_empty();
    }
    read
}

/// Whether some return of the function is reached with XMM0 still
/// holding the value it had at entry (no instruction or call having
/// written it on that path), and whether an instruction reads that entry
/// value: a floating-point parameter the function may hand back unchanged.
pub(crate) fn entry_xmm0_at_returns(ir: &FunctionIr) -> (bool, bool) {
    let index: BTreeMap<u64, usize> = ir
        .blocks
        .iter()
        .enumerate()
        .map(|(position, block)| (block.start, position))
        .collect();
    let mut entry_in = vec![false; ir.blocks.len()];
    if let Some(&first) = index.get(&ir.entry) {
        entry_in[first] = true;
    }
    let (mut returned, mut read) = (false, false);
    for _ in 0..MAX_PASSES {
        let mut changed = false;
        for (position, block) in ir.blocks.iter().enumerate() {
            let mut entry = entry_in[position];
            for instruction in &block.instructions {
                match step(instruction, ir.schema_version, &Sites::NONE) {
                    Step::Plain { reads, writes, .. } => {
                        read |= entry && reads & 1 != 0;
                        if writes & 1 != 0 {
                            entry = false;
                        }
                    }
                    Step::Call { .. } | Step::Unknown => entry = false,
                }
            }
            if entry
                && block.instructions.last().is_some_and(|last| {
                    last.effects
                        .iter()
                        .any(|effect| matches!(effect, Effect::Return { .. }))
                })
            {
                returned = true;
            }
            for next in block
                .successors
                .iter()
                .filter_map(|start| index.get(start).copied())
            {
                if entry && !entry_in[next] {
                    entry_in[next] = true;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    (returned, read)
}

/// The number of XMM0 to XMM3 a register name gives.
pub(crate) fn argument_register(name: &str) -> Option<u8> {
    argument_register_of(name, Abi::Microsoft)
}

/// Whether a parameter of a function of `convention` named `name` is a
/// floating-point argument register: XMM0 to XMM3 under Microsoft x64,
/// XMM0 to XMM7 under System V.
pub(crate) fn float_parameter(convention: Option<crate::ir::CallConvention>, name: &str) -> bool {
    let abi = match convention {
        Some(crate::ir::CallConvention::MicrosoftX64) => Abi::Microsoft,
        Some(crate::ir::CallConvention::SysvAmd64) => Abi::SystemV,
        _ => return false,
    };
    argument_register_of(name, abi).is_some()
}

/// The number of an argument register of `abi` a register name gives.
pub(crate) fn argument_register_of(name: &str, abi: Abi) -> Option<u8> {
    let index: u8 = name.strip_prefix("xmm")?.parse().ok()?;
    (usize::from(index) < abi.arguments()).then_some(index)
}

/// The places whose value the text of a recovered function shows: an XMM
/// register among the displayed arguments of a call, and XMM0 as the value
/// a return statement shows.
pub(crate) fn rendered(function: &Function, calls: &CallTable, abi: Abi) -> Sites {
    let mut sites = Sites::default();
    for call in &calls.calls {
        let Some(insn) = function.insns.get(call.instruction as usize) else {
            continue;
        };
        if call.possible_result(function) {
            continue;
        }
        for arg in call.displayed_arguments() {
            if let ArgPlace::Register(var) = arg.place
                && arg.float.is_some()
                && let Some(register) = argument_register_of(&function.var_name(var), abi)
            {
                *sites.arguments.entry(insn.address).or_default() |= 1 << register;
            }
        }
    }
    for block in &function.blocks {
        let Terminator::Return { values, .. } = &block.term else {
            continue;
        };
        // A proven two-register result with an XMM register shows it.
        let pair = function
            .result_pair
            .is_some_and(|proof| proof.pair != super::return_uses::ResultPair::RaxRdx)
            && super::emit::pair_returned(function, values).is_some();
        if block.insn_count == 0
            || (!pair && super::emit::float_returned(function, values).is_none())
        {
            continue;
        }
        // The return statement stands for the block's last instruction.
        let last = block.first_insn + block.insn_count - 1;
        if let Some(insn) = function.insns.get(last as usize) {
            sites.returns.insert(insn.address);
        }
    }
    sites
}

/// Drop the floating-point issues of the places the recovered text shows
/// (see [`rendered`]). `function` carries the issues [`report`] gave it
/// from the same `ir`. Returns the calls and jumps, by the address of the
/// instruction, whose XMM argument registers (bit N for XMM N) stay out of
/// the text.
pub(crate) fn discharge(
    ir: &FunctionIr,
    function: &mut Function,
    calls: &CallTable,
    abi: Abi,
) -> BTreeMap<u64, u8> {
    // Issues that did not fit were only counted: which ones is not known.
    let counted = function.omitted_issues > 0;
    if !counted
        && !(function.issues.iter()).any(|issue| {
            matches!(
                issue.kind,
                IssueKind::FloatReturnNotRendered | IssueKind::FloatCallArgumentNotRendered
            )
        })
    {
        return BTreeMap::new();
    }
    let shown = rendered(function, calls, abi);
    let masked = |mask: fn(&super::calls::RecoveredCall) -> u8| -> BTreeSet<(u64, u8)> {
        calls
            .calls
            .iter()
            .filter_map(|call| Some((function.insns.get(call.instruction as usize)?, mask(call))))
            .flat_map(|(insn, mask)| {
                (0..abi.arguments() as u8)
                    .filter(move |register| mask & (1 << register) != 0)
                    .map(move |register| (insn.address, register))
            })
            .collect()
    };
    // What the callee is proven not to look at is no argument of the call.
    let untouched = masked(|call| call.float_untouched);
    // Nor one past the numbers its symbols say it takes.
    let past = masked(|call| call.float_past);
    let alone = function.rax_result == Some(super::return_type::RaxResult::Alone);
    // A place the text shows needs nothing more. A register an
    // instruction read before the place may hold a temporary: it needs
    // nothing more either once the value is shown through what read it,
    // which the analysis finds with the shown places counted as readers.
    // A register nothing read was written for its place, and keeps its
    // issue until that place shows it.
    let still: BTreeSet<(u64, u8)> = hidden(ir, &shown, abi)
        .iter()
        .map(|entry| (entry.site, entry.register))
        .collect();
    // A register call recovery found ambiguous (`calls::ambiguous_floats`)
    // keeps its issue: the text shows the integer register of its position.
    let withheld = masked(|call| call.float_withheld);
    let remaining: Vec<Hidden> = hidden(ir, &Sites::NONE, abi)
        .into_iter()
        .filter(|entry| match entry.kind {
            // Nor is a value the code read already a result where RAX is
            // set for the return alone.
            IssueKind::FloatReturnNotRendered => {
                !shown.returns.contains(&entry.site) && !(alone && entry.read)
            }
            _ if untouched.contains(&(entry.site, entry.register)) => false,
            _ => {
                withheld.contains(&(entry.site, entry.register))
                    || (!past.contains(&(entry.site, entry.register))
                        && shown.shown(entry.site) & (1 << entry.register) == 0
                        && !(entry.read && !still.contains(&(entry.site, entry.register))))
            }
        })
        .collect();
    let mut unshown = BTreeMap::new();
    for entry in &remaining {
        if entry.kind == IssueKind::FloatCallArgumentNotRendered {
            *unshown.entry(entry.site).or_insert(0) |= 1 << entry.register;
        }
    }
    if counted {
        return unshown;
    }
    let remaining: Vec<Issue> = remaining
        .iter()
        .map(|entry| Issue {
            kind: entry.kind,
            address: Some(entry.definition),
        })
        .collect();
    function.issues.retain(|issue| {
        !matches!(
            issue.kind,
            IssueKind::FloatReturnNotRendered | IssueKind::FloatCallArgumentNotRendered
        ) || remaining.contains(issue)
    });
    unshown
}

/// The issues of a lifted Microsoft x64 function, sorted and without
/// duplicates. An issue's address is the instruction that left the value.
pub(crate) fn unrendered(ir: &FunctionIr, abi: Abi) -> Vec<Issue> {
    unrendered_with(ir, &Sites::NONE, abi)
}

/// [`unrendered`] when the text shows the XMM registers of `rendered` at
/// its calls and jumps and XMM0 at its returns.
fn unrendered_with(ir: &FunctionIr, rendered: &Sites, abi: Abi) -> Vec<Issue> {
    let mut issues: Vec<Issue> = hidden(ir, rendered, abi)
        .iter()
        .map(|entry| Issue {
            kind: entry.kind,
            address: Some(entry.definition),
        })
        .collect();
    issues.sort_by_key(|issue| (issue.kind, issue.address));
    issues.dedup();
    issues
}

/// Every place of a lifted Microsoft x64 function that needs a value the
/// text does not show, with the instruction that left the value. The text
/// shows the XMM registers of `rendered` at its calls and jumps and XMM0
/// at its returns.
pub(crate) fn hidden(ir: &FunctionIr, rendered: &Sites, abi: Abi) -> Vec<Hidden> {
    let arguments_of = abi.arguments();
    let index: BTreeMap<u64, usize> = ir
        .blocks
        .iter()
        .enumerate()
        .map(|(position, block)| (block.start, position))
        .collect();
    let steps: Vec<Vec<Step>> = ir
        .blocks
        .iter()
        .map(|block| {
            block
                .instructions
                .iter()
                .map(|instruction| step(instruction, ir.schema_version, rendered))
                .collect()
        })
        .collect();
    let successors: Vec<Vec<usize>> = ir
        .blocks
        .iter()
        .map(|block| {
            block
                .successors
                .iter()
                .filter_map(|start| index.get(start).copied())
                .collect()
        })
        .collect();
    let exits: Vec<Exit> = ir
        .blocks
        .iter()
        .map(|block| {
            let Some(last) = block.instructions.last() else {
                return Exit::Other;
            };
            let leaves = |target: &ControlTarget| match target {
                ControlTarget::Direct { address } => !index.contains_key(address),
                _ => block.successors.is_empty(),
            };
            if last
                .effects
                .iter()
                .any(|effect| matches!(effect, Effect::Return { .. }))
            {
                Exit::Return
            } else if last.effects.iter().any(|effect| {
                matches!(effect, Effect::Branch { target, condition: None } if leaves(target))
            }) {
                Exit::Leave
            } else {
                Exit::Other
            }
        })
        .collect();

    // What the text shows of the registers where a block leaves the
    // function: XMM0 at a rendered return, the argument registers of a
    // rendered jump.
    let exit_shown: Vec<u16> = ir
        .blocks
        .iter()
        .zip(&exits)
        .map(|(block, exit)| {
            let Some(last) = block.instructions.last() else {
                return 0;
            };
            match exit {
                Exit::Return => u16::from(rendered.returns.contains(&last.address)),
                Exit::Leave => u16::from(rendered.shown(last.address)),
                Exit::Other => 0,
            }
        })
        .collect();
    // Backward: the registers shown at the start of each block.
    let mut live_in = vec![0_u16; ir.blocks.len()];
    let live_out = |live_in: &[u16], block: usize| {
        successors[block]
            .iter()
            .fold(exit_shown[block], |all, &next| all | live_in[next])
    };
    for _ in 0..MAX_PASSES {
        let mut changed = false;
        for block in (0..ir.blocks.len()).rev() {
            let mut live = live_out(&live_in, block);
            for &step in steps[block].iter().rev() {
                live = live_before(step, live, abi);
            }
            if live != live_in[block] {
                live_in[block] = live;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    // Forward: for XMM0 to XMM3, the instruction that left a value the
    // text does not show, at the start of each block.
    // With the instruction: whether another has read the register since,
    // and whether a call that leaves the register alone lies between.
    type Held = [Option<(u64, bool, bool)>; MAX_ARGUMENTS];
    let arguments = |held: &Held, site: u64| {
        let held = *held;
        (0..arguments_of).filter_map(move |register| {
            held[register].map(|(definition, read, _)| Hidden {
                kind: IssueKind::FloatCallArgumentNotRendered,
                definition,
                site,
                register: register as u8,
                read,
            })
        })
    };
    let merge = |into: &mut Held, from: &Held| {
        let mut changed = false;
        for (slot, value) in into.iter_mut().zip(from) {
            let merged = match (*slot, *value) {
                (Some((a, read_a, past_a)), Some((b, read_b, past_b))) => {
                    Some((a.min(b), read_a || read_b, past_a && past_b))
                }
                (a, b) => a.or(b),
            };
            changed |= merged != *slot;
            *slot = merged;
        }
        changed
    };
    let mut hidden_in = vec![[None; MAX_ARGUMENTS]; ir.blocks.len()];
    let mut issues = Vec::new();
    // The last pass runs once more after the fixed point and reports.
    let mut settled = false;
    for pass in 0..=MAX_PASSES {
        // Without a fixed point the last pass still reports what it has.
        let report = settled || pass == MAX_PASSES;
        let mut changed = false;
        for block in 0..ir.blocks.len() {
            // What the text shows after each instruction of the block.
            let mut after = vec![0_u16; steps[block].len()];
            let mut live = live_out(&live_in, block);
            for (position, &step) in steps[block].iter().enumerate().rev() {
                after[position] = live;
                live = live_before(step, live, abi);
            }
            let mut hidden = hidden_in[block];
            for (position, instruction) in ir.blocks[block].instructions.iter().enumerate() {
                match steps[block][position] {
                    Step::Plain { reads, writes, .. } => {
                        for (register, slot) in hidden.iter_mut().enumerate().take(arguments_of) {
                            if reads & (1 << register) != 0
                                && let Some((_, read, _)) = slot
                            {
                                *read = true;
                            }
                            if writes & (1 << register) != 0 {
                                *slot = (after[position] & (1 << register) == 0).then_some((
                                    instruction.address,
                                    false,
                                    false,
                                ));
                            }
                        }
                    }
                    Step::Call { kept, .. } => {
                        if report {
                            issues.extend(arguments(&hidden, instruction.address));
                        }
                        // A value the callee leaves in place was there for
                        // it: at a later call it is an argument again or a
                        // leftover, as one an instruction read.
                        for (register, slot) in hidden.iter_mut().enumerate() {
                            *slot = slot
                                .filter(|_| kept & (1 << register) != 0)
                                .map(|(definition, ..)| (definition, true, true));
                        }
                    }
                    Step::Unknown => hidden = [None; MAX_ARGUMENTS],
                }
            }
            if report && let Some(last) = ir.blocks[block].instructions.last() {
                match exits[block] {
                    // What a call was given is no result for lying in XMM0
                    // still: `returns_across_kept_calls` says where it is.
                    Exit::Return => issues.extend(hidden[0].filter(|&(.., past)| !past).map(
                        |(definition, read, _)| Hidden {
                            kind: IssueKind::FloatReturnNotRendered,
                            definition,
                            site: last.address,
                            register: 0,
                            read,
                        },
                    )),
                    Exit::Leave => issues.extend(arguments(&hidden, last.address)),
                    Exit::Other => {}
                }
            }
            for &next in &successors[block] {
                changed |= merge(&mut hidden_in[next], &hidden);
            }
        }
        if report {
            break;
        }
        settled = !changed;
    }
    issues.sort_by_key(|entry| {
        (
            entry.kind,
            entry.definition,
            entry.site,
            entry.register,
            entry.read,
        )
    });
    issues.dedup();
    issues
}

/// Add the issues of [`unrendered`] to a function built from `ir`.
pub(crate) fn report(ir: &FunctionIr, function: &mut Function, abi: Abi) {
    for issue in unrendered(ir, abi) {
        if function.issues.contains(&issue) {
            continue;
        }
        if function.issues.len() < MAX_ISSUES {
            function.issues.push(issue);
        } else {
            function.omitted_issues += 1;
        }
    }
    function
        .issues
        .sort_by_key(|issue| (issue.kind, issue.address));
}

#[cfg(test)]
mod tests {
    //! Expected issues are worked out from the instruction listing beside
    //! each case and the Microsoft x64 convention.

    use super::*;
    use crate::ir::lift_function_for_schema;

    /// A value nothing reads before the return is the result; one a compare,
    /// a store or a call reads as well may be left over from that.
    #[test]
    fn a_value_written_for_the_return_alone_is_the_result() {
        let mul: &[u8] = &[0xf3, 0x0f, 0x59, 0xc1]; // mulss xmm0, xmm1
        let load: &[u8] = &[0xf3, 0x0f, 0x10, 0x01]; // movss xmm0, [rcx]
        let compare: &[u8] = &[0x0f, 0x2f, 0xc1]; // comiss xmm0, xmm1
        let store: &[u8] = &[0xf3, 0x0f, 0x11, 0x01]; // movss [rcx], xmm0
        let copy: &[u8] = &[0x0f, 0x28, 0xc2]; // movaps xmm0, xmm2
        let clear: &[u8] = &[0x0f, 0x57, 0xc0]; // xorps xmm0, xmm0
        let ret: &[u8] = &[0xc3];
        for (instructions, expected) in [
            (vec![mul, ret], Some(true)),
            (vec![load, ret], Some(false)),
            (vec![clear, ret], Some(true)),
            (vec![mul, compare, ret], None),
            (vec![mul, store, ret], None),
            (vec![mul, store, copy, ret], Some(true)),
            (vec![ret], None),
        ] {
            assert_eq!(
                written_for_return(&lifted(&instructions), Abi::Microsoft, 0, &BTreeSet::new()),
                expected.map(|computed| Written {
                    computed,
                    sure: true
                }),
                "{instructions:02x?}"
            );
        }
    }

    /// A sum only its own loop reads is made for the return; one the loop
    /// also stores may be left over. A number loaded from the image's
    /// constants is one of the source.
    #[test]
    fn a_running_sum_is_made_for_the_return() {
        let clear: &[u8] = &[0x0f, 0x57, 0xc0]; // xorps xmm0, xmm0
        let add: &[u8] = &[0xf3, 0x0f, 0x58, 0x01]; // addss xmm0, [rcx]
        let store: &[u8] = &[0xf3, 0x0f, 0x11, 0x02]; // movss [rdx], xmm0
        let count: &[u8] = &[0xff, 0xc8]; // dec eax
        let ret: &[u8] = &[0xc3];
        for (body, expected) in [
            (vec![add, count], Some(true)),
            (vec![add, store, count], None),
        ] {
            // The body runs once or more: its block leads to itself.
            let mut ir = lifted(&[&[clear], body.as_slice(), &[ret]].concat());
            let mut first = ir.blocks.remove(0);
            let mut last = first.clone();
            last.instructions = first.instructions.split_off(1 + body.len());
            let mut round = first.clone();
            round.instructions = first.instructions.split_off(1);
            for block in [&mut round, &mut last] {
                block.start = block.instructions[0].address;
            }
            first.successors = vec![round.start];
            round.successors = vec![round.start, last.start];
            ir.blocks = vec![first, round, last];
            for (abi, sure) in [(Abi::SystemV, true), (Abi::Microsoft, false)] {
                assert_eq!(
                    written_for_return(&ir, abi, 0, &BTreeSet::new()),
                    expected.map(|computed| Written { computed, sure }),
                    "{body:02x?}"
                );
            }
        }
        let load: &[u8] = &[0xf3, 0x0f, 0x10, 0x01]; // movss xmm0, [rcx]
        let ir = lifted(&[load, ret]);
        let first = BTreeSet::from([ir.entry]);
        assert_eq!(
            written_for_return(&ir, Abi::Microsoft, 0, &first),
            Some(Written {
                computed: true,
                sure: true
            })
        );
    }

    /// What an instruction reads, or whose flags one reads, was not made
    /// for the return.
    #[test]
    fn a_value_in_rax_an_instruction_reads_is_spent() {
        let mask: &[u8] = &[0xb8, 0, 1, 0, 0]; // mov eax, 0x100
        let test: &[u8] = &[0x66, 0x85, 0x01]; // test [rcx], ax
        let less: &[u8] = &[0x83, 0xe8, 0x01]; // sub eax, 1
        let differs: &[u8] = &[0x0f, 0x95, 0xc1]; // setne cl
        let ret: &[u8] = &[0xc3];
        for (instructions, expected) in [
            (vec![mask, test, ret], true),
            (vec![mask, ret], false),
            (vec![mask, test, less, ret], false),
            (vec![less, differs, ret], true),
            (vec![test, less, ret], false),
            (vec![ret], true),
        ] {
            assert_eq!(
                rax_spent(&lifted(&instructions)),
                expected,
                "{instructions:02x?}"
            );
        }
    }

    /// The last write of XMM0 says how wide the number is, whichever register
    /// it was made in; what a call or a vector operation leaves is no scalar.
    #[test]
    fn the_scalar_a_function_leaves_has_the_width_of_its_last_operation() {
        let single: &[u8] = &[0xf3, 0x0f, 0x59, 0xc1]; // mulss xmm0, xmm1
        let double: &[u8] = &[0xf2, 0x0f, 0x10, 0x01]; // movsd xmm0, [rcx]
        let widen: &[u8] = &[0xf3, 0x0f, 0x5a, 0xc0]; // cvtss2sd xmm0, xmm0
        let narrow: &[u8] = &[0xf2, 0x0f, 0x5a, 0xc0]; // cvtsd2ss xmm0, xmm0
        let other: &[u8] = &[0xf2, 0x0f, 0x58, 0xd1]; // addsd xmm2, xmm1
        let copy: &[u8] = &[0x0f, 0x28, 0xc2]; // movaps xmm0, xmm2
        let part: &[u8] = &[0xf3, 0x0f, 0x10, 0xc2]; // movss xmm0, xmm2
        let clear: &[u8] = &[0x0f, 0x57, 0xc0]; // xorps xmm0, xmm0
        let vector: &[u8] = &[0x0f, 0x58, 0xc1]; // addps xmm0, xmm1
        let call: &[u8] = &[0xe8, 0, 0x10, 0, 0]; // call
        let ret: &[u8] = &[0xc3];
        let leaves = |ir: &FunctionIr| {
            let index = (ir.blocks.iter().enumerate())
                .map(|(position, block)| (block.start, position))
                .collect();
            returned_lanes(ir, Abi::Microsoft, &index, &BTreeMap::new())
        };
        for (instructions, expected) in [
            (vec![single, ret], FLOAT_LANE),
            (vec![double, ret], DOUBLE_LANE),
            (vec![single, widen, ret], DOUBLE_LANE),
            (vec![double, narrow, ret], FLOAT_LANE),
            (vec![other, single, ret], FLOAT_LANE),
            (vec![other, single, copy, ret], DOUBLE_LANE),
            (vec![double, part, ret], NO_LANE),
            (vec![clear, ret], 0),
            (vec![double, vector, ret], NO_LANE),
            (vec![double, call, ret], NO_LANE),
            (vec![call, single, ret], FLOAT_LANE),
            (vec![ret], NO_LANE),
        ] {
            let ir = lifted(&instructions);
            assert_eq!(leaves(&ir), expected, "{instructions:02x?}");
        }
        // Two returns, one of a `double` and one of what a call leaves.
        let mut ir = lifted(&[double, ret, call, ret]);
        let mut first = ir.blocks.remove(0);
        let mut second = first.clone();
        second.instructions = first.instructions.split_off(2);
        second.start = second.instructions[0].address;
        let mut head = first.clone();
        head.start = 0x900;
        head.instructions.clear();
        head.successors = vec![first.start, second.start];
        ir.entry = head.start;
        first.successors.clear();
        ir.blocks = vec![head, first, second];
        assert_eq!(leaves(&ir), DOUBLE_LANE | NO_LANE);
    }

    /// The issues of one block of a PE32+ x86-64 graph at 0x1000 with
    /// these instructions.
    fn issues(instructions: &[&[u8]]) -> Vec<(IssueKind, u64)> {
        unrendered(&lifted(instructions), Abi::Microsoft)
            .into_iter()
            .map(|issue| (issue.kind, issue.address.unwrap()))
            .collect()
    }

    fn lifted(instructions: &[&[u8]]) -> FunctionIr {
        let mut graph = super::super::macho_cleanup::tests::fixture();
        graph.architecture = "x86_64".to_owned();
        graph.format = "pe".to_owned();
        graph.exception_cleanup = None;
        graph.call_targets.clear();
        graph.blocks.truncate(1);
        graph.blocks[0].successors.clear();
        let template = graph.blocks[0].instructions[0].clone();
        graph.blocks[0].start = 0x1000;
        graph.entry = 0x1000;
        graph.blocks[0].instructions.clear();
        let mut address = 0x1000;
        for bytes in instructions {
            let mut record = template.clone();
            record.address = address;
            record.size = bytes.len() as u32;
            record.bytes = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
            record.flow = "next".to_owned();
            record.text = String::new();
            address += bytes.len() as u64;
            graph.blocks[0].instructions.push(record);
        }
        lift_function_for_schema(&graph, crate::ir::X86_PACKED_CONVERT_IR_SCHEMA_VERSION)
    }

    /// What a body does with the RAX it is called with.
    #[test]
    fn the_rax_a_body_is_called_with() {
        use crate::decompile::register_flow::{EntryRax, entry_rax};
        const RET: &[u8] = &[0xc3];
        let found = |instructions: &[&[u8]]| entry_rax(&lifted(instructions));
        let used = |instructions: &[&[u8]]| found(instructions).used;
        // mov eax, [rcx]; ret
        assert_eq!(found(&[&[0x8b, 0x01], RET]), EntryRax::default());
        // add rcx, rax; ret, and cmove rax, rcx; ret
        assert!(used(&[&[0x48, 0x01, 0xc1], RET]));
        assert!(used(&[&[0x48, 0x0f, 0x44, 0xc1], RET]));
        // xor eax, eax reads nothing; mov al, 1 leaves the rest in place.
        assert!(!used(&[&[0x31, 0xc0], &[0x48, 0x01, 0xc1], RET]));
        assert!(used(&[&[0xb0, 1], &[0x48, 0x01, 0xc1], RET]));
        // syscall, and call rdx: what runs there may read it.
        assert!(used(&[&[0x0f, 0x05], RET]));
        assert!(used(&[&[0xff, 0xd2], RET]));
        // A call hands it on and answers in it.
        let called = found(&[CALL, &[0x48, 0x01, 0xc1], RET]);
        assert!(!called.used);
        assert_eq!(called.passed.into_iter().collect::<Vec<_>>(), [0x1015]);
    }

    /// `movaps xmm1, xmm3; call; jmp 0x1000`, entered at 0x1100: the block
    /// at 0x1000, before the entry, is not where the function starts.
    #[test]
    fn a_function_starts_at_its_entry_and_not_at_its_lowest_block() {
        let mut ir = lifted(&[&[0x0f, 0x28, 0xcb], CALL, &[0xe9, 0xf3, 0xfe, 0xff, 0xff]]);
        let mut entry = ir.blocks[0].clone();
        entry.start = 0x1100;
        entry.successors = vec![0x1000];
        ir.blocks[0] = lifted(&[RET]).blocks.remove(0);
        ir.blocks.push(entry);
        ir.entry = 0x1100;
        let (handed, _) = entries_handed_on(&ir, Abi::Microsoft, &[]);
        let handed: Vec<(u8, u8)> = handed.iter().map(|&(_, from, to)| (from, to)).collect();
        assert_eq!(handed, [(0, 0), (2, 2), (3, 1), (3, 3)]);
    }

    /// `float second(float a, float b) { return b; }` is
    /// `movaps xmm0, xmm1; ret`: XMM1 is an argument though no arithmetic
    /// reads it. XMM0 at a plain `ret` may be nobody's.
    #[test]
    fn an_argument_moved_to_the_result_register_is_read() {
        let read = |code: &[&[u8]]| entries_handed_on(&lifted(code), Abi::Microsoft, &[]).1;
        assert_eq!(read(&[&[0x0f, 0x28, 0xc1], RET]), 0b10);
        assert_eq!(read(&[&[0x0f, 0x28, 0xc3], RET]), 0b1000);
        assert_eq!(read(&[RET]), 0);
    }

    const RET: &[u8] = &[0xc3];
    const CALL: &[u8] = &[0xe8, 0x10, 0, 0, 0];
    use IssueKind::{FloatCallArgumentNotRendered as Argument, FloatReturnNotRendered as Return};

    #[test]
    fn a_return_address_written_back_unchanged_is_not_overwritten() {
        // lock or qword [rsp], 0; ret: the fence GCC emits for a
        // sequentially consistent barrier keeps the return address.
        let fence: &[u8] = &[0xf0, 0x48, 0x83, 0x0c, 0x24, 0x00];
        assert!(returns_through_stored_addresses(&lifted(&[fence, RET])).is_empty());
        // add qword [rsp], 0 likewise.
        let add: &[u8] = &[0x48, 0x83, 0x04, 0x24, 0x00];
        assert!(returns_through_stored_addresses(&lifted(&[add, RET])).is_empty());
        // or qword [rsp], 1 and mov [rsp], rcx do change it: a jump.
        let or_one: &[u8] = &[0x48, 0x83, 0x0c, 0x24, 0x01];
        assert_eq!(
            returns_through_stored_addresses(&lifted(&[or_one, RET])),
            vec![0x1005]
        );
        let store: &[u8] = &[0x48, 0x89, 0x0c, 0x24];
        assert_eq!(
            returns_through_stored_addresses(&lifted(&[store, RET])),
            vec![0x1004]
        );
    }

    #[test]
    fn a_value_left_in_xmm0_at_a_return_is_reported_unless_the_text_shows_it() {
        // cvtsi2sd xmm0, ecx; ret: the result exists only in XMM0.
        assert_eq!(
            issues(&[&[0xf2, 0x0f, 0x2a, 0xc1], RET]),
            [(Return, 0x1000)]
        );
        // mov eax, ecx; ret: no XMM register is written.
        assert_eq!(issues(&[&[0x8b, 0xc1], RET]), []);
        // cvtsi2sd xmm4, ecx; ret: XMM4 returns nothing.
        assert_eq!(issues(&[&[0xf2, 0x0f, 0x2a, 0xe1], RET]), []);
        // cvtsi2sd xmm0, ecx; movq rax, xmm0; ret: a general register
        // carries the value into the text.
        assert_eq!(
            issues(&[
                &[0xf2, 0x0f, 0x2a, 0xc1],
                &[0x66, 0x48, 0x0f, 0x7e, 0xc0],
                RET
            ]),
            []
        );
        // xorps xmm0, xmm0; movups [rcx], xmm0; ret: the store shows it.
        assert_eq!(issues(&[&[0x0f, 0x57, 0xc0], &[0x0f, 0x11, 0x01], RET]), []);
        // movss xmm0, [rcx]; comiss xmm0, xmm1; ret: the compare shows it.
        assert_eq!(
            issues(&[&[0xf3, 0x0f, 0x10, 0x01], &[0x0f, 0x2f, 0xc1], RET]),
            []
        );
        // cvtsi2sd xmm0, ecx; mulsd xmm1, xmm0; ret: the only reader leaves
        // its own result in XMM1, which nothing shows.
        assert_eq!(
            issues(&[&[0xf2, 0x0f, 0x2a, 0xc1], &[0xf2, 0x0f, 0x59, 0xc8], RET]),
            [(Return, 0x1000)]
        );
        // cvtsi2sd xmm1, ecx; movaps xmm0, xmm1; ret: the copy is what
        // reaches the return.
        assert_eq!(
            issues(&[&[0xf2, 0x0f, 0x2a, 0xc9], &[0x0f, 0x28, 0xc1], RET]),
            [(Return, 0x1004)]
        );
        // cvtdq2pd xmm0, xmm0; ret: a packed conversion is no different.
        assert_eq!(
            issues(&[&[0xf3, 0x0f, 0xe6, 0xc0], RET]),
            [(Return, 0x1000)]
        );
    }

    #[test]
    fn a_call_takes_hidden_arguments_and_leaves_its_own_result() {
        // cvtsi2ss xmm1, ecx; call; ret: XMM1 is the second argument. After
        // the call XMM0 holds the callee's value, which the call shows.
        assert_eq!(
            issues(&[&[0xf3, 0x0f, 0x2a, 0xc9], CALL, RET]),
            [(Argument, 0x1000)]
        );
        // call; ret: nothing of this function's is in XMM0.
        assert_eq!(issues(&[CALL, RET]), []);
        // call; addss xmm0, xmm1; ret: computed from the callee's value.
        assert_eq!(
            issues(&[CALL, &[0xf3, 0x0f, 0x58, 0xc1], RET]),
            [(Return, 0x1005)]
        );
        // cvtsi2ss xmm4, ecx; call; ret: XMM4 passes no argument.
        assert_eq!(issues(&[&[0xf3, 0x0f, 0x2a, 0xe1], CALL, RET]), []);
        // movss xmm2, [rcx]; movss [rdx], xmm2; call; ret: the store shows it.
        assert_eq!(
            issues(&[
                &[0xf3, 0x0f, 0x10, 0x11],
                &[0xf3, 0x0f, 0x11, 0x12],
                CALL,
                RET
            ]),
            []
        );
        // cvtsi2ss xmm1, ecx; jmp rax: a jump out of the function is a call
        // whose callee returns to this function's caller.
        assert_eq!(
            issues(&[&[0xf3, 0x0f, 0x2a, 0xc9], &[0xff, 0xe0]]),
            [(Argument, 0x1000)]
        );
        // cvtsi2sd xmm0, ecx; cvtsi2ss xmm3, edx; call; ret: both.
        assert_eq!(
            issues(&[
                &[0xf2, 0x0f, 0x2a, 0xc1],
                &[0xf3, 0x0f, 0x2a, 0xda],
                CALL,
                RET
            ]),
            [(Argument, 0x1000), (Argument, 0x1004)]
        );
    }

    #[test]
    fn sites_keep_a_register_nothing_read_apart_from_one_an_instruction_read() {
        // cvtsi2sd xmm0, ecx; cvtsi2ss xmm3, edx; call; cvtsi2sd xmm0, ecx; ret:
        // two registers written for the call at 0x1008, and XMM0 written
        // for the return at 0x1011.
        let ir = lifted(&[
            &[0xf2, 0x0f, 0x2a, 0xc1],
            &[0xf3, 0x0f, 0x2a, 0xda],
            CALL,
            &[0xf2, 0x0f, 0x2a, 0xc1],
            RET,
        ]);
        let found = sites(&ir);
        assert_eq!(found.arguments, BTreeMap::from([(0x1008, 0b1001)]));
        assert!(found.spare.is_empty());
        assert_eq!(found.returns, BTreeSet::from([0x1011]));
        assert_eq!(found.shown(0x1008), 0b1001);
        assert_eq!(found.shown(0x1000), 0);

        // movss xmm1, [rcx]; movss xmm0, [rdx]; addss xmm0, xmm1; call; ret:
        // XMM0 holds the sum, written for the call at 0x100c. The addition
        // read XMM1, which may be its temporary.
        let ir = lifted(&[
            &[0xf3, 0x0f, 0x10, 0x09],
            &[0xf3, 0x0f, 0x10, 0x02],
            &[0xf3, 0x0f, 0x58, 0xc1],
            CALL,
            RET,
        ]);
        let found = sites(&ir);
        assert_eq!(found.arguments, BTreeMap::from([(0x100c, 0b01)]));
        assert_eq!(found.spare, BTreeMap::from([(0x100c, 0b10)]));
        assert!(found.returns.is_empty());
        assert_eq!(found.shown(0x100c), 0b11);

        // With XMM0 shown at the call, what was read into it is shown.
        let shown = Sites {
            arguments: BTreeMap::from([(0x100c, 0b01)]),
            ..Sites::default()
        };
        assert_eq!(unrendered_with(&ir, &shown, Abi::Microsoft), []);
        // With nothing shown there, both instructions are reported: the
        // one that left XMM1 and the one that left XMM0.
        assert_eq!(
            unrendered_with(&ir, &Sites::NONE, Abi::Microsoft)
                .iter()
                .map(|issue| issue.address.unwrap())
                .collect::<Vec<_>>(),
            [0x1000, 0x1008]
        );
        // A shown return does not show what reaches a call.
        let shown = Sites {
            returns: BTreeSet::from([0x1011]),
            ..Sites::default()
        };
        assert_eq!(unrendered_with(&ir, &shown, Abi::Microsoft).len(), 2);

        // cvtsi2ss xmm1, ecx; jmp rax: a jump out of the function is a
        // place like a call.
        let found = sites(&lifted(&[&[0xf3, 0x0f, 0x2a, 0xc9], &[0xff, 0xe0]]));
        assert_eq!(found.arguments, BTreeMap::from([(0x1004, 0b10)]));

        // mov eax, ecx; ret: no place.
        assert_eq!(sites(&lifted(&[&[0x8b, 0xc1], RET])), Sites::default());
    }

    #[test]
    fn a_value_read_on_another_way_was_not_written_for_the_call() {
        use crate::decompile::ssa_build::tests::{
            block, branch, call, compare, constant, function, read, write,
        };
        // 0: rdx = 7; r8 = 9; if (rcx) goto 0x10
        // 4: compare rdx, 7
        // 0x10: call
        let found = read_elsewhere(
            &function(vec![
                block(
                    0,
                    &[0x10, 4],
                    vec![
                        write("rdx", constant(7)),
                        write("r8", constant(9)),
                        compare(read("rcx"), constant(0)),
                        branch(0x10, Some("e")),
                    ],
                ),
                block(4, &[0x10], vec![compare(read("rdx"), constant(7))]),
                block(
                    0x10,
                    &[],
                    vec![call(crate::ir::CallConvention::MicrosoftX64, None)],
                ),
            ]),
            Abi::Microsoft,
        );
        // R8 is written for the call alone; RCX and R9 are not written.
        assert_eq!(found.get(&0x10), Some(&0b1011));
    }

    #[test]
    fn a_test_against_zero_and_a_move_to_another_place_are_no_use_of_their_own() {
        use crate::decompile::ssa_build::tests::{
            block, branch, call, compare, constant, function, read, write,
        };
        // 0: rdx = 7; r8 = 9; r9 = 5; if (rdx == 0) goto 0x10
        // 5: call
        // 0x10: rdx = r8; compare r9, 5; call
        let ir = function(vec![
            block(
                0,
                &[5, 0x10],
                vec![
                    write("rdx", constant(7)),
                    write("r8", constant(9)),
                    write("r9", constant(5)),
                    compare(read("rdx"), constant(0)),
                    branch(0x10, Some("e")),
                ],
            ),
            block(
                5,
                &[],
                vec![call(crate::ir::CallConvention::MicrosoftX64, None)],
            ),
            block(
                0x10,
                &[],
                vec![
                    write("rdx", read("r8")),
                    compare(read("r9"), constant(5)),
                    call(crate::ir::CallConvention::MicrosoftX64, None),
                ],
            ),
        ]);
        // All but RCX have another reader; only R9 has one that computes
        // with it. RCX was never written.
        let elsewhere = read_elsewhere(&ir, Abi::Microsoft);
        assert_eq!(elsewhere.get(&5), Some(&0b1111));
        let for_more = read_for_more(&ir, Abi::Microsoft);
        assert_eq!(for_more.get(&5), Some(&0b1001));
    }

    #[test]
    fn a_value_written_before_a_call_that_passes_it_over_waits_for_the_next_one() {
        use crate::decompile::ssa_build::tests::{
            block, branch, call, compare, constant, function, read, write,
        };
        let abi = crate::ir::CallConvention::MicrosoftX64;
        // 0: rcx = 1; rdx = 7; r8 = 9; r9 = 5; compare r9, 5; if .. goto 0x20
        // 0x10: call
        // 0x11: call
        // 0x20: rdx = 3; call
        let ir = function(vec![
            block(
                0,
                &[0x10, 0x20],
                vec![
                    write("rcx", constant(1)),
                    write("rdx", constant(7)),
                    write("r8", constant(9)),
                    write("r9", constant(5)),
                    compare(read("r9"), constant(5)),
                    branch(0x20, Some("e")),
                ],
            ),
            block(0x10, &[0x20], vec![call(abi, None), call(abi, None)]),
            block(0x20, &[], vec![write("rdx", constant(3)), call(abi, None)]),
        ]);
        let spare = read_integers(&ir, Abi::Microsoft);
        let found = |passes: u8| carried(&ir, Abi::Microsoft, &spare, |_| passes);
        // The first call is handed the values themselves; `spare` names none
        // but R9 there, which an instruction read.
        assert_eq!(found(0b1110).get(&0x10), None);
        // The second one: RCX may be the first call's.
        assert_eq!(found(0b1110).get(&0x11), Some(&0b0110));
        assert_eq!(found(0).get(&0x11), None);
        // RDX is written again on both ways to the third one, R8 kept over two
        // calls on one of them; `spare` has only what no way brings unread.
        assert_eq!(found(0b1110).get(&0x21), None);
        assert_eq!(found(0b1111).len(), 1);
    }

    #[test]
    fn an_unmodeled_instruction_that_writes_xmm0_is_reported_too() {
        // vaddsd xmm0, xmm0, xmm1; ret: opaque under schema 48, and its
        // write of XMM0 is what reaches the return.
        assert_eq!(
            issues(&[&[0xc5, 0xfb, 0x58, 0xc1], RET]),
            [(Return, 0x1000)]
        );
    }
}
