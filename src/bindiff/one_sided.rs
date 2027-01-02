//! The slots of calls through a table and the member offsets that one
//! function of a changed pair uses and the other does not.
//!
//! What two compilers, or one compiler with other inlining, make of the same
//! source differs in registers, order and number of instructions. The set of
//! slots and offsets stays, but for what is told apart here: a number that
//! moved in other pairs too (a member or a virtual function added to a
//! class), and a callee whose code is in the function in one build and is
//! called in the other. An offset counted from another address of the same
//! object is not told apart.
//!
//! An address formed with a number (`lea`, `add`) is listed only where the
//! value it is formed from is accessed through, here or in a function it is
//! passed to: a sum of two integers looks the same. Pairs with a sum that
//! only one function makes and that is not known to be an address are
//! counted.

use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    rc::Rc,
};

use iced_x86::{
    Code, FlowControl, Instruction, InstructionInfoFactory, Mnemonic, OpAccess, OpKind, Register,
};
use serde_json::{Value, json};

use super::{
    MIN_SHARED_SHIFT,
    facts::Build,
    features::RefKind,
    function_ref,
    matcher::{Pair, Target, change, observed_name},
    shifts::{self, Kind, Rows, hex, immediate_bits},
    weak::whole,
};

/// Functions that one function's own code is read from.
const MAX_PARTS: usize = 64;
/// Callees below a callee that are looked into.
const MAX_DEPTH: usize = 3;
/// Numbers kept of one callee and those below it.
const MAX_DEEP: usize = 4096;
/// Calls a pointer is followed through to where it is accessed.
const MAX_PASSED: usize = 2;
/// An image that lies below can be anywhere in memory.
const LOWEST_FIXED: u64 = 0x10000;
/// Numbers or callees listed in one place.
const MAX_LISTED: usize = 12;
const MAX_CALLEES: usize = 4;
/// Pairs named per row.
const MAX_EXAMPLES: usize = 3;

/// The registers an argument may be in.
const SYSTEM_V: [Register; 6] = [
    Register::RDI,
    Register::RSI,
    Register::RDX,
    Register::RCX,
    Register::R8,
    Register::R9,
];
const WINDOWS: [Register; 4] = [Register::RCX, Register::RDX, Register::R8, Register::R9];
const KEPT: [Register; 6] = [
    Register::RBX,
    Register::RBP,
    Register::R12,
    Register::R13,
    Register::R14,
    Register::R15,
];

/// What is known of a register: whether it is an address in the frame or the
/// base of a PE image, how far it is from a value of unknown origin and which
/// one that is, the access that loaded it, and the sum that made it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Held {
    frame: bool,
    image: bool,
    /// The origin is the address of static data.
    data: bool,
    offset: i64,
    origin: u32,
    load: Option<u32>,
    address: Option<u32>,
}

impl Held {
    fn of_frame() -> Self {
        Self {
            frame: true,
            ..Self::default()
        }
    }

    /// Whether what lies at a displacement from it is no member of an object.
    fn is_place(self) -> bool {
        self.frame || self.image
    }
}

/// What is known where an instruction starts.
#[derive(Debug, Clone, Default)]
struct State {
    registers: [Held; 16],
    /// What the frame holds of it that a later load is to know, by the place:
    /// counted from RSP or not,
    /// and the displacement.
    saved: Vec<((bool, i64), Held)>,
}

impl State {
    fn save(&mut self, at: (bool, i64), held: Option<Held>) {
        self.saved.retain(|(place, _)| *place != at);
        let held = held.filter(|held| {
            held.is_place()
                || held.data
                || held.load.is_some()
                || held.address.is_some()
                || held.offset != 0
                || (held.origin as usize) <= ARGUMENT_ORIGINS
        });
        self.saved.extend(held.map(|held| (at, held)));
    }

    fn saved(&self, at: (bool, i64)) -> Option<Held> {
        let mut saved = self.saved.iter();
        saved.find(|(place, _)| *place == at).map(|(_, held)| *held)
    }
}

/// The origins that are what a function is entered with: the number of the
/// register and one.
const ARGUMENT_ORIGINS: usize = 16;

/// What the registers hold where a function is entered.
fn entered() -> State {
    let mut state = State::default();
    for (at, held) in state.registers.iter_mut().enumerate() {
        held.origin = at as u32 + 1;
    }
    state
}

/// One access through a register.
#[derive(Debug, Clone, Copy)]
struct Access {
    /// As the instruction has it, and counted from where the register's
    /// value was before constants were added.
    raw: i64,
    total: i64,
    width: i64,
    slot: bool,
    /// Loads a register through what was read at the start of an object: an
    /// entry of its table, called in code that joins this from elsewhere, or
    /// a member behind a first member that is a pointer.
    entry: bool,
}

impl Access {
    /// The number that names it: that of the instruction, if there is one.
    fn label(self) -> i64 {
        if self.raw == 0 { self.total } else { self.raw }
    }
}

/// A number added to a register of eight bytes, as the address of a member is
/// formed. So is a sum of two integers.
#[derive(Debug)]
struct Address {
    /// The function whose listing has the instruction, and where.
    part: u32,
    at: u64,
    raw: i64,
    total: i64,
    origin: u32,
    /// Accessed through, passed to a call, stored or returned. What is only
    /// compared is the end of a loop.
    used: bool,
    /// The instruction is in a loop, and whether the sum goes back into it
    /// there (see [`Side::is_step`]), once that was asked.
    looped: bool,
    step: Cell<Option<bool>>,
}

#[derive(Debug, Default)]
struct Calls {
    times: usize,
    /// Its address is taken.
    tested: bool,
    /// What the arguments may be from the values the caller has.
    added: Vec<i64>,
}

/// What one function with its parts uses.
#[derive(Debug, Default)]
struct Uses {
    accesses: Vec<Access>,
    /// Numbers added to a register elsewhere (`lea`, `add`), sorted when the
    /// function is read.
    addends: Vec<i64>,
    addresses: Vec<Address>,
    /// How many origins there are, and those that are accessed through.
    origins: u32,
    pointers: Vec<bool>,
    /// Which argument of which function has which origin, and the origins
    /// passed to an import as a pointer.
    passed: Vec<(u32, usize, u32)>,
    calls: BTreeMap<u32, Calls>,
    /// Whether all of the code was read.
    unread: bool,
}

impl Calls {
    fn add(&mut self, added: i64) {
        if !self.added.contains(&added) {
            self.added.push(added);
        }
    }
}

impl Uses {
    fn access_through(&mut self, origin: u32) {
        let at = origin as usize;
        if at >= self.pointers.len() {
            self.pointers.resize(at + 1, false);
        }
        self.pointers[at] = true;
    }

    fn is_pointer(&self, origin: u32) -> bool {
        self.pointers.get(origin as usize) == Some(&true)
    }

    /// Whether the slot is called, or loaded with no call known to be of it:
    /// each block is read once, for one of the ways into it.
    fn has_slot(&self, slot: i64) -> bool {
        let mut accesses = self.accesses.iter();
        accesses.any(|one| (one.slot || one.entry) && one.raw == slot)
    }

    /// Whether a member at `offset` is accessed or its address taken, alone
    /// or as a part of something wider.
    fn has_member(&self, offset: i64) -> bool {
        self.addends.binary_search(&offset).is_ok()
            || self.accesses.iter().any(|one| {
                [one.raw, one.total]
                    .iter()
                    .any(|from| (*from..from + one.width).contains(&offset))
            })
    }
}

/// The numbers that a callee and those below it use.
#[derive(Debug, Default)]
struct Deep {
    slots: BTreeSet<i64>,
    members: BTreeSet<i64>,
    addresses: BTreeSet<i64>,
}

/// What the name of a function says it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Named {
    Unread,
    Without,
    Whole,
    Part,
}

/// What a call, a jump out of the function or an address goes to.
#[derive(Debug, Clone, Copy)]
enum Reached {
    Function(u32),
    /// An import, whose first arguments are so many pointers, or no function.
    Other {
        pointers: usize,
    },
}

/// One build's functions as they are read here.
pub(super) struct Side<'x, 'a> {
    build: &'x Build<'a>,
    /// The functions that are a part of another one, paired as such.
    parts: HashSet<u32>,
    windows: bool,
    /// Where a PE image lies.
    image_base: Option<u64>,
    /// Where an ELF image lies that its code names with absolute addresses.
    fixed: Option<std::ops::Range<i64>>,
    /// The image's own functions by the names its slots are bound to, for the
    /// calls through one.
    own: OnceCell<HashMap<&'a str, Option<u32>>>,
    /// The rows that the unwind tables of a PE image chain to each function.
    chained: OnceCell<HashMap<u64, Vec<u64>>>,
    named: Vec<Cell<Named>>,
    reached: RefCell<HashMap<(u8, u64), Reached>>,
    uses: RefCell<HashMap<u32, Rc<Uses>>>,
    deep: RefCell<HashMap<(u32, usize), Rc<Deep>>>,
}

fn place(register: Register) -> Option<usize> {
    let full = register.full_register();
    (Register::RAX..=Register::R15)
        .contains(&full)
        .then(|| full as usize - Register::RAX as usize)
}

impl<'x, 'a> Side<'x, 'a> {
    pub fn new(build: &'x Build<'a>, parts: HashSet<u32>, windows: bool) -> Self {
        let image_base = windows
            .then(|| build.image.pe64_layout().map(|layout| layout.image_base))
            .flatten();
        let sections = build.image.section_ranges();
        let low = sections
            .iter()
            .map(|range| range.0)
            .filter(|from| *from != 0);
        let (low, high) = (low.min(), sections.iter().map(|range| range.1).max());
        let fixed = low
            .zip(high)
            .filter(|(low, _)| !windows && *low >= LOWEST_FIXED)
            .map(|(low, high)| low as i64..high as i64);
        Self {
            build,
            parts,
            windows,
            image_base,
            fixed,
            own: OnceCell::new(),
            chained: OnceCell::new(),
            named: vec![Cell::new(Named::Unread); build.features.functions.len()],
            reached: RefCell::default(),
            uses: RefCell::default(),
            deep: RefCell::default(),
        }
    }

    fn arguments(&self) -> &'static [Register] {
        if self.windows { &WINDOWS } else { &SYSTEM_V }
    }

    /// Whether `callee` is a part of the function `owner`, which goes to it:
    /// by its name, or, where it has none, by its pair or because a branch
    /// goes there.
    fn is_part(&self, callee: u32, owner: u32, branch: bool) -> bool {
        let known = &self.named[callee as usize];
        if known.get() == Named::Unread {
            known.set(match observed_name(self.build.index, callee as usize) {
                None => Named::Without,
                Some(name) if name.contains(".part.") || name.contains(".cold") => Named::Part,
                Some(_) => Named::Whole,
            });
        }
        if known.get() == Named::Whole {
            return false;
        }
        let name = |ordinal| observed_name(self.build.index, ordinal as usize);
        match (name(callee), name(owner)) {
            _ if callee == owner => false,
            (Some(part), Some(own)) => whole(part) == whole(own),
            (Some(_), None) => false,
            (None, _) => branch || self.parts.contains(&callee),
        }
    }

    /// Whether `ordinal` is by its name the unlikely part of a function that
    /// keeps its frame in RBP, which is known where it jumps back there.
    fn is_part_of_framed(&self, ordinal: u32) -> bool {
        let named = |at: u32| observed_name(self.build.index, at as usize);
        let Some(name) = named(ordinal).filter(|name| name.contains(".cold")) else {
            return false;
        };
        let code = |at| shifts::instructions(&self.build.image, self.build.features, at, 64);
        let owner = code(ordinal).into_iter().flatten().find_map(|one| {
            let jumps = matches!(
                one.flow_control(),
                FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch
            );
            let to = jumps.then(|| self.holding(one.near_branch_target()))??;
            (to != ordinal && named(to).is_some_and(|own| whole(own) == whole(name))).then_some(to)
        });
        owner
            .and_then(code)
            .is_some_and(|code| code.iter().any(sets_frame))
    }

    fn uses(&self, ordinal: u32) -> Rc<Uses> {
        if let Some(known) = self.uses.borrow().get(&ordinal) {
            return known.clone();
        }
        let uses = Rc::new(self.read(ordinal));
        self.uses.borrow_mut().insert(ordinal, uses.clone());
        uses
    }

    fn read(&self, ordinal: u32) -> Uses {
        let mut uses = Uses {
            origins: ARGUMENT_ORIGINS as u32,
            ..Uses::default()
        };
        let mut state = entered();
        let start = self.build.features.functions[ordinal as usize].address;
        if self.is_funclet(start) {
            // The frame of the function it is a part of.
            state.registers[2] = Held::of_frame();
        }
        // Whether RBP is the frame where an exception is caught, and in a
        // part that was paired as a function of its own.
        let mut framed = self.is_part_of_framed(ordinal);
        if framed {
            state.registers[5] = Held::of_frame();
        }
        let mut seen = HashSet::from([ordinal]);
        let mut ahead = vec![(ordinal, Some(state))];
        while let Some((part, state)) = ahead.pop() {
            let (code, whole) = self.listing(part);
            uses.unread |= !whole;
            if code.is_empty() {
                continue;
            }
            let function = &self.build.features.functions[part as usize];
            framed |= code.iter().any(sets_frame);
            let pads = self.landing_pads(function.address);
            let mut loops = vec![0_i32; code.len() + 1];
            for (at, one) in code.iter().enumerate() {
                if matches!(
                    one.flow_control(),
                    FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch
                ) && one.near_branch_target() <= one.ip()
                    && let Some(to) = place_in(&code, one.near_branch_target())
                {
                    loops[to] += 1;
                    loops[at + 1] -= 1;
                }
            }
            let mut depth = 0;
            for each in &mut loops {
                depth += *each;
                *each = depth;
            }
            let mut reader = Reader {
                side: self,
                code: &code,
                loops,
                framed,
                uses: &mut uses,
                info: InstructionInfoFactory::new(),
                parts: Vec::new(),
                owner: ordinal,
                part,
                entered: true,
            };
            reader.run(state);
            let mut found: Vec<(u32, Option<State>)> = std::mem::take(&mut reader.parts)
                .into_iter()
                .map(|(part, state)| (part, Some(state)))
                .collect();
            // No jump goes to code that only an exception enters. What is
            // entered by a jump, too, is read from there first.
            let caught = pads.iter().filter_map(|pad| self.holding(*pad));
            let caught = caught.filter(|part| self.is_part(*part, ordinal, true));
            found.splice(0..0, caught.map(|part| (part, None)));
            for (part, state) in found.into_iter().rev() {
                if seen.len() >= MAX_PARTS {
                    uses.unread = true;
                } else if seen.insert(part) {
                    ahead.push((part, state));
                }
            }
        }
        uses.addends.sort_unstable();
        uses.addends.dedup();
        uses
    }

    /// The code of a function with the rows that the unwind tables of a PE
    /// image chain to it, by address, and whether that is all of it. The
    /// function runs into such a row without a jump.
    fn listing(&self, ordinal: u32) -> (Vec<Instruction>, bool) {
        let image = &self.build.image;
        let function = &self.build.features.functions[ordinal as usize];
        let mut rows = vec![(function.address, function.end)];
        let chained = self.chained.get_or_init(|| {
            let mut chained: HashMap<u64, Vec<u64>> = HashMap::new();
            if self.windows {
                for (row, owner) in image.parts_of_functions() {
                    chained.entry(owner).or_default().push(row);
                }
            }
            chained
        });
        let mut whole = true;
        if self.windows
            && let Some((from, to)) = image.unwind_row_range(function.address)
        {
            // A row of another function that the index gives as one of its own
            // is not all of a function, nor is code from the middle of a row.
            whole = from == function.address && image.part_owner(from).is_none();
            // The index may end a function inside its row.
            if from == function.address {
                rows[0].1 = to.max(function.end);
            }
        }
        for row in chained.get(&function.address).into_iter().flatten() {
            if (rows[0].0..rows[0].1).contains(row) {
                continue;
            }
            match image.unwind_row_range(*row) {
                Some((from, to)) if from == *row && to > from => rows.push((from, to)),
                _ => whole = false,
            }
        }
        rows.sort_unstable();
        let mut parts: Vec<Vec<Instruction>> = Vec::new();
        let mut last = 0;
        for (from, to) in rows {
            let from = from.max(last);
            if from < to {
                let (part, valid) = shifts::decoded(image, from, to, 64);
                let read = part.last().map_or(from, Instruction::next_ip);
                // What does not decode matters where control runs into it.
                whole &= read > from && (!valid || read >= to);
                parts.push(part);
                last = to;
            }
        }
        // The tables of a PE function lie behind its code in the same row.
        if let Some(base) = self.image_base {
            let mut tables = BTreeSet::new();
            for part in &parts {
                for one in part {
                    if tables.range(part[0].ip()..=one.ip()).next().is_some() {
                        break;
                    }
                    if one.memory_index() != Register::None && one.memory_displ_size() >= 4 {
                        tables.insert(base.wrapping_add(one.memory_displacement64()));
                    }
                }
            }
            for part in parts.iter_mut().filter(|part| !part.is_empty()) {
                if let Some(table) = tables.range(part[0].ip() + 1..).next() {
                    part.retain(|one| one.next_ip() <= *table);
                }
            }
        }
        (parts.concat(), whole)
    }

    /// Whether what an addition in a loop makes comes back to it as the value
    /// it adds to, through copies, other additions and the frame: then it
    /// goes from one element to the next. An address made from a pointer that
    /// each round loads or keeps elsewhere is none.
    fn is_step(&self, one: &Address) -> bool {
        if !one.looped {
            return false;
        }
        if let Some(known) = one.step.get() {
            return known;
        }
        let (code, _) = self.listing(one.part);
        let step = place_in(&code, one.at).is_none_or(|at| self.comes_back(&code, at));
        one.step.set(Some(step));
        step
    }

    fn comes_back(&self, code: &[Instruction], sum: usize) -> bool {
        let bit = |register: Register| place(register).map_or(0, |at| 1_u64 << at);
        let source = match code[sum].mnemonic() {
            Mnemonic::Lea => bit(code[sum].memory_base()),
            _ => bit(code[sum].op0_register()),
        };
        let framed = code.iter().any(sets_frame);
        let mut slots: Vec<(Register, i64)> = Vec::new();
        let mut info = InstructionInfoFactory::new();
        let mut known = vec![0_u64; code.len()];
        let mut ahead = Vec::new();
        follow(code, sum, bit(code[sum].op0_register()), &mut ahead);
        while let Some((at, holding)) = ahead.pop() {
            if holding & !known[at] == 0 {
                continue;
            }
            known[at] |= holding;
            let mut holding = known[at];
            if at == sum && holding & source != 0 {
                return true;
            }
            let one = &code[at];
            let base = one.memory_base();
            // The bit of the place in the frame that it names.
            let slot = (base == Register::RSP || framed && base == Register::RBP)
                .then(|| (base, one.memory_displacement64() as i64))
                .filter(|_| one.memory_index() == Register::None)
                .map_or(0, |slot| {
                    let at = slots.iter().position(|one| *one == slot);
                    let at = at.unwrap_or_else(|| {
                        slots.push(slot);
                        slots.len() - 1
                    });
                    if at < 48 { 1 << (16 + at) } else { 0 }
                });
            let has = |bits: u64| holding & bits != 0;
            let to_register = one.op0_kind() == OpKind::Register;
            let wide = to_register && one.op0_register().size() == 8;
            let from_register = one.op1_kind() == OpKind::Register;
            let other = if from_register {
                bit(one.op1_register())
            } else {
                slot
            };
            let to = if to_register {
                bit(one.op0_register())
            } else {
                slot
            };
            // What it writes, and whether the value is in it then.
            let written = match one.mnemonic() {
                Mnemonic::Mov if wide => Some((to, has(other))),
                Mnemonic::Mov if one.op0_kind() == OpKind::Memory => Some((
                    to,
                    from_register && one.op1_register().size() == 8 && has(other),
                )),
                Mnemonic::Lea if wide => Some((to, has(bit(base)) || has(bit(one.memory_index())))),
                Mnemonic::Add | Mnemonic::Sub if wide => {
                    Some((to, has(to) || from_register && has(other)))
                }
                Mnemonic::Inc | Mnemonic::Dec if wide => Some((to, has(to))),
                _ if wide && is_cmov(one) => Some((to, has(to) || has(other))),
                _ => None,
            };
            if let Some((to, holds)) = written {
                holding = if holds { holding | to } else { holding & !to };
            } else if matches!(
                one.flow_control(),
                FlowControl::Call | FlowControl::IndirectCall
            ) {
                for at in 0..16 {
                    if !self.is_kept(at) {
                        holding &= !(1 << at);
                    }
                }
            } else {
                for used in info.info(one).used_registers() {
                    if !matches!(
                        used.access(),
                        OpAccess::Read
                            | OpAccess::CondRead
                            | OpAccess::None
                            | OpAccess::NoMemAccess
                    ) {
                        holding &= !bit(used.register());
                    }
                }
            }
            if one.stack_pointer_increment() != 0 && one.flow_control() == FlowControl::Next
                || to_register
                    && one.op0_register() == Register::RSP
                    && !matches!(one.mnemonic(), Mnemonic::Cmp | Mnemonic::Test)
            {
                for (at, _) in (0..48)
                    .zip(&slots)
                    .filter(|(_, slot)| slot.0 == Register::RSP)
                {
                    holding &= !(1 << (16 + at));
                }
            }
            if holding != 0 {
                follow(code, at, holding, &mut ahead);
            }
        }
        false
    }

    /// Whether a call leaves the register of that number as it was.
    fn is_kept(&self, at: usize) -> bool {
        at == 4
            || self.windows && (at == 6 || at == 7)
            || KEPT.iter().any(|kept| place(*kept) == Some(at))
    }

    /// Whether the function at `start` is code of another one that runs in
    /// the frame of that one: a `catch` block of a PE image, for example.
    fn is_funclet(&self, start: u64) -> bool {
        let funclets = self.windows.then(|| self.build.image.pe_x64_funclets());
        funclets.flatten().is_some_and(|funclets| {
            funclets.get(&start).is_some_and(|parts| {
                let mut parts = parts.iter();
                parts.any(|(_, part)| *part != crate::funclets::Part::Destructor)
            })
        })
    }

    /// Where exceptions that pass the function at `start` are caught.
    fn landing_pads(&self, start: u64) -> Vec<u64> {
        if self.windows {
            return Vec::new();
        }
        let tables = self.build.image.elf_x64_call_site_tables();
        let pads = tables.get(&start).map(|table| table.landing_pads());
        let pads = pads.unwrap_or_default().into_iter();
        pads.map(|(pad, _)| pad).collect()
    }

    fn reached(&self, kind: RefKind, target: u64) -> Reached {
        let mut known = self.reached.borrow_mut();
        *known.entry((kind as u8, target)).or_insert_with(|| {
            match self.build.resolver.target(kind, target, 0) {
                Target::Function(callee) => Reached::Function(callee),
                Target::Import(name) => self.own(name).map_or_else(
                    || Reached::Other {
                        pointers: pointers_of(name),
                    },
                    Reached::Function,
                ),
                _ => Reached::Other { pointers: 0 },
            }
        })
    }

    /// The image's own function that the name of a slot is bound to, if it
    /// is one.
    fn own(&self, name: &str) -> Option<u32> {
        let own = self.own.get_or_init(|| {
            let mut own = HashMap::new();
            for (_, name, _, address, _) in &self.build.features.header.defined_slots {
                let function = self
                    .holding(*address)
                    .filter(|at| self.build.features.functions[*at as usize].address == *address);
                own.entry(name.as_str())
                    .and_modify(|one| {
                        if *one != function {
                            *one = None;
                        }
                    })
                    .or_insert(function);
            }
            own
        });
        own.get(name).copied().flatten()
    }

    /// The function whose code is at `address`.
    fn holding(&self, address: u64) -> Option<u32> {
        let functions = &self.build.features.functions;
        let after = functions.partition_point(|function| function.address <= address);
        let at = after.checked_sub(1)?;
        (address < functions[at].end).then_some(at as u32)
    }

    /// Whether the function accesses something through its argument `at`, in
    /// itself or in what it passes it to.
    fn is_accessed_through(&self, callee: u32, at: usize, depth: usize) -> bool {
        let uses = self.uses(callee);
        let Some(origin) = self.arguments().get(at).and_then(|one| place(*one)) else {
            return false;
        };
        self.is_pointer(&uses, origin as u32 + 1, depth)
    }

    fn is_pointer(&self, uses: &Uses, origin: u32, depth: usize) -> bool {
        uses.is_pointer(origin)
            || depth > 0
                && uses.passed.iter().any(|(callee, at, passed)| {
                    *passed == origin && self.is_accessed_through(*callee, *at, depth - 1)
                })
    }

    /// What is in the code of `ordinal` and of what it calls.
    fn deep(&self, ordinal: u32, depth: usize) -> Rc<Deep> {
        if let Some(known) = self.deep.borrow().get(&(ordinal, depth)) {
            return known.clone();
        }
        let uses = self.uses(ordinal);
        let mut deep = Deep::default();
        for one in &uses.accesses {
            if one.slot {
                deep.slots.insert(one.raw);
            } else {
                deep.members.extend([one.raw, one.total]);
            }
        }
        let used = uses.addresses.iter().filter(|one| one.used);
        for one in used.filter(|one| !self.is_step(one)) {
            deep.addresses.extend([one.raw, one.total]);
        }
        if depth > 0 {
            for (callee, calls) in &uses.calls {
                if *callee == ordinal || deep.members.len() + deep.slots.len() > MAX_DEEP {
                    continue;
                }
                let below = self.deep(*callee, depth - 1);
                deep.slots.extend(&below.slots);
                for added in &calls.added {
                    let moved = |one: &i64| one.wrapping_add(*added);
                    deep.members.extend(below.members.iter().map(moved));
                    deep.addresses.extend(below.addresses.iter().map(moved));
                }
            }
        }
        let deep = Rc::new(deep);
        self.deep
            .borrow_mut()
            .insert((ordinal, depth), deep.clone());
        deep
    }
}

/// Reads one listing, each block once, in the state it is first reached in.
struct Reader<'r, 'x, 'a> {
    side: &'r Side<'x, 'a>,
    code: &'r [Instruction],
    /// How many loops each instruction is in.
    loops: Vec<i32>,
    /// Whether RBP is the frame in code that no jump or call enters.
    framed: bool,
    uses: &'r mut Uses,
    info: InstructionInfoFactory,
    parts: Vec<(u32, State)>,
    owner: u32,
    /// The function whose listing it is.
    part: u32,
    /// Whether a jump or call leads to the code that is read. Else it may be
    /// no code.
    entered: bool,
}

impl Reader<'_, '_, '_> {
    /// A value of which nothing is known.
    fn unknown(&mut self) -> Held {
        self.uses.origins += 1;
        Held {
            origin: self.uses.origins,
            ..Held::default()
        }
    }

    /// What the registers hold in code that is entered in a way not read.
    fn caught(&mut self) -> State {
        let mut state = State::default();
        for at in 0..state.registers.len() {
            state.registers[at] = self.unknown();
        }
        if self.framed {
            state.registers[5] = Held::of_frame();
        }
        state
    }

    fn run(&mut self, state: Option<State>) {
        let mut done = vec![false; self.code.len()];
        let mut ahead = Vec::new();
        if let Some(state) = state {
            let start = self.side.build.features.functions[self.part as usize].address;
            ahead.push((place_in(self.code, start).unwrap_or(0), state));
        }
        // Where a jump through a table goes is not read: the blocks nothing
        // else reaches start as the last such jump left the registers.
        let mut table = None;
        let mut next = 0;
        loop {
            while let Some((at, state)) = ahead.pop() {
                self.block(at, state, &mut done, &mut ahead, &mut table);
            }
            while done.get(next) == Some(&true) {
                next += 1;
            }
            if next >= self.code.len() {
                break;
            }
            let state = match &table {
                Some(table) => State::clone(table),
                None => self.caught(),
            };
            self.entered = false;
            ahead.push((next, state));
        }
    }

    fn block(
        &mut self,
        mut at: usize,
        mut state: State,
        done: &mut [bool],
        ahead: &mut Vec<(usize, State)>,
        table: &mut Option<State>,
    ) {
        while at < self.code.len() && !done[at] {
            done[at] = true;
            let one = self.code[at];
            self.access(at, &one, &mut state);
            match one.flow_control() {
                FlowControl::Next | FlowControl::Interrupt => {}
                FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch => {
                    let target = one.near_branch_target();
                    match place_in(self.code, target) {
                        Some(place) if done[place] => {}
                        Some(place) => ahead.push((place, state.clone())),
                        None => {
                            self.passes(&state);
                            self.goes(
                                RefKind::Jump,
                                target,
                                &state,
                                one.flow_control() == FlowControl::ConditionalBranch,
                            );
                        }
                    }
                    if one.flow_control() == FlowControl::UnconditionalBranch {
                        return;
                    }
                }
                FlowControl::Call => {
                    self.passes(&state);
                    self.goes(RefKind::Call, one.near_branch_target(), &state, false);
                    self.called(&mut state);
                }
                FlowControl::IndirectCall => {
                    self.passes(&state);
                    if one.is_ip_rel_memory_operand() {
                        self.goes(
                            RefKind::SlotCall,
                            one.ip_rel_memory_address(),
                            &state,
                            false,
                        );
                    }
                    self.called(&mut state);
                }
                FlowControl::IndirectBranch => {
                    self.passes(&state);
                    let through = match one.op0_kind() {
                        OpKind::Register => self.held(one.op0_register(), &state).load.is_some(),
                        _ => one.memory_index() == Register::None,
                    };
                    if one.is_ip_rel_memory_operand() {
                        self.goes(
                            RefKind::SlotJump,
                            one.ip_rel_memory_address(),
                            &state,
                            false,
                        );
                    } else if !through {
                        *table = Some(state);
                    }
                    return;
                }
                FlowControl::Return => {
                    self.hands_on(state.registers[0]);
                    return;
                }
                _ => return,
            }
            if !goes_on(self.code, at) {
                // A call at the end does not return. Other code runs on into
                // some that is not in the listing.
                self.uses.unread |= one.flow_control() != FlowControl::Call
                    && !is_padding(&one)
                    && (self.entered || self.side.holding(one.next_ip()).is_some());
                return;
            }
            at += 1;
        }
    }

    fn called(&mut self, state: &mut State) {
        for at in 0..state.registers.len() {
            if !self.side.is_kept(at) {
                state.registers[at] = self.unknown();
            }
        }
    }

    /// What may be an argument where the function calls or ends in a jump.
    fn passes(&mut self, state: &State) {
        for register in self.side.arguments() {
            self.hands_on(self.held(*register, state));
        }
    }

    /// The value leaves the function, or is accessed through.
    fn hands_on(&mut self, held: Held) {
        if let Some(address) = held.address {
            self.uses.addresses[address as usize].used = true;
        }
    }

    fn goes(&mut self, kind: RefKind, target: u64, state: &State, branch: bool) {
        let callee = match self.side.reached(kind, target) {
            Reached::Function(callee) => callee,
            Reached::Other { pointers } => {
                for register in &self.side.arguments()[..pointers] {
                    let held = self.held(*register, state);
                    if !held.is_place() {
                        self.uses.access_through(held.origin);
                    }
                }
                return;
            }
        };
        if kind != RefKind::Data && self.side.is_part(callee, self.owner, branch) {
            self.parts.push((callee, state.clone()));
            return;
        }
        let calls = self.uses.calls.entry(callee).or_default();
        calls.times += 1;
        calls.tested |= kind == RefKind::Data;
        calls.add(0);
        for (at, register) in self.side.arguments().iter().enumerate() {
            if let Some(held) = place(*register).map(|at| state.registers[at])
                && !held.is_place()
            {
                calls.add(held.offset);
                if kind != RefKind::Data {
                    self.uses.passed.push((callee, at, held.origin));
                }
            }
        }
    }

    fn held(&self, register: Register, state: &State) -> Held {
        if register.full_register() == Register::RSP {
            return Held::of_frame();
        }
        place(register).map_or_else(Held::default, |at| state.registers[at])
    }

    fn access(&mut self, at: usize, one: &Instruction, state: &mut State) {
        let looped = self.loops[at] > 0;
        let memory = (0..one.op_count()).any(|at| one.op_kind(at) == OpKind::Memory);
        let base = one.memory_base();
        let through = memory && base != Register::None && !one.is_ip_rel_memory_operand();
        let displacement = one.memory_displacement64() as i64;
        let from = if through {
            self.held(base, state)
        } else {
            Held::default()
        };
        let total = from.offset.wrapping_add(displacement);
        let index = one.memory_index();
        // From the base of the image, or from its absolute address, a
        // displacement is the address of data.
        let fixed = self.side.fixed.as_ref();
        let in_image = through
            && (from.image
                || from.data && total < 0
                || index != Register::None && self.held(index, state).image
                || fixed.is_some_and(|fixed| fixed.contains(&displacement)));
        // The place in the frame that is accessed.
        let plain = through && one.memory_index() == Register::None;
        let in_frame =
            (plain && from.frame).then_some((base.full_register() == Register::RSP, displacement));
        let wide = |register: Register| register.size() == 8;
        let mut result = None;
        match one.mnemonic() {
            Mnemonic::Nop => return,
            // A call through a table that the compiler tests for one function
            // has the code of that one beside it.
            Mnemonic::Lea if one.is_ip_rel_memory_operand() => {
                let address = one.ip_rel_memory_address();
                self.goes(RefKind::Data, address, state, false);
                if Some(address) == self.side.image_base && wide(one.op0_register()) {
                    result = Some(Held {
                        image: true,
                        ..Held::default()
                    });
                } else if wide(one.op0_register()) {
                    result = Some(Held {
                        data: true,
                        ..self.unknown()
                    });
                }
            }
            Mnemonic::Lea if in_image => {
                // With a displacement it is the address of some data.
                if displacement == 0 && wide(one.op0_register()) {
                    result = Some(Held {
                        image: true,
                        ..Held::default()
                    });
                }
            }
            Mnemonic::Lea => {
                let in_frame =
                    from.frame || index != Register::None && self.held(index, state).frame;
                if through && !in_frame {
                    self.uses.addends.extend([displacement, total]);
                }
                if in_frame {
                    result = wide(one.op0_register()).then(Held::of_frame);
                } else if through && wide(one.op0_register()) && index == Register::None {
                    result = Some(self.summed(from, displacement, one.ip(), looped));
                }
            }
            Mnemonic::Mov
                if one.op0_kind() == OpKind::Register
                    && one.op1_kind() == OpKind::Register
                    && wide(one.op0_register())
                    && wide(one.op1_register()) =>
            {
                result = Some(self.held(one.op1_register(), state));
            }
            Mnemonic::Add | Mnemonic::Sub
                if one.op0_kind() == OpKind::Register && wide(one.op0_register()) =>
            {
                let held = self.held(one.op0_register(), state);
                let added = immediate_bits(one.op1_kind()).map(|bits| {
                    let value = shifts::signed_immediate(one, 1, bits);
                    if one.mnemonic() == Mnemonic::Sub {
                        value.wrapping_neg()
                    } else {
                        value
                    }
                });
                let other = (one.op1_kind() == OpKind::Register)
                    .then(|| self.held(one.op1_register(), state));
                let either = |is: fn(&Held) -> bool| is(&held) || other.as_ref().is_some_and(is);
                result = match added {
                    _ if either(|held| held.frame) => Some(Held::of_frame()),
                    None if either(|held| held.image) => Some(Held {
                        image: true,
                        ..Held::default()
                    }),
                    Some(value) if !held.image => {
                        let sum = held.offset.wrapping_add(value);
                        self.uses.addends.extend([value, sum]);
                        Some(self.summed(held, value, one.ip(), looped))
                    }
                    _ => None,
                };
            }
            // An address in the frame that is rounded stays in it.
            Mnemonic::And | Mnemonic::Shr | Mnemonic::Shl
                if one.op0_kind() == OpKind::Register
                    && wide(one.op0_register())
                    && self.held(one.op0_register(), state).frame =>
            {
                result = Some(Held::of_frame());
            }
            _ => {}
        }
        for operand in 0..one.op_count() {
            let register = match one.op_kind(operand) {
                OpKind::MemorySegRSI => Register::RSI,
                OpKind::MemoryESRDI => Register::RDI,
                _ => continue,
            };
            let held = self.held(register, state);
            if !held.is_place() {
                self.uses.access_through(held.origin);
                self.hands_on(held);
            }
        }
        if memory
            && in_frame.is_none()
            && one.op0_kind() == OpKind::Memory
            && one.mnemonic() == Mnemonic::Mov
            && one.op1_kind() == OpKind::Register
            && wide(one.op1_register())
        {
            self.hands_on(self.held(one.op1_register(), state));
        }
        if through && one.mnemonic() != Mnemonic::Lea && !from.frame && !in_image {
            // Of two registers added either may be the pointer.
            if index == Register::None || one.memory_index_scale() > 1 {
                self.uses.access_through(from.origin);
                self.hands_on(from);
            }
            let calls = matches!(
                one.flow_control(),
                FlowControl::IndirectCall | FlowControl::IndirectBranch
            );
            let at = self.uses.accesses.len() as u32;
            let loads = one.mnemonic() == Mnemonic::Mov
                && one.op0_kind() == OpKind::Register
                && wide(one.op0_register())
                && one.memory_index() == Register::None;
            let table = from
                .load
                .is_some_and(|load| self.uses.accesses[load as usize].raw == 0);
            self.uses.accesses.push(Access {
                raw: displacement,
                total,
                width: one.memory_size().size().max(1) as i64,
                slot: calls && one.memory_index() == Register::None,
                entry: loads && table,
            });
            if loads {
                result = Some(Held {
                    load: Some(at),
                    ..self.unknown()
                });
            }
        }
        if let Some(at) = in_frame {
            let whole = one.mnemonic() == Mnemonic::Mov && one.memory_size().size() == 8;
            if one.op0_kind() == OpKind::Register {
                if whole && wide(one.op0_register()) {
                    result = state.saved(at);
                }
            } else if one.op0_kind() == OpKind::Memory && one.flow_control() == FlowControl::Next {
                let held = (whole && one.op1_kind() == OpKind::Register)
                    .then(|| self.held(one.op1_register(), state));
                if !matches!(one.mnemonic(), Mnemonic::Cmp | Mnemonic::Test) {
                    state.save(at, held);
                }
            }
        }
        if matches!(
            one.flow_control(),
            FlowControl::IndirectCall | FlowControl::IndirectBranch
        ) {
            let called = match one.op0_kind() {
                OpKind::Register => Some(self.held(one.op0_register(), state)),
                _ => in_frame.and_then(|at| state.saved(at)),
            };
            if let Some(load) = called.and_then(|called| called.load) {
                self.uses.accesses[load as usize].slot = true;
            }
        }
        // Where RSP moves, its places are others.
        if one.stack_pointer_increment() != 0 && one.flow_control() == FlowControl::Next
            || one.op0_kind() == OpKind::Register
                && one.op0_register() == Register::RSP
                && !matches!(one.mnemonic(), Mnemonic::Cmp | Mnemonic::Test)
        {
            state.saved.retain(|((stack, _), _)| !stack);
        }
        if one.flow_control() != FlowControl::Next || one.code() == Code::INVALID {
            return;
        }
        if let Some(written) = plainly_written(one) {
            if let Some(at) = written.and_then(place)
                && at != 4
            {
                state.registers[at] = self.unknown();
            }
        } else {
            let mut written = 0_u16;
            for used in self.info.info(one).used_registers() {
                if !matches!(
                    used.access(),
                    OpAccess::Read | OpAccess::CondRead | OpAccess::None | OpAccess::NoMemAccess
                ) && let Some(at) = place(used.register())
                    && at != 4
                {
                    written |= 1 << at;
                }
            }
            while written != 0 {
                state.registers[written.trailing_zeros() as usize] = self.unknown();
                written &= written - 1;
            }
        }
        if let Some(held) = result
            && let Some(at) = place(one.op0_register())
        {
            state.registers[at] = held;
        }
    }
}

impl Reader<'_, '_, '_> {
    /// What `held` and a number make.
    fn summed(&mut self, held: Held, added: i64, at: u64, looped: bool) -> Held {
        let offset = held.offset.wrapping_add(added);
        let mut address = None;
        if held.data {
            // Other code forms the same address of static data directly.
        } else if added != 0 {
            address = Some(self.uses.addresses.len() as u32);
            self.uses.addresses.push(Address {
                part: self.part,
                at,
                raw: added,
                total: offset,
                origin: held.origin,
                used: false,
                looped,
                step: Cell::new(None),
            });
        } else {
            address = held.address;
        }
        Held {
            offset,
            address,
            load: None,
            ..held
        }
    }
}

/// Where the branch target `target` is in `code`, whose rows need not lie side
/// by side.
fn place_in(code: &[Instruction], target: u64) -> Option<usize> {
    let at = code.partition_point(|one| one.ip() < target);
    let inside = code.get(at).is_some_and(|one| one.ip() == target)
        || at
            .checked_sub(1)
            .is_some_and(|at| target < code[at].next_ip());
    (inside && at < code.len()).then_some(at)
}

/// Whether the instruction behind the one at `at` is the next in `code`.
fn goes_on(code: &[Instruction], at: usize) -> bool {
    code.get(at + 1)
        .is_some_and(|next| next.ip() == code[at].next_ip())
}

/// Where control goes from the instruction at `at`, with `holding`. Through a
/// table it may go to whatever no instruction before it runs into.
fn follow(code: &[Instruction], at: usize, holding: u64, ahead: &mut Vec<(usize, u64)>) {
    let ends = |one: &Instruction| {
        matches!(
            one.flow_control(),
            FlowControl::UnconditionalBranch | FlowControl::IndirectBranch | FlowControl::Return
        )
    };
    let one = &code[at];
    match one.flow_control() {
        FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch => {
            let to = place_in(code, one.near_branch_target());
            ahead.extend(to.map(|to| (to, holding)));
        }
        FlowControl::IndirectBranch => {
            let labels = (1..code.len()).filter(|at| ends(&code[at - 1]));
            ahead.extend(labels.map(|at| (at, holding)));
        }
        _ => {}
    }
    if !ends(one) && goes_on(code, at) {
        ahead.push((at + 1, holding));
    }
}

fn is_cmov(one: &Instruction) -> bool {
    one.condition_code() != iced_x86::ConditionCode::None
        && one.flow_control() == FlowControl::Next
        && one.op_count() == 2
}

/// Whether the instruction is one that no code runs into but to stop.
fn is_padding(one: &Instruction) -> bool {
    one.flow_control() == FlowControl::Interrupt
        || matches!(one.mnemonic(), Mnemonic::Nop | Mnemonic::Hlt)
}

/// Whether the instruction makes RBP the frame pointer.
fn sets_frame(one: &Instruction) -> bool {
    one.op0_kind() == OpKind::Register
        && one.op0_register() == Register::RBP
        && match one.mnemonic() {
            Mnemonic::Mov => {
                one.op1_kind() == OpKind::Register && one.op1_register() == Register::RSP
            }
            Mnemonic::Lea => one.memory_base() == Register::RSP,
            _ => false,
        }
}

/// How many of the first arguments of an imported function are pointers.
fn pointers_of(import: &str) -> usize {
    match import.split('@').next().unwrap_or(import) {
        "memcpy" | "memmove" | "memcmp" | "strcpy" | "strncpy" | "strcmp" | "strncmp"
        | "strcat" | "strncat" | "strstr" => 2,
        "memset" | "strlen" | "strchr" | "strrchr" | "memchr" | "free" => 1,
        _ => 0,
    }
}

/// The register that an instruction writes, for those that are most of any
/// code and write their first operand at most: asking the decoder for every
/// register that is used takes most of the time of this view.
fn plainly_written(one: &Instruction) -> Option<Option<Register>> {
    match one.mnemonic() {
        Mnemonic::Cmp | Mnemonic::Test => Some(None),
        Mnemonic::Mov
        | Mnemonic::Movzx
        | Mnemonic::Movsx
        | Mnemonic::Movsxd
        | Mnemonic::Lea
        | Mnemonic::Movss
        | Mnemonic::Movaps
        | Mnemonic::Movups
        | Mnemonic::Add
        | Mnemonic::Sub
        | Mnemonic::And
        | Mnemonic::Or
        | Mnemonic::Xor => Some((one.op0_kind() == OpKind::Register).then(|| one.op0_register())),
        _ => None,
    }
}

/// What is listed of `all`, and how many more there are.
fn listed(mut shown: Vec<String>, all: usize) -> Value {
    if all > shown.len() {
        shown.push(format!("and {} more", all - shown.len()));
    }
    json!(shown)
}

/// The numbers only one function of a pair uses.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Only {
    slots: BTreeSet<i64>,
    members: BTreeSet<i64>,
    addresses: BTreeSet<i64>,
}

impl Only {
    /// What `uses`, of a function of `side`, has alone, and whether it has
    /// alone a sum that is not known to be an address.
    fn of(side: &Side<'_, '_>, uses: &Uses, other: &Uses) -> (Self, bool) {
        let mut only = Self::default();
        let mut unproven = false;
        for one in &uses.accesses {
            if one.slot {
                if !other.has_slot(one.raw) {
                    only.slots.insert(one.raw);
                }
            } else if one.label() != 0
                && !(one.raw != 0 && other.has_member(one.raw))
                && !(one.total != 0 && other.has_member(one.total))
            {
                only.members.insert(one.label());
            }
        }
        for one in &uses.addresses {
            if one.used
                && !other.has_member(one.raw)
                && !(one.total != 0 && other.has_member(one.total))
                && !only.members.contains(&one.raw)
                && !only.members.contains(&one.total)
            {
                if side.is_pointer(uses, one.origin, MAX_PASSED) && !side.is_step(one) {
                    only.addresses.insert(one.raw);
                } else {
                    unproven = true;
                }
            }
        }
        (only, unproven)
    }

    fn len(&self) -> usize {
        self.slots.len() + self.members.len() + self.addresses.len()
    }

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn json(&self) -> Value {
        let list = |numbers: &BTreeSet<i64>| {
            let shown = numbers.iter().take(MAX_LISTED).map(|number| hex(*number));
            listed(shown.collect(), numbers.len())
        };
        let mut out = json!({});
        if !self.slots.is_empty() {
            out["call_slots"] = json!(list(&self.slots));
        }
        if !self.members.is_empty() {
            out["member_offsets"] = json!(list(&self.members));
        }
        if !self.addresses.is_empty() {
            out["addresses"] = json!(list(&self.addresses));
        }
        out
    }
}

/// A number of a kind that was one in the old build and is another now.
type Move = (Kind, i64, i64);

fn kind(slot: bool) -> Kind {
    if slot { Kind::Slot } else { Kind::Member }
}

/// The moves between two functions with the same number of accesses. None of
/// a kind that two accesses moved against each other in: they changed places
/// in the code.
fn aligned(sides: [&Side<'_, '_>; 2], old: &Uses, new: &Uses) -> BTreeSet<Move> {
    if old.accesses.len() != new.accesses.len() {
        return BTreeSet::new();
    }
    let mut moves: BTreeSet<Move> = old
        .accesses
        .iter()
        .zip(&new.accesses)
        .filter(|(from, to)| from.slot == to.slot && from.width == to.width && from.raw != to.raw)
        .map(|(from, to)| (kind(from.slot), from.raw, to.raw))
        .collect();
    if old.addresses.len() == new.addresses.len() {
        let pairs = old.addresses.iter().zip(&new.addresses);
        let moved = pairs.filter(|(from, to)| {
            from.raw != to.raw
                && from.used
                && to.used
                && old.is_pointer(from.origin)
                && new.is_pointer(to.origin)
                && !sides[0].is_step(from)
                && !sides[1].is_step(to)
        });
        moves.extend(moved.map(|(from, to)| (Kind::Member, from.raw, to.raw)));
    }
    for one in [Kind::Slot, Kind::Member] {
        let back = |(kind, from, to): &Move| *kind == one && moves.contains(&(one, *to, *from));
        if moves.iter().any(back) {
            moves.retain(|(kind, ..)| *kind != one);
        }
    }
    moves
}

/// One pair in which the sets differ.
struct Differs {
    at: u32,
    uses: [Rc<Uses>; 2],
    /// What is in one function only, then without what moved.
    only: [Only; 2],
}

impl Differs {
    fn numbers(&self, side: usize, kind: Kind) -> BTreeSet<i64> {
        self.uses[side]
            .accesses
            .iter()
            .filter(|one| one.slot == (kind == Kind::Slot))
            .map(|one| one.raw)
            .chain(
                self.uses[side]
                    .addresses
                    .iter()
                    .filter(|one| kind == Kind::Member && one.used)
                    .map(|one| one.raw),
            )
            .collect()
    }

    /// Takes the numbers out that `is_move` explains by one of the other
    /// function: the move, if they are `from` and `to`. Returns the moves.
    fn without(
        &mut self,
        kind: Kind,
        deltas: &BTreeSet<i64>,
        is_move: &dyn Fn(Move) -> bool,
    ) -> BTreeSet<Move> {
        let all = [self.numbers(0, kind), self.numbers(1, kind)];
        let mut out = BTreeSet::new();
        for side in 0..2 {
            let mut stays = |number: &i64| {
                let found = deltas.iter().find_map(|delta| {
                    let one = if side == 0 {
                        (kind, *number, number.wrapping_add(*delta))
                    } else {
                        (kind, number.wrapping_sub(*delta), *number)
                    };
                    let other = if side == 0 { one.2 } else { one.1 };
                    (all[1 - side].contains(&other) && is_move(one)).then_some(one)
                });
                out.extend(found);
                found.is_none()
            };
            let only = &mut self.only[side];
            if kind == Kind::Slot {
                only.slots.retain(&mut stays);
            } else {
                only.members.retain(&mut stays);
                only.addresses.retain(&mut stays);
            }
        }
        out
    }

    fn is_empty(&self) -> bool {
        self.only.iter().all(Only::is_empty)
    }
}

/// What a view says of the pairs.
#[derive(Default)]
pub(super) struct Found {
    /// The pairs of which nothing is known that would explain them, those
    /// with the same numbers in one row, with the indexes of examples.
    pub open: Rows,
    /// Those of them whose numbers are as far off as others moved.
    pub as_far: Rows,
    /// The pairs explained by a callee, by the callees.
    pub inlined: Rows,
    /// The pairs explained by moves, by the kind and how far.
    pub moves: BTreeMap<(&'static str, String), (Value, Vec<u32>)>,
    /// Pairs read, those whose sets differ, and those explained by moves, by
    /// callees and by nothing; and those that could not be read.
    pub read: usize,
    pub differ: usize,
    pub moved: usize,
    pub by_callees: usize,
    pub unexplained: usize,
    pub not_read: usize,
    /// Pairs in which a sum that only one function makes is not known to be
    /// an address.
    pub unproven: usize,
}

/// The sets of `pairs` that `keep` keeps; the others count as evidence of
/// what moved. `slot_moved` says what the tables of the classes say of a
/// slot, where they were read.
pub(super) fn found<'x, 'a>(
    pairs: &[(u32, &Pair)],
    keep: &dyn Fn(&Pair) -> bool,
    all: &[Pair],
    [old, new]: [&Side<'x, 'a>; 2],
    slot_moved: Option<&dyn Fn(i64, i64) -> bool>,
) -> Found {
    let mut out = Found::default();
    let mut moves: BTreeMap<Move, BTreeSet<u32>> = BTreeMap::new();
    let mut differs = Vec::new();
    for (at, pair) in pairs {
        if pair.changes & (change::OPERANDS | change::INSTRUCTIONS | change::PART) == 0 {
            continue;
        }
        let kept = keep(pair);
        let uses = [old.uses(pair.old), new.uses(pair.new)];
        if uses.iter().any(|uses| uses.unread) {
            out.not_read += usize::from(kept);
            continue;
        }
        out.read += usize::from(kept);
        // Other instructions may be as many by chance.
        if pair.changes & (change::INSTRUCTIONS | change::PART) == 0 {
            for one in aligned([old, new], &uses[0], &uses[1]) {
                moves.entry(one).or_default().insert(*at);
            }
        }
        if !kept {
            continue;
        }
        let (old_only, unproven_old) = Only::of(old, &uses[0], &uses[1]);
        let (new_only, unproven_new) = Only::of(new, &uses[1], &uses[0]);
        out.unproven += usize::from(unproven_old || unproven_new);
        let only = [old_only, new_only];
        if !only.iter().all(Only::is_empty) {
            differs.push(Differs {
                at: *at,
                uses,
                only,
            });
        }
    }
    out.differ = differs.len();
    // How far numbers moved in several pairs.
    let mut by_delta: BTreeMap<(Kind, i64), BTreeSet<u32>> = BTreeMap::new();
    for ((kind, from, to), pairs) in &moves {
        by_delta
            .entry((*kind, to.wrapping_sub(*from)))
            .or_default()
            .extend(pairs);
    }
    let shared = |pairs: &BTreeSet<u32>| pairs.len() as u64 >= MIN_SHARED_SHIFT;
    by_delta.retain(|_, pairs| shared(pairs));
    let deltas = |kind: Kind| -> BTreeSet<i64> {
        by_delta
            .keys()
            .filter(|(one, _)| *one == kind)
            .map(|(_, delta)| *delta)
            .collect()
    };
    let deltas = [
        (Kind::Slot, deltas(Kind::Slot)),
        (Kind::Member, deltas(Kind::Member)),
    ];
    let partner: HashMap<u32, u32> = all.iter().map(|pair| (pair.old, pair.new)).collect();
    let back: HashMap<u32, u32> = all.iter().map(|pair| (pair.new, pair.old)).collect();
    let mut open: BTreeMap<[Only; 2], (Vec<u32>, BTreeSet<i64>)> = BTreeMap::new();
    // By the callees and by which of the two functions has numbers alone.
    type Key = (BTreeSet<[Option<u32>; 2]>, [bool; 2]);
    let mut inlined: BTreeMap<Key, ([Only; 2], Vec<u32>)> = BTreeMap::new();
    let mut moved: BTreeMap<(Kind, i64), ([Only; 2], Vec<u32>)> = BTreeMap::new();
    for mut one in differs {
        let mut made = BTreeSet::new();
        for (kind, deltas) in &deltas {
            let tables = slot_moved.filter(|_| *kind == Kind::Slot);
            made.extend(one.without(*kind, deltas, &|(_, from, to)| {
                tables.is_some_and(|moved| moved(from, to))
            }));
            made.extend(one.without(*kind, deltas, &|one| moves.get(&one).is_some_and(shared)));
        }
        if one.is_empty() {
            out.moved += 1;
            for (kind, from, to) in &made {
                let entry = moved.entry((*kind, to.wrapping_sub(*from))).or_default();
                for (only, number) in entry.0.iter_mut().zip([from, to]) {
                    match kind {
                        Kind::Slot => only.slots.insert(*number),
                        _ => only.members.insert(*number),
                    };
                }
                if entry.1.last() != Some(&one.at) {
                    entry.1.push(one.at);
                }
            }
            continue;
        }
        let rest = one.only.clone();
        let callees = callees(&mut one, [old, new], [&partner, &back]);
        if one.is_empty() {
            out.by_callees += 1;
            let sides = [0, 1].map(|side: usize| rest[side].is_empty());
            let entry = inlined.entry((callees, sides)).or_default();
            for (all, rest) in entry.0.iter_mut().zip(rest) {
                all.slots.extend(rest.slots);
                all.members.extend(rest.members);
                all.addresses.extend(rest.addresses);
            }
            entry.1.push(one.at);
        } else {
            out.unexplained += 1;
            // As far as others moved, but not one of their moves.
            let only = one.only.clone();
            let mut as_far = BTreeSet::new();
            for (kind, deltas) in &deltas {
                let moves = one.without(*kind, deltas, &|_| true);
                as_far.extend(moves.iter().map(|(_, from, to)| to.wrapping_sub(*from)));
            }
            if !one.is_empty() {
                as_far.clear();
            }
            let entry = open.entry(only).or_default();
            entry.0.push(one.at);
            entry.1.extend(as_far);
        }
    }
    let row = |only: &[Only; 2], pairs: &[u32]| {
        let mut row = json!({ "kind": "one_sided", "pairs": pairs.len() });
        for (key, only) in ["old_only", "new_only"].iter().zip(only) {
            if !only.is_empty() {
                row[*key] = only.json();
            }
        }
        let examples = pairs.iter().take(MAX_EXAMPLES).copied().collect();
        (row, examples)
    };
    let mut open: Vec<_> = open.into_iter().collect();
    // A slot first: no compiler makes one. Then what most pairs have.
    open.sort_by_key(|(only, (pairs, _))| {
        (
            only.iter().all(|only| only.slots.is_empty()),
            std::cmp::Reverse(pairs.len()),
        )
    });
    for (only, (pairs, as_far)) in &open {
        let (mut row, examples) = row(only, pairs);
        if as_far.is_empty() {
            out.open.push((row, examples));
        } else {
            let as_far: Vec<String> = as_far.iter().map(|delta| hex(*delta)).collect();
            row["as_far_as_moves_elsewhere"] = json!(as_far);
            out.as_far.push((row, examples));
        }
    }
    let mut inlined: Vec<_> = inlined.into_iter().collect();
    inlined.sort_by_key(|(_, (_, pairs))| std::cmp::Reverse(pairs.len()));
    out.inlined = inlined
        .iter()
        .map(|((callees, _), (only, pairs))| {
            let (mut row, examples) = row(only, pairs);
            let named = callees
                .iter()
                .take(MAX_CALLEES)
                .map(|[left, right]| match (left, right) {
                    (Some(left), _) => function_ref(old.build.index, *left, false),
                    (None, right) => function_ref(new.build.index, right.unwrap_or(0), false),
                });
            let named: Vec<Value> = named.collect();
            row["likely"] = json!("inlined");
            row["callees"] = json!(named);
            if callees.len() > named.len() {
                row["callees_not_listed"] = json!(callees.len() - named.len());
            }
            (row, examples)
        })
        .collect();
    out.moves = moved
        .iter()
        .map(|((kind, delta), (only, pairs))| {
            let (mut row, examples) = row(only, pairs);
            row["likely"] = json!("moved");
            row["delta"] = json!(hex(*delta));
            ((kind.name(), hex(*delta)), (row, examples))
        })
        .collect();
    out
}

/// Takes the numbers out of `one` that a function uses which the other build
/// calls more often, or whose address it compares with: its code may be here
/// in place of the call. Returns those functions, old and new.
fn callees(
    one: &mut Differs,
    sides: [&Side<'_, '_>; 2],
    partner: [&HashMap<u32, u32>; 2],
) -> BTreeSet<[Option<u32>; 2]> {
    let mut out = BTreeSet::new();
    let uses = one.uses.clone();
    for here in 0..2 {
        for (callee, calls) in &uses[here].calls {
            let there = partner[here].get(callee).copied();
            let times = there
                .and_then(|there| uses[1 - here].calls.get(&there))
                .map_or(0, |calls| calls.times);
            if calls.times <= times {
                continue;
            }
            // What the callee itself has in the build where its code may be,
            // if it is there too, and else in the one that calls it. A pair that
            // is not read has no row that would show what changed in it.
            let read = |there: &u32| {
                !sides[here].uses(*callee).unread && !sides[1 - here].uses(*there).unread
            };
            let deep = match there.filter(read) {
                Some(there) => sides[1 - here].deep(there, MAX_DEPTH),
                None => sides[here].deep(*callee, MAX_DEPTH),
            };
            // A callee that is tested for has its code beside the test.
            for side in if calls.tested {
                [1 - here, here]
            } else {
                [1 - here, 1 - here]
            } {
                let only = &mut one.only[side];
                let before = only.len();
                only.slots.retain(|slot| !deep.slots.contains(slot));
                only.members.retain(|member| {
                    let of = |added: &i64| deep.members.contains(&member.wrapping_sub(*added));
                    !calls.added.iter().any(of)
                });
                only.addresses.retain(|address| {
                    let of = |added: &i64| {
                        let inside = address.wrapping_sub(*added);
                        deep.addresses.contains(&inside) || deep.members.contains(&inside)
                    };
                    !calls.added.iter().any(of)
                });
                if before != only.len() {
                    let mut pair = [Some(*callee), there];
                    if here == 1 {
                        pair.reverse();
                    }
                    out.insert(pair);
                }
            }
        }
    }
    out
}
