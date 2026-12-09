use iced_x86::{Decoder, DecoderOptions};

use super::super::{
    Effect, LiftStatus, Location, RegisterSlice, Value, X86FloatOp, X87_IR_SCHEMA_VERSION, X87Op,
    x86_core,
};
use super::{candidate, stack_register};

fn lift_at(bytes: &[u8], schema: u32) -> (LiftStatus, Vec<Effect>) {
    let instruction = Decoder::with_ip(64, bytes, 0x1000, DecoderOptions::NONE).decode();
    assert_eq!(instruction.len(), bytes.len(), "{bytes:x?}");
    x86_core::lift(&instruction, schema)
}

fn lift(bytes: &[u8]) -> Vec<Effect> {
    let (status, effects) = lift_at(bytes, X87_IR_SCHEMA_VERSION);
    assert_eq!(status, LiftStatus::Exact, "{bytes:x?}: {effects:?}");
    effects
}

fn st(index: u8) -> Value {
    Value::Read {
        location: Box::new(Location::Register {
            slice: stack_register(index),
        }),
    }
}

/// The register stack after the effects, as the values each register is
/// given (or keeps), from symbols `st0`..`st7` for the registers before.
fn stack_after(effects: &[Effect]) -> Vec<Value> {
    let mut stack: Vec<Value> = (0..8).map(st).collect();
    for effect in effects {
        if let Effect::Write {
            destination: Location::Register { slice },
            value,
            ..
        } = effect
            && let Some(index) = super::super::x87_stack_index(&slice.root)
        {
            stack[usize::from(index)] = value.clone();
        }
    }
    stack
}

fn status_op(effects: &[Effect]) -> Option<X87Op> {
    effects.iter().find_map(|effect| match effect {
        Effect::X87 { op, .. } => Some(*op),
        _ => None,
    })
}

#[test]
fn loads_push_and_stores_pop() {
    // fld dword [rax]
    let effects = lift(&[0xd9, 0x00]);
    let stack = stack_after(&effects);
    assert!(matches!(
        &stack[0],
        Value::X87 { op: X86FloatOp::X87Extend, bits: 80, operands } if matches!(
            operands.as_slice(),
            [Value::Read { location }] if matches!(location.as_ref(), Location::Memory { bits: 32, .. })
        )
    ));
    assert_eq!(stack[1..], (0..7).map(st).collect::<Vec<_>>()[..]);
    assert_eq!(status_op(&effects), Some(X87Op::Load));
    // fld1, fldz
    for (bytes, constant) in [([0xd9, 0xe8], 0x3ff0_0000_0000_0000), ([0xd9, 0xee], 0)] {
        let stack = stack_after(&lift(&bytes));
        assert!(matches!(
            &stack[0],
            Value::X87 { op: X86FloatOp::X87Extend, operands, .. }
                if operands == &[Value::Constant { value: constant, bits: 64 }]
        ));
    }
    // fld st(2): the old st2 on top.
    let stack = stack_after(&lift(&[0xd9, 0xc2]));
    assert_eq!(stack[0], st(2));
    assert_eq!(stack[1], st(0));
    // fstp dword [rax]: rounded by the control word, then a pop.
    let effects = lift(&[0xd9, 0x18]);
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Write {
            destination: Location::Memory { bits: 32, .. },
            value: Value::X87 { op: X86FloatOp::X87Round, bits: 32, operands },
            ..
        } if operands.len() == 2
    )));
    let stack = stack_after(&effects);
    assert_eq!(stack[..7], (1..8).map(st).collect::<Vec<_>>()[..]);
    assert_eq!(stack[7], st(0));
    // fstp tbyte [rax] keeps the value as it is.
    let effects = lift(&[0xdb, 0x38]);
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Write {
            destination: Location::Memory { bits: 80, .. },
            value: Value::X87 { op: X86FloatOp::X87Round, bits: 80, operands },
            ..
        } if operands == &[st(0)]
    )));
    // fst qword [rax] does not pop.
    let effects = lift(&[0xdd, 0x10]);
    assert_eq!(stack_after(&effects), (0..8).map(st).collect::<Vec<_>>());
}

#[test]
fn register_stores_and_exchanges() {
    // fstp st(1): ST1 := ST0, then a pop: the old ST0 on top.
    let stack = stack_after(&lift(&[0xdd, 0xd9]));
    assert_eq!(stack[0], st(0));
    assert_eq!(stack[1..7], (2..8).map(st).collect::<Vec<_>>()[..]);
    assert_eq!(stack[7], st(0));
    // fstp st(0): a plain pop.
    let stack = stack_after(&lift(&[0xdd, 0xd8]));
    assert_eq!(stack[..7], (1..8).map(st).collect::<Vec<_>>()[..]);
    assert_eq!(stack[7], st(0));
    // fst st(3)
    let stack = stack_after(&lift(&[0xdd, 0xd3]));
    assert_eq!(stack[3], st(0));
    assert_eq!(stack[0], st(0));
    // fxch st(2)
    let stack = stack_after(&lift(&[0xd9, 0xca]));
    assert_eq!((&stack[0], &stack[2]), (&st(2), &st(0)));
}

#[test]
fn arithmetic_status_and_compares() {
    // fchs, fabs
    for (bytes, op) in [
        ([0xd9, 0xe0], X86FloatOp::X87ChangeSign),
        ([0xd9, 0xe1], X86FloatOp::X87Absolute),
    ] {
        let stack = stack_after(&lift(&bytes));
        assert_eq!(
            stack[0],
            Value::X87 {
                op,
                bits: 80,
                operands: vec![st(0)]
            }
        );
    }
    // fprem, fprem1
    for (bytes, ieee) in [([0xd9, 0xf8], false), ([0xd9, 0xf5], true)] {
        let effects = lift(&bytes);
        assert_eq!(
            stack_after(&effects)[0],
            Value::X87 {
                op: X86FloatOp::X87PartialRemainder { ieee },
                bits: 80,
                operands: vec![st(0), st(1)]
            }
        );
        assert_eq!(status_op(&effects), Some(X87Op::PartialRemainder { ieee }));
    }
    // fucomip st, st(1): flags of the registers before the pop.
    let effects = lift(&[0xdf, 0xe9]);
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::X87 { op: X87Op::Compare { ordered: false, pop: true }, operands }
            if operands == &[st(0), st(1)]
    )));
    assert_eq!(stack_after(&effects)[0], st(1));
    // fcomi st, st(2) does not pop.
    let effects = lift(&[0xdb, 0xf2]);
    assert_eq!(stack_after(&effects), (0..8).map(st).collect::<Vec<_>>());
    // fnclex changes the status word alone.
    let effects = lift(&[0xdb, 0xe2]);
    assert_eq!(
        effects,
        vec![Effect::X87 {
            op: X87Op::ClearExceptions,
            operands: Vec::new()
        }]
    );
    // fnstsw ax
    let effects = lift(&[0xdf, 0xe0]);
    assert!(matches!(
        effects.as_slice(),
        [Effect::Write { destination: Location::Register { slice: RegisterSlice { bits: 16, .. } }, value, .. }]
            if matches!(value, Value::Read { location } if matches!(
                location.as_ref(),
                Location::Register { slice } if slice.root.as_str() == "x87_status"
            ))
    ));
}

#[test]
fn earlier_schemas_and_other_instructions_stay_opaque() {
    let (status, _) = lift_at(&[0xd9, 0xf8], X87_IR_SCHEMA_VERSION - 1);
    assert_ne!(status, LiftStatus::Exact);
    // fadd st, st(1) is not lifted; the bounded effect names the x87 state.
    let (status, effects) = lift_at(&[0xd8, 0xc1], X87_IR_SCHEMA_VERSION);
    assert_ne!(status, LiftStatus::Exact);
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::BoundedOpaque { registers, .. }
            if registers.iter().any(|root| root == "st0") && registers.iter().any(|root| root == "x87_status")
    )));
}

#[test]
fn candidates_are_escape_opcodes() {
    assert!(candidate("d9f8"));
    assert!(candidate("41d900"));
    assert!(candidate("dfe0"));
    assert!(!candidate("90"));
    assert!(!candidate("0f58c1"));
}
