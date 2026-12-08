//! Parameter spills to the Microsoft x64 home space.
//!
//! The caller of a Microsoft x64 function allocates 32 bytes above the
//! return address, one 8-byte slot for each register parameter (RCX, RDX,
//! R8 and R9 at entry RSP plus 8, 0x10, 0x18 and 0x20), which the callee
//! may use for any purpose (Microsoft Learn, "x64 calling convention",
//! "Parameter passing" and "Stack allocation"). Compilers spill a register
//! parameter to its own slot and read it back later. Such a slot holds the
//! parameter's entry value wherever it is read, so the text prints the
//! parameter there and leaves the spill out, as it leaves out the saves of
//! preserved registers.
//!
//! A slot qualifies when every store that touches its bytes is a 64-bit
//! store of the entry value of the slot's own register at the slot, every
//! load that touches it is a 64-bit load at the slot that a store reaches
//! on every path, no address in the home space at or below the slot is
//! used as a value (a callee given one could reach the slot), and the
//! function has no instruction whose effects are not modeled. Like a
//! hidden save, this rests on no access through another pointer reaching
//! the slot.

use std::collections::HashMap;

use super::calls::entry_stack_offset;
use super::hir::{Function, Op, ValueId, VarId};
use crate::ssa::Variable;

/// The register parameters of the Microsoft x64 convention, by home slot.
const HOME_REGISTERS: [&str; 4] = ["rcx", "rdx", "r8", "r9"];

/// The spills of register parameters to their home slots.
#[derive(Debug, Default, Clone)]
pub struct Homes {
    /// Each load of a qualifying slot, with the entry value it reads.
    pub loads: HashMap<ValueId, ValueId>,
    /// The spills, which the text leaves out.
    pub stores: Vec<ValueId>,
    /// The registers spilled, in slot order.
    pub registers: Vec<String>,
}

/// The home-slot spills of `function`, whose entry stack pointer is `sp`.
/// Call only for the Microsoft x64 convention.
pub fn parameter_homes(function: &Function, sp: VarId) -> Homes {
    let mut homes = Homes::default();
    if function
        .values
        .iter()
        .any(|value| matches!(value.op, Op::SlotAddr(_) | Op::OpaqueEffect { .. }))
    {
        return homes;
    }
    // Accesses of the home space: (offset, bytes, value, is a store).
    let mut accesses: Vec<(i64, i64, ValueId, bool)> = Vec::new();
    // Home-space addresses used as anything but an access address.
    let mut let_go: Vec<i64> = Vec::new();
    let ids = function
        .blocks
        .iter()
        .flat_map(|block| block.phis.iter().chain(&block.body).copied());
    for id in ids {
        let value = function.value(id);
        match value.op {
            Op::Load { addr, .. } => {
                if let Some(offset) = entry_stack_offset(function, addr, sp) {
                    accesses.push((offset, i64::from(value.bits.div_ceil(8)), id, false));
                }
            }
            Op::Store { addr, v, .. } => {
                if let Some(offset) = entry_stack_offset(function, addr, sp) {
                    let bits = function.value(v).bits;
                    accesses.push((offset, i64::from(bits.div_ceil(8)), id, true));
                }
            }
            _ => {}
        }
        // A stack address used as a value: stored, passed to a call, or
        // anything else but the address of an access or a constant step
        // (the rule of `calls::Frame`).
        let mut escape = |operand: ValueId| {
            if let Some(offset) = entry_stack_offset(function, operand, sp)
                && !matches!(function.value(operand).op, Op::LiveIn(_))
            {
                let_go.push(offset);
            }
        };
        match &value.op {
            Op::Load { .. } => {}
            Op::Store { v, .. } => escape(*v),
            Op::Call(site) => {
                for arg in &site.args {
                    let super::hir::ArgLoc::Register(var) = arg.loc;
                    if var != sp {
                        escape(arg.value);
                    }
                }
            }
            Op::Bin(crate::ir::BinaryOp::Add | crate::ir::BinaryOp::Subtract, a, b)
                if matches!(function.value(*b).op, Op::Const(_))
                    || matches!(function.value(*a).op, Op::Const(_)) => {}
            op => op.for_each_operand(escape),
        }
    }
    for (slot, root) in HOME_REGISTERS.iter().enumerate() {
        let start = 8 + 8 * slot as i64;
        let end = start + 8;
        // A callee handed an address at or below the slot (up to the
        // return address) could reach it.
        if let_go.iter().any(|&offset| (0..end).contains(&offset)) {
            continue;
        }
        let touching: Vec<&(i64, i64, ValueId, bool)> = accesses
            .iter()
            .filter(|&&(offset, bytes, ..)| offset < end && start < offset.saturating_add(bytes))
            .collect();
        let mut entry: Option<ValueId> = None;
        let mut ok = !touching.is_empty();
        for &&(offset, bytes, id, store) in &touching {
            if offset != start || bytes != 8 {
                ok = false;
                break;
            }
            if store {
                let Op::Store { v, .. } = function.value(id).op else {
                    ok = false;
                    break;
                };
                let own = matches!(function.value(v).op, Op::LiveIn(var)
                    if is_register(function, var, root))
                    && function.value(v).bits == 64;
                if !own || entry.is_some_and(|known| known != v) {
                    ok = false;
                    break;
                }
                entry = Some(v);
            }
        }
        let Some(entry) = entry.filter(|_| ok) else {
            continue;
        };
        let stores: Vec<ValueId> = touching
            .iter()
            .filter(|access| access.3)
            .map(|access| access.2)
            .collect();
        let loads: Vec<ValueId> = touching
            .iter()
            .filter(|access| !access.3)
            .map(|access| access.2)
            .collect();
        if !stored_before_every_load(function, &stores, &loads) {
            continue;
        }
        for load in loads {
            homes.loads.insert(load, entry);
        }
        homes.stores.extend(stores);
        homes.registers.push((*root).to_owned());
    }
    homes
}

fn is_register(function: &Function, var: VarId, root: &str) -> bool {
    matches!(
        function.vars.get(usize::from(var)).map(|var| &var.variable),
        Some(Variable::Register { root: name }) if name == root
    )
}

/// Whether every path from the entry to each of `loads` passes one of
/// `stores` first.
fn stored_before_every_load(function: &Function, stores: &[ValueId], loads: &[ValueId]) -> bool {
    if loads.is_empty() {
        return true;
    }
    let blocks = &function.blocks;
    // Whether a store is behind on every path into each block's end.
    let mut out: Vec<Option<bool>> = vec![None; blocks.len()];
    let mut bad = false;
    for round in 0..=blocks.len() + 1 {
        let mut changed = false;
        for (index, block) in blocks.iter().enumerate() {
            let mut current = if index == 0 {
                false
            } else {
                let mut meet: Option<bool> = None;
                for &pred in &block.preds {
                    if let Some(Some(stored)) = out.get(pred as usize) {
                        meet = Some(meet.unwrap_or(true) && *stored);
                    }
                }
                match meet {
                    Some(meet) => meet,
                    None => continue,
                }
            };
            for &id in &block.body {
                if stores.contains(&id) {
                    current = true;
                } else if loads.contains(&id) && !current && round > 0 {
                    bad = true;
                }
            }
            if out[index] != Some(current) {
                out[index] = Some(current);
                changed = true;
            }
        }
        if !changed && round > 0 {
            break;
        }
    }
    // A load in a block never reached from the entry is not checked.
    !bad && !loads.iter().any(|&load| {
        blocks
            .iter()
            .enumerate()
            .any(|(index, block)| block.body.contains(&load) && out[index].is_none())
    })
}
