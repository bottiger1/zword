use super::address_constants::{
    AddressModel, Lanes, combined, comparable, extended, extracted, foldable, inserted,
};
use super::hir::Pred;
use crate::ir::BinaryOp;

const MOVED: AddressModel = AddressModel::Relocated { header: None };

fn lanes(constant: u128, address: u8) -> Lanes {
    Lanes { constant, address }
}

/// An address and a number make an address, the distance of two addresses is
/// a number, and any other sum is neither.
#[test]
fn an_address_moved_by_a_number_is_an_address() {
    let (address, number) = (lanes(0x40_1000, 1), lanes(0x20, 0));
    let of = |op, a, b| combined(op, a, b, 64);
    assert_eq!(of(BinaryOp::Add, address, number), Some(1));
    assert_eq!(of(BinaryOp::Add, number, address), Some(1));
    assert_eq!(of(BinaryOp::Subtract, address, number), Some(1));
    assert_eq!(of(BinaryOp::Add, number, number), Some(0));
    assert_eq!(of(BinaryOp::Subtract, address, address), Some(0));
    for (op, a, b) in [
        (BinaryOp::Subtract, number, address),
        (BinaryOp::Add, address, address),
        (BinaryOp::Multiply, address, number),
        (BinaryOp::ShiftLeft, address, lanes(4, 0)),
        (BinaryOp::ShiftRight, address, lanes(4, 0)),
        (BinaryOp::RotateLeft, address, lanes(4, 0)),
        (BinaryOp::X86ShiftLeft, address, number),
        (BinaryOp::And, address, address),
        (BinaryOp::Xor, address, address),
    ] {
        assert_eq!(of(op, a, b), None, "{op:?}");
    }
}

/// An image moves by whole pages of at least 4 KiB: what changes only the
/// offset in the page gives the same step from the symbol wherever the image
/// is, and the offset itself is a number. Whatever reaches past it depends on
/// the page.
#[test]
fn an_aligned_or_tagged_address_is_one_and_its_page_offset_a_number() {
    let address = lanes(0x40_1238, 1);
    let of = |op, mask: u64| combined(op, address, lanes(u128::from(mask), 0), 64);
    for mask in [!0x3f, !0xf, !0xfff, u64::MAX, !0x800] {
        assert_eq!(of(BinaryOp::And, mask), Some(1), "{mask:#x}");
    }
    for mask in [0xfff, 7, 0] {
        assert_eq!(of(BinaryOp::And, mask), Some(0), "{mask:#x}");
    }
    for mask in [!0x1fff, 0xffff, 0x1000, 0xffff_ffff, u64::MAX >> 1] {
        assert_eq!(of(BinaryOp::And, mask), None, "{mask:#x}");
    }
    for op in [BinaryOp::Or, BinaryOp::Xor] {
        for tag in [0, 1, 7, 0xfff] {
            assert_eq!(of(op, tag), Some(1), "{tag:#x}");
        }
        for tag in [0x1000, 1 << 63, u64::MAX] {
            assert_eq!(of(op, tag), None, "{tag:#x}");
        }
    }
    // The low half of an address, moved modulo 2^32.
    let half = |op, mask| combined(op, address, lanes(mask, 0), 32);
    assert_eq!(half(BinaryOp::And, 0xffff_ffc0), Some(1));
    assert_eq!(half(BinaryOp::And, 0x3f), Some(0));
    assert_eq!(half(BinaryOp::And, 0xffff_0000), None);
}

/// Two addresses are in the same order wherever the image is, an address is
/// never zero, and nothing tells it from another number.
#[test]
fn an_address_compares_with_addresses_and_with_zero() {
    let (address, other, number) = (lanes(0x4040, 1), lanes(0x4080, 1), lanes(0x4040, 0));
    let zero = lanes(0, 0);
    for pred in [Pred::Eq, Pred::Ult, Pred::Sge] {
        assert!(comparable(pred, address, other, 64));
        assert!(comparable(pred, number, zero, 64));
        assert!(!comparable(pred, address, number, 64));
        assert!(!comparable(pred, number, address, 64));
    }
    assert!(comparable(Pred::Ne, address, zero, 64));
    assert!(!comparable(Pred::Ne, address, zero, 32));
    assert!(!comparable(Pred::Ult, address, other, 32));
}

/// Two addresses stored through one vector register: each lane keeps what
/// it is, through the shuffles that place it and the reads that take it.
#[test]
fn the_lanes_of_a_vector_are_addresses_each_for_itself() {
    let low = lanes(0x40_1000, 1);
    let high = combined(BinaryOp::ShiftLeft, low, lanes(64, 0), 128);
    assert_eq!(high, Some(2));
    let number = lanes(7, 0);
    let both = combined(BinaryOp::Or, lanes(0x40_1000 << 64, 2), number, 128);
    assert_eq!(both, Some(2));
    assert_eq!(extracted(64, 2, 64), Some(1));
    assert_eq!(extracted(0, 2, 64), Some(0));
    assert_eq!(extracted(32, 2, 32), Some(0));
    assert_eq!(extracted(0, 3, 128), Some(3));
    assert_eq!(inserted(0, 64, 1, 64, 128), Some(2));
    assert_eq!(inserted(3, 0, 0, 64, 128), Some(2));
    assert_eq!(inserted(2, 0, 3, 128, 128), Some(3));
}

/// Parts of an address: the byte that no loader changes is a number, and
/// writing it leaves an address; any other part depends on where the image is.
#[test]
fn a_part_of_an_address_is_a_number_only_inside_its_page() {
    assert_eq!(extracted(0, 1, 8), Some(0));
    assert_eq!(extracted(4, 1, 8), Some(0));
    assert_eq!(extracted(0, 1, 64), Some(1));
    for (lo, bits) in [(8, 8), (0, 16), (0, 32), (32, 32), (4, 60)] {
        assert_eq!(extracted(lo, 1, bits), None, "{lo} {bits}");
    }
    assert_eq!(inserted(1, 0, 0, 8, 64), Some(1));
    assert_eq!(inserted(1, 8, 0, 8, 64), None);
    assert_eq!(inserted(1, 0, 0, 16, 64), None);
    assert_eq!(inserted(0, 0, 1, 32, 64), None);
    assert_eq!(inserted(0, 0, 1, 32, 32), Some(1));
    // The zero-extended low half is not the address.
    assert_eq!(extended(false, 1, 32), None);
    assert_eq!(extended(true, 1, 32), None);
    assert_eq!(extended(false, 1, 64), Some(1));
    assert_eq!(extended(false, 0, 32), Some(0));
}

/// At a fixed address every fold gives the number the code computes.
#[test]
fn only_a_moved_image_keeps_an_operation_on_an_address() {
    assert_eq!(foldable(MOVED, None), None);
    assert_eq!(foldable(MOVED, Some(1)), Some(1));
    for model in [
        AddressModel::Unexamined,
        AddressModel::Fixed { elf: true },
        AddressModel::Fixed { elf: false },
    ] {
        assert_eq!(foldable(model, None), Some(0));
        assert_eq!(foldable(model, Some(1)), Some(1));
    }
}
