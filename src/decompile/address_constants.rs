//! Which constants of a function are addresses of the image.
//!
//! The number an instruction holds says nothing of what it means: in a
//! shared object, whose addresses start at zero, sizes, flags and hash
//! factors equal addresses of its data. What proves an address on x86-64:
//!
//! - a RIP-relative operand: the constant is the address it computes;
//! - a relocation of the instruction's field: the loader writes an address
//!   there;
//! - in an ELF image, `mov r64, imm32` in its sign-extended form with a
//!   number that is not negative. Compilers move such a number with the
//!   shorter `mov r32, imm32`, and keep the long form for a symbol
//!   (`R_X86_64_32S`, kernel code).
//!
//! An address plus or minus a number is an address of the same object, and
//! the passes that fold constants keep that (`combined`, `folded`).
//!
//! In an image loaded at a fixed address a plain immediate may be an address
//! too, and nothing in the file says which: such a constant prints as its
//! number, with what the image has there in a comment, unless the function
//! itself reads or writes through it or passes it where a prototype takes a
//! string (`literals`, `names`).

use std::collections::HashSet;

use iced_x86::{Code, Decoder, DecoderOptions, OpKind};

use super::calls::CalleeSource;
use super::hir::{Function, Op, ValueId};
use crate::ir::{BinaryOp, FunctionIr, decode_hex_into};

/// What a constant not proven to be an address may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AddressModel {
    /// The image is not examined for it (not x86-64 ELF or PE): any constant
    /// may be an address.
    #[default]
    Unexamined,
    /// The image is loaded at a fixed address: it may be one.
    Fixed { elf: bool },
    /// The loader moves the image and writes the addresses its code holds:
    /// it is a number.
    Relocated,
}

/// A constant and its lanes that are addresses (`Value::address`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Lanes {
    pub constant: u128,
    pub address: u8,
}

/// The lanes of `a op b` that are addresses: an address plus or minus a
/// number, and a lane the operation leaves as it is.
pub(crate) fn combined(op: BinaryOp, a: Lanes, b: Lanes, bits: u16) -> u8 {
    if a.address | b.address == 0 {
        return 0;
    }
    let each = |keep: &dyn Fn(u64, u64, u8, u8) -> u8| {
        (0..2).fold(0, |lanes, lane| {
            let part = |of: Lanes| ((of.constant >> (64 * lane)) as u64, of.address >> lane & 1);
            let ((x, p), (y, q)) = (part(a), part(b));
            lanes | keep(x, y, p, q) << lane
        })
    };
    match op {
        BinaryOp::Add if bits <= 64 => (a.address ^ b.address) & 1,
        BinaryOp::Subtract if bits <= 64 => a.address & !b.address & 1,
        BinaryOp::Or | BinaryOp::Xor => each(&|x, y, p, q| match (x, y) {
            (_, 0) => p,
            (0, _) => q,
            _ => 0,
        }),
        BinaryOp::And => each(&|x, y, p, q| match (x, y) {
            (_, u64::MAX) => p,
            (u64::MAX, _) => q,
            _ => 0,
        }),
        BinaryOp::ShiftLeft if bits == 128 && b.constant == 64 => a.address << 1 & 2,
        BinaryOp::ShiftRight if bits == 128 && b.constant == 64 => a.address >> 1,
        _ => 0,
    }
}

/// The lanes of a constant extended from `bits` that are addresses.
pub(crate) fn extended(signed: bool, address: u8, bits: u16) -> u8 {
    if signed && bits > 64 { 0 } else { address }
}

/// The lanes of `bits` taken from bit `lo` of a constant that are addresses.
pub(crate) fn extracted(lo: u8, address: u8, bits: u16) -> u8 {
    if !lo.is_multiple_of(64) || bits < 32 {
        return 0;
    }
    let lanes = address >> (lo / 64);
    if bits <= 64 { lanes & 1 } else { lanes }
}

/// The lanes of a constant that are addresses after `bits` at bit `lo` were
/// replaced by a field with the lanes `field`.
pub(crate) fn inserted(into: u8, lo: u8, field: u8, bits: u16) -> u8 {
    let end = u16::from(lo) + bits;
    let kept = (0..2).fold(0, |lanes, lane| {
        let start = 64 * lane;
        let untouched = end <= start || u16::from(lo) >= start + 64;
        lanes | u8::from(untouched) << lane
    });
    let placed = if lo.is_multiple_of(64) && bits >= 64 {
        field << (lo / 64) & 3
    } else {
        0
    };
    into & kept | placed
}

/// The lanes of `id`, a value computed from constants alone, that are
/// addresses. Its operands are marked already, but for those a loop brings
/// back.
pub(crate) fn folded(function: &Function, id: ValueId) -> u8 {
    let value = function.value(id);
    let address = |id: ValueId| function.value(id).address;
    let bits = |id: ValueId| function.value(id).bits;
    let constant = |id: ValueId| match function.value(id).op {
        Op::Const(constant) => Some(constant.get()),
        _ => None,
    };
    let lanes = |id: ValueId| Lanes {
        constant: constant(id).unwrap_or_default(),
        address: address(id),
    };
    match &value.op {
        Op::Bin(op, a, b) => combined(*op, lanes(*a), lanes(*b), value.bits),
        Op::Ext { signed, v } => extended(*signed, address(*v), bits(*v)),
        Op::Extract { lo, v } => extracted(*lo, address(*v), value.bits),
        Op::Insert { lo, into, v } => inserted(address(*into), *lo, address(*v), bits(*v)),
        Op::Select { c, t, f } => match constant(*c) {
            Some(c) => address(if c & 1 == 1 { *t } else { *f }),
            None => address(*t) & address(*f),
        },
        Op::Phi { inputs, .. } => inputs
            .iter()
            .filter(|(_, input)| constant(*input).is_some())
            .map(|&(_, input)| address(input))
            .reduce(|a, b| a & b)
            .unwrap_or(0),
        _ => 0,
    }
}

/// Whether a constant may print as the address it equals: always where the
/// image is not examined or fixed, only a proven one in a relocated image.
pub(crate) fn may_be_address(function: &Function, id: ValueId) -> bool {
    function.address_model != AddressModel::Relocated || function.value(id).address & 1 == 1
}

/// Whether a constant prints as the address it equals only where its use
/// shows that it is one.
pub(crate) fn needs_use(function: &Function, id: ValueId) -> bool {
    matches!(function.address_model, AddressModel::Fixed { .. })
        && function.value(id).address & 1 == 0
}

/// Mark the constants of a function as construction left it, one
/// instruction each, that are addresses.
pub(crate) fn mark(function: &mut Function, ir: &FunctionIr, callees: &dyn CalleeSource) {
    function.address_model = callees.address_model();
    if function.address_model == AddressModel::Unexamined {
        return;
    }
    // Constants of an instruction that also holds the same number as an
    // immediate: the address is the one memory is reached through.
    let mut twins = Vec::new();
    for id in 0..function.values.len() {
        let value = &function.values[id];
        let Op::Const(constant) = value.op else {
            continue;
        };
        let (constant, bits) = (constant.get(), value.bits);
        if bits < 32 || constant == 0 {
            continue;
        }
        let &[member] = function.origins.members(value.origin) else {
            continue;
        };
        let Some(insn) = function.insns.get(member as usize) else {
            continue;
        };
        let Some(instruction) = ir
            .blocks
            .get(insn.ir_block as usize)
            .and_then(|block| block.instructions.get(insn.ir_index as usize))
        else {
            continue;
        };
        let evidence = evidence(
            instruction.address,
            instruction.bytes.as_str(),
            constant,
            bits,
            function.address_model,
            callees,
        );
        match evidence {
            Evidence::None => {}
            Evidence::Address => function.values[id].address = 1,
            Evidence::Either => {
                function.values[id].address = 1;
                twins.push(id as ValueId);
            }
        }
    }
    if twins.is_empty() {
        return;
    }
    let mut reached = HashSet::new();
    for block in &function.blocks {
        for &id in &block.body {
            if let Op::Load { addr, .. } | Op::Store { addr, .. } = function.value(id).op {
                reached.insert(addr);
            }
        }
    }
    for id in twins {
        if !reached.contains(&id) {
            function.values[id as usize].address = 0;
        }
    }
}

enum Evidence {
    None,
    Address,
    /// The instruction holds the number as an immediate, too.
    Either,
}

/// What the instruction says of a constant it was lifted to.
fn evidence(
    ip: u64,
    hex: &str,
    constant: u128,
    bits: u16,
    model: AddressModel,
    callees: &dyn CalleeSource,
) -> Evidence {
    let mut buffer = [0; 15];
    let Some(size) = decode_hex_into(hex, &mut buffer).filter(|&size| size <= buffer.len()) else {
        return Evidence::None;
    };
    let mut decoder = Decoder::with_ip(64, &buffer[..size], ip, DecoderOptions::NONE);
    let instruction = decoder.decode();
    if instruction.is_invalid() {
        return Evidence::None;
    }
    let mask = super::rules::low_mask(bits);
    let fields = decoder.get_constant_offsets(&instruction);
    let mut proven = false;
    let mut plain = false;
    for operand in 0..instruction.op_count() {
        if !matches!(
            instruction.op_kind(operand),
            OpKind::Immediate32 | OpKind::Immediate64 | OpKind::Immediate32to64
        ) || u128::from(instruction.immediate(operand)) & mask != constant
        {
            continue;
        }
        let moved_symbol = model == AddressModel::Fixed { elf: true }
            && instruction.code() == Code::Mov_rm64_imm32
            && instruction.op0_kind() == OpKind::Register
            && instruction.immediate32() as i32 > 0;
        if moved_symbol
            || (fields.has_immediate()
                && callees.address_field(ip + fields.immediate_offset() as u64))
        {
            proven = true;
        } else {
            plain = true;
        }
    }
    // The parts of a wide access lie past the operand's address.
    const WIDEST: u128 = 64;
    if instruction.is_ip_rel_memory_operand() {
        let target = u128::from(instruction.ip_rel_memory_address()) & mask;
        proven |= (target..target + WIDEST).contains(&constant);
    } else if fields.has_displacement()
        && u128::from(instruction.memory_displacement64()) & mask == constant
        && callees.address_field(ip + fields.displacement_offset() as u64)
    {
        proven = true;
    }
    match (proven, plain) {
        (true, false) => Evidence::Address,
        (true, true) => Evidence::Either,
        (false, _) => Evidence::None,
    }
}
