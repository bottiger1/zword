//! The slots of calls through a table and the member offsets that one
//! function of a changed pair uses and the other does not.
//!
//! What two compilers, or one compiler with other inlining, make of the same
//! source differs in registers, order and number of instructions. The set of
//! slots and offsets stays, but for three things that are told apart here: a
//! number that moved in other pairs too (a member or a virtual function
//! added to a class), a callee whose code is in the function in one build
//! and is called in the other, and an offset counted from another address of
//! the same object.

use std::{
    cell::RefCell,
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
/// Numbers, callees or moves listed in one place.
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

/// What is known of a register: how far it is from a value of unknown
/// origin, whether it is an address in the frame, and the access that
/// loaded it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Held {
    frame: bool,
    offset: i64,
    load: Option<u32>,
}

/// What is known where an instruction starts.
#[derive(Debug, Clone, Default)]
struct State {
    registers: [Held; 16],
    /// What the frame holds of it, by the place: counted from RSP or not,
    /// and the displacement.
    saved: Vec<((bool, i64), Held)>,
}

impl State {
    fn save(&mut self, at: (bool, i64), held: Option<Held>) {
        self.saved.retain(|(place, _)| *place != at);
        let held = held.filter(|held| !held.frame && *held != Held::default());
        self.saved.extend(held.map(|held| (at, held)));
    }

    fn saved(&self, at: (bool, i64)) -> Option<Held> {
        let mut saved = self.saved.iter();
        saved.find(|(place, _)| *place == at).map(|(_, held)| *held)
    }
}

/// A function's own code never reads the RBP it is entered with: what does
/// is a part, or a block reached in a way not read, of a function that has
/// its frame there.
fn entered() -> State {
    let mut state = State::default();
    state.registers[5].frame = true;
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

#[derive(Debug, Default)]
struct Calls {
    times: usize,
    /// Its address is taken.
    tested: bool,
    /// What the arguments may be from the values the caller has.
    added: BTreeSet<i64>,
}

/// What one function with its parts uses.
#[derive(Debug, Default)]
struct Uses {
    accesses: Vec<Access>,
    /// Numbers added to a register elsewhere (`lea`, `add`).
    addends: BTreeSet<i64>,
    calls: BTreeMap<u32, Calls>,
    /// Whether all of the code was read.
    unread: bool,
}

impl Uses {
    /// Whether the slot is called, or loaded with no call known to be of it:
    /// each block is read once, for one of the ways into it.
    fn has_slot(&self, slot: i64) -> bool {
        let mut accesses = self.accesses.iter();
        accesses.any(|one| (one.slot || one.entry) && one.raw == slot)
    }

    /// Whether a member at `offset` is accessed or its address taken, alone
    /// or as a part of something wider.
    fn has_member(&self, offset: i64) -> bool {
        self.addends.contains(&offset)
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
}

/// One build's functions as they are read here.
pub(super) struct Side<'x, 'a> {
    build: &'x Build<'a>,
    /// The functions that are a part of another one, paired as such.
    parts: HashSet<u32>,
    windows: bool,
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
        Self {
            build,
            parts,
            windows,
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
        let name = |ordinal| observed_name(self.build.index, ordinal as usize);
        match (name(callee), name(owner)) {
            _ if callee == owner => false,
            (Some(part), Some(own)) => {
                whole(part) == whole(own) && (part.contains(".part.") || part.contains(".cold"))
            }
            (Some(_), None) => false,
            (None, _) => branch || self.parts.contains(&callee),
        }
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
        let mut uses = Uses::default();
        let mut seen = HashSet::from([ordinal]);
        let mut ahead = vec![(ordinal, entered())];
        while let Some((part, state)) = ahead.pop() {
            let listing = shifts::instructions(&self.build.image, self.build.features, part, 64);
            let Some(code) = listing else {
                uses.unread = true;
                continue;
            };
            let end = self.build.features.functions[part as usize].end;
            uses.unread |= code.last().is_none_or(|last| last.next_ip() < end);
            let mut reader = Reader {
                side: self,
                code: &code,
                uses: &mut uses,
                info: InstructionInfoFactory::new(),
                parts: Vec::new(),
                owner: ordinal,
            };
            reader.run(state);
            for (part, state) in std::mem::take(&mut reader.parts) {
                if seen.len() >= MAX_PARTS {
                    uses.unread = true;
                } else if seen.insert(part) {
                    ahead.push((part, state));
                }
            }
        }
        uses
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
        if depth > 0 {
            for (callee, calls) in &uses.calls {
                if *callee == ordinal || deep.members.len() + deep.slots.len() > MAX_DEEP {
                    continue;
                }
                let below = self.deep(*callee, depth - 1);
                deep.slots.extend(&below.slots);
                for added in &calls.added {
                    deep.members
                        .extend(below.members.iter().map(|one| one.wrapping_add(*added)));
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
    uses: &'r mut Uses,
    info: InstructionInfoFactory,
    parts: Vec<(u32, State)>,
    owner: u32,
}

impl Reader<'_, '_, '_> {
    fn run(&mut self, state: State) {
        let mut done = vec![false; self.code.len()];
        let mut ahead = vec![(0, state)];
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
            ahead.push((next, table.clone().unwrap_or_else(entered)));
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
            self.access(&one, &mut state);
            match one.flow_control() {
                FlowControl::Next | FlowControl::Interrupt => {}
                FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch => {
                    let target = one.near_branch_target();
                    match shifts::place_of(self.code, target) {
                        Some(place) => ahead.push((place, state.clone())),
                        None => self.goes(
                            RefKind::Jump,
                            target,
                            &state,
                            one.flow_control() == FlowControl::ConditionalBranch,
                        ),
                    }
                    if one.flow_control() == FlowControl::UnconditionalBranch {
                        return;
                    }
                }
                FlowControl::Call => {
                    self.goes(RefKind::Call, one.near_branch_target(), &state, false);
                    self.called(&mut state);
                }
                FlowControl::IndirectCall => {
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
                _ => return,
            }
            at += 1;
        }
    }

    fn called(&self, state: &mut State) {
        for (at, held) in state.registers.iter_mut().enumerate() {
            let windows = self.side.windows && (at == 6 || at == 7);
            if !KEPT.iter().any(|kept| place(*kept) == Some(at)) && at != 4 && !windows {
                *held = Held::default();
            }
        }
    }

    fn goes(&mut self, kind: RefKind, target: u64, state: &State, branch: bool) {
        let Target::Function(callee) = self.side.build.resolver.target(kind, target, 0) else {
            return;
        };
        if kind != RefKind::Data && self.side.is_part(callee, self.owner, branch) {
            self.parts.push((callee, state.clone()));
            return;
        }
        let calls = self.uses.calls.entry(callee).or_default();
        calls.times += 1;
        calls.tested |= kind == RefKind::Data;
        calls.added.insert(0);
        for register in self.side.arguments() {
            if let Some(at) = place(*register)
                && !state.registers[at].frame
            {
                calls.added.insert(state.registers[at].offset);
            }
        }
    }

    fn held(&self, register: Register, state: &State) -> Held {
        if register.full_register() == Register::RSP {
            return Held {
                frame: true,
                ..Held::default()
            };
        }
        place(register).map_or_else(Held::default, |at| state.registers[at])
    }

    fn access(&mut self, one: &Instruction, state: &mut State) {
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
                self.goes(RefKind::Data, one.ip_rel_memory_address(), state, false);
            }
            Mnemonic::Lea => {
                if through && !from.frame {
                    self.uses.addends.extend([displacement, total]);
                }
                if through && wide(one.op0_register()) {
                    result = Some(Held {
                        frame: from.frame,
                        offset: if from.frame { 0 } else { total },
                        load: None,
                    });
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
                match added {
                    Some(value) if !held.frame => {
                        let offset = held.offset.wrapping_add(value);
                        self.uses.addends.extend([value, offset]);
                        result = Some(Held {
                            offset,
                            load: None,
                            ..held
                        });
                    }
                    _ => result = Some(Held { load: None, ..held }),
                }
            }
            _ => {}
        }
        if through && one.mnemonic() != Mnemonic::Lea && !from.frame {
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
                    ..Held::default()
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
                state.registers[at] = Held::default();
            }
        } else {
            for used in self.info.info(one).used_registers() {
                if !matches!(
                    used.access(),
                    OpAccess::Read | OpAccess::CondRead | OpAccess::None | OpAccess::NoMemAccess
                ) && let Some(at) = place(used.register())
                    && at != 4
                {
                    state.registers[at] = Held::default();
                }
            }
        }
        if let Some(held) = result
            && let Some(at) = place(one.op0_register())
        {
            state.registers[at] = held;
        }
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
}

impl Only {
    fn of(uses: &Uses, other: &Uses) -> Self {
        let mut only = Self::default();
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
        only
    }

    fn is_empty(&self) -> bool {
        self.slots.is_empty() && self.members.is_empty()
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
fn aligned(old: &Uses, new: &Uses) -> BTreeSet<Move> {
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
            let only = match kind {
                Kind::Slot => &mut self.only[side].slots,
                _ => &mut self.only[side].members,
            };
            only.retain(|number| {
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
            });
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
    /// The pairs explained by a callee, by the callees.
    pub inlined: Rows,
    /// The pairs explained by moves, by the kind and how far.
    pub moves: BTreeMap<(&'static str, String), (Value, Vec<u32>)>,
    /// Those of these moves that few pairs make, as the others that go as
    /// far are of other numbers.
    pub few: BTreeMap<(&'static str, String), Value>,
    /// Pairs read, those whose sets differ, and those explained by moves, by
    /// callees and by nothing; and those that could not be read.
    pub read: usize,
    pub differ: usize,
    pub moved: usize,
    pub by_callees: usize,
    pub unexplained: usize,
    pub not_read: usize,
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
            for one in aligned(&uses[0], &uses[1]) {
                moves.entry(one).or_default().insert(*at);
            }
        }
        let only = [Only::of(&uses[0], &uses[1]), Only::of(&uses[1], &uses[0])];
        if kept && !only.iter().all(Only::is_empty) {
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
    let mut few: BTreeMap<Move, BTreeSet<u32>> = BTreeMap::new();
    let mut open: BTreeMap<[Only; 2], Vec<u32>> = BTreeMap::new();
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
        // The moves that few pairs make explain a pair only whole, and only
        // where no table says otherwise.
        let before = one.only.clone();
        let mut lone = BTreeSet::new();
        for (kind, deltas) in &deltas {
            if *kind == Kind::Member || slot_moved.is_none() {
                lone.extend(one.without(*kind, deltas, &|_| true));
            }
        }
        if one.is_empty() {
            out.moved += 1;
            for (kind, from, to) in made.iter().chain(&lone) {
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
            for each in lone {
                few.entry(each).or_default().insert(one.at);
            }
            continue;
        }
        one.only = before;
        let rest = one.only.clone();
        let callees = callees(&mut one, [old, new], [&partner, &back]);
        if one.is_empty() {
            out.by_callees += 1;
            let sides = [0, 1].map(|side: usize| rest[side].is_empty());
            let entry = inlined.entry((callees, sides)).or_default();
            for (all, rest) in entry.0.iter_mut().zip(rest) {
                all.slots.extend(rest.slots);
                all.members.extend(rest.members);
            }
            entry.1.push(one.at);
        } else {
            out.unexplained += 1;
            open.entry(one.only).or_default().push(one.at);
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
    open.sort_by_key(|(only, pairs)| {
        (
            only.iter().all(|only| only.slots.is_empty()),
            std::cmp::Reverse(pairs.len()),
        )
    });
    out.open = open.iter().map(|(only, pairs)| row(only, pairs)).collect();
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
    let mut by_row: BTreeMap<(&'static str, String), Vec<String>> = BTreeMap::new();
    for ((kind, from, to), pairs) in few {
        let address = pairs.first().map(|at| {
            let pair = &all[*at as usize];
            old.build.index.function(pair.old as usize).address
        });
        let more = if pairs.len() > 1 {
            format!(" and {} more", pairs.len() - 1)
        } else {
            String::new()
        };
        by_row
            .entry((kind.name(), hex(to.wrapping_sub(from))))
            .or_default()
            .push(format!(
                "{} to {} in {:#x}{more}",
                hex(from),
                hex(to),
                address.unwrap_or(0)
            ));
    }
    out.few = by_row
        .into_iter()
        .map(|(key, moves)| {
            let all = moves.len();
            (
                key,
                listed(moves.into_iter().take(MAX_LISTED).collect(), all),
            )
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
            // if it is there too, and else in the one that calls it.
            let deep = match there {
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
                let before = only.slots.len() + only.members.len();
                only.slots.retain(|slot| !deep.slots.contains(slot));
                only.members.retain(|member| {
                    let of = |added: &i64| deep.members.contains(&member.wrapping_sub(*added));
                    !calls.added.iter().any(of)
                });
                if before != only.slots.len() + only.members.len() {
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
