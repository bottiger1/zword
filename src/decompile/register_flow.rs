//! What x86-64 machine code keeps in registers over its own calls.
//!
//! A convention says which registers a call may destroy, and a compiler that
//! knows the callee's code knows better: GCC (`-fipa-ra`) and MSVC keep a
//! value in a volatile register across a call of a function that leaves the
//! register alone. That a callee destroys a register is therefore a claim,
//! and it needs evidence here: code of the callee, or of a function it calls,
//! that writes the register, or a call no compiler sees into (through a
//! pointer or an import), before which every compiler gives up its volatile
//! registers. A limit reached, a body not found and a register that cannot
//! be followed leave the answer open, and whoever asks takes an open answer
//! for "may still be there".
//!
//! The registers of a mask ([`Registers`]) are numbered as x86 encodes them:
//! bit N for general-purpose register N (RAX, RCX, RDX, RBX, ...), bit
//! `16 + N` for XMM N of the first eight.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use iced_x86::{
    ConditionCode, Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory,
    Mnemonic, OpAccess, OpKind, Register,
};

use super::callee_reads::{Destination, FLOAT_READS_SHIFT};
use super::calls::argument_registers;
use crate::ir::{CallConvention, ControlTarget, Effect, FunctionIr, InstructionIr, Location};

/// A set of registers, as the module says.
pub type Registers = u32;

/// The bit of XMM0 in [`Registers`].
const VECTOR_SHIFT: u32 = 16;
/// The bit of XMM0 among those [`left_alone`] adds for the XMM registers no
/// code reads.
pub const UNTOUCHED_SHIFT: u32 = 24;

/// The register of `name` (`"r8"`, `"xmm2"`), as its bit's number.
pub fn number(name: &str) -> Option<usize> {
    if let Some(vector) = name.strip_prefix("xmm") {
        return vector
            .parse()
            .ok()
            .filter(|&vector: &usize| vector < 8)
            .map(|vector| 16 + vector);
    }
    GENERAL.iter().position(|register| *register == name)
}

/// The general-purpose registers in the order x86 numbers them.
const GENERAL: [&str; 16] = [
    "rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13",
    "r14", "r15",
];

/// The registers a call may destroy under `convention`.
pub fn volatile(convention: CallConvention) -> Registers {
    let general = 1 | 1 << 1 | 1 << 2 | 0b1111 << 8;
    match convention {
        CallConvention::SysvAmd64 => general | 1 << 6 | 1 << 7 | 0xff << 16,
        _ => general | 0x3f << 16,
    }
}

/// The general-purpose registers volatile under both conventions.
const VOLATILE_EVERYWHERE: Registers = 0b1111_0000_0111;

/// Which registers one body writes, itself and through what it calls: the
/// parts [`written`] puts together.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Writes {
    /// Registers an instruction writes, anywhere and in any part.
    pub own: Registers,
    /// Registers an instruction reads, anywhere and in any part, or may
    /// read: all of them for one whose reads nothing lists.
    pub reads: Registers,
    /// A call or a jump through a pointer: what is there may use every
    /// volatile register, and no compiler takes it for less.
    pub unseen: bool,
    /// Calls and jumps out by address, and through pointer slots at a
    /// fixed address (an import's).
    pub callees: Vec<u64>,
    pub slots: Vec<u64>,
    /// Volatile registers a `pop` writes: a routine in assembly that saves
    /// its caller's registers (a profiling hook) hands them back.
    pub popped: Registers,
    /// This is every instruction of the body, and it leaves by returns and
    /// jumps alone: a register not in `own` is one the body never writes.
    pub whole: bool,
}

/// One condition of a value that outlived calls: the callee of this address
/// (or behind this slot) left this register alone.
pub type Survived = (u64, u8);

/// What may become of the entry value of an argument register after a call
/// of the body that may have left it in its register.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Late {
    /// An instruction reads it, code not known receives it, or it is
    /// returned.
    Used,
    /// The function at the address receives it in the register of this bit
    /// of [`argument_registers`].
    Passed(u64, u32),
    /// Still in RDX where a System V function returns: the second half of a
    /// result only if it returns one of two registers.
    Returned,
    /// It stands in the register of a bit at a call through the slot at an
    /// address: a use, but what the text lists there may be declared.
    Through(u64, u32),
}

/// The integer argument registers whose entry value may be read after a
/// call, each fact true only if every callee named kept the value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LateUses {
    pub conditions: Vec<Survived>,
    /// The bit of the register received, what becomes of it, and the
    /// `conditions` (by index) it needs.
    pub facts: Vec<(u32, Late, u128)>,
}

/// How many alternatives a register keeps before they are taken together.
const MAX_WAYS: usize = 6;
/// Conditions or callees one body numbers; what lies past them is left out,
/// which claims less.
const MAX_NAMED: usize = 127;

/// Adds `way` to `ways`, a list of sets none of which holds another. Fewer
/// members claim less, so past the limit the common members stand for all.
///
/// With `proof` a way claims more the fewer members it has: past the limit
/// further ways are left out instead.
fn add_way(ways: &mut Vec<u128>, way: u128, proof: bool) -> bool {
    if ways.iter().any(|known| known & !way == 0) {
        return false;
    }
    ways.retain(|known| way & !known != 0);
    if proof && ways.len() >= MAX_WAYS {
        return false;
    }
    ways.push(way);
    if ways.len() > MAX_WAYS {
        let common = ways.iter().fold(u128::MAX, |all, way| all & way);
        *ways = vec![common];
    }
    true
}

/// Numbers `item` in `names`.
fn numbered<T: PartialEq>(names: &mut Vec<T>, item: T) -> Option<u32> {
    if let Some(known) = names.iter().position(|name| *name == item) {
        return Some(known as u32);
    }
    (names.len() < MAX_NAMED).then(|| {
        names.push(item);
        names.len() as u32 - 1
    })
}

enum Callee {
    /// Code of the image, by address.
    Direct(u64),
    /// Through the pointer at a fixed address.
    Slot(u64),
    Unseen,
}

struct Step<'a> {
    source: &'a InstructionIr,
    decoded: Instruction,
    reads: Registers,
    writes: Registers,
    /// Registers written whole: nothing of the value before is left.
    whole: Registers,
    /// Registers written only when a condition holds (`cmove`): the value
    /// before may be the one after.
    maybe: Registers,
    call: Option<(Callee, Option<CallConvention>)>,
}

/// The bit of `register`, when it is one of a mask's.
fn bit(register: Register) -> Registers {
    let full = register.full_register();
    if full.is_gpr() {
        1 << full.number()
    } else if full.is_vector_register() && full.number() < 8 {
        1 << (16 + full.number())
    } else {
        0
    }
}

/// The instruction its bytes give; `None` when they do not decode.
fn decode(source: &InstructionIr) -> Option<Instruction> {
    let bytes = crate::ir::decode_hex(source.bytes.as_str())?;
    let decoded = Decoder::with_ip(64, &bytes, source.address, DecoderOptions::NONE).decode();
    (!decoded.is_invalid()).then_some(decoded)
}

/// The instruction with the registers it names; `None` when its bytes do
/// not decode.
fn step<'a>(source: &'a InstructionIr, factory: &mut InstructionInfoFactory) -> Option<Step<'a>> {
    let decoded = decode(source)?;
    let (mut reads, mut writes, mut whole, mut maybe) = (0, 0, 0, 0);
    // `vzeroupper` leaves the XMM registers alone.
    let clears_upper = decoded.mnemonic() == Mnemonic::Vzeroupper;
    for used in factory.info(&decoded).used_registers() {
        let register = used.register();
        let mask = if clears_upper { 0 } else { bit(register) };
        match used.access() {
            OpAccess::None | OpAccess::NoMemAccess => {}
            OpAccess::Read | OpAccess::CondRead => reads |= mask,
            OpAccess::Write => {
                writes |= mask;
                // A 32-bit write clears the rest; a vector write may leave
                // the upper lanes.
                if register.is_gpr() && register.size() >= 4 {
                    whole |= mask;
                }
            }
            OpAccess::CondWrite => {
                writes |= mask;
                maybe |= mask;
            }
            OpAccess::ReadWrite | OpAccess::ReadCondWrite => {
                reads |= mask;
                writes |= mask;
            }
        }
    }
    let call = source.effects.iter().find_map(|effect| {
        let (target, convention) = match effect {
            Effect::AbiCall {
                target, convention, ..
            } => (target, Some(*convention)),
            Effect::Call { target } => (target, None),
            _ => return None,
        };
        let callee = match target {
            ControlTarget::Direct { address } => Callee::Direct(*address),
            _ => crate::callee_effects::pointer_slot(target).map_or(Callee::Unseen, Callee::Slot),
        };
        Some((callee, convention))
    });
    Some(Step {
        source,
        decoded,
        reads,
        writes,
        whole: whole & !reads,
        maybe,
        call,
    })
}

/// A memory operand an instruction on vector registers, or one that converts
/// a number to an integer, reads, `[base + offset]` with nothing else in the address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VectorRead {
    pub address: u64,
    pub base: &'static str,
    pub offset: i64,
    pub bytes: u32,
}

/// The [`VectorRead`]s of `ir`, by instruction address.
pub fn vector_reads(ir: &FunctionIr) -> Vec<VectorRead> {
    let mut factory = InstructionInfoFactory::new();
    let mut found = Vec::new();
    for source in ir.blocks.iter().flat_map(|block| &block.instructions) {
        let Some(decoded) = decode(source) else {
            continue;
        };
        if !(0..decoded.op_count()).any(|at| {
            decoded.op_kind(at) == OpKind::Register && decoded.op_register(at).is_vector_register()
        }) && !converts_to_integer(decoded.mnemonic())
        {
            continue;
        }
        for memory in factory.info(&decoded).used_memory() {
            if memory.index() != Register::None
                || !memory.base().is_gpr64()
                || matches!(memory.segment(), Register::FS | Register::GS)
                || !matches!(memory.access(), OpAccess::Read | OpAccess::ReadWrite)
            {
                continue;
            }
            found.push(VectorRead {
                address: source.address,
                base: GENERAL[memory.base().number()],
                offset: memory.displacement() as i64,
                bytes: memory.memory_size().size() as u32,
            });
        }
    }
    found.sort_unstable_by_key(|read| read.address);
    found
}

/// A memory operand an instruction on vector registers reads whose address
/// adds two registers, one of them scaled or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexedRead {
    pub address: u64,
    pub registers: [&'static str; 2],
    pub offset: i64,
}

/// The [`IndexedRead`]s of `ir`, by instruction address.
pub fn indexed_reads(ir: &FunctionIr) -> Vec<IndexedRead> {
    let mut factory = InstructionInfoFactory::new();
    let mut found = Vec::new();
    for source in ir.blocks.iter().flat_map(|block| &block.instructions) {
        let Some(decoded) = decode(source) else {
            continue;
        };
        if !(0..decoded.op_count()).any(|at| {
            decoded.op_kind(at) == OpKind::Register && decoded.op_register(at).is_vector_register()
        }) && !converts_to_integer(decoded.mnemonic())
        {
            continue;
        }
        for memory in factory.info(&decoded).used_memory() {
            if memory.index().is_gpr64()
                && memory.base().is_gpr64()
                && !matches!(memory.segment(), Register::FS | Register::GS)
                && matches!(memory.access(), OpAccess::Read | OpAccess::ReadWrite)
            {
                found.push(IndexedRead {
                    address: source.address,
                    registers: [
                        GENERAL[memory.base().number()],
                        GENERAL[memory.index().number()],
                    ],
                    offset: memory.displacement() as i64,
                });
            }
        }
    }
    found.sort_unstable_by_key(|read| read.address);
    found
}

/// Bytes of memory an instruction reads or whose address it takes, `[base +
/// offset]` with nothing else in the address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperandRead {
    pub address: u64,
    pub base: &'static str,
    pub offset: i64,
    pub bytes: u32,
    /// They are the operand of scalar single-precision arithmetic or of a
    /// comparison, or MOVSS loads them and such an instruction takes them
    /// from the register on some path.
    pub single: bool,
}

/// The [`OperandRead`]s of `ir`, by instruction address.
pub fn operand_reads(ir: &FunctionIr) -> Vec<OperandRead> {
    let mut factory = InstructionInfoFactory::new();
    let blocks: Vec<Vec<Option<Instruction>>> = ir
        .blocks
        .iter()
        .map(|block| block.instructions.iter().map(decode).collect())
        .collect();
    let mut found = Vec::new();
    for (index, block) in blocks.iter().enumerate() {
        for (at, decoded) in block.iter().enumerate() {
            let Some(decoded) = decoded else {
                continue;
            };
            for memory in factory.info(decoded).used_memory() {
                if memory.index() != Register::None
                    || !memory.base().is_gpr64()
                    || matches!(memory.segment(), Register::FS | Register::GS)
                    || matches!(memory.access(), OpAccess::Write | OpAccess::None)
                {
                    continue;
                }
                let loaded = decoded.op_register(0);
                found.push(OperandRead {
                    address: decoded.ip(),
                    base: GENERAL[memory.base().number()],
                    offset: memory.displacement() as i64,
                    bytes: memory.memory_size().size() as u32,
                    single: takes_single(decoded.mnemonic())
                        || matches!(decoded.mnemonic(), Mnemonic::Movss | Mnemonic::Vmovss)
                            && loaded.is_xmm()
                            && taken_as_single(ir, &blocks, (index, at + 1), loaded),
                });
            }
        }
    }
    found.sort_unstable_by_key(|read| read.address);
    found
}

/// Whether the instruction makes an integer of a `float` or `double`: its
/// operand may be in memory, and no vector register is named then.
fn converts_to_integer(mnemonic: Mnemonic) -> bool {
    use Mnemonic::*;
    matches!(
        mnemonic,
        Cvtss2si
            | Cvttss2si
            | Cvtsd2si
            | Cvttsd2si
            | Vcvtss2si
            | Vcvttss2si
            | Vcvtsd2si
            | Vcvttsd2si
    )
}

/// Whether the source operand of the instruction is one `float`.
fn takes_single(mnemonic: Mnemonic) -> bool {
    use Mnemonic::*;
    matches!(
        mnemonic,
        Addss
            | Subss
            | Mulss
            | Divss
            | Minss
            | Maxss
            | Sqrtss
            | Comiss
            | Ucomiss
            | Cvtss2sd
            | Cvtss2si
            | Cvttss2si
            | Vaddss
            | Vsubss
            | Vmulss
            | Vdivss
            | Vminss
            | Vmaxss
            | Vsqrtss
            | Vcomiss
            | Vucomiss
            | Vcvtss2sd
            | Vcvtss2si
            | Vcvttss2si
    )
}

/// Whether, on some path from the instruction `from` (block and index), a
/// scalar single-precision instruction takes the low lane of `register`
/// before anything writes it. Copies are not followed.
fn taken_as_single(
    ir: &FunctionIr,
    blocks: &[Vec<Option<Instruction>>],
    from: (usize, usize),
    register: Register,
) -> bool {
    let places = places(ir);
    let mut factory = InstructionInfoFactory::new();
    let mut seen = BTreeSet::new();
    let mut work = vec![from];
    'paths: while let Some((index, start)) = work.pop() {
        for decoded in &blocks[index][start..] {
            let Some(decoded) = decoded else {
                continue 'paths;
            };
            let named = (0..decoded.op_count()).any(|at| {
                decoded.op_kind(at) == OpKind::Register && decoded.op_register(at) == register
            });
            if named && takes_single(decoded.mnemonic()) {
                // The conversions and the square root write their first
                // operand without reading it.
                let info = factory.info(decoded);
                if info.used_registers().iter().any(|used| {
                    used.register() == register
                        && matches!(
                            used.access(),
                            OpAccess::Read | OpAccess::ReadWrite | OpAccess::CondRead
                        )
                }) && !(decoded.op_register(0) == register
                    && decoded.op_register(1) != register
                    && matches!(decoded.mnemonic(), Mnemonic::Sqrtss | Mnemonic::Cvtss2sd))
                {
                    return true;
                }
            }
            let writes = factory.info(decoded).used_registers().iter().any(|used| {
                used.register().full_register() == register.full_register()
                    && !matches!(used.access(), OpAccess::Read | OpAccess::CondRead)
            });
            if writes
                || matches!(
                    decoded.flow_control(),
                    FlowControl::Call | FlowControl::IndirectCall
                )
            {
                continue 'paths;
            }
        }
        for next in &ir.blocks[index].successors {
            if let Some(&next) = places.get(next)
                && seen.insert(next)
            {
                work.push((next, 0));
            }
        }
    }
    false
}

/// The registers a call hands back as the IR says (a stack probe's).
fn handed_back(source: &InstructionIr) -> Registers {
    crate::callee_effects::kept_registers(&source.effects)
        .into_iter()
        .filter_map(number)
        .fold(0, |mask, register| mask | 1 << register)
}

/// Where a jump that ends a block leaves the body: `Some(Some(address))`
/// for an address outside its blocks, `Some(None)` for one not known.
fn leaves(
    step: &Step<'_>,
    successors: &[u64],
    inside: &HashMap<u64, usize>,
) -> Option<Option<u64>> {
    match step.decoded.flow_control() {
        FlowControl::UnconditionalBranch | FlowControl::ConditionalBranch => {
            let target = step.decoded.near_branch_target();
            (!inside.contains_key(&target)).then_some(Some(target))
        }
        FlowControl::IndirectBranch if successors.is_empty() => Some(None),
        _ => None,
    }
}

fn places(ir: &FunctionIr) -> HashMap<u64, usize> {
    ir.blocks
        .iter()
        .enumerate()
        .map(|(index, block)| (block.start, index))
        .collect()
}

/// The [`Writes`] of the instructions of `ir` that `counts` takes for the
/// function's own.
pub fn writes(ir: &FunctionIr, counts: impl Fn(u64) -> bool) -> Writes {
    let inside = places(ir);
    let mut factory = InstructionInfoFactory::new();
    let mut found = Writes {
        whole: true,
        ..Writes::default()
    };
    let (mut callees, mut slots) = (BTreeSet::new(), BTreeSet::new());
    for block in &ir.blocks {
        for source in &block.instructions {
            if !counts(source.address) {
                found.whole = false;
                continue;
            }
            let Some(step) = step(source, &mut factory) else {
                found.whole = false;
                continue;
            };
            // A system call answers in RAX, and what an interrupt leaves is
            // not known.
            found.whole &= step.call.is_some()
                || !matches!(
                    step.decoded.flow_control(),
                    FlowControl::Call
                        | FlowControl::IndirectCall
                        | FlowControl::Interrupt
                        | FlowControl::XbeginXabortXend
                );
            // What the decoder does not list (FXRSTOR loads every XMM
            // register) the lifted effects bound, or nothing does.
            for effect in &source.effects {
                match effect {
                    Effect::Opaque { .. } => found.whole = false,
                    Effect::BoundedOpaque { registers, .. } => {
                        for number in registers.iter().filter_map(|root| number(root)) {
                            found.own |= 1 << number;
                        }
                        found.reads = Registers::MAX;
                    }
                    _ => {}
                }
            }
            found.own |= step.writes;
            found.reads |= step.reads;
            if step.decoded.mnemonic() == Mnemonic::Pop {
                found.popped |= step.writes & VOLATILE_EVERYWHERE;
            }
            match step.call {
                Some((Callee::Direct(address), _)) => {
                    callees.insert(address);
                }
                Some((Callee::Slot(slot), _)) => {
                    slots.insert(slot);
                }
                Some((Callee::Unseen, _)) => found.unseen = true,
                None => match leaves(&step, &block.successors, &inside) {
                    Some(Some(address)) => {
                        callees.insert(address);
                    }
                    // Through a fixed slot (an import's stub) or a register.
                    Some(None) if step.decoded.is_ip_rel_memory_operand() => {
                        slots.insert(step.decoded.ip_rel_memory_address());
                    }
                    Some(None) => found.unseen = true,
                    None => {}
                },
            }
        }
    }
    found.callees = callees.into_iter().collect();
    found.slots = slots.into_iter().collect();
    found
}

/// What a whole body does with the RAX it is called with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EntryRax {
    /// An instruction reads it before one writes it, or may leave it as the
    /// result (`cmove rax, rcx`), or code not known here
    /// is reached with it (a pointer, an import: the stack probe and a System
    /// V function of variable arguments take a number in it).
    pub used: bool,
    /// Functions of the image called or jumped to with it in place.
    pub passed: BTreeSet<u64>,
}

/// [`EntryRax`] of the body `ir`. A call answers in RAX: what is read there
/// after one is the callee's.
pub fn entry_rax(ir: &FunctionIr) -> EntryRax {
    const RAX: Registers = 1;
    let inside = places(ir);
    let mut factory = InstructionInfoFactory::new();
    let mut found = EntryRax::default();
    let Some(&first) = inside.get(&ir.entry) else {
        found.used = true;
        return found;
    };
    let mut seen = vec![false; ir.blocks.len()];
    let mut work = vec![first];
    while let Some(position) = work.pop() {
        if std::mem::replace(&mut seen[position], true) {
            continue;
        }
        let block = &ir.blocks[position];
        let mut gone = false;
        for source in &block.instructions {
            let step = step(source, &mut factory).filter(|_| {
                !(source.effects.iter()).any(|effect| {
                    matches!(effect, Effect::Opaque { .. } | Effect::BoundedOpaque { .. })
                })
            });
            let Some(step) = step.filter(|step| (step.reads | step.maybe) & RAX == 0) else {
                found.used = true;
                return found;
            };
            match step.call {
                Some((Callee::Direct(address), _)) => {
                    found.passed.insert(address);
                    gone = true;
                }
                Some(_) => {
                    found.used = true;
                    return found;
                }
                None => match leaves(&step, &block.successors, &inside) {
                    Some(Some(address)) => {
                        found.passed.insert(address);
                    }
                    Some(None) => {
                        found.used = true;
                        return found;
                    }
                    // `syscall`, an interrupt: what runs there is not known.
                    None if matches!(
                        step.decoded.flow_control(),
                        FlowControl::Call
                            | FlowControl::IndirectCall
                            | FlowControl::Interrupt
                            | FlowControl::XbeginXabortXend
                    ) && step.decoded.mnemonic() != Mnemonic::Int3 =>
                    {
                        found.used = true;
                        return found;
                    }
                    None => {}
                },
            }
            gone |= step.whole & RAX != 0;
            if gone {
                break;
            }
        }
        if !gone {
            work.extend((block.successors.iter()).filter_map(|next| inside.get(next).copied()));
        }
    }
    found
}

/// The volatile registers a call of the function at `entry` leaves as they
/// are: neither its body nor any function it reaches writes them in any
/// part, every instruction of all of them known. A call through a pointer,
/// an import and a `limit` of bodies reached leave no answer (0).
///
/// Bit [`UNTOUCHED_SHIFT`] `+ N` stands for XMM register N that none of them
/// reads either. It is no argument of the function, but for a register a
/// result comes back in ([`result_vectors`]): a body that does nothing
/// returns what it received there. Under Microsoft x64 the bit of XMM0 says
/// that much of a function that takes RCX: the first argument is in one of
/// the two.
pub fn left_alone(
    entry: u64,
    convention: CallConvention,
    body: &mut dyn FnMut(u64) -> Option<Arc<Writes>>,
    import: &dyn Fn(u64) -> bool,
    limit: usize,
) -> Registers {
    let mut kept = volatile(convention);
    let mut reads = 0;
    let mut seen = BTreeSet::new();
    let mut work = vec![entry];
    while let Some(address) = work.pop() {
        if !seen.insert(address) {
            continue;
        }
        if seen.len() > limit || import(address) {
            return 0;
        }
        let Some(writes) = body(address) else {
            return 0;
        };
        kept &= !writes.own;
        reads |= writes.reads;
        if kept == 0 || !writes.whole || writes.unseen || !writes.slots.is_empty() {
            return 0;
        }
        work.extend(&writes.callees);
    }
    kept | (kept & !reads) >> VECTOR_SHIFT << UNTOUCHED_SHIFT
}

/// The XMM registers a result comes back in under `convention`, bit N for
/// XMM N.
pub fn result_vectors(convention: CallConvention) -> u32 {
    match convention {
        CallConvention::SysvAmd64 => 0b11,
        _ => 0b1,
    }
}

/// The names of `registers`, for the call effects that keep them.
pub fn names(registers: Registers) -> Vec<String> {
    let general = (0..16u32)
        .filter(|number| registers & (1 << number) != 0)
        .map(|number| GENERAL[number as usize].to_owned());
    let vector = (0..8u32)
        .filter(|number| registers & (1 << (16 + number)) != 0)
        .map(|number| format!("xmm{number}"));
    general.chain(vector).collect()
}

/// The registers the function at `entry` destroys as a compiler reckons it:
/// what its code or a function it reaches writes, and every volatile one
/// where it calls what no compiler sees into. Each bit has its evidence; one
/// not set says nothing. `import` as for `resolve_float_results`.
pub fn written(
    entry: u64,
    convention: CallConvention,
    body: &mut dyn FnMut(u64) -> Option<Writes>,
    import: &dyn Fn(u64) -> Option<super::callee_reads::Import>,
) -> Registers {
    use super::callee_reads::Import;
    let all = volatile(convention);
    let mut found = 0;
    let mut seen = BTreeSet::new();
    let mut work = vec![entry];
    let mut next = Vec::new();
    // Nearest functions first: most reach a call through a pointer soon.
    while !work.is_empty() {
        for address in work.drain(..) {
            if !seen.insert(address) {
                continue;
            }
            match import(address) {
                Some(Import::Convention) => return all,
                Some(Import::StackProbe) => continue,
                None => {}
            }
            let Some(writes) = body(address).filter(|writes| writes.popped == 0) else {
                continue;
            };
            found |= writes.own & all;
            if writes.unseen
                || writes
                    .slots
                    .iter()
                    .any(|&slot| !matches!(import(slot), Some(Import::StackProbe)))
            {
                return all;
            }
            if found == all {
                return all;
            }
            next.extend(writes.callees);
        }
        std::mem::swap(&mut work, &mut next);
    }
    found
}

/// What may become of the argument registers' entry values after calls of
/// `ir` ([`LateUses`]); what happens to them before is
/// `callee_reads::register_uses`'s to say. `None` when an instruction does
/// not decode.
pub fn late_uses(ir: &FunctionIr, convention: CallConvention) -> Option<LateUses> {
    late(ir, convention, false)
}

/// The argument registers, the vector ones included (their bits as in
/// `BodyReads::direct`), whose entry value `ir` reads after a call where
/// every condition of a fact holds: a lower bound, where [`late_uses`] is
/// an upper one.
pub fn late_reads(ir: &FunctionIr, convention: CallConvention) -> Option<LateUses> {
    late(ir, convention, true)
}

fn late(ir: &FunctionIr, convention: CallConvention, proof: bool) -> Option<LateUses> {
    /// In a register: the argument it came in, whether a call lies between,
    /// and the ways it can have got here.
    type State = BTreeMap<(u8, u8, bool), Vec<u128>>;
    // Each with the bit that stands for it.
    let mut arguments: Vec<(u8, u8)> = argument_registers(convention)
        .iter()
        .zip(0u8..)
        .map(|(name, bit)| number(name).map(|number| (number as u8, bit)))
        .collect::<Option<_>>()?;
    const VECTORS: u8 = FLOAT_READS_SHIFT as u8;
    if proof {
        let count = match convention {
            CallConvention::MicrosoftX64 => 4,
            _ => 8,
        };
        arguments.extend((0..count).map(|index| (16 + index, VECTORS + index)));
    }
    let mut factory = InstructionInfoFactory::new();
    let mut code: Vec<Vec<Step<'_>>> = Vec::with_capacity(ir.blocks.len());
    let mut calls = false;
    for block in &ir.blocks {
        let steps = block
            .instructions
            .iter()
            .map(|source| step(source, &mut factory))
            .collect::<Option<Vec<_>>>()?;
        calls |= steps.iter().any(|step| step.call.is_some());
        code.push(steps);
    }
    let mut late = LateUses::default();
    if !calls {
        return Some(late);
    }
    let inside = places(ir);
    let all = volatile(convention);
    let mut facts: BTreeMap<(u32, Late), Vec<u128>> = BTreeMap::new();
    let mut states: Vec<State> = vec![State::new(); ir.blocks.len()];
    let entry = *inside.get(&ir.entry)?;
    for &(register, bit) in &arguments {
        states[entry].insert((register, bit, false), vec![0]);
    }
    let mut work: Vec<usize> = (0..ir.blocks.len()).rev().collect();
    while let Some(index) = work.pop() {
        let block = &ir.blocks[index];
        let mut state = states[index].clone();
        // What a call or a jump out receives of the late values.
        let receives = |facts: &mut BTreeMap<(u32, Late), Vec<u128>>,
                        state: &State,
                        target: Option<u64>,
                        slot: Option<u64>| {
            for ((register, argument, after), ways) in state {
                let Some(&(_, place)) = arguments.iter().find(|(known, _)| known == register)
                else {
                    continue;
                };
                // What is in place at a call nobody knows need not be read.
                let moved = (*register < 16) == (*argument < VECTORS);
                if !after || (proof && (target.is_none() || !moved)) {
                    continue;
                }
                let late = match (target, slot) {
                    (Some(address), _) => Late::Passed(address, 1 << place),
                    (None, Some(slot)) => Late::Through(slot, 1 << place),
                    (None, None) => Late::Used,
                };
                let known = facts.entry((1 << argument, late)).or_default();
                for &way in ways {
                    add_way(known, way, proof);
                }
            }
        };
        for (position, step) in code[index].iter().enumerate() {
            let last = position + 1 == code[index].len();
            let out = last
                .then(|| leaves(step, &block.successors, &inside))
                .flatten();
            if let Some((callee, called)) = &step.call {
                let target = match callee {
                    Callee::Direct(address) if *called == Some(convention) => Some(*address),
                    _ => None,
                };
                let slot = match callee {
                    Callee::Slot(slot) if *called == Some(convention) => Some(*slot),
                    _ => None,
                };
                receives(&mut facts, &state, target, slot);
                let back = handed_back(step.source);
                let mut after = State::new();
                for ((register, argument, _), ways) in state {
                    let mask = 1u32 << register;
                    let condition = if all & mask == 0 || back & mask != 0 {
                        0
                    } else {
                        match callee {
                            Callee::Direct(address) | Callee::Slot(address) => {
                                match numbered(&mut late.conditions, (*address, register)) {
                                    Some(number) => 1 << number,
                                    None if proof => continue,
                                    None => 0,
                                }
                            }
                            Callee::Unseen => continue,
                        }
                    };
                    let kept = after.entry((register, argument, true)).or_default();
                    for way in ways {
                        add_way(kept, way | condition, proof);
                    }
                }
                state = after;
                continue;
            }
            if let Some(target) = out {
                receives(&mut facts, &state, target, None);
            }
            // A copy into another register is no use of its own, and an
            // operation that clears a register does not read it.
            let same = step.decoded.op_count() == 2
                && step.decoded.op0_kind() == OpKind::Register
                && step.decoded.op1_kind() == OpKind::Register;
            let vector = proof && step.decoded.op0_register().is_vector_register();
            let copy = same
                && match step.decoded.mnemonic() {
                    Mnemonic::Mov => true,
                    Mnemonic::Movaps
                    | Mnemonic::Movapd
                    | Mnemonic::Movups
                    | Mnemonic::Movupd
                    | Mnemonic::Movdqa
                    | Mnemonic::Movdqu => vector,
                    _ => false,
                };
            let clears =
                same && match step.decoded.mnemonic() {
                    Mnemonic::Xor | Mnemonic::Sub => true,
                    Mnemonic::Xorps | Mnemonic::Xorpd | Mnemonic::Pxor => vector,
                    _ => false,
                } && step.decoded.op0_register() == step.decoded.op1_register();
            let mut reads = if clears { 0 } else { step.reads };
            let returns = step.decoded.flow_control() == FlowControl::Return;
            if returns {
                // RAX, and the second half of a System V result.
                reads |= 1;
                if convention == CallConvention::SysvAmd64 && !proof {
                    reads |= 1 << 2;
                }
            }
            let held: Vec<(u8, u8, bool, Vec<u128>)> = state
                .iter()
                .filter(|((register, ..), _)| reads & (1 << register) != 0)
                .map(|(&(register, argument, after), ways)| {
                    (register, argument, after, ways.clone())
                })
                .collect();
            if !copy {
                for (register, argument, _, ways) in held.iter().filter(|(_, _, after, _)| *after) {
                    let late = if returns && *register == 2 {
                        Late::Returned
                    } else {
                        Late::Used
                    };
                    let known = facts.entry((1 << argument, late)).or_default();
                    for &way in ways {
                        add_way(known, way, proof);
                    }
                }
            }
            // What a partial write leaves is no proof of a later read.
            let gone = if proof { step.writes } else { step.whole };
            state.retain(|(register, ..), _| gone & (1 << register) == 0);
            let followed = if proof { 24u8 } else { 16 };
            for register in (0..followed).filter(|register| step.writes & (1 << register) != 0) {
                for (_, argument, after, ways) in &held {
                    let kept = state.entry((register, *argument, *after)).or_default();
                    for &way in ways {
                        add_way(kept, way, proof);
                    }
                }
            }
        }
        for next in &block.successors {
            let Some(&next) = inside.get(next) else {
                continue;
            };
            let mut changed = false;
            for (&place, ways) in &state {
                let into = states[next].entry(place).or_default();
                for &way in ways {
                    changed |= add_way(into, way, proof);
                }
            }
            if changed && !work.contains(&next) {
                work.push(next);
            }
        }
    }
    late.facts = facts
        .into_iter()
        .flat_map(|((argument, what), ways)| ways.into_iter().map(move |way| (argument, what, way)))
        .collect();
    Some(late)
}

/// What the calls since a register was last written may have done to it:
/// one list of callees per way to the place, and the register holds nothing
/// of the function's there when some callee of every way destroys it. An
/// empty way is one without a call.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Since {
    ways: Vec<Vec<Called>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Called {
    /// Code or an import's stub, by address.
    At(u64),
    /// Through a pointer or an import's slot: destroys every volatile register.
    Unseen,
}

impl Since {
    /// Whether every way passes a callee that `destroys` the register.
    pub fn destroyed(&self, mut destroys: impl FnMut(u64) -> bool) -> bool {
        !self.ways.is_empty()
            && self.ways.iter().all(|way| {
                way.iter().any(|called| match called {
                    Called::Unseen => true,
                    Called::At(address) => destroys(*address),
                })
            })
    }
}

/// At each call and jump out of `ir` named in `at`, for each integer argument
/// register of Microsoft x64 and the XMM register of its position, what the
/// calls since its last write may have done to it. Empty when an
/// instruction does not decode. `keeps` says whether the function behind the
/// pointer at an address leaves the registers alone.
pub fn since_written(
    ir: &FunctionIr,
    at: &BTreeSet<u64>,
    keeps: impl Fn(u64) -> bool,
) -> BTreeMap<u64, [[Since; 2]; 4]> {
    const PLACES: [[u8; 2]; 4] = [[1, 16], [2, 17], [8, 18], [9, 19]];
    let mut found = BTreeMap::new();
    if at.is_empty() {
        return found;
    }
    let mut factory = InstructionInfoFactory::new();
    let mut code: Vec<Vec<Step<'_>>> = Vec::with_capacity(ir.blocks.len());
    for block in &ir.blocks {
        let Some(steps) = block
            .instructions
            .iter()
            .map(|source| step(source, &mut factory))
            .collect::<Option<Vec<_>>>()
        else {
            return found;
        };
        code.push(steps);
    }
    let inside = places(ir);
    let Some(&entry) = inside.get(&ir.entry) else {
        return found;
    };
    let mut names: Vec<Called> = Vec::new();
    type State = [[Vec<u128>; 2]; 4];
    let mut states: Vec<State> = vec![State::default(); ir.blocks.len()];
    states[entry] = std::array::from_fn(|_| [vec![0], vec![0]]);
    let mut work: Vec<usize> = (0..ir.blocks.len()).rev().collect();
    let mut settled = false;
    loop {
        let Some(index) = work.pop() else {
            if settled {
                break;
            }
            // Once more over every block, with the final states.
            settled = true;
            work = (0..ir.blocks.len()).collect();
            continue;
        };
        let mut state = states[index].clone();
        for step in &code[index] {
            if settled && at.contains(&step.source.address) {
                let listed = |ways: &Vec<u128>| Since {
                    ways: ways
                        .iter()
                        .map(|way| {
                            names
                                .iter()
                                .enumerate()
                                .filter(|(number, _)| way & (1 << number) != 0)
                                .map(|(_, called)| *called)
                                .collect()
                        })
                        .collect(),
                };
                found.insert(
                    step.source.address,
                    std::array::from_fn(|place| {
                        std::array::from_fn(|kind| listed(&state[place][kind]))
                    }),
                );
            }
            let called = step.call.as_ref().and_then(|(callee, _)| match callee {
                Callee::Direct(address) => Some(Called::At(*address)),
                Callee::Slot(slot) if keeps(*slot) => None,
                Callee::Slot(_) | Callee::Unseen => Some(Called::Unseen),
            });
            let number = called.and_then(|called| numbered(&mut names, called));
            let back = handed_back(step.source);
            for (place, kinds) in PLACES.iter().zip(&mut state) {
                for (&register, ways) in place.iter().zip(kinds) {
                    let mask = 1u32 << register;
                    if step.call.is_some() {
                        if let Some(number) = number.filter(|_| back & mask == 0) {
                            for way in ways.iter_mut() {
                                *way |= 1 << number;
                            }
                        }
                    } else if step.writes & mask != 0 && !ways.is_empty() {
                        *ways = vec![0];
                    }
                }
            }
        }
        if settled {
            continue;
        }
        for next in &ir.blocks[index].successors {
            let Some(&next) = inside.get(next) else {
                continue;
            };
            let mut changed = false;
            for (into, from) in states[next].iter_mut().zip(&state) {
                for (into, from) in into.iter_mut().zip(from) {
                    for &way in from {
                        changed |= add_way(into, way, false);
                    }
                }
            }
            if changed && !work.contains(&next) {
                work.push(next);
            }
        }
    }
    found
}

/// The registers the effects of `source` assign.
fn assigned(source: &InstructionIr) -> Registers {
    source
        .effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Write {
                destination: Location::Register { slice },
                ..
            } => number(slice.root.as_str()),
            _ => None,
        })
        .fold(0, |mask, register| mask | 1 << register)
}

/// Where the values a function received in its argument registers go on some
/// way through it ([`passed_on`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PassedOn {
    /// Per call and jump out: where it goes; the registers received whose
    /// value may stand there;
    /// and the argument register it stands in. Bits as in
    /// [`BodyReads::direct`](super::callee_reads::BodyReads::direct).
    pub to: Vec<(Destination, u32, u32)>,
    /// Per direct call and jump out: the function, and the address each general
    /// argument register was given right before it, for a format string.
    pub texts: Vec<(u64, [Option<u64>; 4])>,
    /// Registers received that go where this does not follow.
    pub lost: u32,
    /// An instruction does not decode, or more addresses than are followed
    /// stand for the pointers called through: nothing is known.
    pub open: bool,
    /// Registers that every way hands to Control Flow Guard's dispatch routine
    /// by a jump to its address.
    pub dispatched: u32,
    /// Registers that arrive as they came at a call or jump to an address
    /// computed from another, of the image, of data or of a function, or from
    /// four bytes at a known place.
    pub computed: u32,
}

impl PassedOn {
    /// Takes the destinations out that `code` says are none, for
    /// [`Self::computed`].
    pub fn set_computed_apart(&mut self, code: impl Fn(u64) -> bool) {
        let computed = &mut self.computed;
        self.to.retain(|&(to, from, _)| match to {
            Destination::Function(at) if !code(at) => {
                *computed |= from;
                false
            }
            _ => true,
        });
    }
}

/// A routine of Control Flow Guard, for [`passed_on`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Guard {
    /// Goes on to the function in RAX with everything else as it came: a call
    /// of it is that function's.
    Dispatch,
    /// Looks at the pointer in RCX and returns with every argument register as
    /// it came.
    Check,
}

/// Addresses of data followed in one function ([`Pointers`]).
const MAX_ADDRESSES: usize = 128;

/// Where the pointers a function calls through may come from, for
/// [`passed_on`]: which addresses each general register may hold or be counted
/// from, and at which it may have been loaded, one bit for each of `known`. A
/// value is taken to be counted from every address it is computed with.
struct Pointers {
    known: Vec<u64>,
    /// More than [`MAX_ADDRESSES`].
    many: bool,
}

/// The state of [`Pointers`] at one place: by register, the addresses it is
/// counted from and the places it was loaded from.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct Sources {
    addresses: [u128; 16],
    loaded: [u128; 16],
    /// The registers that may hold what is computed from one of `addresses`, or
    /// from four bytes at a known place.
    computed: u16,
}

impl Sources {
    /// Adds what another way leads here with.
    fn join(&mut self, other: &Self) {
        let all = self.addresses.iter_mut().chain(&mut self.loaded);
        for (into, from) in all.zip(other.addresses.iter().chain(&other.loaded)) {
            *into |= from;
        }
        self.computed |= other.computed;
    }
}

fn general_number(register: Register) -> Option<usize> {
    let full = register.full_register();
    full.is_gpr().then(|| full.number())
}

impl Pointers {
    fn new() -> Self {
        Self {
            known: Vec::new(),
            many: false,
        }
    }

    fn bit(&mut self, address: u64) -> u128 {
        let at = match self.known.iter().position(|&one| one == address) {
            Some(at) => at,
            None if self.known.len() == MAX_ADDRESSES => {
                self.many = true;
                return 0;
            }
            None => {
                self.known.push(address);
                self.known.len() - 1
            }
        };
        1 << at
    }

    fn listed(&self, bits: u128) -> impl Iterator<Item = u64> {
        (self.known.iter().enumerate())
            .filter(move |(at, _)| bits & (1 << at) != 0)
            .map(|(_, &address)| address)
    }

    /// The addresses the memory operand of `instruction` may be at. With an
    /// index that starts at 1 or -1 the constant lies outside the table: its
    /// start stays among them.
    fn operand(&mut self, instruction: &Instruction, held: &Sources) -> u128 {
        if instruction.is_ip_rel_memory_operand() {
            return self.bit(instruction.ip_rel_memory_address());
        }
        let parts = [instruction.memory_base(), instruction.memory_index()];
        let from = (parts.into_iter().filter_map(general_number))
            .fold(0, |bits, register| bits | held.addresses[register]);
        let indexed = instruction.memory_index() != Register::None;
        let displacement = instruction.memory_displacement64();
        if instruction.memory_base() == Register::None && displacement != 0 {
            return from | self.bit(displacement);
        }
        if displacement == 0 {
            return from;
        }
        let moved: Vec<u64> = (self.listed(from))
            .map(|address| address.wrapping_add(displacement))
            .collect();
        moved
            .into_iter()
            .fold(if indexed { from } else { 0 }, |bits, address| {
                bits | self.bit(address)
            })
    }

    /// The addresses the pointer a call or jump goes through may be read from.
    fn through(&mut self, instruction: &Instruction, held: &Sources) -> u128 {
        match instruction.op0_kind() {
            OpKind::Register => general_number(instruction.op0_register())
                .map_or(0, |register| held.loaded[register]),
            OpKind::Memory => self.operand(instruction, held),
            _ => 0,
        }
    }

    /// What `step` leaves in the registers it writes.
    fn follow(&mut self, step: &Step<'_>, held: &mut Sources) {
        // Nothing is found through the stack pointer.
        let writes = step.writes & 0xffff & !(1 << 4);
        if writes == 0 {
            return;
        }
        let instruction = &step.decoded;
        let memory = (0..instruction.op_count())
            .any(|operand| instruction.op_kind(operand) == OpKind::Memory);
        let (mut addresses, mut loaded) = (0, 0);
        if instruction.mnemonic() == Mnemonic::Lea {
            addresses = self.operand(instruction, held);
            // `lea rbx, [rbx + 8]` steps through one table.
            let own = general_number(instruction.op0_register());
            for part in [instruction.memory_base(), instruction.memory_index()] {
                if let Some(register) = general_number(part) {
                    if Some(register) == own {
                        addresses = held.addresses[register];
                    }
                    addresses |= held.addresses[register];
                }
            }
        } else {
            for register in 0..16 {
                let address = memory
                    && [instruction.memory_base(), instruction.memory_index()]
                        .into_iter()
                        .any(|part| general_number(part) == Some(register));
                if step.reads & (1 << register) != 0 && !address {
                    addresses |= held.addresses[register];
                    loaded |= held.loaded[register];
                }
            }
            if memory && instruction.memory_size().size() == 8 {
                loaded |= self.operand(instruction, held);
            }
            if instruction.mnemonic() == Mnemonic::Mov
                && instruction.op1_kind() == OpKind::Immediate64
            {
                addresses |= self.bit(instruction.immediate(1));
            }
        }
        let of = |register: Register| {
            general_number(register).is_some_and(|at| held.computed & (1 << at) != 0)
        };
        let chosen = instruction.condition_code() != ConditionCode::None;
        // Half an address, or an offset, may be read from a known place.
        let half = memory
            && instruction.mnemonic() != Mnemonic::Lea
            && instruction.memory_size().size() == 4
            && self.operand(instruction, held) != 0;
        let from = (0..16)
            .filter(|at| step.reads & (1 << at) != 0)
            .any(|at| held.computed & (1 << at) != 0);
        let computed = half
            || (addresses != 0 || from)
                && match instruction.mnemonic() {
                    Mnemonic::Lea => !instruction.is_ip_rel_memory_operand(),
                    mnemonic if chosen || mnemonic == Mnemonic::Mov => {
                        chosen && of(instruction.op0_register())
                            || !memory && of(instruction.op1_register())
                    }
                    _ => true,
                };
        for register in 0..16 {
            let mask = 1 << register;
            if writes & mask == 0 {
                continue;
            }
            if step.maybe & mask == 0 {
                held.computed &= !(mask as u16);
            }
            if computed {
                held.computed |= mask as u16;
            }
            if step.maybe & mask != 0 {
                held.addresses[register] |= addresses;
                held.loaded[register] |= loaded;
            } else {
                held.addresses[register] = addresses;
                held.loaded[register] = loaded;
            }
        }
    }
}

/// What the calls and jumps out of `ir` find in the argument registers of the
/// values the function received there, on any way that leads to them: past a
/// call on another way, round a loop, through one case of a switch. A call is
/// taken to leave nothing in the registers `convention` lets it destroy,
/// so a value counts only where a way without a call before leads to the place
/// (or it was kept in a register that calls preserve). What `guard` knows as
/// Control Flow Guard's is no destination of its own.
pub fn passed_on(
    ir: &FunctionIr,
    convention: CallConvention,
    guard: impl Fn(Destination) -> Option<Guard>,
) -> PassedOn {
    const COUNT: usize = 24;
    let mut found = PassedOn::default();
    let general = argument_registers(convention);
    // Each argument register: its number here and its bit there.
    let arguments: Vec<(usize, u32)> = (general.iter().enumerate())
        .filter_map(|(bit, name)| Some((number(name)?, 1 << bit)))
        .chain((0..general.len().min(8)).map(|at| (16 + at, 1 << (FLOAT_READS_SHIFT + at as u32))))
        .collect();
    let mut entry = [0u32; COUNT];
    for &(register, bit) in &arguments {
        entry[register] = bit;
    }
    let inside = places(ir);
    let mut factory = InstructionInfoFactory::new();
    let mut code = Vec::with_capacity(ir.blocks.len());
    for block in &ir.blocks {
        let mut steps = Vec::with_capacity(block.instructions.len());
        for source in &block.instructions {
            let Some(step) = step(source, &mut factory) else {
                found.open = true;
                return found;
            };
            steps.push(step);
        }
        code.push(steps);
    }
    let Some(&first) = inside.get(&ir.entry) else {
        found.open = true;
        return found;
    };
    let destroyed = volatile(convention);
    let mut to = BTreeSet::new();
    let mut texts = BTreeSet::new();
    let mut held_in: Vec<Option<([u32; COUNT], Sources)>> = vec![None; ir.blocks.len()];
    held_in[first] = Some((entry, Sources::default()));
    let mut pointers = Pointers::new();
    let mut work = vec![first];
    let destination = |step: &Step<'_>, successors: &[u64]| match &step.call {
        Some((Callee::Direct(address), _)) => Some(Destination::Function(*address)),
        Some((Callee::Slot(slot), _)) => Some(Destination::Slot(*slot)),
        Some((Callee::Unseen, _)) => Some(Destination::Unknown),
        None => leaves(step, successors, &inside).map(|to| match to {
            Some(address) => Destination::Function(address),
            None if step.decoded.is_ip_rel_memory_operand() => {
                Destination::Slot(step.decoded.ip_rel_memory_address())
            }
            None => Destination::Unknown,
        }),
    };
    let mut guards = BTreeMap::new();
    // Only a call or jump through a register or a computed address asks.
    let mut asked = false;
    for (steps, block) in code.iter().zip(&ir.blocks) {
        for to in (steps.iter()).filter_map(|step| destination(step, &block.successors)) {
            let guard = *guards.entry(to).or_insert_with(|| guard(to));
            asked |= to == Destination::Unknown || guard == Some(Guard::Dispatch);
        }
    }
    // Bits are only ever added to what a block starts with.
    while let Some(position) = work.pop() {
        let Some((mut held, mut sources)) = held_in[position] else {
            continue;
        };
        let block = &ir.blocks[position];
        let mut given = [None; COUNT];
        for step in &code[position] {
            let mut out = destination(step, &block.successors);
            let guard = out.and_then(|to| guards.get(&to).copied().flatten());
            if guard == Some(Guard::Check) && step.call.is_some() {
                // It looks at the pointer in RCX, and leaves every argument
                // register as it is for the call that follows.
                given = [None; COUNT];
                continue;
            }
            let through = match guard {
                // The call is one through RAX.
                Some(Guard::Dispatch) => {
                    out = Some(Destination::Unknown);
                    Some((sources.loaded[0], Some(0)))
                }
                _ if out == Some(Destination::Unknown) => {
                    let register = (step.decoded.op0_kind() == OpKind::Register)
                        .then(|| general_number(step.decoded.op0_register()))
                        .flatten();
                    let from = pointers.through(&step.decoded, &sources);
                    Some((from, register))
                }
                _ => None,
            };
            let mut goes = Vec::from_iter(out);
            if let Some((from, register)) = through {
                goes.extend(pointers.listed(from).map(Destination::Slot));
                let itself = register.map_or(0, |at| sources.addresses[at]);
                goes.extend(pointers.listed(itself).map(Destination::Function));
                if register.is_some_and(|at| sources.computed & (1 << at) != 0) {
                    let arrived = arguments.iter().map(|&(register, _)| held[register]);
                    found.computed |= arrived.fold(0, |all, one| all | one);
                }
            }
            for callee in goes {
                to.extend(
                    (arguments.iter())
                        .filter(|(register, _)| held[*register] != 0)
                        .map(|&(register, bit)| (callee, held[register], bit)),
                );
            }
            if let Some(Destination::Function(callee)) = out {
                let mut four = [None; 4];
                for (into, (register, _)) in four.iter_mut().zip(&arguments[..general.len()]) {
                    *into = given[*register];
                }
                texts.insert((callee, four));
            }
            for (register, given) in given.iter_mut().enumerate() {
                if step.call.is_some() || step.writes & (1 << register) != 0 {
                    *given = None;
                }
            }
            if step.decoded.mnemonic() == Mnemonic::Lea
                && step.decoded.is_ip_rel_memory_operand()
                && let Some(register) = general_number(step.decoded.op0_register())
            {
                given[register] = Some(step.decoded.ip_rel_memory_address());
            }
            if step.call.is_some() {
                let gone = destroyed & !handed_back(step.source);
                for (register, held) in held.iter_mut().enumerate() {
                    if gone & (1 << register) != 0 {
                        *held = 0;
                    }
                }
                for register in (0..16).filter(|register| gone & (1 << register) != 0) {
                    sources.addresses[register] = 0;
                    sources.loaded[register] = 0;
                }
                continue;
            }
            if asked {
                pointers.follow(step, &mut sources);
            }
            let copy = copied_whole(&step.decoded);
            let value = match copy {
                Some((from, into)) => {
                    let value = from.map_or(0, |from| held[from]);
                    if into.is_none() {
                        found.lost |= value;
                    }
                    value
                }
                None => 0,
            };
            for (register, held) in held.iter_mut().enumerate() {
                if step.writes & !step.maybe & (1 << register) != 0 {
                    *held = 0;
                }
            }
            if let Some((_, Some(into))) = copy {
                held[into] = value;
            }
        }
        for &next in (block.successors.iter()).filter_map(|next| inside.get(next)) {
            let known = held_in[next];
            let mut joined = known.unwrap_or(([0; COUNT], Sources::default()));
            for (all, held) in joined.0.iter_mut().zip(held) {
                *all |= held;
            }
            joined.1.join(&sources);
            if known != Some(joined) {
                held_in[next] = Some(joined);
                work.push(next);
            }
        }
    }
    found.open = pointers.many;
    found.texts = texts.into_iter().collect();
    found.to = to.into_iter().collect();
    found
}

/// The registers a move of a whole register, or of the lower half with the
/// upper one cleared, names, from and into; `None` for one that [`Registers`]
/// has no bit for.
fn copied_whole(instruction: &Instruction) -> Option<(Option<usize>, Option<usize>)> {
    if instruction.op_count() != 2
        || instruction.op0_kind() != OpKind::Register
        || instruction.op1_kind() != OpKind::Register
    {
        return None;
    }
    let (into, from) = (instruction.op0_register(), instruction.op1_register());
    let whole = match instruction.mnemonic() {
        Mnemonic::Mov => into.is_gpr64() && from.is_gpr64() || into.is_gpr32() && from.is_gpr32(),
        Mnemonic::Movaps
        | Mnemonic::Movapd
        | Mnemonic::Movups
        | Mnemonic::Movupd
        | Mnemonic::Movdqa
        | Mnemonic::Movdqu
        | Mnemonic::Vmovaps
        | Mnemonic::Vmovapd
        | Mnemonic::Vmovups
        | Mnemonic::Vmovupd
        | Mnemonic::Vmovdqa
        | Mnemonic::Vmovdqu => true,
        _ => false,
    };
    let place = |register| match bit(register) {
        0 => None,
        mask => Some(mask.trailing_zeros() as usize),
    };
    whole.then(|| (place(from), place(into)))
}

/// Who takes what an integer argument register holds after a call: the bit's
/// number among [`argument_registers`], and the function called next with the
/// register in place, `None` for an instruction that reads it.
pub type Taker = (u8, Option<u64>);

/// For each direct call of `ir`, by address, the [`Taker`]s of the registers
/// after it, as if the call left them alone. A further call ends the search.
/// Empty when an instruction does not decode; a lower bound.
pub fn next_takers(ir: &FunctionIr, convention: CallConvention) -> BTreeMap<u64, Vec<Taker>> {
    const MAX_TAKERS: usize = 16;
    let mut found = BTreeMap::new();
    let bits: Vec<Option<usize>> = argument_registers(convention)
        .iter()
        .map(|name| number(name))
        .collect();
    let arguments = |mask: Registers| {
        bits.iter()
            .enumerate()
            .filter(|(_, number)| number.is_some_and(|number| mask & (1 << number) != 0))
            .fold(0u8, |all, (bit, _)| all | 1 << bit)
    };
    let inside = places(ir);
    /// What an instruction takes, and by whom; what is there for one before.
    struct Use {
        address: u64,
        reads: u8,
        to: Option<u64>,
        passes: u8,
        call: bool,
    }
    let mut factory = InstructionInfoFactory::new();
    let mut code: Vec<Vec<Use>> = Vec::with_capacity(ir.blocks.len());
    for block in &ir.blocks {
        let mut uses = Vec::new();
        for source in &block.instructions {
            let Some(step) = step(source, &mut factory) else {
                return found;
            };
            let to = match &step.call {
                Some((Callee::Direct(address), _)) => Some(*address),
                Some(_) => None,
                None => leaves(&step, &block.successors, &inside).flatten(),
            };
            let call = step.call.is_some();
            let written = arguments(step.writes | assigned(source));
            let reads = if call { 0 } else { arguments(step.reads) };
            if call || to.is_some() || written | reads != 0 {
                uses.push(Use {
                    address: source.address,
                    reads,
                    to,
                    passes: if call { 0 } else { !written },
                    call,
                });
            }
        }
        code.push(uses);
    }
    let every = arguments(Registers::MAX);
    let before = |state: &mut BTreeSet<Taker>, one: &Use| {
        state.retain(|(bit, _)| one.passes & (1 << bit) != 0);
        let mut add = |mask: u8, to: Option<u64>| {
            for bit in 0..8 {
                if mask & (1 << bit) != 0 && state.len() < MAX_TAKERS {
                    state.insert((bit, to));
                }
            }
        };
        add(one.reads, None);
        if one.to.is_some() {
            add(every, one.to);
        }
    };
    let mut starts: Vec<BTreeSet<Taker>> = vec![BTreeSet::new(); ir.blocks.len()];
    let after_block = |starts: &[BTreeSet<Taker>], index: usize| {
        let mut state = BTreeSet::new();
        for next in ir.blocks[index]
            .successors
            .iter()
            .filter_map(|next| inside.get(next))
        {
            for taker in &starts[*next] {
                if state.len() < MAX_TAKERS {
                    state.insert(*taker);
                }
            }
        }
        state
    };
    // Each pass is a lower bound of its own: a loop deeper than these is one
    // whose takers are not all found.
    for _ in 0..4 {
        let mut changed = false;
        for index in (0..ir.blocks.len()).rev() {
            let mut state = after_block(&starts, index);
            for one in code[index].iter().rev() {
                before(&mut state, one);
            }
            changed |= state != starts[index];
            starts[index] = state;
        }
        if !changed {
            break;
        }
    }
    for (index, uses) in code.iter().enumerate() {
        let mut state = after_block(&starts, index);
        for one in uses.iter().rev() {
            if one.call && one.to.is_some() && !state.is_empty() {
                found.insert(one.address, state.iter().copied().collect());
            }
            before(&mut state, one);
        }
    }
    found
}

/// What earlier calls did to the argument registers at one call or jump out,
/// in the layout of [`ArgumentUses::destroyed`](super::callee_reads::ArgumentUses).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AfterCalls {
    /// On every way here a call that destroys the register follows its last
    /// write: it holds nothing of this function's.
    pub lost: u32,
    /// On some way here a call follows the register's last write.
    pub over: u32,
    /// The callee here leaves the register alone, and on some way on from
    /// here an instruction, or a function known to take the register, reads
    /// it before anything writes it: the function keeps a value of its own
    /// there over the call.
    pub needed: u32,
}

/// What a call of a function does with the registers of [`AfterCalls`], in
/// its layout.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AtCall {
    /// It destroys them.
    pub destroys: u32,
    /// It is proven to leave them as they are.
    pub keeps: u32,
    /// It is known to read them, as arguments.
    pub takes: u32,
}

/// The [`AfterCalls`] of each call of `ir`, and of each jump that ends a
/// block, by address; empty when an instruction does not decode. `callee`
/// tells of the function at an address; what is called through a pointer
/// destroys all registers, unless `keeps` says that the function behind the
/// slot at an address leaves them.
pub fn after_calls(
    ir: &FunctionIr,
    convention: CallConvention,
    mut callee: impl FnMut(u64) -> AtCall,
    keeps: impl Fn(u64) -> bool,
) -> BTreeMap<u64, AfterCalls> {
    let mut found = BTreeMap::new();
    let vectors = (volatile(convention) >> 16).count_ones().min(8);
    let Some(places_of) = argument_registers(convention)
        .iter()
        .zip(0u32..)
        .map(|(name, bit)| number(name).map(|number| (number as u32, bit)))
        .collect::<Option<Vec<_>>>()
    else {
        return found;
    };
    let registers: Vec<(u32, u32)> = places_of
        .into_iter()
        .chain((0..vectors).map(|index| (16 + index, 8 + index)))
        .collect();
    let arguments = |mask: Registers| {
        registers
            .iter()
            .filter(|(register, _)| mask & (1 << register) != 0)
            .fold(0, |all, (_, bit)| all | 1 << bit)
    };
    let all = arguments(Registers::MAX);
    let inside = places(ir);
    /// What an instruction does: a call with the registers it destroys and
    /// those it hands back, or the registers written.
    enum Does {
        Call(u32, u32),
        Write(u32),
    }
    let mut factory = InstructionInfoFactory::new();
    let mut code: Vec<Vec<(u64, Does)>> = Vec::with_capacity(ir.blocks.len());
    // For each of them the registers it reads and those it leaves alone.
    let mut uses: Vec<Vec<(u32, u32)>> = Vec::with_capacity(ir.blocks.len());
    for block in &ir.blocks {
        let mut used = Vec::with_capacity(block.instructions.len());
        let mut steps = Vec::with_capacity(block.instructions.len());
        for source in &block.instructions {
            let Some(step) = step(source, &mut factory) else {
                return found;
            };
            let does = match &step.call {
                Some((target, _)) => {
                    let told = match target {
                        Callee::Direct(address) => callee(*address),
                        Callee::Slot(slot) if keeps(*slot) => AtCall::default(),
                        Callee::Slot(_) | Callee::Unseen => AtCall {
                            destroys: all,
                            ..AtCall::default()
                        },
                    };
                    used.push((told.takes & all, told.keeps & all));
                    let back = arguments(handed_back(source));
                    Does::Call(told.destroys & all & !back, all)
                }
                None => {
                    let written = arguments(step.writes | assigned(source));
                    let taken = match leaves(&step, &block.successors, &inside) {
                        Some(Some(address)) => callee(address).takes,
                        _ => 0,
                    };
                    used.push((arguments(step.reads) | taken & all, all & !written));
                    Does::Write(written)
                }
            };
            steps.push((source.address, does));
        }
        code.push(steps);
        uses.push(used);
    }
    let Some(&entry) = inside.get(&ir.entry) else {
        return found;
    };
    // The registers read before they are written, from the start of each block.
    let mut live = vec![0u32; ir.blocks.len()];
    let after_block = |live: &[u32], index: usize| {
        ir.blocks[index]
            .successors
            .iter()
            .filter_map(|next| inside.get(next))
            .fold(0, |all, &next| all | live[next])
    };
    let mut settled = false;
    while !settled {
        settled = true;
        for index in (0..ir.blocks.len()).rev() {
            let start = uses[index]
                .iter()
                .rev()
                .fold(after_block(&live, index), |after, (reads, kept)| {
                    reads | after & kept
                });
            settled &= start == live[index];
            live[index] = start;
        }
    }
    let mut states: Vec<Option<AfterCalls>> = vec![None; ir.blocks.len()];
    states[entry] = Some(AfterCalls::default());
    let mut work = vec![entry];
    let apply = |state: &mut AfterCalls, does: &Does| match does {
        Does::Call(destroyed, over) => {
            state.lost |= destroyed;
            state.over |= over;
        }
        Does::Write(written) => {
            state.lost &= !written;
            state.over &= !written;
        }
    };
    while let Some(index) = work.pop() {
        let Some(mut state) = states[index] else {
            continue;
        };
        for (_, does) in &code[index] {
            apply(&mut state, does);
        }
        for next in &ir.blocks[index].successors {
            let Some(&next) = inside.get(next) else {
                continue;
            };
            let joined = states[next].map_or(state, |known| AfterCalls {
                lost: known.lost & state.lost,
                over: known.over | state.over,
                needed: 0,
            });
            if states[next] != Some(joined) {
                states[next] = Some(joined);
                work.push(next);
            }
        }
    }
    for (index, steps) in code.iter().enumerate() {
        // A block no path is known to says nothing.
        let Some(mut state) = states[index] else {
            continue;
        };
        let mut after = after_block(&live, index);
        let mut needed: Vec<u32> = uses[index]
            .iter()
            .rev()
            .map(|(reads, kept)| {
                let over = after & kept;
                after = reads | over;
                over
            })
            .collect();
        needed.reverse();
        for (position, (address, does)) in steps.iter().enumerate() {
            if matches!(does, Does::Call(..)) || position + 1 == steps.len() {
                let needed = match does {
                    Does::Call(..) => needed[position],
                    Does::Write(_) => 0,
                };
                found.insert(*address, AfterCalls { needed, ..state });
            }
            apply(&mut state, does);
        }
    }
    found
}

#[cfg(test)]
mod left_alone_tests {
    use super::*;

    /// A body that writes XMM0 alone and leaves by returns, but for `more`.
    fn body(more: impl Fn(&mut Writes)) -> Option<Arc<Writes>> {
        let mut writes = Writes {
            own: 1 << VECTOR_SHIFT,
            whole: true,
            ..Writes::default()
        };
        more(&mut writes);
        Some(Arc::new(writes))
    }

    fn left(entry: u64, convention: CallConvention) -> Registers {
        left_alone(
            entry,
            convention,
            &mut |address| match address {
                1 => body(|_| {}),
                2 => body(|writes| writes.callees = vec![1]),
                // `jmp [slot]`: a PLT entry, an import's stub.
                3 => body(|writes| writes.slots = vec![0x9000]),
                4 => body(|writes| writes.callees = vec![1, 3]),
                5 => body(|writes| writes.unseen = true),
                6 => body(|writes| writes.callees = vec![0x9000]),
                7 => body(|writes| writes.callees = vec![8]),
                _ => None,
            },
            &|address| address == 0x9000,
            16,
        )
    }

    /// Nothing is known of what the code of another module writes.
    #[test]
    fn a_function_that_reaches_an_import_keeps_no_register() {
        for convention in [CallConvention::SysvAmd64, CallConvention::MicrosoftX64] {
            assert_eq!(left(1, convention) & 1, 1);
            assert_eq!(left(2, convention) & 1, 1);
            for entry in [3, 4, 5, 6, 7, 0x9000] {
                assert_eq!(left(entry, convention), 0, "{entry:#x}");
            }
        }
    }
}
