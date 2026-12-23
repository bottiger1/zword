use super::address_constants::{Lanes, combined, extended, extracted, inserted};
use crate::ir::BinaryOp;

fn lanes(constant: u128, address: u8) -> Lanes {
    Lanes { constant, address }
}

/// An address and a number make an address, and nothing else does: the
/// distance of two addresses is a number, and so is their sum.
#[test]
fn an_address_moved_by_a_number_is_an_address() {
    let (address, number) = (lanes(0x40_1000, 1), lanes(0x20, 0));
    let of = |op, a, b| combined(op, a, b, 64);
    assert_eq!(of(BinaryOp::Add, address, number), 1);
    assert_eq!(of(BinaryOp::Add, number, address), 1);
    assert_eq!(of(BinaryOp::Subtract, address, number), 1);
    assert_eq!(of(BinaryOp::Add, number, number), 0);
    assert_eq!(of(BinaryOp::Subtract, number, address), 0);
    assert_eq!(of(BinaryOp::Subtract, address, address), 0);
    assert_eq!(of(BinaryOp::Add, address, address), 0);
    assert_eq!(of(BinaryOp::Multiply, address, number), 0);
    // `(address & -16)` is another address; `address & -1` is the same.
    assert_eq!(
        of(BinaryOp::And, address, lanes(0xffff_ffff_ffff_fff0, 0)),
        0
    );
    assert_eq!(
        of(BinaryOp::And, address, lanes(u128::from(u64::MAX), 0)),
        1
    );
}

/// Two addresses stored through one vector register: each lane keeps what
/// it is, through the shuffles that place it and the reads that take it.
#[test]
fn the_lanes_of_a_vector_are_addresses_each_for_itself() {
    let low = lanes(0x40_1000, 1);
    let high = combined(BinaryOp::ShiftLeft, low, lanes(64, 0), 128);
    assert_eq!(high, 2);
    let number = lanes(7, 0);
    let both = combined(BinaryOp::Or, lanes(0x40_1000 << 64, high), number, 128);
    assert_eq!(both, 2);
    assert_eq!(extracted(64, both, 64), 1);
    assert_eq!(extracted(0, both, 64), 0);
    assert_eq!(extracted(32, both, 32), 0);
    assert_eq!(inserted(0, 64, 1, 64), 2);
    assert_eq!(inserted(3, 0, 0, 64), 2);
    // A byte written over an address leaves no address.
    assert_eq!(inserted(1, 8, 0, 8), 0);
    assert_eq!(extended(false, 1, 32), 1);
}
