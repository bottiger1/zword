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
//! the passes that fold constants keep that (`combined`). In an image the
//! loader moves they leave every operation on an address whose result is
//! neither a number nor an address plus a number, as `address * 3`.
//!
//! In an image loaded at a fixed address a plain immediate may be an address
//! too, and nothing in the file says which: such a constant prints as its
//! number, with what the image has there in a comment, unless the function
//! itself reads or writes through it or passes it where a prototype takes a
//! string (`literals`, `names`).

use std::collections::HashSet;

use iced_x86::{Code, Decoder, DecoderOptions, OpKind};

use super::calls::CalleeSource;
use super::hir::{Function, Op, Pred, ValueId};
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
    Relocated { header: Option<Header> },
}

pub(crate) const ELF_HEADER: &str = "__ehdr_start";

/// The image's own header, which every address of it lies a fixed distance
/// from, under the name the linker gives it: `__ImageBase` in a PE image,
/// `__ehdr_start` in an ELF one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub name: &'static str,
    pub address: u64,
}

impl AddressModel {
    /// Whether the image is loaded elsewhere than it is linked.
    pub(crate) fn moves(self) -> bool {
        matches!(self, AddressModel::Relocated { .. })
    }
}

/// A constant and its lanes that are addresses (`Value::address`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Lanes {
    pub constant: u128,
    pub address: u8,
}

/// The bits of an address the loader never changes: it moves an image by
/// whole pages.
const PAGE_OFFSET: u64 = 0xfff;

/// The lanes of `a op b` that are addresses, the result being one constant
/// plus the distance the loader moves the image by for each of them.
///
/// `None` where the result has no such form: `address * 3`, `address >> 4`
/// and `address & 0xffff` are other numbers in an image loaded elsewhere.
/// The offset of an address in its page is a number. An address aligned
/// (`& ~0x3f`) or tagged (`| 1`) lies the same step from the symbol wherever
/// a page starts, but another object may lie there, whose name the constant
/// would print with (`folds_binary`).
pub(crate) fn combined(op: BinaryOp, a: Lanes, b: Lanes, bits: u16) -> Option<u8> {
    if a.address | b.address == 0 {
        return Some(0);
    }
    let all = super::rules::low_mask(bits.min(64)) as u64;
    let each = |one: &dyn Fn(u64) -> Option<u8>| {
        let mut lanes = 0;
        for lane in 0..2 {
            let part = |of: Lanes| ((of.constant >> (64 * lane)) as u64, of.address >> lane & 1);
            lanes |= match (part(a), part(b)) {
                ((_, 0), (_, 0)) => 0,
                ((_, 1), (number, 0)) | ((number, 0), (_, 1)) => one(number)?,
                _ => return None,
            } << lane;
        }
        Some(lanes)
    };
    match op {
        BinaryOp::Add if bits <= 64 && a.address & b.address == 0 => Some(1),
        BinaryOp::Subtract if bits <= 64 && a.address == 1 => Some(1 - b.address),
        BinaryOp::Or | BinaryOp::Xor => each(&|number| (number == 0).then_some(1)),
        BinaryOp::And => each(&|number| match number & all {
            0..=PAGE_OFFSET => Some(0),
            whole if whole == all => Some(1),
            _ => None,
        }),
        BinaryOp::ShiftLeft if bits == 128 && b.constant == 64 => Some(a.address << 1 & 2),
        BinaryOp::ShiftRight if bits == 128 && b.constant == 64 => Some(a.address >> 1),
        _ => None,
    }
}

/// Whether a comparison of two constants has one result wherever the image
/// is loaded: of two numbers, of two addresses of it, or of an address and
/// zero.
pub(crate) fn comparable(pred: Pred, a: Lanes, b: Lanes, bits: u16) -> bool {
    let equality = matches!(pred, Pred::Eq | Pred::Ne);
    match (a.address, b.address) {
        (0, 0) => true,
        // The low half of an address wraps round.
        (1, 1) => equality || bits == 64,
        (1, 0) => equality && bits == 64 && b.constant == 0,
        (0, 1) => equality && bits == 64 && a.constant == 0,
        _ => false,
    }
}

/// The lanes of a constant extended from `bits` that are addresses, `None`
/// where the result is no address plus a number: the low half of one says
/// nothing of the upper.
pub(crate) fn extended(signed: bool, address: u8, bits: u16) -> Option<u8> {
    match bits {
        _ if address == 0 => Some(0),
        // The sign of an address of the image is known, not its bits.
        64 if !signed => Some(address),
        _ => None,
    }
}

/// The lanes of `bits` taken from bit `lo` of a constant that are
/// addresses, `None` where they are a part of one the loader changes.
pub(crate) fn extracted(lo: u8, address: u8, bits: u16) -> Option<u8> {
    let (first, start) = (lo / 64, u16::from(lo % 64));
    let touched = address >> first & if start + bits > 64 { 3 } else { 1 };
    match (touched, start) {
        (0, _) => Some(0),
        (_, 0) if bits >= 64 => Some(touched),
        (_, start) if start + bits <= PAGE_OFFSET.count_ones() as u16 => Some(0),
        _ => None,
    }
}

/// The lanes of a constant of `bits` that are addresses after `field_bits`
/// at bit `lo` were replaced by a field with the lanes `field`, `None` where
/// a lane is then part address, part something else: `mov al, 0x41` on an
/// address leaves neither that address nor another one.
pub(crate) fn inserted(into: u8, lo: u8, field: u8, field_bits: u16, bits: u16) -> Option<u8> {
    let (lo, end) = (u16::from(lo), u16::from(lo) + field_bits);
    let mut lanes = 0;
    for lane in 0..2 {
        let (start, stop) = (64 * lane, (64 * lane + 64).min(bits));
        let kept = into >> lane & 1;
        lanes |= if start >= stop || end <= start || lo >= stop {
            kept
        } else if lo <= start && end >= stop {
            // The whole lane is the field's.
            match (field, (start - lo) % 64) {
                (0, _) => 0,
                (field, 0) => field >> ((start - lo) / 64) & 1,
                _ => return None,
            }
        } else if field != 0 || kept == 1 {
            return None;
        } else {
            kept
        } << lane;
    }
    Some(lanes)
}

/// The lanes of a constant folded from ones that hold an address, `None`
/// where it may not be folded: only an image the loader moves makes a
/// difference between the number the code computes and the one here.
pub(crate) fn foldable(model: AddressModel, lanes: Option<u8>) -> Option<u8> {
    match model {
        AddressModel::Relocated { .. } => lanes,
        AddressModel::Unexamined | AddressModel::Fixed { .. } => Some(lanes.unwrap_or(0)),
    }
}

/// The lanes of the constant that `a op b` folds to, `None` where the
/// operation stays. It does wherever it makes a number of bits of an address
/// and bits of another, also in an image loaded at a fixed address: the
/// number would print as whatever object lies there.
pub(crate) fn folds_binary(
    model: AddressModel,
    op: BinaryOp,
    a: Lanes,
    b: Lanes,
    bits: u16,
) -> Option<u8> {
    let lanes = combined(op, a, b, bits);
    let mixes = a.address | b.address != 0
        && matches!(op, BinaryOp::And | BinaryOp::Or | BinaryOp::Xor)
        && lanes.is_none();
    if mixes { None } else { foldable(model, lanes) }
}

/// The lanes of the constant that `field`, `field_bits` wide, written at bit
/// `lo` of `into` folds to, `None` where the write stays. It does where it
/// leaves a part of an address. At a fixed address that is also a byte or a
/// word written into a number of more than 16 bits: compilers write parts of
/// a register over what is left in it, and of the numbers left there nothing
/// tells which is an address.
pub(crate) fn folds_insert(
    model: AddressModel,
    into: Lanes,
    lo: u8,
    field: u8,
    field_bits: u16,
    bits: u16,
) -> Option<u8> {
    let unknown = matches!(model, AddressModel::Fixed { .. })
        && bits <= 64
        && field_bits <= 16
        && into.address == 0
        && into.constant > 0xffff;
    let lanes = inserted(into.address, lo, field, field_bits, bits);
    if unknown || into.address != 0 && lanes.is_none() {
        return None;
    }
    foldable(model, lanes)
}

/// Whether a constant may print as the address it equals: always where the
/// image is not examined or fixed, only a proven one in a relocated image.
pub(crate) fn may_be_address(function: &Function, id: ValueId) -> bool {
    !function.address_model.moves() || function.value(id).address & 1 == 1
}

/// Whether the number a constant holds, in either lane, is another one where
/// the image is loaded: whatever reads it, it does not print as a number.
pub(crate) fn moves(function: &Function, id: ValueId) -> bool {
    function.address_model.moves() && function.value(id).address != 0
}

/// The number a constant is, for whatever follows from its bits or its size.
/// An address of an image the loader moves is none: loaded elsewhere it has
/// other bits, and `x & address & ~0xffff` is zero in no such image.
pub(crate) fn number(function: &Function, id: ValueId) -> Option<u128> {
    match function.values.get(id as usize)?.op {
        Op::Const(constant) if !moves(function, id) => Some(constant.get()),
        _ => None,
    }
}

/// Whether a constant prints as the address it equals only where its use
/// shows that it is one.
pub(crate) fn needs_use(function: &Function, id: ValueId) -> bool {
    matches!(function.address_model, AddressModel::Fixed { .. })
        && function.value(id).address & 1 == 0
}

/// Mark the constants of a function as construction left it, one
/// instruction each, that are addresses. Construction marks the ones an
/// instruction states as an address in full (`Sink::absolute`): of those, a
/// RIP-relative operand's stay. A mask, an extension's `0xffff` or a shift
/// count of the same instruction is another constant, whatever it equals.
pub(crate) fn mark(function: &mut Function, ir: &FunctionIr, callees: &dyn CalleeSource) {
    function.address_model = callees.address_model();
    if function.address_model == AddressModel::Unexamined {
        for value in &mut function.values {
            value.address = 0;
        }
        return;
    }
    // Constants of an instruction that also holds the same number as an
    // immediate: the address is the one memory is reached through.
    let mut twins = Vec::new();
    for id in 0..function.values.len() {
        let value = &mut function.values[id];
        let absolute = std::mem::take(&mut value.address) != 0;
        let Op::Const(constant) = value.op else {
            continue;
        };
        let (constant, bits) = (constant.get(), value.bits);
        if bits < 32 {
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
            absolute,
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

/// What the instruction says of a constant it was lifted to, `absolute` where
/// that is the address of its memory operand.
fn evidence(
    ip: u64,
    hex: &str,
    absolute: bool,
    constant: u128,
    bits: u16,
    model: AddressModel,
    callees: &dyn CalleeSource,
) -> Evidence {
    // Two digits a byte: an opcode and the four bytes of the field an
    // address takes.
    if hex.len() < 10 {
        return Evidence::None;
    }
    let mut buffer = [0; 15];
    let Some(size) = decode_hex_into(hex, &mut buffer).filter(|&size| size <= buffer.len()) else {
        return Evidence::None;
    };
    let mut decoder = Decoder::with_ip(64, &buffer[..size], ip, DecoderOptions::NONE);
    let instruction = decoder.decode();
    if instruction.is_invalid() {
        return Evidence::None;
    }
    if absolute && instruction.is_ip_rel_memory_operand() {
        return Evidence::Address;
    }
    // Any instruction holds zeros of its own.
    if constant == 0 {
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
    if fields.has_displacement()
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

/// Whether the address `id` holds, where it is the stub of an imported
/// function, is not that function's address: in an ELF image the loader
/// moves, code takes that from the function's slot.
pub(crate) fn stub_is_another(function: &Function, id: ValueId) -> bool {
    moves(function, id)
        && matches!(
            function.address_model,
            AddressModel::Relocated {
                header: Some(Header {
                    name: ELF_HEADER,
                    ..
                })
            }
        )
}
