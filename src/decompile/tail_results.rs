//! A tail jump to a function that returns nothing, under Microsoft x64: the
//! result is what the function itself left in the result registers.
//!
//! `int f() { int i = work(); note(3); return i; }` may end in `jmp note`
//! where MSVC knows that `note` leaves EAX alone. Shown as a tail call, the
//! function would hand on a result of `note` and its own would not appear.
//! Such a jump is a call and a return: the callee finds the same stack (one
//! that takes stack arguments is left as it is), and what it leaves alone
//! is there at the return.
//!
//! GCC (`find_tail_calls`) makes a jump only of a call whose result the
//! function returns, or of the last call of a function that returns
//! nothing; it writes `call note; ret` for the function above. A jump of
//! its code to a function that returns nothing means `void`.

use std::collections::{BTreeMap, BTreeSet};

use super::calls::{Callee, CalleeSource};
use super::hir::{Function, Target, Terminator};
use crate::ir::{CallConvention, ControlTarget, Effect, FunctionIr, LiftStatus, Value};
use crate::ssa::Variable;

fn register(root: &str) -> Variable {
    Variable::Register { root: root.into() }
}

fn direct_call(effect: &Effect) -> Option<Option<u64>> {
    match effect {
        Effect::AbiCall {
            target: ControlTarget::Direct { address },
            ..
        }
        | Effect::Call {
            target: ControlTarget::Direct { address },
        } => Some(Some(*address)),
        Effect::AbiCall { .. } | Effect::Call { .. } => Some(None),
        _ => None,
    }
}

/// Whether a call of the function at `address` is known to leave RAX and
/// XMM0 as they were.
pub(super) fn left_alone(
    callees: &dyn CalleeSource,
    address: u64,
    convention: CallConvention,
) -> (bool, bool) {
    let left = callees.left_alone(address, convention);
    let alone =
        |root| super::register_flow::number(root).is_some_and(|number| left & 1 << number != 0);
    (alone("rax"), alone("xmm0"))
}

/// Whether the last write of RAX before the instruction at `before` of the
/// block at `block`, in that block, made a value nothing there reads: a
/// compiler makes none that nothing needs, so it is the function's result
/// where only a return may read it after. A load is one, or a discarded
/// `volatile` read, which the text would drop without it. A call's result
/// and what an instruction makes for another purpose are none, nor under
/// System V is a constant, which a call without a prototype gets in AL.
pub(crate) fn made_for_the_return(
    ir: &FunctionIr,
    block: usize,
    before: usize,
    convention: CallConvention,
) -> bool {
    let rax = register("rax");
    for instruction in ir.blocks[block].instructions[..before].iter().rev() {
        if instruction.status != LiftStatus::Exact
            || instruction
                .effects
                .iter()
                .any(|effect| direct_call(effect).is_some())
        {
            return false;
        }
        let (mut reads, mut writes) = (BTreeSet::new(), Vec::new());
        for effect in &instruction.effects {
            let Some((read, written)) = crate::ssa::effect_variables(effect, ir.schema_version)
            else {
                return false;
            };
            reads.extend(read);
            writes.extend(written);
        }
        if writes.contains(&rax) {
            let constant = instruction.effects.iter().any(|effect| {
                matches!(
                    effect,
                    Effect::Write {
                        value: Value::Constant { .. },
                        ..
                    }
                )
            }) || !reads
                .iter()
                .any(|read| matches!(read, Variable::Register { .. }));
            return writes
                .iter()
                .all(|written| *written == rax || *written == Variable::Flags)
                && (super::return_uses::lifted_plain_load(instruction)
                    || !super::return_uses::lifted_kept_for_its_effect(instruction))
                // A `pop` removes a stack argument ([`popped`]).
                && !super::return_uses::lifted_pop(instruction)
                && !(constant && convention == CallConvention::SysvAmd64);
        }
        if reads.contains(&rax) {
            return false;
        }
    }
    false
}

/// Whether RAX holds what a `pop` before the instruction at `before` of the
/// block at `block` took from the stack: GCC removes a stack argument of an
/// earlier call that way (`push 0; call f; pop rax`).
pub(crate) fn popped(ir: &FunctionIr, block: usize, before: usize) -> bool {
    let rax = register("rax");
    ir.blocks[block].instructions[..before]
        .iter()
        .rev()
        .find(|instruction| {
            instruction.effects.iter().any(|effect| {
                crate::ssa::effect_variables(effect, ir.schema_version)
                    .is_none_or(|(_, writes)| writes.contains(&rax))
            })
        })
        .is_some_and(super::return_uses::lifted_pop)
}

/// The tail jumps of `function` (built from `ir`) that are a call and a
/// return: the callee leaves RAX alone, and either XMM0 too, or RAX was set for the return alone.
/// By the jump's address, whether the callee leaves XMM0 alone.
pub(super) fn find(
    function: &Function,
    ir: &FunctionIr,
    callees: &dyn CalleeSource,
) -> BTreeMap<u64, bool> {
    let mut found = BTreeMap::new();
    let jumps: Vec<(u64, u64, CallConvention)> = (0..function.blocks.len())
        .filter_map(|index| {
            let Terminator::TailCall { site, .. } = &function.blocks[index].term else {
                return None;
            };
            let Target::Direct { address } = site.target else {
                return None;
            };
            let convention = site
                .convention
                .filter(|&convention| convention == CallConvention::MicrosoftX64)?;
            let jump = super::calls::tail_call_insn(function, index)?;
            site.stack.is_empty().then_some((
                function.insns.get(jump as usize)?.address,
                address,
                convention,
            ))
        })
        .collect();
    if jumps.is_empty() || !leaves_a_value(ir) {
        return found;
    }
    let mut known = BTreeMap::new();
    for (jump, target, convention) in jumps {
        let left = *known.entry(target).or_insert_with(|| {
            // A documented result, or stack arguments, which a call would
            // place elsewhere.
            if callees
                .prototype(&Callee::Address(target))
                .is_some_and(|prototype| !prototype.from_itanium_symbol())
                || callees
                    .stack_argument_reads(target, convention)
                    .is_some_and(|reads| reads != 0)
            {
                return None;
            }
            let (rax, xmm0) = left_alone(callees, target, convention);
            rax.then_some(xmm0)
        });
        let Some(keeps_xmm0) = left else { continue };
        let Some((block, last)) = ir.blocks.iter().enumerate().find_map(|(position, block)| {
            let last = block.instructions.len().checked_sub(1)?;
            (block.instructions[last].address == jump
                && super::tailcall::jump_destination(&block.instructions[last].effects)
                    == Some(target))
            .then_some((position, last))
        }) else {
            continue;
        };
        if keeps_xmm0 || made_for_the_return(ir, block, last, convention) {
            found.insert(jump, keeps_xmm0);
        }
    }
    found
}

/// Whether some instruction of `ir` may leave a value in RAX or XMM0.
fn leaves_a_value(ir: &FunctionIr) -> bool {
    let results = [register("rax"), register("xmm0")];
    ir.blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .flat_map(|instruction| &instruction.effects)
        .any(|effect| {
            direct_call(effect).is_some()
                || crate::ssa::effect_variables(effect, ir.schema_version)
                    .is_none_or(|(_, writes)| results.iter().any(|root| writes.contains(root)))
        })
}

/// Make the jumps of `found` calls that return.
pub(super) fn apply(ir: &mut FunctionIr, found: &BTreeMap<u64, bool>, convention: CallConvention) {
    for block in &mut ir.blocks {
        let Some(last) = block.instructions.last_mut() else {
            continue;
        };
        let (Some(&xmm0), Some(target)) = (
            found.get(&last.address),
            super::tailcall::jump_destination(&last.effects),
        ) else {
            continue;
        };
        last.effects = vec![Effect::AbiCall {
            target: ControlTarget::Direct { address: target },
            convention,
            link_address: None,
            go_evidence: None,
        }];
        last.effects
            .extend(crate::callee_effects::kept_write("rax"));
        if xmm0 {
            last.effects
                .extend(crate::callee_effects::kept_write("xmm0"));
        }
        last.effects.push(Effect::Return { stack_pop_bytes: 0 });
        block.successors.clear();
    }
}
