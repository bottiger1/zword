//! What the operand changes of many changed pairs have in common: the same
//! displacement from a register moved by the same amount (a member added
//! to a structure), the same slot of a call through a table moved (a
//! virtual added to a class), or the same immediate changed. One line per
//! shift says how many pairs it explains, instead of one row per pair.

use std::collections::{BTreeMap, BTreeSet};

use iced_x86::{
    Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory, Mnemonic, OpAccess,
    OpKind, Register,
};
use serde_json::{Value, json};

use super::{
    features::{Features, Isa, mapped_bytes},
    matcher::{Pair, change},
};
use crate::image::Image;

/// Pairs named per shift.
const MAX_EXAMPLES: usize = 5;
/// Bytes of one function decoded for its operands.
const MAX_FUNCTION_BYTES: u64 = 1 << 20;

/// Instructions read to find the call of a function that was loaded.
const CALLEE_STEPS: usize = 64;

/// The kind of operand that moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Kind {
    /// A displacement from a register other than the stack: a member.
    Member,
    /// The displacement of a call or jump through memory: a table slot.
    Slot,
    /// A displacement from the stack or frame pointer.
    Stack,
    /// An immediate.
    Immediate,
}

impl Kind {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Member => "member_offset",
            Self::Slot => "call_slot",
            Self::Stack => "stack_offset",
            Self::Immediate => "immediate",
        }
    }
}

#[derive(Default)]
struct Moved {
    /// Pair indexes.
    pairs: BTreeSet<u32>,
    instructions: usize,
    /// The old values that moved, smallest and largest.
    low: Option<i64>,
    high: Option<i64>,
}

pub(super) fn instructions(
    image: &Image,
    features: &Features,
    ordinal: u32,
    bits: u32,
) -> Option<Vec<Instruction>> {
    let function = features.functions.get(ordinal as usize)?;
    let end = function
        .end
        .min(function.address.saturating_add(MAX_FUNCTION_BYTES));
    if end <= function.address {
        return None;
    }
    let (out, valid) = decoded(image, function.address, end, bits);
    valid.then_some(out)
}

/// The instructions from `start` to `end`, up to what does not decode, and
/// whether there is no such place.
pub(super) fn decoded(image: &Image, start: u64, end: u64, bits: u32) -> (Vec<Instruction>, bool) {
    let end = end.min(start.saturating_add(MAX_FUNCTION_BYTES));
    let bytes = mapped_bytes(image, start, end);
    let mut decoder = Decoder::with_ip(bits, &bytes, start, DecoderOptions::NONE);
    let mut out = Vec::with_capacity(bytes.len() / 4);
    while decoder.can_decode() {
        let instruction = decoder.decode();
        if instruction.is_invalid() {
            return (out, false);
        }
        out.push(instruction);
    }
    (out, true)
}

pub(super) fn is_stack(register: Register) -> bool {
    matches!(
        register.full_register(),
        Register::RSP | Register::RBP | Register::ESP | Register::EBP
    )
}

/// The bits of the operand an immediate is used at, `None` for an
/// operand that is not an immediate.
pub(super) fn immediate_bits(kind: OpKind) -> Option<u32> {
    match kind {
        OpKind::Immediate8 | OpKind::Immediate8_2nd => Some(8),
        OpKind::Immediate16 | OpKind::Immediate8to16 => Some(16),
        OpKind::Immediate32 | OpKind::Immediate8to32 => Some(32),
        OpKind::Immediate64 | OpKind::Immediate8to64 | OpKind::Immediate32to64 => Some(64),
        _ => None,
    }
}

/// An immediate as a signed value of its operand's width, so one change
/// reads the same whichever encoding gives it (`mov eax, -8` and
/// `add eax, -8` both read -8).
pub(super) fn signed_immediate(instruction: &Instruction, operand: u32, bits: u32) -> i64 {
    at_width(instruction.immediate(operand) as i64, bits)
}

/// `value` taken at `bits`, as a signed number.
fn at_width(value: i64, bits: u32) -> i64 {
    let unused = 64 - bits;
    (value << unused) >> unused
}

/// The operands that differ between two instructions of the same shape,
/// as (kind, old value, new minus old), and whether they also differ in
/// what no shift describes: the mnemonic, an operand's kind or width, a
/// register, or a memory operand's base, index, scale, size or segment
/// override, RIP-relative and base-less operands included. Branch targets
/// and the displacements of RIP-relative and base-less operands are not
/// compared: they move with the code and its data.
pub(super) fn moved(old: &Instruction, new: &Instruction) -> (Vec<(Kind, i64, i64)>, bool) {
    if old.mnemonic() != new.mnemonic() || old.op_count() != new.op_count() {
        return (Vec::new(), true);
    }
    let mut out = Vec::new();
    let mut other = false;
    for operand in 0..old.op_count() {
        let (left, right) = (old.op_kind(operand), new.op_kind(operand));
        // Two immediates used at one width compare by value, whichever
        // encoding each has (`cmp rdi, 100` takes a byte, `cmp rdi, 200`
        // four); the change is taken at that width too.
        if let (Some(bits), Some(width)) = (immediate_bits(left), immediate_bits(right)) {
            if bits != width {
                return (Vec::new(), true);
            }
            let (from, to) = (
                signed_immediate(old, operand, bits),
                signed_immediate(new, operand, bits),
            );
            if from != to {
                out.push((Kind::Immediate, from, at_width(to.wrapping_sub(from), bits)));
            }
            continue;
        }
        if left != right {
            return (Vec::new(), true);
        }
        if left == OpKind::Register {
            other |= old.op_register(operand) != new.op_register(operand);
        } else if left == OpKind::Memory {
            if old.memory_base() != new.memory_base()
                || old.memory_index() != new.memory_index()
                || old.memory_index_scale() != new.memory_index_scale()
                || old.memory_size() != new.memory_size()
                || old.segment_prefix() != new.segment_prefix()
            {
                other = true;
                continue;
            }
            // The displacement of a RIP-relative or base-less operand is a
            // data address, which no row here describes.
            if old.is_ip_rel_memory_operand() || old.memory_base() == Register::None {
                continue;
            }
            let (from, to) = (
                old.memory_displacement64() as i64,
                new.memory_displacement64() as i64,
            );
            if from != to {
                let kind = if matches!(
                    old.flow_control(),
                    FlowControl::IndirectCall | FlowControl::IndirectBranch
                ) {
                    Kind::Slot
                } else if is_stack(old.memory_base()) {
                    Kind::Stack
                } else {
                    Kind::Member
                };
                out.push((kind, from, to.wrapping_sub(from)));
            }
        }
    }
    (out, other)
}

/// Whether an instruction writes a part of the register.
fn writes(one: &Instruction, register: Register) -> bool {
    let mut info = InstructionInfoFactory::new();
    info.info(one).used_registers().iter().any(|used| {
        used.register().full_register() == register.full_register()
            && !matches!(used.access(), OpAccess::Read | OpAccess::CondRead)
    })
}

/// Whether the memory operand of the instruction at `at` is relative to an
/// address that was loaded through another pointer, as that of a table of
/// virtual functions is loaded from its object: the last write of the
/// register before it, in the order of the code, is such a load. The member
/// of a structure whose address the function was given is none.
pub(super) fn is_in_table(code: &[Instruction], at: usize) -> bool {
    let base = code[at].memory_base();
    if base == Register::None || base.is_ip() || code[at].memory_index() != Register::None {
        return false;
    }
    let Some(load) = code[..at].iter().rev().find(|one| writes(one, base)) else {
        return false;
    };
    load.mnemonic() == Mnemonic::Mov
        && load.op0_kind() == OpKind::Register
        && load.op0_register() == base
        && load.op1_kind() == OpKind::Memory
        && load.memory_index() == Register::None
        && load.memory_base() != Register::None
        && !load.is_ip_rel_memory_operand()
        && !matches!(load.memory_base(), Register::RSP | Register::ESP)
}

/// Whether the instruction at `at` loads the address of a function that is
/// then called, or jumped to, through the register it is loaded in. gcc
/// writes a virtual call so where it first compares the function with the
/// one it expects. Read on both sides of each branch, up to a call and to
/// another write of the register. `code` may be without its padding.
pub(super) fn loads_callee(code: &[Instruction], at: usize) -> bool {
    let load = &code[at];
    if load.mnemonic() != Mnemonic::Mov
        || load.op0_kind() != OpKind::Register
        || load.op1_kind() != OpKind::Memory
        || load.memory_base() == Register::None
        || load.is_ip_rel_memory_operand()
        || is_stack(load.memory_base())
        || load.memory_index() != Register::None
        || load.op0_register().size() < 4
    {
        return false;
    }
    let held = load.op0_register();
    let mut seen = BTreeSet::new();
    let mut ahead = vec![at + 1];
    while let Some(at) = ahead.pop() {
        let Some(one) = code.get(at) else { continue };
        if seen.len() >= CALLEE_STEPS || !seen.insert(at) {
            continue;
        }
        let place = |target: u64| place_of(code, target);
        match one.flow_control() {
            FlowControl::IndirectCall | FlowControl::IndirectBranch => {
                if one.op0_kind() == OpKind::Register && one.op0_register() == held {
                    return true;
                }
                continue;
            }
            FlowControl::Next => {
                if !writes(one, held) {
                    ahead.push(at + 1);
                }
            }
            FlowControl::ConditionalBranch => {
                ahead.push(at + 1);
                ahead.extend(place(one.near_branch_target()));
            }
            FlowControl::UnconditionalBranch => ahead.extend(place(one.near_branch_target())),
            _ => {}
        }
    }
    false
}

/// Where the branch target `target` is in `code`, which may be without its
/// padding; `None` where it is outside.
pub(super) fn place_of(code: &[Instruction], target: u64) -> Option<usize> {
    let inside = code.first()?.ip() <= target && target < code.last()?.next_ip();
    inside.then(|| code.partition_point(|one| one.ip() < target))
}

/// A signed number in hex.
pub(crate) fn hex(value: i64) -> String {
    if value < 0 {
        format!("-{:#x}", value.unsigned_abs())
    } else {
        format!("{value:#x}")
    }
}

/// The number [`hex`] wrote.
pub(super) fn number(text: &str) -> Option<i64> {
    let (sign, digits) = match text.strip_prefix('-') {
        Some(digits) => (-1, digits),
        None => (1, text),
    };
    let value = i64::from_str_radix(digits.strip_prefix("0x")?, 16).ok()?;
    Some(sign * value)
}

/// One row per shift, with the pair indexes it names as examples.
pub(crate) type Rows = Vec<(Value, Vec<u32>)>;

/// What [`shifts`] found.
pub(crate) struct Found {
    pub rows: Rows,
    /// Pairs whose instructions were compared.
    pub read: usize,
    /// Pairs read that are in no row, by index.
    pub unexplained: Vec<u32>,
    /// Pairs in a row that also differ in what no row describes (see
    /// [`moved`]), by index.
    pub partly_explained: Vec<u32>,
}

/// The shifts among `pairs` (changed pairs, by index), most pairs first:
/// each names the kind, the amount, how many pairs and instructions it
/// explains, the old values that moved, and example pair indexes.
/// `None` for an instruction set this does not read.
pub(crate) fn shifts(
    isa: Isa,
    pairs: &[(u32, &Pair)],
    old: (&Image, &Features),
    new: (&Image, &Features),
) -> Option<Found> {
    let Isa::X86 { bits } = isa else {
        return None;
    };
    let mut table: BTreeMap<(Kind, i64), Moved> = BTreeMap::new();
    let mut read = 0;
    let mut unexplained = Vec::new();
    let mut partly_explained = Vec::new();
    for (at, pair) in pairs {
        if pair.changes & change::OPERANDS == 0 {
            continue;
        }
        // A function whose own code is the same, token for token: its
        // operands differ in a part of its code, read as the part's own
        // pair. Nothing to read here.
        let (Some(old_function), Some(new_function)) = (
            old.1.functions.get(pair.old as usize),
            new.1.functions.get(pair.new as usize),
        ) else {
            continue;
        };
        if old.1.strict_of(old_function) == new.1.strict_of(new_function) {
            continue;
        }
        let (Some(left), Some(right)) = (
            instructions(old.0, old.1, pair.old, bits),
            instructions(new.0, new.1, pair.new, bits),
        ) else {
            continue;
        };
        if left.len() != right.len() {
            continue;
        }
        read += 1;
        let mut seen: BTreeSet<(Kind, i64)> = BTreeSet::new();
        let mut other = false;
        for (old, new) in left.iter().zip(&right) {
            let (changes, differs) = moved(old, new);
            other |= differs;
            for (kind, from, delta) in changes {
                let entry = table.entry((kind, delta)).or_default();
                entry.instructions += 1;
                entry.low = Some(entry.low.map_or(from, |low| low.min(from)));
                entry.high = Some(entry.high.map_or(from, |high| high.max(from)));
                if seen.insert((kind, delta)) {
                    entry.pairs.insert(*at);
                }
            }
        }
        if seen.is_empty() {
            unexplained.push(*at);
        } else if other {
            partly_explained.push(*at);
        }
    }
    let mut rows: Vec<((Kind, i64), Moved)> = table.into_iter().collect();
    rows.sort_by(|a, b| {
        b.1.pairs
            .len()
            .cmp(&a.1.pairs.len())
            .then(b.1.instructions.cmp(&a.1.instructions))
            .then(a.0.cmp(&b.0))
    });
    let rows = rows
        .into_iter()
        .map(|((kind, delta), moved)| {
            let examples: Vec<u32> = moved.pairs.iter().take(MAX_EXAMPLES).copied().collect();
            (
                json!({
                    "kind": kind.name(),
                    "delta": hex(delta),
                    "pairs": moved.pairs.len(),
                    "instructions": moved.instructions,
                    "old_from": moved.low.map(hex),
                    "old_to": moved.high.map(hex),
                }),
                examples,
            )
        })
        .collect();
    Some(Found {
        rows,
        read,
        unexplained,
        partly_explained,
    })
}
