//! What says that a table of function addresses without type information is
//! a vtable: x86-64 code that writes its address at the start of an object,
//! the function's first argument (`this`) or memory just allocated.
//!
//! An array of function addresses is read from data in the same way. Code
//! that only keeps its address elsewhere (a stack slot, a global variable, a
//! later field) does not tell the two apart: such a table is doubtful.
//!
//! The code of a function is followed once, in the order of its addresses.
//! Where paths meet, only what all of them agree on is kept, and at the start
//! of a loop nothing the loop writes.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use iced_x86::{
    Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory, Mnemonic, OpAccess,
    OpKind, Register,
};

use super::{ClassModel, Data, Groups, MAX_SLOTS, SlotTarget, Source, Starts, Symbols, Vtable};
use crate::{
    function_index::FunctionIndex,
    image::Image,
    quick_refs::{QuickRefs, RefKind},
};

/// Instructions followed for one image.
const MAX_INSTRUCTIONS: usize = 8_000_000;
/// Longest function followed.
const MAX_FUNCTION_BYTES: u64 = 1 << 20;
/// Instructions of loops looked at again, per function.
const MAX_LOOP_WORK: usize = 1 << 20;
/// Largest object taken for one just allocated.
const MAX_OBJECT_BYTES: u64 = 1 << 24;

/// The tables without type information that code refers to.
#[derive(Default)]
pub(super) struct Found {
    /// Their address goes to the start of an object.
    pub tables: Vec<Vtable>,
    /// Their address is only kept elsewhere: maybe arrays of functions.
    pub doubtful: Vec<Vtable>,
    /// Zeros before these tables may be slots of theirs.
    pub open: HashSet<u64>,
    /// Addresses beside those of tables in data (a table of tables), where
    /// there are only zeros.
    pub empty: usize,
    /// Some code that refers to such tables was not followed.
    pub unfollowed: bool,
}

/// What a register or a stack slot holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    Number(u64),
    /// An address in an object (0: the first argument, otherwise the call
    /// that allocated it).
    Object(u64, i64),
    /// An address in the function's stack frame.
    Frame(i64),
}

#[derive(Clone, PartialEq, Default)]
struct State {
    registers: [Option<Held>; 16],
    vectors: [[Option<Held>; 2]; 16],
    frame: BTreeMap<i64, Held>,
}

impl State {
    /// Keep what both states hold.
    fn meet(&mut self, other: &State) {
        for (own, other) in self.registers.iter_mut().zip(&other.registers) {
            if *own != *other {
                *own = None;
            }
        }
        for (own, other) in self
            .vectors
            .iter_mut()
            .flatten()
            .zip(other.vectors.iter().flatten())
        {
            if *own != *other {
                *own = None;
            }
        }
        self.frame
            .retain(|at, held| other.frame.get(at) == Some(held));
    }

    fn register(&self, register: Register) -> Option<Held> {
        self.registers[general(register)?]
    }

    fn set(&mut self, register: Register, held: Option<Held>) {
        if let Some(at) = general(register) {
            self.registers[at] = held;
        } else if register.is_xmm() {
            self.vectors[register.number() % 16] = [None; 2];
        }
    }

    /// The address a memory operand names.
    fn address(&self, instruction: &Instruction) -> Option<Held> {
        if instruction.memory_index() != Register::None
            || matches!(instruction.segment_prefix(), Register::FS | Register::GS)
        {
            return None;
        }
        let displacement = instruction.memory_displacement64();
        match instruction.memory_base() {
            Register::None | Register::RIP => Some(Held::Number(displacement)),
            base => add(self.register(base)?, displacement as i64),
        }
    }

    /// Forget the stack slots that `size` bytes written at `at` touch.
    fn overwrite(&mut self, at: Option<Held>, size: usize) {
        if let Some(Held::Frame(at)) = at {
            let end = at.saturating_add(size.max(1) as i64);
            let touched: Vec<i64> = self
                .frame
                .range(at.saturating_sub(7)..end)
                .map(|(&slot, _)| slot)
                .collect();
            for slot in touched {
                self.frame.remove(&slot);
            }
        }
    }
}

fn general(register: Register) -> Option<usize> {
    (register.is_gpr64() || register.is_gpr32()).then(|| register.number())
}

fn add(held: Held, by: i64) -> Option<Held> {
    Some(match held {
        Held::Number(value) => Held::Number(value.wrapping_add_signed(by)),
        Held::Object(object, at) => Held::Object(object, at.checked_add(by)?),
        Held::Frame(at) => Held::Frame(at.checked_add(by)?),
    })
}

/// Where one function writes the address of a table: `Some(offset)` in an
/// object, `None` elsewhere.
type Stores = Vec<(u64, Option<i64>)>;

struct Follow<'a> {
    microsoft: bool,
    /// The tables asked about.
    wanted: &'a HashMap<u64, Vtable>,
    /// Whether the function at an address (or behind an import slot) may
    /// allocate memory.
    allocates: &'a dyn Fn(u64) -> bool,
    factory: InstructionInfoFactory,
    /// The tables whose words code picks by a number: arrays, as each slot
    /// of a vtable has its own meaning.
    indexed: HashSet<u64>,
    /// A function was not followed to its end.
    unfinished: bool,
}

impl Follow<'_> {
    fn first_argument(&self) -> Register {
        if self.microsoft {
            Register::RCX
        } else {
            Register::RDI
        }
    }

    fn volatile(&self, register: usize) -> bool {
        match register {
            0..=2 | 8..=11 => true,
            6 | 7 => !self.microsoft,
            _ => false,
        }
    }

    fn function(&mut self, code: &[u8], address: u64) -> Stores {
        let instructions: Vec<Instruction> =
            Decoder::with_ip(64, code, address, DecoderOptions::NONE)
                .into_iter()
                .collect();
        let end = address + code.len() as u64;
        let inside = |target: u64| (address..end).contains(&target);
        // Loops: the first instruction, and the last that jumps back to it.
        let mut loops: HashMap<u64, usize> = HashMap::new();
        for (position, instruction) in instructions.iter().enumerate() {
            if let Some(target) = jump_target(instruction)
                && inside(target)
                && target <= instruction.ip()
            {
                loops.insert(target, position);
            }
        }
        let mut stores = Stores::new();
        let mut waiting: HashMap<u64, State> = HashMap::new();
        let mut entry = State::default();
        entry.set(self.first_argument(), Some(Held::Object(0, 0)));
        entry.set(Register::RSP, Some(Held::Frame(0)));
        let mut state = Some(entry);
        let mut work = 0;
        for (position, instruction) in instructions.iter().enumerate() {
            if let Some(other) = waiting.remove(&instruction.ip()) {
                match &mut state {
                    Some(state) => state.meet(&other),
                    None => state = Some(other),
                }
            }
            if let Some(&last) = loops.get(&instruction.ip()) {
                work += last - position + 1;
                if work > MAX_LOOP_WORK {
                    self.unfinished = true;
                    return stores;
                }
                if let Some(state) = &mut state {
                    self.forget(state, &instructions[position..=last]);
                }
            }
            // Code no followed path reaches: nothing is known in it.
            let known = state.get_or_insert_with(State::default);
            self.pick(known, instruction);
            let target = jump_target(instruction).filter(|&target| inside(target));
            match instruction.flow_control() {
                FlowControl::Next => self.step(known, instruction, &mut stores),
                FlowControl::Call | FlowControl::IndirectCall => self.call(known, instruction),
                FlowControl::ConditionalBranch => {}
                _ => {
                    if let Some(target) = target {
                        meet_at(&mut waiting, target, known);
                    }
                    state = None;
                    continue;
                }
            }
            if let Some(target) = target
                && target > instruction.ip()
            {
                meet_at(&mut waiting, target, known);
            }
        }
        stores
    }

    /// Note the table of which an instruction reads the word a register
    /// tells.
    fn pick(&mut self, state: &State, instruction: &Instruction) {
        if instruction.memory_index() == Register::None || instruction.mnemonic() == Mnemonic::Lea {
            return;
        }
        let by = instruction.memory_displacement64();
        let table = match instruction.memory_base() {
            Register::None => Some(by),
            base => match state.register(base) {
                Some(Held::Number(base)) => Some(base.wrapping_add(by)),
                _ => None,
            },
        };
        if let Some(table) = table
            && self.wanted.contains_key(&table)
        {
            self.indexed.insert(table);
        }
    }

    /// Forget what `instructions` write.
    fn forget(&mut self, state: &mut State, instructions: &[Instruction]) {
        let before = state.clone();
        for instruction in instructions {
            if matches!(
                instruction.flow_control(),
                FlowControl::Call | FlowControl::IndirectCall
            ) {
                self.clobber(state);
            }
            self.written(&before, state, instruction, false);
        }
    }

    /// Forget the registers and stack slots an instruction writes. The stack
    /// pointer has its value of before at the end of a loop's round.
    fn written(
        &mut self,
        before: &State,
        state: &mut State,
        instruction: &Instruction,
        stack_pointer: bool,
    ) {
        let info = self.factory.info(instruction);
        let writes = |access: OpAccess| {
            !matches!(
                access,
                OpAccess::None | OpAccess::Read | OpAccess::CondRead | OpAccess::NoMemAccess
            )
        };
        for used in info.used_registers() {
            let full = used.register().full_register();
            if writes(used.access()) && (stack_pointer || full != Register::RSP) {
                if full.is_vector_register() {
                    state.vectors[full.number() % 16] = [None; 2];
                } else {
                    state.set(full, None);
                }
            }
        }
        for used in info.used_memory() {
            if writes(used.access()) && used.index() == Register::None {
                let at = before
                    .register(used.base())
                    .and_then(|base| add(base, used.displacement() as i64));
                state.overwrite(at, used.memory_size().size());
            }
        }
    }

    fn clobber(&self, state: &mut State) {
        for (number, held) in state.registers.iter_mut().enumerate() {
            if self.volatile(number) {
                *held = None;
            }
        }
        state.vectors = Default::default();
    }

    fn call(&self, state: &mut State, instruction: &Instruction) {
        let size = state.register(self.first_argument());
        let callee = match instruction.op0_kind() {
            OpKind::NearBranch64 => Some(instruction.near_branch64()),
            OpKind::Memory if instruction.memory_base() == Register::RIP => {
                Some(instruction.memory_displacement64())
            }
            _ => None,
        };
        self.clobber(state);
        if let Some(Held::Number(size)) = size
            && (8..=MAX_OBJECT_BYTES).contains(&size)
            && callee.is_some_and(|callee| (self.allocates)(callee))
        {
            state.set(
                Register::RAX,
                Some(Held::Object(instruction.ip().max(1), 0)),
            );
        }
    }

    fn store(&self, state: &mut State, at: Option<Held>, held: Option<Held>, stores: &mut Stores) {
        state.overwrite(at, 8);
        if let (Some(Held::Frame(at)), Some(held)) = (at, held) {
            state.frame.insert(at, held);
        }
        if let Some(Held::Number(table)) = held
            && self.wanted.contains_key(&table)
        {
            let offset = match at {
                Some(Held::Object(_, offset)) => Some(offset),
                _ => None,
            };
            stores.push((table, offset));
        }
    }

    fn step(&mut self, state: &mut State, instruction: &Instruction, stores: &mut Stores) {
        let (to, from) = (instruction.op0_kind(), instruction.op1_kind());
        let destination = instruction.op0_register();
        let immediate = matches!(
            from,
            OpKind::Immediate8
                | OpKind::Immediate32
                | OpKind::Immediate64
                | OpKind::Immediate8to64
                | OpKind::Immediate8to32
                | OpKind::Immediate32to64
        );
        let wide = destination.is_gpr64();
        // The value a move or `lea` puts in its destination.
        let value = |state: &State| -> Option<Held> {
            if immediate {
                return Some(Held::Number(instruction.immediate(1)));
            }
            match from {
                OpKind::Register => state.register(instruction.op1_register()),
                OpKind::Memory => match state.address(instruction)? {
                    Held::Frame(at) => state.frame.get(&at).copied(),
                    _ => None,
                },
                _ => None,
            }
        };
        match instruction.mnemonic() {
            Mnemonic::Mov if to == OpKind::Register && general(destination).is_some() => {
                let held = value(state).filter(|held| {
                    wide || matches!(held, Held::Number(value) if *value <= u64::from(u32::MAX))
                });
                state.set(destination, held);
            }
            Mnemonic::Mov
                if to == OpKind::Memory
                    && instruction.memory_size().size() == 8
                    && (immediate || instruction.op1_register().is_gpr64()) =>
            {
                let at = state.address(instruction);
                let held = value(state);
                self.store(state, at, held, stores);
            }
            Mnemonic::Lea if wide => {
                let held = state.address(instruction);
                state.set(destination, held);
            }
            Mnemonic::Push => {
                let held = (to == OpKind::Register && wide)
                    .then(|| state.register(destination))
                    .flatten();
                let at = state
                    .register(Register::RSP)
                    .and_then(|stack| add(stack, -8));
                state.set(Register::RSP, at);
                state.overwrite(at, 8);
                if let (Some(Held::Frame(at)), Some(held)) = (at, held) {
                    state.frame.insert(at, held);
                }
            }
            Mnemonic::Pop if to == OpKind::Register && wide => {
                let stack = state.register(Register::RSP);
                let held = match stack {
                    Some(Held::Frame(at)) => state.frame.get(&at).copied(),
                    _ => None,
                };
                state.set(Register::RSP, stack.and_then(|stack| add(stack, 8)));
                state.set(destination, held);
            }
            Mnemonic::Add | Mnemonic::Sub if to == OpKind::Register && wide && immediate => {
                let by = instruction.immediate(1) as i64;
                let by = if instruction.mnemonic() == Mnemonic::Sub {
                    by.wrapping_neg()
                } else {
                    by
                };
                let held = state.register(destination).and_then(|held| add(held, by));
                state.set(destination, held);
            }
            // An aligned stack: how far it moved is not known, so its slots
            // are none of those before.
            Mnemonic::And if destination == Register::RSP => {
                let held = match state.register(Register::RSP) {
                    Some(Held::Frame(at)) => Some(Held::Frame(at.saturating_sub(1 << 40))),
                    _ => None,
                };
                state.set(Register::RSP, held);
            }
            // Two pointers in one vector register, stored together.
            Mnemonic::Movq | Mnemonic::Vmovq
                if destination.is_xmm() && from == OpKind::Register =>
            {
                let held = state.register(instruction.op1_register());
                state.vectors[destination.number() % 16] = [held, None];
            }
            Mnemonic::Punpcklqdq if destination.is_xmm() && from == OpKind::Register => {
                let high = state.vectors[instruction.op1_register().number() % 16][0];
                state.vectors[destination.number() % 16][1] = high;
            }
            Mnemonic::Movaps | Mnemonic::Movups | Mnemonic::Movdqa | Mnemonic::Movdqu
                if to == OpKind::Memory && instruction.op1_register().is_xmm() =>
            {
                let at = state.address(instruction);
                let [low, high] = state.vectors[instruction.op1_register().number() % 16];
                self.store(state, at, low, stores);
                self.store(state, at.and_then(|at| add(at, 8)), high, stores);
            }
            _ => {
                let before = state.clone();
                self.written(&before, state, instruction, true);
            }
        }
    }
}

fn meet_at(waiting: &mut HashMap<u64, State>, target: u64, state: &State) {
    waiting
        .entry(target)
        .and_modify(|known| known.meet(state))
        .or_insert_with(|| state.clone());
}

fn jump_target(instruction: &Instruction) -> Option<u64> {
    (matches!(
        instruction.flow_control(),
        FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch
    ) && instruction.op0_kind() == OpKind::NearBranch64)
        .then(|| instruction.near_branch64())
}

/// A name of a function that allocates memory for an object.
fn allocator(name: &str) -> bool {
    ["_Znw", "??2@", "malloc", "operator new"]
        .iter()
        .any(|known| name.contains(known))
}

/// The words of tables already read, with their headers: ends by start.
pub(super) struct Covered(BTreeMap<u64, u64>);

impl Covered {
    /// `headers`: the tables without RTTI have the Itanium header.
    pub(super) fn new<'t>(tables: impl Iterator<Item = &'t Vtable>, headers: bool) -> Self {
        let mut spans = BTreeMap::new();
        for table in tables {
            let header = match table.source {
                Source::MsvcRtti => 8,
                Source::VtableStore if !headers => 0,
                _ => 16,
            };
            spans.insert(
                table.address.saturating_sub(header),
                table.address.saturating_add(8 * table.slots.len() as u64),
            );
        }
        Self(spans)
    }

    pub(super) fn holds(&self, address: u64) -> bool {
        self.0
            .range(..=address)
            .next_back()
            .is_some_and(|(_, &end)| address < end)
    }

    fn after(&self, address: u64) -> Option<u64> {
        self.0.range(address..).next().map(|(&start, _)| start)
    }
}

/// The function a word of data holds, by its value or by the symbol the
/// loader binds it to.
pub(super) fn function_word(data: &Data, at: u64) -> bool {
    match data.pointer(at) {
        Some(value) => data.is_code(value),
        None => data.bound(at).is_some_and(|name| !name.starts_with("_ZT")),
    }
}

/// [`function_word`]'s function, as a slot.
fn function_at(data: &Data, at: u64) -> Option<SlotTarget> {
    if let Some(value) = data.pointer(at) {
        return data.is_code(value).then_some(SlotTarget::Code(value));
    }
    data.bound(at)
        .filter(|name| !name.starts_with("_ZT"))
        .map(|name| SlotTarget::Import(name.to_owned()))
}

/// The function addresses directly behind a table that ends only because
/// code or data uses the address there. They are more slots of the table, or
/// other data (a table without RTTI, an array). None where the end is
/// certain: a word that is no function address, a table that is listed
/// (`listed`), an address that a symbol names, or the end of the section or
/// of the table's own sized symbol.
pub(super) fn possible_slots(
    image: &Image,
    data: &Data,
    starts: &Starts,
    groups: &Groups,
    listed: &BTreeSet<u64>,
    table: &Vtable,
) -> Vec<SlotTarget> {
    if !ends_at_use(table) || groups.end_of(table.address).is_some() {
        return Vec::new();
    }
    let limit = starts.limit(image, table.address);
    (table.slots.len()..=MAX_SLOTS)
        .map(|slot| table.address.saturating_add(8 * slot as u64))
        .take_while(|&at| {
            at < limit && (at == table.address || !listed.contains(&at) && !starts.named(at))
        })
        .map_while(|at| function_at(data, at))
        .collect()
}

/// Whether the slots end where they ran into an address in use. The reader
/// of tables without RTTI calls that `next_table` too.
pub(super) fn ends_at_use(table: &Vtable) -> bool {
    matches!(table.end, "referenced" | "next_symbol")
        || table.source == Source::VtableStore && table.end == "next_table"
}

/// The start of every run of function addresses in data that code does not
/// write, that may be a vtable and is in none of the tables read.
///
/// The Itanium header before a table is a number and the typeinfo, a zero
/// without type information; before a function it can also be a null slot.
/// The Microsoft ABI has no header without type information: there every run
/// counts but words that code only reads (pointers of the run-time library
/// and the control-flow guard) and those behind a zero whose address is taken
/// (its lists of functions to call, which start with a zero).
#[allow(clippy::too_many_arguments)]
fn runs(
    data: &Data,
    places: &Places,
    symbols: &Symbols,
    groups: &Groups,
    covered: &Covered,
    taken: &HashSet<u64>,
    read: &HashSet<u64>,
    written: &HashSet<u64>,
    headers: bool,
) -> Vec<u64> {
    let mut starts = Vec::new();
    let mut previous = None;
    let slot = |at: u64| function_word(data, at) && (taken.contains(&at) || !read.contains(&at));
    for word in data.words() {
        if !places.hold(word) || written.contains(&word) || !slot(word) {
            continue;
        }
        let first = previous != word.checked_sub(8) || taken.contains(&word);
        previous = Some(word);
        if !first
            || covered.holds(word)
            || groups.end_of(word).is_some()
            || named_otherwise(symbols, word)
        {
            continue;
        }
        let possible = if headers {
            after_header(data, word)
        } else {
            taken.contains(&word)
                || word
                    .checked_sub(8)
                    .is_none_or(|before| !taken.contains(&before) || data.raw64(before) != Some(0))
        };
        if possible {
            starts.push(word);
        }
    }
    starts
}

/// Whether the two words before an address can be the header of an Itanium
/// table, or null slots after it.
fn after_header(data: &Data, table: u64) -> bool {
    let Some(typeinfo) = table.checked_sub(8) else {
        return false;
    };
    let known = data
        .bound(typeinfo)
        .is_some_and(|name| name.starts_with("_ZTI"))
        || data.pointer(typeinfo).is_some_and(|value| {
            value == 0 && !data.relocated(typeinfo) || value != 0 && type_object(data, value)
        });
    known
        && table
            .checked_sub(16)
            .is_some_and(|top| !data.relocated(top) && data.raw64(top).is_some())
}

/// The tables of function addresses that no type information or vtable
/// symbol explains.
#[allow(clippy::too_many_arguments)]
pub(super) fn tables(
    image: &Image,
    data: &Data,
    symbols: &Symbols,
    groups: &Groups,
    covered: &Covered,
    starts: &Starts,
    index: &FunctionIndex,
    refs: &QuickRefs,
    model: &ClassModel,
) -> Found {
    let elf = image.info.format == "elf";
    let headers = elf || image.info.format == "macho";
    let sections = ReadOnly::of(image);
    let places = Places::of(image);
    let mut found = Found::default();
    let mut wanted: HashMap<u64, Vtable> = model
        .vtables
        .iter()
        .filter(|table| table.source == Source::VtableStore)
        .filter(|table| groups.end_of(table.address).is_none())
        .map(|table| (table.address, table.clone()))
        .collect();
    // The words whose address code or data holds, and those code reads.
    let mut taken: HashSet<u64> = HashSet::new();
    let mut read: HashSet<u64> = HashSet::new();
    let mut written: HashSet<u64> = HashSet::new();
    let mut referenced: BTreeSet<u64> = BTreeSet::new();
    for row in (0..refs.len()).map(|at| refs.row(at)) {
        if row.target % 8 != 0 {
            continue;
        }
        match row.kind {
            RefKind::DataAddress | RefKind::ImmediateAddress => {
                referenced.insert(row.target);
                if places.hold(row.target) {
                    taken.insert(row.target);
                }
            }
            RefKind::DataRead | RefKind::IndirectCallSlot | RefKind::IndirectJumpSlot => {
                read.insert(row.target);
            }
            RefKind::DataWrite | RefKind::DataReadWrite => {
                written.insert(row.target);
            }
            _ => {}
        }
    }
    // A zero may be the first slot of a table whose address is beside
    // others in data (the table of tables of a class with virtual bases).
    let mut empty: BTreeSet<u64> = BTreeSet::new();
    let zero = |at: u64| data.raw64(at) == Some(0) && !data.relocated(at);
    for word in data.words() {
        let target = |at: u64| {
            data.pointer(at)
                .filter(|&value| value % 8 == 0 && !data.is_code(value) && places.hold(value))
        };
        let Some(value) = target(word) else {
            continue;
        };
        if function_word(data, value) {
            taken.insert(value);
        } else if headers
            && zero(value)
            && !covered.holds(value)
            && groups.end_of(value).is_none()
            && after_header(data, value)
            && [word.wrapping_sub(8), word.wrapping_add(8)]
                .into_iter()
                .filter_map(target)
                .any(|other| {
                    other != value
                        && (covered.holds(other)
                            || function_word(data, other) && after_header(data, other))
                })
        {
            empty.insert(value);
        }
    }
    let mut functions: BTreeSet<u32> = BTreeSet::new();
    if image.info.architecture == "x86_64" {
        for &target in &referenced {
            if wanted.contains_key(&target) || groups.end_of(target).is_some() {
                continue;
            }
            if let Some(table) = candidate(image, data, model, starts, covered, target) {
                wanted.insert(target, table);
            } else if headers && zero(target) && places.hold(target) && after_header(data, target) {
                // Null slots first: the table is listed from its first
                // function, unless that has a reference of its own.
                let first = (1..=MAX_SLOTS as u64)
                    .map_while(|slot| target.checked_add(8 * slot))
                    .find(|&at| !zero(at));
                if let Some(first) = first
                    && !taken.contains(&first)
                    && let Some(table) = candidate(image, data, model, starts, covered, first)
                {
                    found.open.insert(first);
                    wanted.insert(target, table);
                }
            }
        }
        for row in (0..refs.len()).map(|at| refs.row(at)) {
            if matches!(row.kind, RefKind::DataAddress | RefKind::ImmediateAddress)
                && let Some(function) = row.function
                && wanted.contains_key(&row.target)
            {
                functions.insert(function);
            }
        }
    }
    let allocates = |callee: u64| {
        if let Some(name) = symbols.imports.get(&callee) {
            return allocator(name);
        }
        match index
            .at_entry(callee)
            .and_then(|function| index.function_name(&function))
        {
            Some(name) => allocator(name.name),
            // Without symbols the size it is given has to do.
            None => true,
        }
    };
    let mut follow = Follow {
        microsoft: !elf,
        wanted: &wanted,
        allocates: &allocates,
        factory: InstructionInfoFactory::new(),
        indexed: HashSet::new(),
        unfinished: false,
    };
    let mut proven: HashSet<u64> = HashSet::new();
    let mut stored: HashSet<u64> = HashSet::new();
    let mut left = MAX_INSTRUCTIONS;
    for ordinal in functions {
        let function = index.function(ordinal as usize);
        let size = function.end.saturating_sub(function.address);
        if size == 0 || size > MAX_FUNCTION_BYTES {
            found.unfollowed = true;
            continue;
        }
        // At least a byte for each instruction.
        let Some(after) = left.checked_sub(size as usize) else {
            found.unfollowed = true;
            break;
        };
        let Some(code) = read_code(image, function.address, size as usize) else {
            found.unfollowed = true;
            continue;
        };
        left = after;
        for (table, offset) in follow.function(&code, function.address) {
            stored.insert(table);
            if offset.is_some_and(|offset| {
                if elf {
                    has_header(data, table, offset)
                } else {
                    offset == 0
                }
            }) && sections.holds(table)
                && !named_otherwise(symbols, table)
            {
                proven.insert(table);
            }
        }
    }
    let known: HashSet<u64> = model
        .vtables
        .iter()
        .filter(|table| table.source == Source::VtableStore)
        .map(|table| table.address)
        .collect();
    found.unfollowed |= follow.unfinished;
    let arrays = follow.indexed;
    let mut listed: HashSet<u64> = HashSet::new();
    let mut all: Vec<(u64, Vtable)> = wanted.into_iter().collect();
    all.sort_by_key(|(target, _)| *target);
    for (target, table) in all {
        if listed.contains(&table.address) {
            continue;
        }
        if proven.contains(&target) && !arrays.contains(&target) {
            listed.insert(table.address);
            found.tables.push(table);
        } else if known.contains(&target)
            || proven.contains(&target)
            || stored.contains(&target) && table.slots.len() > 1
        {
            listed.insert(table.address);
            found.doubtful.push(table);
        }
    }
    // Whatever else may be a table is counted.
    for pointer in image.pe_guard_pointers() {
        taken.remove(&pointer);
        read.insert(pointer);
    }
    let rest: Vec<u64> = runs(
        data, &places, symbols, groups, covered, &taken, &read, &written, headers,
    )
    .into_iter()
    .filter(|start| !listed.contains(start))
    .collect();
    let objects = if elf && !(rest.is_empty() && empty.is_empty()) {
        Objects::of(image)
    } else {
        Objects::default()
    };
    let within = Covered::new(found.tables.iter().chain(&found.doubtful), headers);
    for start in rest {
        if within.holds(start) || objects.hold(start) {
            continue;
        }
        if let Some(table) = candidate(image, data, model, starts, covered, start) {
            found.doubtful.push(table);
        } else {
            found.empty += 1;
        }
    }
    found.empty += empty
        .iter()
        .filter(|&&at| !within.holds(at) && !objects.hold(at))
        .count();
    found
}

/// The addresses for which `wanted` holds that x86-64 code adds to a
/// register in a memory operand (`[reg*8+address]`). The reference index
/// leaves them out. An image that is not moved can hold the address itself,
/// and Microsoft code the distance from the image's start, which the function
/// then loads. False when some code was not read.
pub(super) fn indexed_addresses(
    image: &Image,
    index: &FunctionIndex,
    moved: bool,
    wanted: &dyn Fn(u64) -> bool,
) -> (BTreeSet<u64>, bool) {
    let mut found = BTreeSet::new();
    let mut complete = true;
    let base = image.pe_image_base();
    if image.info.architecture != "x86_64" || moved && base.is_none() {
        return (found, complete);
    }
    let (low, high) = image
        .info
        .segments
        .iter()
        .filter(|segment| !segment.executable)
        .fold((u64::MAX, 0), |(low, high), segment| {
            (
                low.min(segment.address),
                high.max(segment.address.saturating_add(segment.memory_size)),
            )
        });
    let possible = |address: u64| {
        address.is_multiple_of(8) && (low..high).contains(&address) && wanted(address)
    };
    let from_base = |value: u64| {
        let address = base?.checked_add(value)?;
        (value < 1 << 31 && possible(address)).then_some(address)
    };
    let direct = |value: u64| (!moved && value < 1 << 31 && possible(value)).then_some(value);
    for function in (0..index.len()).map(|ordinal| index.function(ordinal)) {
        let size = function.end.saturating_sub(function.address);
        if size < 5 {
            continue;
        }
        let code = (size <= MAX_FUNCTION_BYTES)
            .then(|| read_code(image, function.address, size as usize))
            .flatten();
        let Some(code) = code else {
            complete = false;
            continue;
        };
        // Few functions have such bytes at all.
        let any = code.windows(4).any(|bytes| {
            let value = u64::from(u32::from_le_bytes(bytes.try_into().unwrap_or_default()));
            value % 8 == 0 && (direct(value).is_some() || from_base(value).is_some())
        });
        if !any {
            continue;
        }
        let mut loads_base = false;
        let mut distances = Vec::new();
        for instruction in Decoder::with_ip(64, &code, function.address, DecoderOptions::NONE) {
            if instruction.is_ip_rel_memory_operand() {
                loads_base |= instruction.mnemonic() == Mnemonic::Lea
                    && Some(instruction.ip_rel_memory_address()) == base;
                continue;
            }
            if instruction.memory_base() == Register::None
                && instruction.memory_index() == Register::None
                || instruction.memory_displ_size() < 4
                || matches!(instruction.segment_prefix(), Register::FS | Register::GS)
            {
                continue;
            }
            let value = instruction.memory_displacement64();
            found.extend(direct(value));
            distances.extend(from_base(value));
        }
        if loads_base {
            found.extend(distances);
        }
    }
    (found, complete)
}

/// Data that a symbol names and does not call a vtable, by its size.
#[derive(Default)]
struct Objects(Vec<(u64, u64)>);

impl Objects {
    fn of(image: &Image) -> Self {
        let mut spans = image
            .elf_object_extents(super::MAX_OBJECTS)
            .unwrap_or_default();
        spans.sort_unstable();
        // Ends that do not go back: the last span that starts before an
        // address then tells whether any holds it.
        let mut end = 0;
        for span in &mut spans {
            end = span.1.max(end);
            span.1 = end;
        }
        Self(spans)
    }

    fn hold(&self, address: u64) -> bool {
        let at = self.0.partition_point(|&(start, _)| start <= address);
        at > 0 && address < self.0[at - 1].1
    }
}

fn read_code(image: &Image, address: u64, size: usize) -> Option<Vec<u8>> {
    let mut code = Vec::with_capacity(size);
    while code.len() < size {
        let chunk = image
            .read_code(
                address.checked_add(code.len() as u64)?,
                (size - code.len()).min(super::READ_WINDOW),
            )
            .ok()?;
        if chunk.is_empty() {
            return None;
        }
        code.extend_from_slice(&chunk);
    }
    code.truncate(size);
    Some(code)
}

/// The function addresses from `target` on, up to other data that something
/// refers to or names.
#[allow(clippy::too_many_arguments)]
fn candidate(
    image: &Image,
    data: &Data,
    model: &ClassModel,
    starts: &Starts,
    covered: &Covered,
    target: u64,
) -> Option<Vtable> {
    let slot_at = |at: u64| function_at(data, at);
    slot_at(target)?;
    // Inside a table already known.
    if covered.holds(target)
        || model
            .by_address
            .range(..=target)
            .next_back()
            .is_some_and(|(&start, &table)| {
                target < start + 8 * model.vtables[table].slots.len().max(1) as u64
            })
    {
        return None;
    }
    let after = target.checked_add(8)?;
    let mut stop = starts.end(image, target).0;
    let next = [
        model.by_address.range(after..).next().map(|(&at, _)| at),
        covered.after(after),
    ];
    for next in next.into_iter().flatten() {
        stop = stop.min(next);
    }
    let mut slots = Vec::new();
    let mut end = "non_code_word";
    loop {
        let at = target + 8 * slots.len() as u64;
        if at >= stop {
            end = "referenced";
            break;
        }
        let Some(slot) = slot_at(at) else {
            // Slots of an abstract class, or the next table's header.
            if image.info.format != "pe" && data.raw64(at) == Some(0) && !data.relocated(at) {
                end = "zero_words";
            }
            break;
        };
        if slots.len() == MAX_SLOTS {
            end = "slot_bound";
            break;
        }
        slots.push(slot);
    }
    (!slots.is_empty()).then_some(Vtable {
        address: target,
        class: None,
        offset: 0,
        header: None,
        slots,
        end,
        source: Source::VtableStore,
        stores: Vec::new(),
    })
}

/// Whether the two words before a table are the header g++ writes for the
/// table of the subobject at `offset`: the offset to the top, and a zero or
/// the address of a typeinfo that was not recognized.
fn has_header(data: &Data, table: u64, offset: i64) -> bool {
    let word = |before: u64| {
        let at = table.checked_sub(before)?;
        (!data.relocated(at)).then(|| data.raw64(at)).flatten()
    };
    let typeinfo = table
        .checked_sub(8)
        .and_then(|at| data.pointer(at))
        .is_some_and(|value| {
            value == 0 && word(8) == Some(0) || value != 0 && type_object(data, value)
        });
    offset >= 0 && typeinfo && word(16) == Some(offset.wrapping_neg() as u64)
}

/// The data that can hold tables. A vtable is read-only, but a linker can be
/// told to put constants in a section that the program can write.
struct Places(Vec<(u64, u64)>);

impl Places {
    fn of(image: &Image) -> Self {
        // Lists for the loader, its own tables, and unwind data.
        let other = |name: &str| {
            [
                ".got",
                ".plt",
                ".init_array",
                ".fini_array",
                ".preinit_array",
                ".ctors",
                ".dtors",
                ".dynamic",
                ".dyn",
                ".gnu",
                ".rel",
                ".hash",
                ".note",
                ".interp",
                ".eh_frame",
                ".gcc_except_table",
            ]
            .iter()
            .any(|prefix| name.starts_with(prefix))
        };
        let mut spans: Vec<(u64, u64)> = image
            .named_data_section_ranges()
            .into_iter()
            .filter(|(name, ..)| !other(name))
            .map(|(_, start, end)| (start, end))
            .collect();
        if spans.is_empty() {
            spans = image
                .info
                .segments
                .iter()
                .map(|segment| {
                    (
                        segment.address,
                        segment.address.saturating_add(segment.memory_size),
                    )
                })
                .collect();
        }
        spans.sort_unstable();
        Self(spans)
    }

    fn hold(&self, address: u64) -> bool {
        let at = self.0.partition_point(|&(start, _)| start <= address);
        at > 0 && address < self.0[at - 1].1
    }
}

/// Whether data at an address can be a typeinfo: its second word points to
/// its name.
fn type_object(data: &Data, address: u64) -> bool {
    address.is_multiple_of(8)
        && data.contains(address)
        && address
            .checked_add(8)
            .and_then(|name| data.pointer(name))
            .is_some_and(|name| data.contains(name))
}

/// The data the program cannot change once loaded. All data of an ELF image
/// without section headers, and of a Mach-O image, whose constants may lie
/// in a segment the loader closes later.
pub(super) struct ReadOnly(Option<Vec<(u64, u64)>>);

impl ReadOnly {
    pub(super) fn of(image: &Image) -> Self {
        let mut spans: Vec<(u64, u64)> = match image.info.format.as_str() {
            "elf" => image
                .named_data_section_ranges()
                .into_iter()
                .filter(|(name, ..)| {
                    name.starts_with(".rodata") || name.starts_with(".data.rel.ro")
                })
                .map(|(_, start, end)| (start, end))
                .collect(),
            "macho" => Vec::new(),
            _ => image
                .info
                .segments
                .iter()
                .filter(|segment| !segment.writable)
                .map(|segment| {
                    (
                        segment.address,
                        segment.address.saturating_add(segment.memory_size),
                    )
                })
                .collect(),
        };
        spans.sort_unstable();
        let known = !spans.is_empty() || !matches!(image.info.format.as_str(), "elf" | "macho");
        Self(known.then_some(spans))
    }

    pub(super) fn holds(&self, address: u64) -> bool {
        self.0.as_ref().is_none_or(|spans| {
            let at = spans.partition_point(|&(start, _)| start <= address);
            at > 0 && address < spans[at - 1].1
        })
    }
}

/// Whether a symbol names the data and does not call it a vtable.
fn named_otherwise(symbols: &Symbols, address: u64) -> bool {
    symbols.data.get(&address).is_some_and(|names| {
        !names
            .iter()
            .any(|name| name.starts_with("_ZTV") || name.starts_with("??_7"))
    })
}
