//! Loads printed at their reader instead of through a variable.
//!
//! `uint32_t v1 = *(uint32_t*)(rcx + 8); if (c) return v1;` prints as `if
//! (c) return *(uint32_t*)(rcx + 8);` when reading the memory at the reader
//! gives the value the load gave: on every path from the load to the reader
//! nothing writes memory, and the address is computed from values that
//! cannot change in between.
//!
//! A load has one reader, or it keeps its variable: the code reads the
//! memory once, and the memory may be a `volatile` object or one another
//! thread writes, where two reads can give two values (C11 5.1.2.3p6).
//! Nothing in the code tells such an object from another. Read-only image
//! data is neither, and may be read at several readers.
//!
//! What may stand between is decided on the HIR, where every store, call
//! and effect that may write memory is a value of its block. The memory
//! state is followed through blocks with one predecessor; a block with
//! several predecessors and no memory join starts a state of its own, so a
//! load is reread there only when it is in that block itself. A reader is
//! where the text evaluates the read: the statement that reads the load,
//! the terminator of the block for a branch, return or switch, the end of
//! the predecessor for a join's input. A folded tree that reads the load is
//! written out before the next memory write (`emit`), so it reads where it
//! is defined or earlier.
//!
//! The address is a constant, an entry value, a variable assigned once
//! that dominates the load, or a small expression of those: a variable
//! assigned on several paths is not reread. A value printed at each reader
//! already (a width conversion, `inline_conversions`) is not stacked on top
//! of a reread load: its readers are not the load's. A load is not printed
//! inside the address of another load (`*(uint64_t*)(*(uint64_t*)v + 8)`)
//! unless its own address is a constant, where it reads like a global
//! variable's name.
//!
//! The read half of one instruction that reads and writes the same memory
//! (`lock cmpxchg [m]`, CAS, `lock add [m]`, XCHG with memory) is not
//! reread: its load and a store to the same address cite one instruction.
//! The single-thread lowering already gives that instruction one read;
//! printing two would present one access of a word that other threads may
//! write as two independent reads, which ordinary memory alone permits.
//!
//! Nor is a load that an atomic operation's operand is computed from, where
//! the text names the operand again behind the operation (`kept`).
//!
//! `eval::run_tree` evaluates a reread load where the text reads it and
//! fails the run if the memory it reads is not the memory the load read.
//!
//! Under the readable-declarations layer (`aliasing` given) a plain store
//! between the load and a reader no longer stops it when the store provably
//! writes none of the bytes the load reads (`condense_alias`): both
//! addresses one base plus constants whose ranges do not overlap, or one
//! of them in the function's own unescaped frame and the other not relative
//! to the stack pointer. A call, any other memory effect and either half of
//! a read-modify-write instruction still stop it.

use super::calls::CallTable;
use super::condense_alias::Aliasing;
use super::emit::{Kind, VarInfo, printed_operands, shown_at_end, writes_memory};
use super::hir::{Class, Function, IntrinsicDef, Op, Target, Terminator, ValueId, ValueOp};
use super::limits::{Budget, LimitHit};
use super::switch::Switches;
use crate::ir::{BinaryOp, X86FloatOp};

/// Readers a load of read-only image data may have.
const MAX_CONSTANT_READERS: usize = 3;
/// Nodes of the address expression printed at each reader.
const MAX_ADDRESS_NODES: u32 = 4;
/// Candidate loads considered in one function.
const MAX_CANDIDATES: usize = 4_096;

const NONE: u32 = u32::MAX;

/// Mark loads to be printed at their reader. A load becomes `Kind::Trivial`
/// with no variable; parts of its address that were folded become
/// `Kind::Trivial` too.
#[allow(clippy::too_many_arguments)]
pub(crate) fn rematerialize(
    function: &Function,
    calls: &CallTable,
    switches: &Switches,
    kind: &mut [Kind],
    var_of: &mut [u32],
    vars: &[VarInfo],
    kept: &std::collections::HashSet<ValueId>,
    aliasing: Option<&Aliasing>,
    budget: &mut Budget,
) -> Result<(), LimitHit> {
    let count = function.values.len();
    // Each store's address with each instruction it cites: a load that
    // shares both is the read half of a read-modify-write instruction.
    let mut stored: std::collections::HashSet<(ValueId, u32)> = std::collections::HashSet::new();
    for block in &function.blocks {
        budget.spend(1 + block.body.len() as u64)?;
        for &id in &block.body {
            let value = function.value(id);
            if let Op::Store { addr, .. } = value.op {
                for &insn in function.origins.members(value.origin) {
                    stored.insert((addr, insn));
                }
            }
        }
    }
    // Values used as the address of a load or store.
    let mut address = vec![false; count];
    for block in &function.blocks {
        for &id in &block.body {
            if let Op::Load { addr, .. } | Op::Store { addr, .. } = function.value(id).op {
                address[addr as usize] = true;
            }
        }
    }
    // Candidates: loads with a variable of their own, assigned only there.
    let mut number = vec![NONE; count];
    let mut candidates: Vec<ValueId> = Vec::new();
    for block in &function.blocks {
        for &id in &block.body {
            let slot = id as usize;
            let value = function.value(id);
            let Op::Load { addr, .. } = value.op else {
                continue;
            };
            if kind[slot] != Kind::Var
                || kept.contains(&id)
                || value.pinned
                || !matches!(value.bits, 8 | 16 | 32 | 64)
                || value.class != Class::Int
                || function
                    .origins
                    .members(value.origin)
                    .iter()
                    .any(|&insn| stored.contains(&(addr, insn)))
            {
                continue;
            }
            let var = var_of[slot];
            if var == NONE || vars.get(var as usize).is_none_or(|info| info.web) {
                continue;
            }
            if candidates.len() >= MAX_CANDIDATES {
                break;
            }
            number[slot] = candidates.len() as u32;
            candidates.push(id);
        }
    }
    if candidates.is_empty() {
        return Ok(());
    }

    // The memory state before each body value and at each block's end.
    let blocks = function.blocks.len();
    let mut state_in = vec![0u64; blocks];
    let mut state_out = vec![0u64; blocks];
    let mut state_at = vec![0u64; count];
    // The writer that made each state from the one before it (states a
    // block with several predecessors starts have none).
    let mut made_by: std::collections::HashMap<u64, (ValueId, u64)> =
        std::collections::HashMap::new();
    let mut fresh = 1u64;
    for (index, block) in function.blocks.iter().enumerate() {
        budget.spend(1 + block.body.len() as u64)?;
        let joined = block
            .phis
            .iter()
            .find(|&&phi| function.value(phi).class == Class::Mem);
        let mut state = match (joined, block.preds.as_slice()) {
            (None, [pred]) if (*pred as usize) < index => state_out[*pred as usize],
            _ => {
                fresh += 1;
                fresh
            }
        };
        state_in[index] = state;
        for &id in &block.body {
            state_at[id as usize] = state;
            if writes_memory(function, id) || function.value(id).class == Class::Mem {
                fresh += 1;
                if aliasing.is_some() {
                    made_by.insert(fresh, (id, state));
                }
                state = fresh;
            }
        }
        state_out[index] = state;
    }

    // Each candidate's readers, as memory states; `None` once a reader
    // disqualifies it. A load read inside the brackets of a call is reread
    // only when its address is a name or a name plus a constant, so that
    // the call stays easy to read; one read as the target of a call
    // through a pointer, or by a value that is itself printed at each of
    // its readers, is not reread.
    let mut readers: Vec<Option<Vec<u64>>> = vec![Some(Vec::new()); candidates.len()];
    let mut flat_only = vec![false; candidates.len()];
    let mut operands = Vec::new();
    let note = |operand: ValueId,
                state: u64,
                access: Access,
                readers: &mut [Option<Vec<u64>>],
                flat_only: &mut [bool]| {
        let candidate = number.get(operand as usize).copied().unwrap_or(NONE);
        if candidate == NONE {
            return;
        }
        let entry = &mut readers[candidate as usize];
        match access {
            Access::Denied => *entry = None,
            Access::Flat => flat_only[candidate as usize] = true,
            Access::Any => {}
        }
        if let Some(list) = entry {
            list.push(state);
            let most = if function.read_only.contains_key(&operand) {
                MAX_CONSTANT_READERS
            } else {
                1
            };
            if list.len() > most {
                *entry = None;
            }
        }
    };
    for (index, block) in function.blocks.iter().enumerate() {
        for &id in block.phis.iter().chain(&block.body) {
            budget.spend(1)?;
            let reader_kind = kind[id as usize];
            match reader_kind {
                Kind::Skip | Kind::Leaf | Kind::Mem => continue,
                Kind::Phi => {
                    if let Op::Phi { inputs, .. } = &function.value(id).op {
                        for &(pred, input) in inputs.iter() {
                            let state = state_out.get(pred as usize).copied().unwrap_or(0);
                            note(input, state, Access::Any, &mut readers, &mut flat_only);
                        }
                    }
                    continue;
                }
                _ => {}
            }
            printed_operands(function, calls, id, &mut operands);
            let state = state_at[id as usize];
            let (pointer, hides_arguments) = match &function.value(id).op {
                Op::Call(site) => (
                    match site.target {
                        Target::Indirect { value } => Some(value),
                        Target::Direct { .. } => None,
                    },
                    calls.of_value(id).is_some_and(|call| call.hide_arguments),
                ),
                _ => (None, false),
            };
            for &operand in &operands {
                // A load of a constant address reads like a global
                // variable's name, `*(uint64_t*)0x6b098`.
                let global = matches!(
                    function.value(operand).op,
                    Op::Load { addr, .. } if matches!(function.value(addr).op, Op::Const(_))
                );
                let access = if hides_arguments
                    || reader_kind == Kind::Trivial
                    || pointer == Some(operand)
                {
                    Access::Denied
                } else if reader_kind == Kind::Fold
                    && !global
                    && match function.value(id).op {
                        Op::Load { .. } => true,
                        Op::Bin(BinaryOp::Add | BinaryOp::Subtract, ..) => address[id as usize],
                        _ => false,
                    }
                {
                    // An address computed from the load, printed where its
                    // own load is: `*(uint64_t*)(*(uint64_t*)v + 8)` nests
                    // brackets wherever it lands, a call's included.
                    Access::Denied
                } else if matches!(function.value(id).op, Op::Call(_) | Op::Intrinsic { .. }) {
                    Access::Flat
                } else {
                    Access::Any
                };
                note(operand, state, access, &mut readers, &mut flat_only);
            }
        }
        shown_at_end(function, calls, switches, index as u32, &mut operands);
        let (pointer, hides_arguments) = match &block.term {
            Terminator::TailCall { site, .. } => (
                match site.target {
                    Target::Indirect { value } => Some(value),
                    Target::Direct { .. } => None,
                },
                calls
                    .of_block(index as u32)
                    .is_some_and(|call| call.hide_arguments),
            ),
            _ => (None, false),
        };
        for &operand in &operands {
            let access = match block.term {
                Terminator::IndirectJump { .. } => Access::Denied,
                Terminator::TailCall { .. } if hides_arguments || pointer == Some(operand) => {
                    Access::Denied
                }
                Terminator::TailCall { .. } => Access::Flat,
                _ => Access::Any,
            };
            note(
                operand,
                state_out[index],
                access,
                &mut readers,
                &mut flat_only,
            );
        }
    }

    for (candidate, &id) in candidates.iter().enumerate() {
        let Some(list) = &readers[candidate] else {
            continue;
        };
        let own = state_at[id as usize];
        // One reader in another block reads it there once: the variable
        // only carried it across the block boundary. Under the
        // readable-declarations layer the memory a reader sees may differ
        // by stores that miss the load.
        let unchanged = |state: u64| {
            if state == own {
                return true;
            }
            let Some(aliasing) = aliasing else {
                return false;
            };
            let mut at = state;
            while at != own {
                let Some(&(writer, before)) = made_by.get(&at) else {
                    return false;
                };
                if before >= at || !aliasing.store_misses_load_declared(function, writer, id) {
                    return false;
                }
                at = before;
            }
            true
        };
        if list.is_empty() || !list.iter().all(|&state| unchanged(state)) {
            continue;
        }
        let Op::Load { addr, .. } = function.value(id).op else {
            continue;
        };
        if flat_only[candidate] && !flat(function, kind, var_of, vars, addr) {
            continue;
        }
        let mut parts = Vec::new();
        if !fixed(function, kind, var_of, vars, addr, &mut parts, 0)
            .is_some_and(|size| size <= MAX_ADDRESS_NODES)
        {
            continue;
        }
        for part in parts {
            kind[part as usize] = Kind::Trivial;
            var_of[part as usize] = NONE;
        }
        kind[id as usize] = Kind::Trivial;
        var_of[id as usize] = NONE;
    }
    Ok(())
}

/// Mark loads of read-only image data that only floating-point
/// operations read to be printed at each reader, as the literal they read
/// (`x * 0.75f /* 0x180002020 */`), instead of through a variable assigned
/// where the load stands (`uint32_t v1 = g_180002020;` and
/// `__float_from_bits(v1)`).
///
/// The bytes are in no part of the image the loader writes, the pages are
/// mapped read-only, and the function stores to none of them
/// (`literals::read_only_loads`): the text states that read-only image data
/// is not modified at run time, and under that a read gives the same value
/// wherever it is evaluated, whatever memory is written in between. Only a
/// finite value of a scalar `float` or `double` read as a lane of its own
/// width by every reader is printed so, the literal being that type's:
/// a value also read as integer bits keeps its variable.
///
/// Gives the loads, sorted.
#[allow(clippy::too_many_arguments)]
pub(crate) fn read_only_floats(
    function: &Function,
    calls: &CallTable,
    switches: &Switches,
    kind: &mut [Kind],
    var_of: &mut [u32],
    vars: &[VarInfo],
    budget: &mut Budget,
) -> Result<Vec<ValueId>, LimitHit> {
    if function.read_only.is_empty() {
        return Ok(Vec::new());
    }
    let count = function.values.len();
    // Candidates: finite scalar lanes with a variable of their own.
    let mut qualifies = vec![false; count];
    let mut any = false;
    for (&id, &constant) in &function.read_only {
        budget.spend(1)?;
        let slot = id as usize;
        let value = function.value(id);
        let Op::Load { addr, .. } = value.op else {
            continue;
        };
        let finite = match value.bits {
            32 => (constant as u32 >> 23) & 0xff != 0xff,
            64 => (constant as u64 >> 52) & 0x7ff != 0x7ff,
            _ => false,
        };
        let var = var_of[slot];
        if !finite
            || value.class != Class::Int
            || kind[slot] != Kind::Var
            || var == NONE
            || vars.get(var as usize).is_none_or(|info| info.web)
            || kind.get(addr as usize) != Some(&Kind::Leaf)
            || !matches!(function.value(addr).op, Op::Const(_))
        {
            continue;
        }
        qualifies[slot] = true;
        any = true;
    }
    if !any {
        return Ok(Vec::new());
    }
    // Every reader must read the candidate as a lane of its width.
    let mut read = vec![false; count];
    let mut operands = Vec::new();
    for (index, block) in function.blocks.iter().enumerate() {
        budget.spend(1 + (block.phis.len() + block.body.len()) as u64)?;
        for &id in block.phis.iter().chain(&block.body) {
            let reader_kind = kind[id as usize];
            match reader_kind {
                Kind::Skip | Kind::Leaf | Kind::Mem => continue,
                Kind::Phi => {
                    if let Op::Phi { inputs, .. } = &function.value(id).op {
                        for &(_, input) in inputs.iter() {
                            qualifies[input as usize] = false;
                        }
                    }
                    continue;
                }
                _ => {}
            }
            printed_operands(function, calls, id, &mut operands);
            for &operand in &operands {
                let slot = operand as usize;
                if !qualifies[slot] {
                    continue;
                }
                if reader_kind == Kind::Trivial
                    || !reads_lane(function, id, operand, function.value(operand).bits)
                {
                    qualifies[slot] = false;
                } else {
                    read[slot] = true;
                }
            }
        }
        shown_at_end(function, calls, switches, index as u32, &mut operands);
        for &operand in &operands {
            qualifies[operand as usize] = false;
        }
    }
    let mut marked = Vec::new();
    for &id in function.read_only.keys() {
        let slot = id as usize;
        if qualifies[slot] && read[slot] {
            kind[slot] = Kind::Trivial;
            var_of[slot] = NONE;
            marked.push(id);
        }
    }
    Ok(marked)
}

/// Whether `reader` is a scalar SSE operation that reads `operand` only
/// as a lane of `bits`, which the text prints as a `float` (32) or
/// `double` (64) operand.
fn reads_lane(function: &Function, reader: ValueId, operand: ValueId, bits: u16) -> bool {
    let Op::Intrinsic { name, args } = &function.value(reader).op else {
        return false;
    };
    let Some(IntrinsicDef::Value {
        op:
            ValueOp::X86Float {
                op,
                bits: lane_bits,
                ..
            },
    }) = function.intrinsics.get(*name as usize)
    else {
        return false;
    };
    let (from, operands) = match op {
        X86FloatOp::Add
        | X86FloatOp::Subtract
        | X86FloatOp::Multiply
        | X86FloatOp::Divide
        | X86FloatOp::Minimum
        | X86FloatOp::Maximum
        | X86FloatOp::CompareOrdered
        | X86FloatOp::CompareUnordered => (*lane_bits, 2),
        X86FloatOp::SquareRoot | X86FloatOp::RoundToIntegral { .. } => (*lane_bits, 1),
        X86FloatOp::Widen => (32, 1),
        X86FloatOp::Narrow => (64, 1),
        _ => return false,
    };
    matches!(bits, 32 | 64) && from == bits && args.len() == operands && args.contains(&operand)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Access {
    Any,
    /// Inside a call's brackets.
    Flat,
    Denied,
}

/// Whether an address prints as a name, or a name plus or minus a constant.
fn flat(
    function: &Function,
    kind: &[Kind],
    var_of: &[u32],
    vars: &[VarInfo],
    addr: ValueId,
) -> bool {
    let name = |id: ValueId| match kind.get(id as usize) {
        Some(Kind::Leaf) => true,
        Some(Kind::Var | Kind::Bound) => var_of.get(id as usize).is_some_and(|&var| {
            var != NONE && vars.get(var as usize).is_some_and(|info| !info.web)
        }),
        _ => false,
    };
    if name(addr) {
        return true;
    }
    match function.value(addr).op {
        Op::Bin(BinaryOp::Add | BinaryOp::Subtract, a, b) => {
            let constant = |id: ValueId| matches!(function.value(id).op, Op::Const(_));
            (name(a) && constant(b)) || (constant(a) && name(b))
        }
        _ => false,
    }
}

/// Nodes of an address expression whose value is the same wherever its
/// load is read, with the folded parts that must print in place.
fn fixed(
    function: &Function,
    kind: &[Kind],
    var_of: &[u32],
    vars: &[VarInfo],
    id: ValueId,
    parts: &mut Vec<ValueId>,
    depth: u32,
) -> Option<u32> {
    if depth > MAX_ADDRESS_NODES {
        return None;
    }
    let slot = id as usize;
    match kind.get(slot)? {
        Kind::Leaf => Some(1),
        Kind::Var | Kind::Bound => {
            let var = *var_of.get(slot)?;
            (var != NONE && vars.get(var as usize).is_some_and(|info| !info.web)).then_some(1)
        }
        Kind::Trivial | Kind::Fold => {
            // A pure operation of fixed operands.
            let mut total = 1u32;
            let mut visit = |operand: ValueId| -> Option<()> {
                total += fixed(function, kind, var_of, vars, operand, parts, depth + 1)?;
                Some(())
            };
            match function.value(id).op {
                Op::Bin(_, a, b) => {
                    visit(a)?;
                    visit(b)?;
                }
                Op::Ext { v, .. } | Op::Extract { v, .. } | Op::Not(v) | Op::Neg(v) => visit(v)?,
                _ => return None,
            }
            if kind[slot] == Kind::Fold {
                parts.push(id);
            }
            Some(total)
        }
        _ => None,
    }
}
