//! x87 floating point (IR schema 64): loads, stores, register moves, the
//! sign operations, partial remainders, compares into EFLAGS, stores of
//! the status word and FNCLEX.
//!
//! The register stack is the registers `st0`..`st7`, counted from the top
//! of the stack as the instructions name them (ST(0) is `st0`). A push
//! writes the new value to `st0` and moves every other register down one
//! place; a pop moves every register up one place and the old `st0` to
//! `st7`, which is where the physical register goes when TOP moves. The
//! values are [`Value::X87`] operations on 80-bit double extended values,
//! and every instruction ends with an [`Effect::X87`] that updates the
//! status word (TOP, the condition codes and the exception flags) and, for
//! a compare, the arithmetic flags. All effects read the state before the
//! instruction.
//!
//! The other x87 instructions (arithmetic, integer loads and stores,
//! control word and environment transfers, transcendental functions) are
//! not lifted.

use iced_x86::{Code, Instruction, OpKind, Register};

use super::{
    Effect, Location, RegisterSlice, Value, X86FloatOp, X87Op, effective_address_with_absolute,
    read, register_slice,
};

/// The width of an x87 register and of the double extended format.
const EXTENDED_BITS: u8 = 80;

/// The bits of the double precision constants FLD1 and FLDZ push, which
/// the double extended format holds exactly.
const DOUBLE_ONE: u64 = 0x3ff0_0000_0000_0000;
const DOUBLE_ZERO: u64 = 0;

/// The register `index` places below the top of the stack.
pub(super) fn stack_register(index: u8) -> RegisterSlice {
    RegisterSlice {
        root: format!("st{index}").into(),
        low_bit: 0,
        bits: EXTENDED_BITS,
    }
}

fn stack_value(index: u8) -> Value {
    read(Location::Register {
        slice: stack_register(index),
    })
}

fn word(root: &str) -> Value {
    read(Location::Register {
        slice: RegisterSlice {
            root: root.into(),
            low_bit: 0,
            bits: 16,
        },
    })
}

fn write(destination: Location, value: Value) -> Effect {
    Effect::Write {
        destination,
        value,
        zero_extend_upper: false,
    }
}

fn write_stack(index: u8, value: Value) -> Effect {
    write(
        Location::Register {
            slice: stack_register(index),
        },
        value,
    )
}

fn x87(op: X86FloatOp, bits: u16, operands: Vec<Value>) -> Value {
    Value::X87 { op, bits, operands }
}

/// The memory operand of `bits`.
fn memory(instruction: &Instruction, bits: u16) -> Option<Location> {
    (instruction.op0_kind() == OpKind::Memory).then_some(())?;
    Some(Location::Memory {
        address: effective_address_with_absolute(instruction, true)?,
        bits,
    })
}

/// The index of the ST(i) register operand `operand`.
fn stack_index(instruction: &Instruction, operand: u32) -> Option<u8> {
    (instruction.op_kind(operand) == OpKind::Register).then_some(())?;
    let register = instruction.op_register(operand);
    let index = (register as u32).checked_sub(Register::ST0 as u32)?;
    (index < 8).then_some(index as u8)
}

/// Push `value`: it becomes `st0` and every register moves down one place.
fn push(value: Value) -> Vec<Effect> {
    let mut effects = vec![write_stack(0, value)];
    for index in 0..7 {
        effects.push(write_stack(index + 1, stack_value(index)));
    }
    effects
}

/// The registers after a pop from the state `before` (the value of each
/// register once the instruction's own transfer is done): every register
/// moves up one place and `st0` becomes `st7`. Writes that leave a register
/// as it was are left out.
fn pop(before: [Value; 8]) -> Vec<Effect> {
    let mut effects = Vec::with_capacity(8);
    for index in 0..8u8 {
        let value = before[usize::from((index + 1) % 8)].clone();
        if value != stack_value(index) {
            effects.push(write_stack(index, value));
        }
    }
    effects
}

/// The registers as they are before the instruction.
fn registers() -> [Value; 8] {
    std::array::from_fn(|index| stack_value(index as u8))
}

fn status(op: X87Op, operands: Vec<Value>) -> Effect {
    Effect::X87 { op, operands }
}

/// FLD of a memory operand or a constant: push its double extended value.
fn load(source: Value) -> Vec<Effect> {
    let mut effects = push(x87(X86FloatOp::X87Extend, 80, vec![source.clone()]));
    effects.push(status(X87Op::Load, vec![source]));
    effects
}

/// FST/FSTP to memory: ST(0) rounded to `bits` by the control word.
fn store(instruction: &Instruction, bits: u16, pop_after: bool) -> Option<Vec<Effect>> {
    let destination = memory(instruction, bits)?;
    let operands = if bits == 80 {
        vec![stack_value(0)]
    } else {
        vec![stack_value(0), word("x87_control")]
    };
    let mut effects = vec![write(
        destination,
        x87(X86FloatOp::X87Round, bits, operands.clone()),
    )];
    if pop_after {
        effects.extend(pop(registers()));
    }
    effects.push(status(
        X87Op::Store {
            bits,
            pop: pop_after,
        },
        operands,
    ));
    Some(effects)
}

/// FST/FSTP ST(i): ST(0) copied to ST(i), then a pop for FSTP.
fn store_register(index: u8, pop_after: bool) -> Vec<Effect> {
    let mut effects = Vec::new();
    if pop_after {
        let mut before = registers();
        before[usize::from(index)] = stack_value(0);
        effects.extend(pop(before));
    } else if index != 0 {
        effects.push(write_stack(index, stack_value(0)));
    }
    effects.push(status(
        X87Op::Store {
            bits: 80,
            pop: pop_after,
        },
        vec![stack_value(0)],
    ));
    effects
}

/// An operation of ST(0) whose result replaces it.
fn unary(op: X86FloatOp, status_op: X87Op) -> Vec<Effect> {
    vec![
        write_stack(0, x87(op, 80, vec![stack_value(0)])),
        status(status_op, vec![stack_value(0)]),
    ]
}

/// FUCOMI, FCOMI and their popping forms.
fn compare(index: u8, ordered: bool, pop_after: bool) -> Vec<Effect> {
    let mut effects = Vec::new();
    if pop_after {
        effects.extend(pop(registers()));
    }
    effects.push(status(
        X87Op::Compare {
            ordered,
            pop: pop_after,
        },
        vec![stack_value(0), stack_value(index)],
    ));
    effects
}

/// The effects of an x87 instruction this schema lifts, or `None`.
pub(super) fn lift(instruction: &Instruction) -> Option<Vec<Effect>> {
    use Code::*;
    let effects = match instruction.code() {
        Fld_m32fp => load(read(memory(instruction, 32)?)),
        Fld_m64fp => load(read(memory(instruction, 64)?)),
        Fld_m80fp => load(read(memory(instruction, 80)?)),
        Fld1 => load(Value::Constant {
            value: DOUBLE_ONE,
            bits: 64,
        }),
        Fldz => load(Value::Constant {
            value: DOUBLE_ZERO,
            bits: 64,
        }),
        Fld_sti => {
            let source = stack_value(stack_index(instruction, 0)?);
            let mut effects = push(source.clone());
            effects.push(status(X87Op::Load, vec![source]));
            effects
        }
        Fst_m32fp => store(instruction, 32, false)?,
        Fst_m64fp => store(instruction, 64, false)?,
        Fstp_m32fp => store(instruction, 32, true)?,
        Fstp_m64fp => store(instruction, 64, true)?,
        Fstp_m80fp => store(instruction, 80, true)?,
        Fst_sti => store_register(stack_index(instruction, 0)?, false),
        Fstp_sti => store_register(stack_index(instruction, 0)?, true),
        Fxch_st0_sti => {
            let index = stack_index(instruction, 1)?;
            let mut effects = Vec::new();
            if index != 0 {
                effects.push(write_stack(0, stack_value(index)));
                effects.push(write_stack(index, stack_value(0)));
            }
            effects.push(status(X87Op::Exchange, Vec::new()));
            effects
        }
        Fnclex => vec![status(X87Op::ClearExceptions, Vec::new())],
        Fchs => unary(X86FloatOp::X87ChangeSign, X87Op::ChangeSign),
        Fabs => unary(X86FloatOp::X87Absolute, X87Op::Absolute),
        Fprem | Fprem1 => {
            let ieee = instruction.code() == Fprem1;
            let operands = vec![stack_value(0), stack_value(1)];
            vec![
                write_stack(
                    0,
                    x87(
                        X86FloatOp::X87PartialRemainder { ieee },
                        80,
                        operands.clone(),
                    ),
                ),
                status(X87Op::PartialRemainder { ieee }, operands),
            ]
        }
        Fucomi_st0_sti => compare(stack_index(instruction, 1)?, false, false),
        Fucomip_st0_sti => compare(stack_index(instruction, 1)?, false, true),
        Fcomi_st0_sti => compare(stack_index(instruction, 1)?, true, false),
        Fcomip_st0_sti => compare(stack_index(instruction, 1)?, true, true),
        Fnstsw_AX => vec![write(
            Location::Register {
                slice: register_slice(Register::AX)?,
            },
            word("x87_status"),
        )],
        Fnstsw_m2byte => vec![write(memory(instruction, 16)?, word("x87_status"))],
        _ => return None,
    };
    Some(effects)
}

/// The roots of the x87 state: the register stack and the status and
/// control words.
pub(super) const STATE_ROOTS: [&str; 10] = [
    "st0",
    "st1",
    "st2",
    "st3",
    "st4",
    "st5",
    "st6",
    "st7",
    "x87_control",
    "x87_status",
];

/// Whether an instruction may change the x87 state: an x87 instruction
/// (its mnemonic starts with F, as every one of D8 to DF and the state
/// saves do) or one that names an x87 or MMX register.
pub(super) fn touches_state(instruction: &Instruction) -> bool {
    format!("{:?}", instruction.mnemonic()).starts_with('F')
        || (0..instruction.op_count()).any(|operand| {
            instruction.op_kind(operand) == OpKind::Register && {
                let register = instruction.op_register(operand);
                register.is_st() || register.is_mm()
            }
        })
}

/// Whether this schema lifts the instruction.
pub(super) fn lifts(instruction: &Instruction) -> bool {
    lift(instruction).is_some()
}

/// Whether the hexadecimal bytes of an instruction may be an x87 one: the
/// first byte after any prefixes is an escape opcode D8 to DF. The cheap
/// filter before decoding.
pub(super) fn candidate(bytes: &str) -> bool {
    let mut at = 0;
    while let Some(pair) = bytes.get(at..at + 2) {
        let Ok(byte) = u8::from_str_radix(pair, 16) else {
            return false;
        };
        match byte {
            0xd8..=0xdf => return true,
            // REX, operand and address size, segment and repeat prefixes.
            0x40..=0x4f | 0x66 | 0x67 | 0x26 | 0x2e | 0x36 | 0x3e | 0x64 | 0x65 | 0xf2 | 0xf3 => {
                at += 2;
            }
            _ => return false,
        }
    }
    false
}

#[cfg(test)]
#[path = "x86_x87_tests.rs"]
mod tests;
