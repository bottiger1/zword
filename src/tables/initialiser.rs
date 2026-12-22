//! What a static initialiser leaves in the data it stores to.
//!
//! The loader (or the C runtime) runs the functions of one list before any
//! other code of the image: `.init_array` in an ELF image, the array handed
//! to `_initterm` in a PE one. Such a function is walked from its start for
//! as long as its code runs in one line. Every store is kept byte by byte; a
//! value that is not a constant, an address or a copy of data nothing writes
//! is unknown. A call may write what it was given or what an earlier store
//! handed on, and a call into the image may write anything, so those bytes
//! become unknown again. The stores count for a table only where the walk
//! passed every instruction of the initialiser that names it.

use std::collections::{BTreeMap, HashMap, HashSet};

use iced_x86::{
    Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory, Mnemonic, OpKind,
    Register,
};

use super::{
    Data, Pointer, Word,
    evidence::{Base, Registers, Value, code_bytes, forget_written, immediate, moved, writes},
    lookup::Ref,
};
use crate::{
    function_index::FunctionIndex,
    quick_refs::{QuickRefs, RefKind, ReferenceSource as _},
};

/// Instructions walked in one initialiser.
const MAX_STEPS: usize = 200_000;
/// Functions of the list of initialisers read.
const MAX_INITIALISERS: u64 = 1 << 16;

/// One stored byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Byte {
    Known(u8),
    /// Byte `at` of the address of a place of the image.
    Pointer {
        target: u64,
        at: u8,
    },
    Unknown,
}

/// What a walk of one initialiser found.
#[derive(Debug, Default)]
pub(crate) struct Walk {
    /// Bytes stored in the image, by address.
    stored: BTreeMap<u64, Byte>,
    /// The instructions passed.
    passed: HashSet<u64>,
    /// It ended with the function's return.
    returned: bool,
    /// Addresses of the image that were handed on: stored, or in a register
    /// at a call.
    open: Vec<u64>,
}

struct Machine<'d> {
    data: &'d Data,
    registers: Registers,
    /// The two halves of each vector register written.
    vectors: HashMap<Register, [Option<Value>; 2]>,
    /// Bytes the code stored relative to the stack.
    stack: BTreeMap<u64, Byte>,
    walk: Walk,
}

/// Whether a call of this import writes nothing of the image but what it is
/// for: registering a function to run at exit.
fn registers_exit(name: &str) -> bool {
    matches!(
        name.split('@').next().unwrap_or(name),
        "__cxa_atexit" | "atexit" | "_onexit" | "_crt_atexit"
    )
}

impl Machine<'_> {
    fn bytes_of(value: Option<Value>, width: usize) -> Vec<Byte> {
        (0..width)
            .map(|at| match value {
                Some(Value {
                    base: Base::Number,
                    offset,
                }) => Byte::Known(offset.to_le_bytes()[at]),
                Some(Value {
                    base: Base::Image,
                    offset,
                }) if width == 8 => Byte::Pointer {
                    target: offset,
                    at: at as u8,
                },
                _ => Byte::Unknown,
            })
            .collect()
    }

    /// Store `bytes` at `at`; at an address that is not known they may land
    /// on anything stored before.
    fn store(&mut self, at: Option<Value>, bytes: &[Byte]) {
        let into = match at.map(|at| at.base) {
            Some(Base::Image) => &mut self.walk.stored,
            Some(Base::Stack) => &mut self.stack,
            _ => {
                self.drop_all();
                self.stack.clear();
                return;
            }
        };
        let at = at.map_or(0, |at| at.offset);
        for (offset, byte) in bytes.iter().enumerate() {
            into.insert(at.wrapping_add(offset as u64), *byte);
            if let Byte::Pointer { target, at: 0 } = byte {
                self.walk.open.push(*target);
            }
        }
    }

    fn drop_all(&mut self) {
        for byte in self.walk.stored.values_mut() {
            *byte = Byte::Unknown;
        }
    }

    /// The eight bytes at `at`, where they are known.
    fn load(&self, at: Option<Value>) -> Option<Value> {
        let at = at?;
        let slots = match at.base {
            Base::Image => &self.walk.stored,
            Base::Stack => &self.stack,
            _ => return None,
        };
        let bytes: Vec<Option<Byte>> = (0..8)
            .map(|offset| slots.get(&at.offset.wrapping_add(offset)).copied())
            .collect();
        if bytes.iter().all(Option::is_none) && at.base == Base::Image {
            // Data nothing writes, as loaded.
            if let Some(target) = self.data.bound_target(at.offset) {
                return Some(Value::image(target));
            }
            if self.data.writable(at.offset) || self.data.writable(at.offset.wrapping_add(7)) {
                return None;
            }
            if at.offset % 8 != 0 {
                let read = self.data.image.read_mapped_bytes(at.offset, 8).ok()?;
                let aligned = at.offset & !7;
                let plain = [aligned, aligned + 8].iter().all(|slot| {
                    self.data
                        .word(*slot)
                        .is_some_and(|word| word.pointer.is_none())
                });
                return plain
                    .then(|| read.bytes.as_slice().try_into().ok())
                    .flatten()
                    .map(|bytes| Value::number(u64::from_le_bytes(bytes)));
            }
            let word = self.data.word(at.offset)?;
            return match word.pointer {
                None => Some(Value::number(u64::from_le_bytes(word.bytes))),
                Some(Pointer::To(target)) => Some(Value::image(target)),
                Some(Pointer::Import(_)) => None,
            };
        }
        let bytes: Vec<Byte> = bytes.into_iter().collect::<Option<_>>()?;
        if let Byte::Pointer { target, at: 0 } = bytes[0] {
            let whole = bytes.iter().enumerate().all(|(place, byte)| {
                *byte
                    == Byte::Pointer {
                        target,
                        at: place as u8,
                    }
            });
            return whole.then(|| Value::image(target));
        }
        let mut number = [0; 8];
        for (place, byte) in bytes.iter().enumerate() {
            let Byte::Known(value) = byte else {
                return None;
            };
            number[place] = *value;
        }
        Some(Value::number(u64::from_le_bytes(number)))
    }

    /// A narrower load: the low bytes of the eight there, zero above.
    fn load_narrow(&self, at: Option<Value>, width: usize) -> Option<Value> {
        if width == 8 {
            return self.load(at);
        }
        let value = self.load(at)?;
        (value.base == Base::Number)
            .then(|| Value::number(value.offset & ((1_u64 << (8 * width)) - 1)))
    }

    /// The vector moves compilers join two words of a record with. `false`
    /// for an instruction that is none of them.
    fn vector(&mut self, instruction: &Instruction) -> bool {
        use Mnemonic::{
            Movapd, Movaps, Movd, Movdqa, Movdqu, Movhpd, Movhps, Movlhps, Movlpd, Movlps, Movq,
            Movsd, Movss, Movupd, Movups, Pinsrq, Punpcklqdq, Pxor, Unpcklpd, Xorpd, Xorps,
        };
        let mnemonic = instruction.mnemonic();
        let known = matches!(
            mnemonic,
            Movaps
                | Movapd
                | Movdqa
                | Movdqu
                | Movups
                | Movupd
                | Movq
                | Movd
                | Movss
                | Movsd
                | Movhps
                | Movhpd
                | Movlps
                | Movlpd
                | Movlhps
                | Punpcklqdq
                | Unpcklpd
                | Pinsrq
                | Pxor
                | Xorps
                | Xorpd
        );
        if !known {
            return false;
        }
        let memory = (0..instruction.op_count())
            .any(|operand| instruction.op_kind(operand) == OpKind::Memory)
            .then(|| self.registers.address(instruction));
        let zero = Some(Value::number(0));
        let halves = |machine: &Self, register: Register| {
            machine.vectors.get(&register).copied().unwrap_or([None; 2])
        };
        if instruction.op0_kind() == OpKind::Memory {
            let at = memory.flatten();
            let from = instruction.op1_register();
            if !from.is_xmm() {
                return false;
            }
            let value = halves(self, from);
            let high = at.map(|at| at.plus(8));
            match mnemonic {
                Movaps | Movapd | Movdqa | Movdqu | Movups | Movupd => {
                    self.store(at, &Self::bytes_of(value[0], 8));
                    if at.is_some() {
                        self.store(high, &Self::bytes_of(value[1], 8));
                    }
                }
                Movhps | Movhpd => self.store(at, &Self::bytes_of(value[1], 8)),
                Movss | Movd => self.store(at, &Self::bytes_of(value[0], 4)),
                _ => self.store(at, &Self::bytes_of(value[0], 8)),
            }
            return true;
        }
        let to = instruction.op0_register();
        if to.is_gpr() {
            let value = halves(self, instruction.op1_register())[0];
            match value {
                Some(value) => self.registers.write(to, value),
                None => self.registers.forget(to),
            }
            return true;
        }
        if !to.is_xmm() {
            return false;
        }
        let source: [Option<Value>; 2] = match (memory, instruction.op1_kind()) {
            (Some(at), _) => [self.load(at), self.load(at.map(|at| at.plus(8)))],
            (None, OpKind::Register) => {
                let from = instruction.op1_register();
                if from.is_xmm() {
                    halves(self, from)
                } else if from.is_gpr() {
                    let value = self.registers.read(from);
                    let value = matches!(value.base, Base::Number | Base::Image).then_some(value);
                    [value, zero]
                } else {
                    return false;
                }
            }
            _ => return false,
        };
        let low = |value: Option<Value>| {
            value
                .filter(|value| value.base == Base::Number)
                .map(|value| Value::number(value.offset & 0xffff_ffff))
        };
        let old = halves(self, to);
        let loads = memory.is_some();
        let new = match mnemonic {
            Movaps | Movapd | Movdqa | Movdqu | Movups | Movupd => source,
            Movq => [source[0], zero],
            Movd => [low(source[0]), zero],
            Movss if loads => [self.load_narrow(memory.flatten(), 4), zero],
            Movsd if loads => [source[0], zero],
            Movsd => [source[0], old[1]],
            Movhps | Movhpd => [old[0], source[0]],
            Movlps | Movlpd => [source[0], old[1]],
            Movlhps | Punpcklqdq | Unpcklpd => [old[0], source[0]],
            Pinsrq => match instruction.try_immediate(2) {
                Ok(place) if place & 1 == 1 => [old[0], source[0]],
                Ok(_) => [source[0], old[1]],
                Err(_) => [None; 2],
            },
            Pxor | Xorps | Xorpd if !loads && instruction.op1_register() == to => [zero; 2],
            _ => [None; 2],
        };
        self.vectors.insert(to, new);
        true
    }

    /// One instruction that does not leave the line.
    fn step(&mut self, instruction: &Instruction, info: &mut InstructionInfoFactory) {
        if self.vector(instruction) {
            return;
        }
        let memory_first = instruction.op_count() > 0 && instruction.op0_kind() == OpKind::Memory;
        match instruction.mnemonic() {
            Mnemonic::Push => {
                let value = match instruction.op0_kind() {
                    OpKind::Register => Some(self.registers.read(instruction.op0_register())),
                    OpKind::Memory => {
                        let at = self.registers.address(instruction);
                        self.load(at)
                    }
                    _ => immediate(instruction, 0).map(Value::number),
                };
                let top = self.registers.get(Register::RSP).plus(8_u64.wrapping_neg());
                self.registers.write(Register::RSP, top);
                self.store(Some(top), &Self::bytes_of(value, 8));
                return;
            }
            Mnemonic::Pop if !memory_first => {
                let top = self.registers.get(Register::RSP);
                let value = self.load(Some(top));
                match value {
                    Some(value) => self.registers.write(instruction.op0_register(), value),
                    None => self.registers.forget(instruction.op0_register()),
                }
                self.registers.write(Register::RSP, top.plus(8));
                return;
            }
            Mnemonic::Mov if memory_first => {
                let at = self.registers.address(instruction);
                let (value, width) = match instruction.op1_kind() {
                    OpKind::Register => {
                        let from = instruction.op1_register();
                        if !from.is_gpr()
                            || matches!(
                                from,
                                Register::AH | Register::BH | Register::CH | Register::DH
                            )
                        {
                            (None, instruction.memory_size().size())
                        } else if from.size() < 4 {
                            let value = self.registers.get(from);
                            ((value.base == Base::Number).then_some(value), from.size())
                        } else {
                            (Some(self.registers.read(from)), from.size())
                        }
                    }
                    _ => (
                        immediate(instruction, 1).map(Value::number),
                        instruction.memory_size().size(),
                    ),
                };
                self.store(at, &Self::bytes_of(value, width));
                return;
            }
            Mnemonic::Mov | Mnemonic::Movzx
                if !memory_first
                    && instruction.op1_kind() == OpKind::Memory
                    && instruction.op0_register().is_gpr()
                    && instruction.op0_register().size() >= 4 =>
            {
                let at = self.registers.address(instruction);
                let width = instruction.memory_size().size();
                match self.load_narrow(at, width) {
                    Some(value) => self.registers.write(instruction.op0_register(), value),
                    None => self.registers.forget(instruction.op0_register()),
                }
                return;
            }
            _ => {}
        }
        if let Some((to, value)) = moved(instruction, &mut self.registers) {
            self.registers.write(to, value);
            return;
        }
        // Anything else: what it writes is not known.
        let mut lost = Vec::new();
        for used in info.info(instruction).used_registers() {
            if writes(used.access())
                && (used.register().is_xmm() || used.register().is_vector_register())
            {
                let number = used.register().number();
                lost.push(Register::XMM0 + number as u32);
            }
        }
        for register in lost {
            self.vectors.remove(&register);
        }
        let stores: Vec<usize> = info
            .info(instruction)
            .used_memory()
            .iter()
            .filter(|used| writes(used.access()))
            .map(|used| used.memory_size().size())
            .collect();
        if !stores.is_empty() {
            let repeats = instruction.has_rep_prefix() || instruction.has_repne_prefix();
            let at = if stores.len() == 1 && memory_first && !repeats {
                self.registers.address(instruction)
            } else {
                None
            };
            match (at, stores[0]) {
                (Some(at), size) if size != 0 => {
                    self.store(Some(at), &vec![Byte::Unknown; size]);
                }
                _ => self.store(None, &[]),
            }
        }
        forget_written(instruction, &mut self.registers, info);
    }

    /// What a call leaves: `import` is the name of the import it reaches,
    /// `None` for code of the image or a target that is not known.
    fn call(&mut self, import: Option<&str>) {
        let windows = self.data.image.info.format == "pe";
        match import {
            Some(name) if registers_exit(name) => {}
            None => {
                self.drop_all();
                self.stack.clear();
            }
            Some(_) => {
                for register in [
                    Register::RAX,
                    Register::RBX,
                    Register::RCX,
                    Register::RDX,
                    Register::RSI,
                    Register::RDI,
                    Register::RBP,
                    Register::R8,
                    Register::R9,
                    Register::R10,
                    Register::R11,
                    Register::R12,
                    Register::R13,
                    Register::R14,
                    Register::R15,
                ] {
                    let value = self.registers.get(register);
                    if value.base == Base::Image {
                        self.walk.open.push(value.offset);
                    }
                }
                // Whatever lies in one section with an address the callee can
                // reach may be written through it.
                let reached: Vec<(u64, u64)> = self
                    .walk
                    .open
                    .iter()
                    .filter_map(|address| self.data.region(*address))
                    .map(|region| (region.start, region.end))
                    .collect::<HashSet<_>>()
                    .into_iter()
                    .collect();
                for (start, end) in reached {
                    for byte in self.walk.stored.range_mut(start..end) {
                        *byte.1 = Byte::Unknown;
                    }
                }
                self.stack.clear();
            }
        }
        self.registers.forget_volatile(windows);
        self.vectors.clear();
    }
}

/// Walk the initialiser at `entry`. `import_of` names the import a call or
/// jump target (or the slot it goes through) reaches.
pub(crate) fn walk(data: &Data, entry: u64, import_of: &dyn Fn(u64) -> Option<String>) -> Walk {
    let mut machine = Machine {
        data,
        registers: Registers::new(),
        vectors: HashMap::new(),
        stack: BTreeMap::new(),
        walk: Walk::default(),
    };
    let mut info = InstructionInfoFactory::new();
    let mut at = entry;
    let mut steps = 0;
    'code: loop {
        if !data.image.is_executable_address(at) {
            break;
        }
        let Some(code) = code_bytes(data, at, 4096) else {
            break;
        };
        let mut decoder = Decoder::with_ip(64, &code, at, DecoderOptions::NONE);
        while decoder.can_decode() {
            let instruction = decoder.decode();
            if instruction.is_invalid() {
                // Cut by the end of what was read: read on from here.
                if instruction.ip() != at && code.len() == 4096 {
                    at = instruction.ip();
                    continue 'code;
                }
                break 'code;
            }
            steps += 1;
            if steps > MAX_STEPS || !machine.walk.passed.insert(instruction.ip()) {
                break 'code;
            }
            match instruction.flow_control() {
                FlowControl::Next => machine.step(&instruction, &mut info),
                FlowControl::Call => {
                    let import = import_of(instruction.near_branch_target());
                    machine.call(import.as_deref());
                }
                FlowControl::IndirectCall => {
                    let import = instruction
                        .is_ip_rel_memory_operand()
                        .then(|| import_of(instruction.ip_rel_memory_address()))
                        .flatten();
                    machine.call(import.as_deref());
                }
                FlowControl::UnconditionalBranch => {
                    let target = instruction.near_branch_target();
                    if let Some(name) = import_of(target) {
                        machine.call(Some(&name));
                        machine.walk.returned = true;
                        break 'code;
                    }
                    at = target;
                    continue 'code;
                }
                FlowControl::Return => {
                    machine.walk.returned = true;
                    break 'code;
                }
                _ => {
                    // The instruction itself was not carried out.
                    machine.walk.passed.remove(&instruction.ip());
                    break 'code;
                }
            }
        }
        at = decoder.ip();
    }
    machine.walk
}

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
        if let Some(range) = data.region_named(".init_array") {
            list(range.start, range.end);
        }
        return out;
    }
    for ordinal in index.names_exact("_initterm") {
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

impl Walk {
    /// Put what the initialiser stored into `words`, read at `start`. Bytes
    /// past another function's first store belong to something else and are
    /// unknown. Gives whether it stored anything; `None`, with nothing
    /// changed, where the walk does not show all it stores there.
    pub fn fill(
        &self,
        data: &Data,
        named: &[Ref],
        by: u32,
        start: u64,
        words: &mut [Word],
    ) -> Option<bool> {
        let mut end = start + 8 * words.len() as u64;
        // Another function's store: what it leaves is not known.
        for place in named {
            if place.stores && place.function != by {
                end = end.min(place.target & !7);
            }
        }
        if data.object_at(start).is_some() && end != start + 8 * words.len() as u64 {
            return None;
        }
        let shown = named
            .iter()
            .filter(|place| place.function == by && place.target < end)
            .all(|place| self.passed.contains(&place.source));
        if !shown {
            return None;
        }
        // Code after the walk may write through an address handed on.
        let same = |address: u64| {
            data.region(address).map(|region| region.start)
                == data.region(start).map(|region| region.start)
        };
        if !self.returned && self.open.iter().any(|address| same(*address)) {
            return None;
        }
        if self.stored.range(start..end).next().is_none() {
            return Some(false);
        }
        for (at, word) in words.iter_mut().enumerate() {
            let slot = start + 8 * at as u64;
            if slot >= end {
                word.unknown = 0xff;
                word.pointer = None;
                continue;
            }
            let bytes: Vec<Option<Byte>> = (0..8)
                .map(|offset| self.stored.get(&(slot + offset)).copied())
                .collect();
            if bytes.iter().all(Option::is_none) {
                continue;
            }
            if let Some(Byte::Pointer { target, at: 0 }) = bytes[0]
                && (0..8).all(|at| {
                    bytes[at]
                        == Some(Byte::Pointer {
                            target,
                            at: at as u8,
                        })
                })
            {
                *word = Word {
                    bytes: target.to_le_bytes(),
                    pointer: Some(Pointer::To(target)),
                    unknown: 0,
                };
                continue;
            }
            // Part of a pointer written over: none of it is shown.
            if word.pointer.take().is_some() {
                word.unknown = 0xff;
            }
            for (place, byte) in bytes.iter().enumerate() {
                match byte {
                    None => {}
                    Some(Byte::Known(value)) => {
                        word.bytes[place] = *value;
                        word.unknown &= !(1 << place);
                    }
                    Some(_) => {
                        word.bytes[place] = 0;
                        word.unknown |= 1 << place;
                    }
                }
            }
        }
        Some(true)
    }
}
