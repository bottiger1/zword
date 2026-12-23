//! The functions that run before the program's own code.
//!
//! The loader (or the C runtime) runs the functions of one list first:
//! `.init_array` in an ELF image, the array handed to `_initterm` in a PE
//! one. What they store is not worked out: data one of them may write is not
//! known from the file (see [`super::writers`]).

use std::collections::{HashMap, HashSet};

use iced_x86::{Decoder, DecoderOptions, FlowControl, InstructionInfoFactory, Mnemonic, Register};

use super::{
    Data, Pointer,
    evidence::{Base, Registers, code_bytes, forget_written, moved, writes},
};
use crate::{
    function_index::FunctionIndex,
    quick_refs::{QuickRefs, RefKind, ReferenceSource as _},
};

/// Functions of the list of initialisers read.
const MAX_INITIALISERS: u64 = 1 << 16;

/// The functions the loader or the C runtime runs before other code.
pub(crate) fn initialisers(data: &Data, index: &FunctionIndex, refs: &QuickRefs) -> HashSet<u64> {
    let mut out = HashSet::new();
    let mut list = |start: u64, end: u64| {
        if end <= start || (end - start) / 8 > MAX_INITIALISERS || !start.is_multiple_of(8) {
            return;
        }
        for word in data.words(start..end & !7).into_iter().flatten() {
            if let Some(Pointer::To(target)) = word.pointer {
                out.insert(target);
            }
        }
    };
    if data.image.info.format == "elf" {
        for name in [".preinit_array", ".init_array"] {
            if let Some(range) = data.region_named(name) {
                list(range.start, range.end);
            }
        }
        for ordinal in index.names_exact("_init") {
            out.insert(index.name(ordinal).address);
        }
        return out;
    }
    for ordinal in index
        .names_exact("_initterm")
        .chain(index.names_exact("_initterm_e"))
    {
        let name = index.name(ordinal);
        // Its import slot, the thunk that jumps through it, or itself.
        let mut callees = vec![name.address];
        for row in refs.references_to(name.address, name.address + 1, 0, 64).1 {
            if row.kind == RefKind::IndirectJumpSlot {
                callees.push(row.source);
            }
        }
        for callee in callees {
            for row in refs.references_to(callee, callee + 1, 0, 64).1 {
                if !matches!(row.kind, RefKind::Call | RefKind::IndirectCallSlot) {
                    continue;
                }
                let Some(function) = row.function else {
                    continue;
                };
                let start = index.function(function as usize).address;
                if let Some((first, last)) = bounds_passed(data, start, row.source) {
                    list(first, last);
                }
            }
        }
    }
    out
}

/// The data places the code of `[start, end)` names in an operand: the
/// place, the instruction, and whether it is stored to.
pub(crate) fn named_places(data: &Data, start: u64, end: u64) -> Vec<(u64, u64, bool)> {
    let mut out = Vec::new();
    let mut info = InstructionInfoFactory::new();
    let mut at = start;
    while at < end {
        let Some(code) = code_bytes(data, at, (end - at).min(64 * 1024)) else {
            break;
        };
        let mut decoder = Decoder::with_ip(64, &code, at, DecoderOptions::NONE);
        let mut next = at;
        while decoder.can_decode() {
            let instruction = decoder.decode();
            if instruction.is_invalid() {
                break;
            }
            next = instruction.next_ip();
            if !instruction.is_ip_rel_memory_operand() {
                if data.fixed()
                    && let Ok(value) = instruction.try_immediate(1)
                    && data.is_data(value)
                {
                    out.push((value, instruction.ip(), false));
                }
                continue;
            }
            let target = instruction.ip_rel_memory_address();
            let stores = info
                .info(&instruction)
                .used_memory()
                .iter()
                .any(|used| writes(used.access()));
            out.push((
                data.bound_target(target).unwrap_or(target),
                instruction.ip(),
                stores,
            ));
        }
        if next == at {
            break;
        }
        at = next;
    }
    out
}

/// The two addresses passed to the call at `call` in the function at
/// `start`, as set in the line of code before it.
fn bounds_passed(data: &Data, start: u64, call: u64) -> Option<(u64, u64)> {
    let code = code_bytes(data, start, call.checked_sub(start)?.min(64 * 1024))?;
    let mut registers = Registers::new();
    let mut info = InstructionInfoFactory::new();
    for instruction in &mut Decoder::with_ip(64, &code, start, DecoderOptions::NONE) {
        if instruction.flow_control() != FlowControl::Next {
            registers.forget_all();
        } else if let Some((to, value)) = moved(&instruction, &mut registers) {
            registers.write(to, value);
        } else {
            forget_written(&instruction, &mut registers, &mut info);
        }
    }
    let [first, last] = [Register::RCX, Register::RDX].map(|register| registers.get(register));
    (first.base == Base::Image && last.base == Base::Image && first.offset <= last.offset)
        .then_some((first.offset, last.offset))
}

/// The import a call reaches: `address` is an import slot, or a stub whose
/// first jump goes through one. `slots` names the import of each slot.
pub(crate) fn import_name(
    data: &Data,
    index: &FunctionIndex,
    slots: &HashMap<u64, usize>,
    address: u64,
) -> Option<String> {
    let named = |slot: u64| {
        slots
            .get(&slot)
            .map(|ordinal| index.name(*ordinal).name.to_owned())
    };
    if let Some(name) = named(address) {
        return Some(name);
    }
    let code = code_bytes(data, address, 32)?;
    let mut decoder = Decoder::with_ip(64, &code, address, DecoderOptions::NONE);
    for instruction in decoder.iter().take(3) {
        if instruction.flow_control() == FlowControl::IndirectBranch {
            return instruction
                .is_ip_rel_memory_operand()
                .then(|| named(instruction.ip_rel_memory_address()))
                .flatten();
        }
        if !matches!(
            instruction.mnemonic(),
            Mnemonic::Endbr64 | Mnemonic::Nop | Mnemonic::Push
        ) {
            return None;
        }
    }
    None
}
