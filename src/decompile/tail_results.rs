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

use super::calls::{Callee, CalleeSource, STACK_ARGUMENTS_BY_ADDRESS};
use super::hir::{Function, Target, Terminator};
use crate::ir::{
    CallConvention, ControlTarget, Effect, FunctionIr, InstructionIr, LiftStatus, Value,
};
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

/// Whether every value RAX may hold before the instruction at `before` of the
/// block at `block` was made for the function's return: the instruction that
/// left it there writes nothing else, and no other instruction reads the
/// value. A compiler makes none that nothing needs, so it is the function's
/// result where only a return may read it after. A load is one, or a
/// discarded `volatile` read, which the text would drop without it. A call's
/// result and what an instruction makes for another purpose are none. A
/// direct call of a function that `keeps` says leaves RAX alone is passed
/// over; it gives the number of XMM argument registers that function reads
/// where it may return in XMM0. Under System V a call without a prototype
/// gets the number it passes in AL, so a small constant before one is a
/// result only where another path returns a constant with no call after it.
pub(crate) fn made_for_the_return(
    ir: &FunctionIr,
    block: usize,
    before: usize,
    convention: CallConvention,
    keeps: &dyn Fn(u64) -> Option<u8>,
) -> bool {
    let (made, every) = makers(ir, block, before, keeps);
    every && !made.is_empty() && only_returned(ir, &made, convention, keeps)
}

/// Whether some value RAX may hold before the instruction at `before` of the
/// block at `block` was made for the function's return, as
/// [`made_for_the_return`] says of all: `mov eax, 5` that joins what a call
/// left before one `ret`. The function returns an integer then.
pub(crate) fn one_made_for_the_return(
    ir: &FunctionIr,
    block: usize,
    before: usize,
    convention: CallConvention,
    keeps: &dyn Fn(u64) -> Option<u8>,
) -> bool {
    let (made, _) = makers(ir, block, before, keeps);
    made.iter()
        .any(|&made| only_returned(ir, &[made], convention, keeps))
}

/// The instructions (block and index) that made a value for RAX and nothing
/// else ([`makes_a_result`]) which it may hold before the instruction at
/// `before` of the block at `block`, and whether it holds one of theirs on
/// every path.
fn makers(
    ir: &FunctionIr,
    block: usize,
    before: usize,
    keeps: &dyn Fn(u64) -> Option<u8>,
) -> (Vec<(usize, usize)>, bool) {
    let position = positions(ir);
    let from = predecessors(ir, &position);
    // Back to each instruction that wrote RAX.
    let mut every = true;
    let mut made = Vec::new();
    let mut whole = vec![false; ir.blocks.len()];
    let mut work = vec![(block, before)];
    while let Some((block, before)) = work.pop() {
        let instructions = &ir.blocks[block].instructions[..before];
        let last = instructions
            .iter()
            .rposition(|instruction| !matches!(use_of_rax(ir, instruction, keeps), Rax::Untouched));
        match last {
            Some(last)
                if matches!(
                    use_of_rax(ir, &instructions[last], keeps),
                    Rax::Written { .. }
                ) && makes_a_result(ir, &instructions[last]) =>
            {
                made.push((block, last));
            }
            Some(_) => every = false,
            // The value RAX had at the entry, or on no path at all.
            None if from[block].is_empty() || ir.blocks[block].start == ir.entry => every = false,
            None => {
                for &earlier in &from[block] {
                    if !std::mem::replace(&mut whole[earlier], true) {
                        work.push((earlier, ir.blocks[earlier].instructions.len()));
                    }
                }
            }
        }
    }
    (made, every)
}

/// Whether RAX may hold nothing but the number of XMM arguments a System V
/// call without a prototype passes in AL before the instruction at `before`
/// of the block at `block`.
pub(crate) fn may_count_arguments(
    ir: &FunctionIr,
    block: usize,
    before: usize,
    convention: CallConvention,
    keeps: &dyn Fn(u64) -> Option<u8>,
) -> bool {
    let (made, every) = makers(ir, block, before, keeps);
    convention == CallConvention::SysvAmd64
        && every
        && made.iter().all(|&(block, at)| {
            constant_result(ir, &ir.blocks[block].instructions[at])
                .is_some_and(|count| count <= VECTOR_ARGUMENTS)
        })
}

/// The calls (block and index) at the addresses `at` that `keeps` says leave
/// RAX alone, and each such call RAX may have been carried over on the way
/// to one.
pub(crate) fn passed_over(
    ir: &FunctionIr,
    at: &BTreeSet<u64>,
    keeps: &dyn Fn(u64) -> Option<u8>,
) -> BTreeSet<(usize, usize)> {
    let mut named = BTreeSet::new();
    if at.is_empty() {
        return named;
    }
    let from = predecessors(ir, &positions(ir));
    let leaves = |instruction: &InstructionIr| {
        let callee = instruction.effects.iter().find_map(direct_call).flatten();
        callee.is_some_and(|callee| keeps(callee).is_some())
            && matches!(use_of_rax(ir, instruction, keeps), Rax::Untouched)
    };
    let mut work: Vec<(usize, usize)> = Vec::new();
    for (position, block) in ir.blocks.iter().enumerate() {
        for (index, instruction) in block.instructions.iter().enumerate() {
            if at.contains(&instruction.address) && leaves(instruction) {
                work.push((position, index + 1));
            }
        }
    }
    let mut whole = vec![false; ir.blocks.len()];
    while let Some((block, before)) = work.pop() {
        let mut open = true;
        for index in (0..before).rev() {
            let instruction = &ir.blocks[block].instructions[index];
            if leaves(instruction) {
                named.insert((block, index));
            } else if matches!(use_of_rax(ir, instruction, keeps), Rax::Written { .. }) {
                open = false;
                break;
            }
        }
        if open && ir.blocks[block].start != ir.entry {
            for &earlier in &from[block] {
                if !std::mem::replace(&mut whole[earlier], true) {
                    work.push((earlier, ir.blocks[earlier].instructions.len()));
                }
            }
        }
    }
    named
}

/// Whether nothing but a return may read what the instructions `made` left
/// in RAX.
fn only_returned(
    ir: &FunctionIr,
    made: &[(usize, usize)],
    convention: CallConvention,
    keeps: &dyn Fn(u64) -> Option<u8>,
) -> bool {
    let position = positions(ir);
    // The numbers a call without a prototype may take in AL. It passes as
    // many floats as the callee reads or more; a variadic one spills all.
    let counts: Vec<u64> = made
        .iter()
        .filter(|_| convention == CallConvention::SysvAmd64 && !returns_a_constant(ir, keeps))
        .filter_map(|&(block, at)| constant_result(ir, &ir.blocks[block].instructions[at]))
        .filter(|&count| count <= VECTOR_ARGUMENTS)
        .collect();
    let counted = |instruction: &InstructionIr| {
        let callee = instruction.effects.iter().find_map(direct_call).flatten();
        callee.and_then(keeps).is_some_and(|floats| {
            let floats = u64::from(floats);
            (floats == VECTOR_ARGUMENTS && !counts.is_empty())
                || counts.iter().any(|&count| count >= floats)
        })
    };
    // On from each: nothing may read it before RAX is written again.
    let mut whole = vec![false; ir.blocks.len()];
    let mut work: Vec<(usize, usize)> = made.iter().map(|&(block, at)| (block, at + 1)).collect();
    while let Some((block, start)) = work.pop() {
        let next = ir.blocks[block].instructions[start..]
            .iter()
            .map(|instruction| match use_of_rax(ir, instruction, keeps) {
                Rax::Untouched if counted(instruction) => Rax::Read,
                rax => rax,
            })
            .find(|rax| !matches!(rax, Rax::Untouched));
        match next {
            Some(Rax::Written { reads: false }) => {}
            Some(_) => return false,
            None => {
                for next in &ir.blocks[block].successors {
                    if let Some(&next) = position.get(next)
                        && !std::mem::replace(&mut whole[next], true)
                    {
                        work.push((next, 0));
                    }
                }
            }
        }
    }
    true
}

fn positions(ir: &FunctionIr) -> BTreeMap<u64, usize> {
    ir.blocks
        .iter()
        .enumerate()
        .map(|(position, block)| (block.start, position))
        .collect()
}

fn predecessors(ir: &FunctionIr, position: &BTreeMap<u64, usize>) -> Vec<Vec<usize>> {
    let mut from = vec![Vec::new(); ir.blocks.len()];
    for (at, block) in ir.blocks.iter().enumerate() {
        for next in block
            .successors
            .iter()
            .filter_map(|next| position.get(next))
        {
            from[*next].push(at);
        }
    }
    from
}

/// Whether RAX may still hold before the instruction at `before` of the block
/// at `block` what it held at the entry, which is no result: an instruction
/// or a call that is not one `keeps` names has not set it on some path.
pub(crate) fn never_set(
    ir: &FunctionIr,
    block: usize,
    before: usize,
    keeps: &dyn Fn(u64) -> Option<u8>,
) -> bool {
    let from = predecessors(ir, &positions(ir));
    let sets = |instruction: &InstructionIr| {
        let call = instruction
            .effects
            .iter()
            .any(|effect| direct_call(effect).is_some());
        match use_of_rax(ir, instruction, keeps) {
            Rax::Written { .. } => true,
            Rax::Untouched => false,
            // `call rax` sets it, an instruction not known may not.
            Rax::Read => call,
        }
    };
    let mut whole = vec![false; ir.blocks.len()];
    let mut work = vec![(block, before)];
    while let Some((block, before)) = work.pop() {
        if ir.blocks[block].instructions[..before].iter().any(sets) {
            continue;
        }
        if from[block].is_empty() || ir.blocks[block].start == ir.entry {
            return true;
        }
        for &earlier in &from[block] {
            if !std::mem::replace(&mut whole[earlier], true) {
                work.push((earlier, ir.blocks[earlier].instructions.len()));
            }
        }
    }
    false
}

/// What an instruction does with RAX.
enum Rax {
    Untouched,
    Read,
    Written {
        /// It reads what RAX held too.
        reads: bool,
    },
}

/// What `instruction` does with RAX, a return aside. A call writes it unless
/// its callee is one that `keeps` names; what is not known reads it.
fn use_of_rax(
    ir: &FunctionIr,
    instruction: &InstructionIr,
    keeps: &dyn Fn(u64) -> Option<u8>,
) -> Rax {
    let rax = register("rax");
    if let Some(callee) = instruction.effects.iter().find_map(direct_call) {
        let kept = callee.is_some_and(|callee| keeps(callee).is_some())
            || crate::callee_effects::kept_registers(&instruction.effects).contains(&"rax");
        // A target in RAX (`call rax`).
        let reads = instruction.effects.iter().any(|effect| match effect {
            Effect::AbiCall { target, .. } | Effect::Call { target } => {
                crate::ssa::effect_variables(
                    &Effect::Call {
                        target: target.clone(),
                    },
                    ir.schema_version,
                )
                .is_none_or(|(reads, _)| reads.contains(&rax))
            }
            _ => false,
        });
        return match (reads, kept) {
            (true, _) => Rax::Read,
            (false, true) => Rax::Untouched,
            (false, false) => Rax::Written { reads: false },
        };
    }
    if instruction.status != LiftStatus::Exact {
        return Rax::Read;
    }
    let (mut read, mut written) = (false, false);
    for effect in &instruction.effects {
        if matches!(effect, Effect::Return { .. }) {
            continue;
        }
        let Some((reads, writes)) = crate::ssa::effect_variables(effect, ir.schema_version) else {
            return Rax::Read;
        };
        read |= reads.contains(&rax);
        written |= writes.contains(&rax);
    }
    match (read, written) {
        (_, true) => Rax::Written { reads: read },
        (true, false) => Rax::Read,
        (false, false) => Rax::Untouched,
    }
}

/// Whether `instruction`, which writes RAX, makes a value there and does
/// nothing else, as [`made_for_the_return`] says.
fn makes_a_result(ir: &FunctionIr, instruction: &InstructionIr) -> bool {
    if instruction
        .effects
        .iter()
        .any(|effect| direct_call(effect).is_some())
    {
        return false;
    }
    let rax = register("rax");
    let mut writes = Vec::new();
    for effect in &instruction.effects {
        let Some((_, written)) = crate::ssa::effect_variables(effect, ir.schema_version) else {
            return false;
        };
        writes.extend(written);
    }
    writes
        .iter()
        .all(|written| *written == rax || *written == Variable::Flags)
        && (super::return_uses::lifted_plain_load(instruction)
            || !super::return_uses::lifted_kept_for_its_effect(instruction))
        // A `pop` removes a stack argument ([`popped`]).
        && !super::return_uses::lifted_pop(instruction)
}

/// The XMM registers System V passes arguments in, the most AL can say.
const VECTOR_ARGUMENTS: u64 = 8;

/// The constant `instruction` writes to RAX, if it writes one.
fn constant_result(ir: &FunctionIr, instruction: &InstructionIr) -> Option<u64> {
    let written = instruction.effects.iter().find_map(|effect| match effect {
        Effect::Write {
            value: Value::Constant { value, .. },
            ..
        } => Some(*value),
        _ => None,
    });
    // `xor eax, eax`, however it is lifted.
    let reads = instruction.effects.iter().any(|effect| {
        crate::ssa::effect_variables(effect, ir.schema_version)
            .is_none_or(|(reads, _)| !reads.is_empty())
    });
    written.or((!reads).then_some(0))
}

/// Whether a block puts a constant in RAX and returns without a call after
/// it: the function returns an integer, as no compiler leaves an unused
/// constant there.
fn returns_a_constant(ir: &FunctionIr, keeps: &dyn Fn(u64) -> Option<u8>) -> bool {
    ir.blocks.iter().any(|block| {
        let returns = block.instructions.last().is_some_and(|last| {
            last.effects
                .iter()
                .any(|effect| matches!(effect, Effect::Return { .. }))
        });
        let last = block.instructions.iter().rev().find(|instruction| {
            instruction
                .effects
                .iter()
                .any(|effect| direct_call(effect).is_some())
                || !matches!(use_of_rax(ir, instruction, keeps), Rax::Untouched)
        });
        returns
            && last
                .is_some_and(|last| makes_a_result(ir, last) && constant_result(ir, last).is_some())
    })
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
                    .is_some_and(|reads| reads & !STACK_ARGUMENTS_BY_ADDRESS != 0)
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
        if keeps_xmm0
            || made_for_the_return(ir, block, last, convention, &|address| {
                left_alone(callees, address, convention)
                    .0
                    .then_some(u8::MAX)
            })
        {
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
