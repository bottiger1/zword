use iced_x86::{Decoder, DecoderOptions};

use super::super::{
    BinaryOp, Effect, LiftStatus, Location, RegisterSlice, Value,
    X86_PACKED_INTEGER_IR_SCHEMA_VERSION, X86_VEX_IR_SCHEMA_VERSION, X86FloatOp, x86_core,
};

fn lift_at(bytes: &[u8], schema: u32) -> (LiftStatus, Vec<Effect>) {
    let instruction = Decoder::with_ip(64, bytes, 0x1000, DecoderOptions::NONE).decode();
    assert_eq!(instruction.len(), bytes.len(), "{bytes:x?}");
    x86_core::lift(&instruction, schema)
}

fn lift(bytes: &[u8]) -> Vec<Effect> {
    let (status, effects) = lift_at(bytes, X86_VEX_IR_SCHEMA_VERSION);
    assert_eq!(status, LiftStatus::Exact, "{bytes:x?}: {effects:?}");
    effects
}

fn xmm(number: u8, bits: u8) -> RegisterSlice {
    RegisterSlice {
        root: format!("xmm{number}").into(),
        low_bit: 0,
        bits,
    }
}

fn reads(number: u8, bits: u8) -> Value {
    Value::Read {
        location: Box::new(Location::Register {
            slice: xmm(number, bits),
        }),
    }
}

/// The roots every register read of a value names.
fn read_roots(value: &Value, roots: &mut Vec<String>) {
    match value {
        Value::Read { location } => {
            if let Location::Register { slice } = location.as_ref() {
                roots.push(slice.root.as_str().to_owned());
            }
        }
        Value::Extend { value, .. } => read_roots(value, roots),
        Value::Binary { left, right, .. } | Value::PackedBinary { left, right, .. } => {
            read_roots(left, roots);
            read_roots(right, roots);
        }
        _ => {}
    }
}

#[test]
fn three_operand_scalar_arithmetic_reads_the_first_source_in_place_of_the_destination() {
    // vaddsd xmm0, xmm1, xmm2: xmm0's low lane is xmm1's plus xmm2's, its
    // upper lane xmm1's.
    let effects = lift(&[0xc5, 0xf3, 0x58, 0xc2]);
    assert_eq!(
        effects,
        [Effect::X86Float {
            op: X86FloatOp::Add,
            bits: 64,
            integer_bits: None,
            register: xmm(0, 128),
            source: reads(2, 64),
            first: Some(Box::new(xmm(1, 128))),
        }]
    );
    // vaddsd xmm0, xmm0, xmm1 is the legacy addsd xmm0, xmm1.
    let effects = lift(&[0xc5, 0xfb, 0x58, 0xc1]);
    assert!(matches!(
        effects.as_slice(),
        [Effect::X86Float { first: None, source, .. }] if *source == reads(1, 64)
    ));
    // vsubsd xmm0, xmm1, xmm0: xmm1 minus xmm0's earlier value; the second
    // source keeps its own register.
    let effects = lift(&[0xc5, 0xf3, 0x5c, 0xc0]);
    assert_eq!(
        effects,
        [Effect::X86Float {
            op: X86FloatOp::Subtract,
            bits: 64,
            integer_bits: None,
            register: xmm(0, 128),
            source: reads(0, 64),
            first: Some(Box::new(xmm(1, 128))),
        }]
    );
    // vsqrtsd xmm0, xmm1, xmm2 and vcvtsi2sd xmm0, xmm1, rax keep xmm1's
    // upper lane.
    for bytes in [
        &[0xc5, 0xf3, 0x51, 0xc2][..],
        &[0xc4, 0xe1, 0xf3, 0x2a, 0xc0],
    ] {
        assert!(
            matches!(
                lift(bytes).as_slice(),
                [Effect::X86Float { first: Some(first), register, .. }]
                    if **first == xmm(1, 128) && *register == xmm(0, 128)
            ),
            "{bytes:x?}"
        );
    }
    // vucomisd xmm0, xmm1 has the legacy operands.
    assert!(matches!(
        lift(&[0xc5, 0xf9, 0x2e, 0xc1]).as_slice(),
        [Effect::X86Float {
            op: X86FloatOp::CompareUnordered,
            first: None,
            ..
        }]
    ));
}

#[test]
fn three_operand_value_forms_read_their_sources() {
    // vxorpd xmm0, xmm1, xmm2
    let effects = lift(&[0xc5, 0xf1, 0x57, 0xc2]);
    let [
        Effect::Write {
            destination: Location::Register { slice },
            value,
            ..
        },
    ] = effects.as_slice()
    else {
        panic!("{effects:?}");
    };
    assert_eq!(*slice, xmm(0, 128));
    assert!(matches!(
        value,
        Value::Binary {
            op: BinaryOp::Xor,
            ..
        }
    ));
    let mut roots = Vec::new();
    read_roots(value, &mut roots);
    roots.sort();
    assert_eq!(roots, ["xmm1", "xmm2"]);
    // vpaddq xmm0, xmm1, xmm0: xmm1 plus xmm0.
    let effects = lift(&[0xc5, 0xf1, 0xd4, 0xc0]);
    let [Effect::Write { value, .. }] = effects.as_slice() else {
        panic!("{effects:?}");
    };
    let Value::PackedBinary { left, right, .. } = value else {
        panic!("{value:?}");
    };
    assert_eq!(**left, reads(1, 128));
    assert_eq!(**right, reads(0, 128));
    // vpsrlq xmm0, xmm1, 4 shifts xmm1 into xmm0.
    let effects = lift(&[0xc5, 0xf9, 0x73, 0xd1, 0x04]);
    let [Effect::Write { value, .. }] = effects.as_slice() else {
        panic!("{effects:?}");
    };
    let mut roots = Vec::new();
    read_roots(value, &mut roots);
    assert!(roots.iter().all(|root| root == "xmm1") && !roots.is_empty());
}

#[test]
fn a_partial_write_takes_the_rest_from_the_first_source() {
    // vmovsd xmm0, xmm1, xmm2: the low 64 bits of xmm2 and the upper 64 of
    // xmm1, written whole.
    let effects = lift(&[0xc5, 0xf3, 0x10, 0xc2]);
    let [
        Effect::Write {
            destination: Location::Register { slice },
            value,
            ..
        },
    ] = effects.as_slice()
    else {
        panic!("{effects:?}");
    };
    assert_eq!(*slice, xmm(0, 128));
    let mut roots = Vec::new();
    read_roots(value, &mut roots);
    roots.sort();
    assert_eq!(roots, ["xmm1", "xmm2"]);
    // vmovss xmm0, xmm1, xmm2 likewise.
    assert!(matches!(
        lift(&[0xc5, 0xf2, 0x10, 0xc2]).as_slice(),
        [Effect::Write { destination: Location::Register { slice }, .. }] if *slice == xmm(0, 128)
    ));
    // vmovapd xmm0, [rax] is the legacy load.
    assert!(matches!(
        lift(&[0xc5, 0xf9, 0x28, 0x00]).as_slice(),
        [Effect::Write { destination: Location::Register { slice }, value: Value::Read { location }, .. }]
            if *slice == xmm(0, 128) && matches!(location.as_ref(), Location::Memory { bits: 128, .. })
    ));
}

#[test]
fn fused_multiply_adds_name_their_operands_in_product_order() {
    // vfmadd213sd xmm0, xmm1, xmm2: xmm1 * xmm0 + xmm2.
    assert_eq!(
        lift(&[0xc4, 0xe2, 0xf1, 0xa9, 0xc2]),
        [Effect::X86FusedMultiplyAdd {
            op: X86FloatOp::FusedMultiplyAdd {
                negate_product: false,
                negate_addend: false,
            },
            bits: 64,
            register: xmm(0, 128),
            operands: vec![reads(1, 64), reads(0, 64), reads(2, 64)],
        }]
    );
    // vfmadd231pd xmm0, xmm1, [rax]: xmm1 * [rax] + xmm0, every lane.
    let effects = lift(&[0xc4, 0xe2, 0xf1, 0xb8, 0x00]);
    let [
        Effect::X86FusedMultiplyAdd {
            op: X86FloatOp::PackedFusedMultiplyAdd { .. },
            bits: 64,
            operands,
            ..
        },
    ] = effects.as_slice()
    else {
        panic!("{effects:?}");
    };
    assert_eq!(operands[0], reads(1, 128));
    assert!(matches!(&operands[1], Value::Read { location }
        if matches!(location.as_ref(), Location::Memory { bits: 128, .. })));
    assert_eq!(operands[2], reads(0, 128));
    // vfnmsub132ss xmm3, xmm4, [rcx + 8]: -(xmm3 * [rcx + 8]) - xmm4.
    let effects = lift(&[0xc4, 0xe2, 0x59, 0x9f, 0x59, 0x08]);
    let [
        Effect::X86FusedMultiplyAdd {
            op:
                X86FloatOp::FusedMultiplyAdd {
                    negate_product: true,
                    negate_addend: true,
                },
            bits: 32,
            operands,
            ..
        },
    ] = effects.as_slice()
    else {
        panic!("{effects:?}");
    };
    assert_eq!(operands[0], reads(3, 32));
    assert_eq!(operands[2], reads(4, 32));
}

#[test]
fn wider_forms_general_register_forms_and_earlier_schemas_are_left_alone() {
    // vaddpd ymm0, ymm1, ymm2: 256 bits stay opaque.
    let (status, _) = lift_at(&[0xc5, 0xf5, 0x58, 0xc2], X86_VEX_IR_SCHEMA_VERSION);
    assert_ne!(status, LiftStatus::Exact);
    // andn eax, ebx, ecx keeps its own lift.
    let (status, effects) = lift_at(&[0xc4, 0xe2, 0x60, 0xf2, 0xc1], X86_VEX_IR_SCHEMA_VERSION);
    assert_eq!(status, LiftStatus::Exact);
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::X86Float { .. }))
    );
    // Schema 62 does not lift a VEX arithmetic form.
    let (status, _) = lift_at(
        &[0xc5, 0xf3, 0x58, 0xc2],
        X86_PACKED_INTEGER_IR_SCHEMA_VERSION,
    );
    assert_ne!(status, LiftStatus::Exact);
}
