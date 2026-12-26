//! The registers a counted `rep stos` / `rep movs` leaves, as values of
//! what the instruction read.
//!
//! A `rep` string instruction with a count (REP, not REPE/REPNE) runs until
//! RCX is zero, so RCX afterwards is 0 whatever it was. With the direction
//! flag clear each iteration steps RDI (and RSI for `movs`) up by the
//! element size, so afterwards RDI is the start plus the count times the
//! element size, modulo 2^64; a count of 0 leaves it at the start, which the
//! same sum gives. (Intel SDM, "REP/REPE/REPZ/REPNE/REPNZ", "STOS", "MOVS".)
//! Read later, these registers then print as `0` and `p + n` instead of as
//! results of the instruction, and the instruction itself is a statement
//! with no result read (`memset(p, 0, n)`), which is how C says it:
//! `memset` and `memcpy` return the start, not the end.
//!
//! The rewrite runs before simplification, which folds the sums.
//! Only 64-bit counts and pointers are rewritten; a direction flag that is
//! not clear on every path leaves RDI and RSI as they are.

use super::hir::{Class, Function, IntrinsicDef, Op, Value, ValueId};
use crate::ir::{BinaryOp, Effect, X86Repeat, X86StringOp};

/// Rewrite the RCX, RDI and RSI results of counted `rep stos` and
/// `rep movs`. Returns how many results were rewritten.
pub(crate) fn resolve(function: &mut Function) -> usize {
    let strings = function.intrinsics.iter().any(|definition| {
        matches!(definition, IntrinsicDef::Effect { effect, .. }
            if matches!(effect.as_ref(), Effect::X86String { repeat: X86Repeat::Count, .. }))
    });
    if !strings {
        return 0;
    }
    let mut rewritten = 0;
    for block in 0..function.blocks.len() {
        let mut index = 0;
        while index < function.blocks[block].body.len() {
            let id = function.blocks[block].body[index];
            index += 1;
            let Some(rewrite) = rewrite_of(function, id) else {
                continue;
            };
            let value = function.values[id as usize].clone();
            let mut added = Vec::new();
            let mut push = |function: &mut Function, op: Op| {
                let new = function.values.len() as ValueId;
                function.values.push(Value {
                    op,
                    bits: 64,
                    class: Class::Int,
                    origin: value.origin,
                    basis: value.basis,
                    uses: 0,
                    tainted: false,
                    address: 0,
                    for_effect: false,
                    pinned: false,
                    rule: None,
                });
                added.push(new);
                new
            };
            let op = match rewrite {
                Rewrite::Zero => Op::constant(0),
                Rewrite::Advance {
                    start,
                    count,
                    bytes,
                } => {
                    let step = if bytes == 1 {
                        count
                    } else {
                        let size = push(function, Op::constant(u128::from(bytes)));
                        push(function, Op::Bin(BinaryOp::Multiply, count, size))
                    };
                    Op::Bin(BinaryOp::Add, start, step)
                }
            };
            let target = &mut function.values[id as usize];
            target.op = op;
            target.class = Class::Int;
            let at = index - 1;
            function.blocks[block]
                .body
                .splice(at..at, added.iter().copied());
            index += added.len();
            rewritten += 1;
        }
    }
    if rewritten > 0 {
        function.recount();
    }
    rewritten
}

enum Rewrite {
    Zero,
    Advance {
        start: ValueId,
        count: ValueId,
        bytes: u16,
    },
}

/// What result `id` is, when it is RCX, RDI or RSI after a counted
/// `rep stos` / `rep movs` that this module rewrites.
fn rewrite_of(function: &Function, id: ValueId) -> Option<Rewrite> {
    let value = function.values.get(id as usize)?;
    let Op::Result { of, index } = value.op else {
        return None;
    };
    if value.bits != 64 {
        return None;
    }
    let Op::Intrinsic { name, args } = &function.values.get(of as usize)?.op else {
        return None;
    };
    let Some(IntrinsicDef::Effect {
        effect,
        reads,
        writes,
        ..
    }) = function.intrinsics.get(*name as usize)
    else {
        return None;
    };
    let Effect::X86String {
        op: op @ (X86StringOp::Store | X86StringOp::Move),
        element_bits,
        repeat: X86Repeat::Count,
    } = effect.as_ref()
    else {
        return None;
    };
    let read_of = |name: &str| {
        reads
            .iter()
            .zip(args.iter())
            .find_map(|(&var, &arg)| (function.var_name(var) == name).then_some(arg))
    };
    let sixty_four = |id: ValueId| {
        function
            .values
            .get(id as usize)
            .is_some_and(|v| v.bits == 64)
    };
    let register = function.var_name(*writes.get(usize::from(index))?);
    let count = read_of("rcx").filter(|&count| sixty_four(count))?;
    match register.as_str() {
        "rcx" => Some(Rewrite::Zero),
        "rdi" | "rsi" => {
            if register == "rsi" && *op != X86StringOp::Move {
                return None;
            }
            let start = read_of(&register).filter(|&start| sixty_four(start))?;
            let clear =
                read_of("df").is_some_and(|df| super::emit_text::direction_clear(function, df));
            clear.then_some(Rewrite::Advance {
                start,
                count,
                bytes: element_bits / 8,
            })
        }
        _ => None,
    }
}
