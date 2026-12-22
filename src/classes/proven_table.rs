//! What proves that a table is a class's vtable.
//!
//! An MSVC table is found by its complete object locator, and an Itanium one
//! inside a `_ZTV` symbol is what the symbol says. Without the symbol an
//! Itanium table is only a header, an offset word and a `type_info` pointer,
//! before words that are code addresses, and a program's own data can look
//! the same: `struct { long long flags; const std::type_info *type; Make
//! make; }` with `flags` 0. Such a table needs both slots that hold code and
//! a constructor or destructor that puts its address at the start of an
//! object. That a store is one in a constructor, and not `r->entries =
//! row.make`, is shown in one of four ways ([`Prover::basis`]).

use std::{
    collections::{BTreeSet, HashMap},
    rc::Rc,
};

use iced_x86::{
    Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory, Mnemonic, OpAccess,
    OpKind, Register,
};

use super::{ClassModel, SlotTarget, Source, Vtable};
use crate::{
    function_index::{Containing, FunctionIndex},
    image::Image,
};

/// Functions that take a table's address read for one table.
const MAX_FUNCTIONS: usize = 32;
/// Bytes read of one function.
const MAX_BYTES: usize = 4096;
/// Bases followed from one class.
const MAX_BASES: usize = 256;
/// Tables proven one from the other.
const MAX_CHAIN: usize = 3;
/// Tables tried as the proof of one.
const MAX_RELATED: usize = 8;

/// An address as an unknown value, named by a number, and a distance.
type Place = (usize, i64);

/// What a function does with objects.
#[derive(Default)]
struct Reading {
    /// Vtable addresses stored: the table, and where.
    stores: Vec<(u64, Place)>,
    /// Functions called (or jumped to last) on an object: the function, and
    /// the address of the object, its first argument.
    calls: Vec<(u64, Place)>,
    /// The values the stack pointer had. A place there may hold one object
    /// after another.
    stack: BTreeSet<usize>,
}

/// The number of the function's own first argument.
const FIRST_ARGUMENT: usize = 0;

/// The proofs of one image's tables.
pub(super) struct Prover<'a> {
    image: &'a Image,
    index: &'a FunctionIndex,
    model: &'a ClassModel,
    read: HashMap<u64, Rc<Reading>>,
}

impl<'a> Prover<'a> {
    pub(super) fn new(image: &'a Image, index: &'a FunctionIndex, model: &'a ClassModel) -> Self {
        Self {
            image,
            index,
            model,
            read: HashMap::new(),
        }
    }

    /// Why the table at `address` is a vtable of the class its header names,
    /// or `None` where that is not proven:
    ///
    /// - `locator`: an MSVC complete object locator;
    /// - `symbol`: an ELF `_ZTV` symbol covers it;
    /// - `destructor`: the functions of two slots in a row put the table's
    ///   address into the object they are called on, or one does and the
    ///   other calls it on that object, as the complete and the deleting
    ///   destructor do;
    /// - `subobjects`: a function puts it and another table of the class
    ///   into one object, as far apart as the tables' offset words say,
    ///   where the class's `type_info` has a base at that offset;
    /// - `pure_virtual`: a slot is the runtime's `__cxa_pure_virtual`, which
    ///   only a compiler puts into a table, and a function puts the table's
    ///   address into an object;
    /// - `base_vtable`: a function puts it into the place in an object that
    ///   holds, before or after, a proven vtable of a base of the class, or
    ///   of a class derived from it, as the `type_info` places them. The
    ///   stack does not count: another object may have had the place.
    ///
    /// The last four are read on x86-64 only.
    pub(super) fn basis(&mut self, address: u64) -> Option<&'static str> {
        self.basis_within(address, MAX_CHAIN)
    }

    fn basis_within(&mut self, address: u64, chain: usize) -> Option<&'static str> {
        let model = self.model;
        let table = &model.vtables[*model.by_address.get(&address)?];
        match table.source {
            Source::MsvcRtti => return Some("locator"),
            Source::ItaniumRtti => {}
            _ => return None,
        }
        if model.symbol_vtables.contains(&address) {
            return Some("symbol");
        }
        if self.image.info.architecture != "x86_64" || !holds_code(table) {
            return None;
        }
        let class = table.class?;
        // Code may compute the address from that of another table of the
        // class, and then only that one counts as taken there. Those that
        // name this table come first where not all are read.
        let rest: BTreeSet<u64> = model.classes[class]
            .vtables
            .iter()
            .flat_map(|&other| &model.vtables[other].stores)
            .copied()
            .filter(|function| !table.stores.contains(function))
            .collect();
        let functions: Vec<u64> = table
            .stores
            .iter()
            .copied()
            .chain(rest)
            .take(MAX_FUNCTIONS)
            .collect();
        if self.has_destructors(table) {
            return Some("destructor");
        }
        let mut stored = Vec::new();
        for function in functions {
            let reading = self.reading(function);
            for &(_, place) in reading.stores.iter().filter(|store| store.0 == address) {
                if reading.stores.iter().any(|&(other, at)| {
                    at.0 == place.0 && self.are_subobjects(table, other, at.1.checked_sub(place.1))
                }) {
                    return Some("subobjects");
                }
                stored.push((Rc::clone(&reading), place));
            }
        }
        if !stored.is_empty() && table.slots.iter().any(is_pure) {
            return Some("pure_virtual");
        }
        if chain == 0 {
            return None;
        }
        let mut related = BTreeSet::new();
        for (reading, place) in stored {
            if reading.stack.contains(&place.0) {
                continue;
            }
            let mut at_place = |table: u64, at: Place| {
                if at == place && table != address {
                    related.insert(table);
                }
            };
            for &(table, at) in &reading.stores {
                at_place(table, at);
            }
            for &(callee, object) in &reading.calls {
                if object.0 != place.0 {
                    continue;
                }
                for &(table, (value, at)) in &self.reading(callee).stores {
                    if value == FIRST_ARGUMENT
                        && let Some(at) = object.1.checked_add(at)
                    {
                        at_place(table, (object.0, at));
                    }
                }
            }
        }
        related
            .into_iter()
            .filter(|&other| self.are_related(table, other))
            .collect::<Vec<_>>()
            .into_iter()
            .take(MAX_RELATED)
            .any(|other| self.basis_within(other, chain - 1).is_some())
            .then_some("base_vtable")
    }

    /// Whether two slots in a row hold the complete and the deleting
    /// destructor of an object `table` belongs to.
    fn has_destructors(&mut self, table: &Vtable) -> bool {
        let own = (FIRST_ARGUMENT, 0);
        table.slots.windows(2).any(|pair| {
            let &[SlotTarget::Code(complete), SlotTarget::Code(deleting)] = pair else {
                return false;
            };
            if complete == deleting || !table.stores.contains(&complete) {
                return false;
            }
            let store = (table.address, own);
            self.reading(complete).stores.contains(&store) && {
                let deleting = self.reading(deleting);
                deleting.stores.contains(&store) || deleting.calls.contains(&(complete, own))
            }
        })
    }

    /// Whether `other` is the table of another subobject of `table`'s class
    /// and belongs `distance` after it in an object.
    fn are_subobjects(&self, table: &Vtable, other: u64, distance: Option<i64>) -> bool {
        let model = self.model;
        let Some(&index) = model.by_address.get(&other) else {
            return false;
        };
        let other = &model.vtables[index];
        let (first, second) = (
            table.offset.min(other.offset),
            table.offset.max(other.offset),
        );
        table.class.is_some_and(|class| {
            other.class == Some(class)
                && other.source == Source::ItaniumRtti
                && first == 0
                && second > 0
                && distance == other.offset.checked_sub(table.offset)
                && holds_code(other)
                && has_base_at(model, class, None, second)
        })
    }

    /// Whether `table` and the table `other`, whose addresses the same place
    /// of an object holds in turn, belong to a class and a base of it that
    /// share that place.
    fn are_related(&self, table: &Vtable, other: u64) -> bool {
        let model = self.model;
        let Some(&index) = model.by_address.get(&other) else {
            return false;
        };
        let other = &model.vtables[index];
        let (Some(class), Some(related), Some(distance)) = (
            table.class,
            other.class,
            table.offset.checked_sub(other.offset),
        ) else {
            return false;
        };
        table.offset >= 0
            && other.offset >= 0
            && (has_base_at(model, class, Some(related), distance)
                || distance
                    .checked_neg()
                    .is_some_and(|distance| has_base_at(model, related, Some(class), distance)))
    }

    fn reading(&mut self, function: u64) -> Rc<Reading> {
        if let Some(read) = self.read.get(&function) {
            return Rc::clone(read);
        }
        let read = Rc::new(read_function(self.image, self.index, self.model, function));
        self.read.insert(function, Rc::clone(&read));
        read
    }
}

/// Whether the table's first slot holds code. One that is null, or bound to
/// anything else, needs a pure slot after it: an abstract class.
fn holds_code(table: &Vtable) -> bool {
    matches!(table.slots.first(), Some(SlotTarget::Code(_))) || table.slots.iter().any(is_pure)
}

/// Whether the loader binds the slot to the runtime's pure-virtual routine.
fn is_pure(slot: &SlotTarget) -> bool {
    matches!(slot, SlotTarget::Import(name) if name.split('@').next() == Some("__cxa_pure_virtual"))
}

/// Whether the `type_info` of `class` has a base (`wanted`, or any) at
/// `offset`, directly or through bases that lie at known offsets.
fn has_base_at(model: &ClassModel, class: usize, wanted: Option<usize>, offset: i64) -> bool {
    let mut work = vec![(class, 0i64)];
    let mut read = 0;
    while let Some((class, at)) = work.pop() {
        for base in &model.classes[class].bases {
            read += 1;
            if read > MAX_BASES {
                return false;
            }
            if base.virtual_base || !base.direct {
                continue;
            }
            let Some(at) = at.checked_add(base.offset) else {
                continue;
            };
            if at == offset && (wanted.is_none() || base.class == wanted) {
                return true;
            }
            if let Some(class) = base.class {
                work.push((class, at));
            }
        }
    }
    false
}

/// What the x86-64 function at `start` stores and calls. After a jump,
/// taken or not, nothing is known of what the registers hold, so all that is
/// said of one value happens on one path. A call keeps the registers the ABI
/// has it keep.
fn read_function(image: &Image, index: &FunctionIndex, model: &ClassModel, start: u64) -> Reading {
    let mut found = Reading::default();
    let starts = |address: u64| match index.containing(address) {
        Containing::Inside(function) => Some(function).filter(|found| found.address == address),
        _ => None,
    };
    let Some(function) = starts(start) else {
        return found;
    };
    let length = usize::try_from(function.end.saturating_sub(start))
        .unwrap_or(MAX_BYTES)
        .min(MAX_BYTES);
    let Ok(bytes) = image.read_code(start, length) else {
        return found;
    };
    let windows = image.info.format == "pe";
    let first = if windows {
        Register::RCX
    } else {
        Register::RDI
    };
    let kept = |register: usize| {
        let register = Register::RAX + register as u32;
        matches!(
            register,
            Register::RBX
                | Register::RBP
                | Register::RSP
                | Register::R12
                | Register::R13
                | Register::R14
                | Register::R15
        ) || (windows && matches!(register, Register::RSI | Register::RDI))
    };
    let mut factory = InstructionInfoFactory::new();
    let mut decoder = Decoder::with_ip(64, &bytes, start, DecoderOptions::NONE);
    let mut instruction = Instruction::default();
    // For each 64-bit register: the constant address it holds, and what it
    // holds as a place.
    let mut constants: [Option<u64>; 16] = [None; 16];
    let mut next = FIRST_ARGUMENT + 1;
    let mut places: [Place; 16] = [(0, 0); 16];
    let mut fresh = || {
        next += 1;
        (next, 0)
    };
    for place in &mut places {
        *place = fresh();
    }
    places[first.number()] = (FIRST_ARGUMENT, 0);
    let table = |address: u64| model.by_address.contains_key(&address).then_some(address);
    while decoder.can_decode() {
        found.stack.insert(places[Register::RSP.number()].0);
        decoder.decode_out(&mut instruction);
        if instruction.is_invalid() {
            break;
        }
        let flow = instruction.flow_control();
        if flow != FlowControl::Next {
            let direct = matches!(flow, FlowControl::Call | FlowControl::UnconditionalBranch)
                && instruction.op0_kind() == OpKind::NearBranch64;
            if direct && starts(instruction.near_branch64()).is_some() {
                found
                    .calls
                    .push((instruction.near_branch64(), places[first.number()]));
            }
            let call = matches!(flow, FlowControl::Call | FlowControl::IndirectCall);
            for register in 0..16 {
                if !(call && kept(register)) {
                    constants[register] = None;
                    places[register] = fresh();
                }
            }
            continue;
        }
        let plain_move = instruction.mnemonic() == Mnemonic::Mov;
        let source = instruction.op1_register();
        let base = instruction.memory_base();
        let based = base.is_gpr64()
            && instruction.memory_index() == Register::None
            && instruction.segment_prefix() == Register::None;
        let addressed = based.then(|| {
            let (value, at) = places[base.number()];
            (
                value,
                at.wrapping_add(instruction.memory_displacement64() as i64),
            )
        });
        if plain_move
            && instruction.op0_kind() == OpKind::Memory
            && instruction.memory_size().size() == 8
            && let Some(place) = addressed
        {
            let value = match instruction.op1_kind() {
                OpKind::Register if source.is_gpr64() => constants[source.number()],
                OpKind::Immediate32to64 => Some(instruction.immediate(1)),
                _ => None,
            };
            if let Some(table) = value.and_then(table) {
                found.stores.push((table, place));
            }
        }
        let (mut constant, mut place) = (None, None);
        let target = instruction.op0_register();
        if instruction.op0_kind() == OpKind::Register && (target.is_gpr64() || target.is_gpr32()) {
            let number = target.full_register().number();
            let step = matches!(
                instruction.op1_kind(),
                OpKind::Immediate8to64 | OpKind::Immediate32to64
            )
            .then(|| instruction.immediate(1) as i64)
            .filter(|_| target.is_gpr64());
            match (instruction.mnemonic(), step) {
                (Mnemonic::Lea, _) if instruction.is_ip_rel_memory_operand() => {
                    constant = Some(instruction.ip_rel_memory_address());
                }
                (Mnemonic::Lea, _) if target.is_gpr64() => {
                    place = addressed;
                    constant = addressed.and_then(|_| {
                        Some(
                            constants[base.number()]?
                                .wrapping_add(instruction.memory_displacement64()),
                        )
                    });
                }
                (Mnemonic::Add | Mnemonic::Sub, Some(step)) => {
                    let step = if instruction.mnemonic() == Mnemonic::Sub {
                        step.wrapping_neg()
                    } else {
                        step
                    };
                    let (value, at) = places[number];
                    place = Some((value, at.wrapping_add(step)));
                    // GCC steps from one table of a class to the next.
                    constant = constants[number].map(|from| from.wrapping_add_signed(step));
                }
                (Mnemonic::Mov, _) => match instruction.op1_kind() {
                    OpKind::Register if source.is_gpr64() => {
                        constant = constants[source.number()];
                        place = Some(places[source.number()]);
                    }
                    OpKind::Immediate32 | OpKind::Immediate32to64 | OpKind::Immediate64 => {
                        constant = Some(instruction.immediate(1));
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        for used in factory.info(&instruction).used_registers() {
            let register = used.register().full_register();
            if register.is_gpr64()
                && !matches!(
                    used.access(),
                    OpAccess::Read | OpAccess::CondRead | OpAccess::None
                )
            {
                constants[register.number()] = None;
                places[register.number()] = fresh();
            }
        }
        if constant.is_some() || place.is_some() {
            let number = target.full_register().number();
            constants[number] = constant;
            if let Some(place) = place {
                places[number] = place;
            }
        }
    }
    found
}
