//! The names of local variables the optimiser keeps in registers.
//!
//! A PDB says in which code a register holds a variable (`S_LOCAL` with
//! `S_DEFRANGE_REGISTER`). At an instruction of such a range the register has
//! one value, set by one instruction, by the function's caller or by the join
//! of several ways; a move from register to register makes no new one. So the
//! record names values, wherever else they are held, and a variable of the
//! text that is only ever given values of `n` is `n`.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use iced_x86::{
    Code, Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory, Mnemonic,
    OpAccess, OpKind, Register,
};
use serde_json::{Value as Json, json};

use super::model::RegisterLocal;
use crate::analysis::FunctionGraph;
use crate::annotations::inferred_names::{acceptable, written};
use crate::decompile::SourceLine;
use crate::decompile::literals::printer_name;
use crate::decompile::provenance::Provenance;
use crate::decompile::tokens::{EntityRef, TokenKind};

/// Instructions of a function that is followed.
const MAX_INSTRUCTIONS: usize = 50_000;
/// The general registers, the vector registers and the flags.
const REGISTERS: usize = 33;
const FLAGS: usize = 32;
const RAX: usize = 0;
const XMM0: usize = 16;

/// The `registers` of a function's stored signature: the ranges as offsets
/// from its entry `low`.
pub(super) fn to_json(low: u64, locals: &[RegisterLocal]) -> Json {
    let rows = locals.iter().map(|local| {
        let ranges = local.ranges.iter().map(|range| {
            let mut row = vec![json!(range.register), json!(u8::from(range.doubtful))];
            for (start, end) in &range.live {
                row.push(json!(start.wrapping_sub(low) as i64));
                row.push(json!(end.saturating_sub(*start)));
            }
            Json::Array(row)
        });
        let mut row = json!({"name": local.name, "ranges": ranges.collect::<Vec<_>>()});
        if local.parameter {
            row["parameter"] = json!(true);
        }
        if local.memory {
            row["memory"] = json!(true);
        }
        if let Some((size, signed)) = local.narrow {
            row["narrow"] = json!([size, signed]);
        }
        if let Some((start, end)) = local.block {
            row["block"] = json!([start.wrapping_sub(low) as i64, end.saturating_sub(start)]);
        }
        row
    });
    Json::Array(rows.collect())
}

/// A variable of the function and the code in which registers hold it.
struct Local {
    name: String,
    parameter: bool,
    memory: bool,
    narrow: Option<(u32, bool)>,
    block: Option<(u64, u64)>,
    ranges: Vec<Range>,
}

struct Range {
    register: usize,
    doubtful: bool,
    live: Vec<(u64, u64)>,
}

fn from_json(low: u64, value: &Json) -> Option<Vec<Local>> {
    let mut locals = Vec::new();
    for row in value.as_array()? {
        let mut ranges = Vec::new();
        for range in row["ranges"].as_array()? {
            let range = range.as_array()?;
            let mut live = Vec::new();
            for part in range.get(2..)?.chunks(2) {
                let start = low.wrapping_add_signed(part[0].as_i64()?);
                live.push((start, start.checked_add(part.get(1)?.as_u64()?)?));
            }
            ranges.push(Range {
                register: number(range[0].as_str()?)?,
                doubtful: range[1] != 0,
                live,
            });
        }
        locals.push(Local {
            name: row["name"].as_str()?.to_owned(),
            parameter: row["parameter"] == true,
            memory: row["memory"] == true,
            narrow: match row["narrow"].as_array() {
                Some(narrow) => Some((narrow.first()?.as_u64()? as u32, narrow.get(1)? == true)),
                None => None,
            },
            block: match row["block"].as_array() {
                Some(block) => {
                    let start = low.wrapping_add_signed(block.first()?.as_i64()?);
                    Some((start, start.checked_add(block.get(1)?.as_u64()?)?))
                }
                None => None,
            },
            ranges,
        });
    }
    Some(locals)
}

/// The number of a register by the name of any part of it but a high byte.
fn number(name: &str) -> Option<usize> {
    if let Some(vector) = name.strip_prefix("xmm").or(name.strip_prefix("ymm")) {
        return vector
            .parse()
            .ok()
            .filter(|n| *n < 16)
            .map(|n: usize| XMM0 + n);
    }
    if let Some(high) = name.strip_prefix('r')
        && high.as_bytes().first().is_some_and(u8::is_ascii_digit)
    {
        let digits = high.trim_end_matches(['b', 'w', 'd']);
        return digits.parse().ok().filter(|n| (8..16).contains(n));
    }
    const LOW: [&str; 8] = ["ax", "cx", "dx", "bx", "sp", "bp", "si", "di"];
    let name = name.trim_start_matches(['r', 'e']);
    LOW.iter().position(|low| {
        *low == name
            || name.strip_suffix('l') == Some(if low.ends_with('x') { &low[..1] } else { low })
    })
}

fn index(register: Register) -> Option<usize> {
    if register.is_gpr() {
        Some(register.full_register().number())
    } else if register.is_vector_register() {
        Some(XMM0 + register.number()).filter(|n| *n < FLAGS)
    } else {
        None
    }
}

/// What a register holds: a number for each place that gives one a value.
type Value = u32;
type State = [Value; REGISTERS];

struct Block {
    first: usize,
    end: usize,
    next: Vec<usize>,
}

/// The function's instructions and the value of every register before each.
struct Flow {
    code: Vec<Instruction>,
    at: HashMap<u64, usize>,
    before: Vec<Option<State>>,
    /// The instruction and register of each value; a join's block instead.
    values: Vec<Origin>,
    known: HashMap<Origin, Value>,
    /// The registers something may still read, before each instruction.
    live: Vec<u64>,
    /// What the ways into a join bring.
    inputs: BTreeMap<Value, BTreeSet<Value>>,
    /// The registers each instruction reads.
    reads: Vec<u64>,
    /// Every way from one instruction to the next that is no plain step.
    edges: Vec<(usize, usize)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Origin {
    Entry(usize),
    Set(usize, usize),
    Join(usize, usize),
}

struct Numbers {
    known: HashMap<Origin, Value>,
    values: Vec<Origin>,
}

impl Numbers {
    fn of(&mut self, origin: Origin) -> Value {
        *self.known.entry(origin).or_insert_with(|| {
            self.values.push(origin);
            self.values.len() as Value - 1
        })
    }
}

/// `mov r, r` of a whole or a zero-extended register, or of a vector one:
/// from and to.
fn copy(instruction: &Instruction) -> Option<(usize, usize)> {
    let moves = matches!(
        instruction.code(),
        Code::Mov_r64_rm64
            | Code::Mov_rm64_r64
            | Code::Mov_r32_rm32
            | Code::Mov_rm32_r32
            | Code::Movaps_xmm_xmmm128
            | Code::Movaps_xmmm128_xmm
            | Code::Movups_xmm_xmmm128
            | Code::Movups_xmmm128_xmm
            | Code::Movapd_xmm_xmmm128
            | Code::Movdqa_xmm_xmmm128
    );
    (moves
        && instruction.op0_kind() == OpKind::Register
        && instruction.op1_kind() == OpKind::Register)
        .then(|| {
            Some((
                index(instruction.op1_register())?,
                index(instruction.op0_register())?,
            ))
        })
        .flatten()
}

/// The registers an instruction reads and writes, the flags one of them.
fn effects(
    info: &mut InstructionInfoFactory,
    instruction: &Instruction,
) -> (Vec<usize>, Vec<usize>) {
    let (mut reads, mut writes) = (Vec::new(), Vec::new());
    let zeroes = matches!(
        instruction.mnemonic(),
        Mnemonic::Xor | Mnemonic::Sub | Mnemonic::Xorps | Mnemonic::Xorpd | Mnemonic::Pxor
    ) && instruction.op_count() == 2
        && instruction.op0_kind() == OpKind::Register
        && instruction.op1_kind() == OpKind::Register
        && instruction.op0_register() == instruction.op1_register();
    for used in info.info(instruction).used_registers() {
        let Some(register) = index(used.register()) else {
            continue;
        };
        let access = used.access();
        let read = matches!(
            access,
            OpAccess::Read | OpAccess::CondRead | OpAccess::ReadWrite | OpAccess::ReadCondWrite
        );
        let write = matches!(
            access,
            OpAccess::Write | OpAccess::CondWrite | OpAccess::ReadWrite | OpAccess::ReadCondWrite
        );
        if read && !zeroes {
            reads.push(register);
        }
        if write {
            writes.push(register);
        }
    }
    if instruction.rflags_read() != 0 {
        reads.push(FLAGS);
    }
    if instruction.rflags_modified() != 0 {
        writes.push(FLAGS);
    }
    if matches!(
        instruction.flow_control(),
        FlowControl::Call | FlowControl::IndirectCall
    ) {
        // rax, rcx, rdx, r8 to r11, xmm0 to xmm5.
        writes.extend([0, 1, 2, 8, 9, 10, 11, FLAGS]);
        writes.extend(XMM0..XMM0 + 6);
        // It may take any of the argument registers.
        reads.extend([1, 2, 8, 9]);
        reads.extend(XMM0..XMM0 + 4);
    }
    for list in [&mut reads, &mut writes] {
        list.sort_unstable();
        list.dedup();
    }
    (reads, writes)
}

impl Flow {
    fn of(graph: &FunctionGraph) -> Option<Self> {
        if graph.architecture != "x86_64"
            || graph.format != "pe"
            || graph.instruction_count > MAX_INSTRUCTIONS
        {
            return None;
        }
        let mut code = Vec::new();
        let mut at = HashMap::new();
        let mut blocks = Vec::new();
        let starts: HashMap<u64, usize> = (graph.blocks.iter().enumerate())
            .map(|(number, block)| (block.start, number))
            .collect();
        for block in &graph.blocks {
            let first = code.len();
            for record in &block.instructions {
                let bytes = crate::ir::decode_hex(&record.bytes)?;
                let mut decoder =
                    Decoder::with_ip(64, &bytes, record.address, DecoderOptions::NONE);
                let instruction = decoder.decode();
                if instruction.is_invalid() || at.insert(record.address, code.len()).is_some() {
                    return None;
                }
                code.push(instruction);
            }
            blocks.push(Block {
                first,
                end: code.len(),
                next: (block.successors.iter())
                    .filter_map(|next| starts.get(next).copied())
                    .collect(),
            });
        }
        let mut info = InstructionInfoFactory::new();
        let (reads, written): (Vec<Vec<usize>>, Vec<Vec<usize>>) = (code.iter())
            .map(|instruction| effects(&mut info, instruction))
            .unzip();
        let mut numbers = Numbers {
            known: HashMap::new(),
            values: Vec::new(),
        };
        let mut entries: Vec<Option<State>> = vec![None; blocks.len()];
        let entry = *starts.get(&graph.entry)?;
        entries[entry] = Some(std::array::from_fn(|register| {
            numbers.of(Origin::Entry(register))
        }));
        let step = |numbers: &mut Numbers, state: &mut State, at: usize| {
            if let Some((from, to)) = copy(&code[at]) {
                state[to] = state[from];
                return;
            }
            for &register in &written[at] {
                state[register] = numbers.of(Origin::Set(at, register));
            }
        };
        let mut pending: BTreeSet<usize> = BTreeSet::from([entry]);
        let mut left = 64 * blocks.len() + 64;
        while let Some(number) = pending.pop_first() {
            left = left.checked_sub(1)?;
            let mut state = entries[number]?;
            for at in blocks[number].first..blocks[number].end {
                step(&mut numbers, &mut state, at);
            }
            for &next in &blocks[number].next {
                match &mut entries[next] {
                    Some(known) => {
                        let mut changed = false;
                        for register in 0..REGISTERS {
                            if known[register] == state[register] {
                                continue;
                            }
                            let join = numbers.of(Origin::Join(next, register));
                            changed |= known[register] != join;
                            known[register] = join;
                        }
                        if changed {
                            pending.insert(next);
                        }
                    }
                    missing => {
                        *missing = Some(state);
                        pending.insert(next);
                    }
                }
            }
        }
        let mut before = vec![None; code.len()];
        let mut inputs: BTreeMap<Value, BTreeSet<Value>> = BTreeMap::new();
        for (block, entry) in blocks.iter().zip(&entries) {
            let Some(mut state) = *entry else { continue };
            for (at, held) in (before.iter_mut().enumerate())
                .take(block.end)
                .skip(block.first)
            {
                *held = Some(state);
                step(&mut numbers, &mut state, at);
            }
            for &next in &block.next {
                for (register, value) in state.iter().enumerate() {
                    if let Some(join) = numbers.known.get(&Origin::Join(next, register)) {
                        inputs.entry(*join).or_default().insert(*value);
                    }
                }
            }
        }
        let mask = |list: &[usize]| {
            list.iter()
                .fold(0u64, |mask, register| mask | 1 << register)
        };
        let masks: Vec<(u64, u64)> = (reads.iter().zip(&written))
            .map(|(reads, writes)| (mask(reads), mask(writes)))
            .collect();
        let mut live = vec![0u64; code.len()];
        let mut starts = vec![0u64; blocks.len()];
        loop {
            let mut changed = false;
            for (number, block) in blocks.iter().enumerate().rev() {
                // What leaves the function may be its result.
                let mut after = match block.next.is_empty() {
                    true => 1 << RAX | 1 << XMM0,
                    false => (block.next.iter()).fold(0, |mask, &next| mask | starts[next]),
                };
                for at in (block.first..block.end).rev() {
                    let (reads, writes) = masks[at];
                    after = after & !writes | reads;
                    live[at] = after;
                }
                changed |= std::mem::replace(&mut starts[number], after) != after;
            }
            if !changed {
                break;
            }
        }
        let edges = (blocks.iter())
            .filter(|block| block.end > block.first)
            .flat_map(|block| (block.next.iter()).map(|&next| (block.end - 1, blocks[next].first)))
            .collect();
        Some(Self {
            edges,
            code,
            at,
            before,
            values: numbers.values,
            known: numbers.known,
            live,
            inputs,
            reads: masks.iter().map(|(reads, _)| *reads).collect(),
        })
    }

    /// `values` and the joins of nothing but them.
    fn joined(&self, values: &BTreeSet<Value>) -> BTreeSet<Value> {
        let mut all: BTreeSet<Value> = self.inputs.keys().copied().collect();
        loop {
            let out: Vec<Value> = (all.iter())
                .filter(|join| {
                    !(self.inputs[*join].iter())
                        .all(|input| values.contains(input) || all.contains(input))
                })
                .copied()
                .collect();
            if out.is_empty() {
                break;
            }
            for join in out {
                all.remove(&join);
            }
        }
        all.extend(values);
        all
    }

    /// What `value` is computed from in one step; nothing for a call.
    fn sources(&self, value: Value) -> Vec<Value> {
        match self.values[value as usize] {
            Origin::Entry(_) => Vec::new(),
            Origin::Join(..) => (self.inputs.get(&value).into_iter().flatten())
                .copied()
                .collect(),
            Origin::Set(at, _)
                if matches!(
                    self.code[at].flow_control(),
                    FlowControl::Call | FlowControl::IndirectCall
                ) =>
            {
                Vec::new()
            }
            Origin::Set(at, _) => (self.before[at].iter().flatten().enumerate())
                .filter(|(register, _)| *register != FLAGS && self.reads[at] >> register & 1 != 0)
                .map(|(_, value)| *value)
                .collect(),
        }
    }

    /// Whether `value` is a register less one.
    fn counts_down(&self, value: Value) -> bool {
        let Origin::Set(at, _) = self.values[value as usize] else {
            return false;
        };
        let instruction = &self.code[at];
        let immediate = || {
            (!matches!(instruction.op1_kind(), OpKind::Register | OpKind::Memory))
                .then(|| instruction.immediate(1) as i64 as i32)
        };
        match instruction.mnemonic() {
            Mnemonic::Dec => true,
            Mnemonic::Sub => immediate() == Some(1),
            Mnemonic::Add => immediate() == Some(-1),
            Mnemonic::Lea => instruction.memory_displacement64() as i32 == -1,
            _ => false,
        }
    }

    /// Whether one of `goals` is computed from a value of `from`, over any
    /// number of steps but no call. A join of several ways alone is no step.
    fn computed(&self, goals: impl Iterator<Item = Value>, from: &BTreeSet<Value>) -> bool {
        self.reached(goals, from, false)
    }

    /// The same where a join alone is a step too.
    fn computed_any(&self, goals: impl Iterator<Item = Value>, from: &BTreeSet<Value>) -> bool {
        self.reached(goals, from, true)
    }

    fn reached(
        &self,
        goals: impl Iterator<Item = Value>,
        from: &BTreeSet<Value>,
        joins: bool,
    ) -> bool {
        let mut pending: Vec<(Value, bool)> = goals.map(|value| (value, joins)).collect();
        let mut seen: BTreeSet<(Value, bool)> = pending.iter().copied().collect();
        while let Some((value, stepped)) = pending.pop() {
            let stepped = stepped || matches!(self.values[value as usize], Origin::Set(..));
            for source in self.sources(value) {
                if stepped && from.contains(&source) {
                    return true;
                }
                if seen.insert((source, stepped)) {
                    pending.push((source, stepped));
                }
            }
        }
        false
    }

    /// Whether the code reads one of `values` as it is. The compiler adds up
    /// the terms of `v = a + b; f(v + 8)` in the order it likes, `a + 8` and
    /// then `b`, and calls the first sum `v`; for `v = a + b - 1` it may keep
    /// `a + b` as `v` and take the 1 away at each use. Such a value is only
    /// read by steps of the kind that made it.
    fn read_as_is(&self, values: &BTreeSet<Value>) -> bool {
        let made: BTreeSet<Step> = (values.iter())
            .filter_map(|value| match self.values[*value as usize] {
                Origin::Set(at, _) => made_by(&self.code[at]),
                _ => None,
            })
            .collect();
        let mut stepped = false;
        for (at, instruction) in self.code.iter().enumerate() {
            // What a `ret` leaves in the result's register may be the result.
            let result = match instruction.flow_control() {
                FlowControl::Return => 1 << RAX | 1 << XMM0,
                _ => 0,
            };
            let read = |register: usize| {
                (self.reads[at] | result) >> register & 1 != 0
                    && self.before[at].is_some_and(|state| values.contains(&state[register]))
            };
            if copy(instruction).is_some() || !(0..FLAGS).any(read) {
                continue;
            }
            if !(made.iter()).any(|step| goes_on(instruction, *step, read)) {
                return true;
            }
            stepped = true;
        }
        !stepped
    }

    /// Whether the code from `start` to `end` is entered at one place.
    fn one_entry(&self, (start, end): (u64, u64)) -> bool {
        let inside = |at: usize| (start..end).contains(&self.code[at].ip());
        let entries: BTreeSet<usize> = (self.edges.iter())
            .filter(|(from, to)| !inside(*from) && inside(*to))
            .map(|(_, to)| *to)
            .collect();
        entries.len() <= 1
    }

    /// Whether `value` is computed from one of several that arms of an `if`
    /// or a `switch` bring and that is no variable (`claimed`): the compiler
    /// makes one of two arms' equal ends, and one record of their variables.
    /// The turns of a loop are no arms.
    fn of_arms(&self, value: Value, claimed: impl Fn(Value) -> bool) -> bool {
        let mut pending = vec![value];
        let mut seen: BTreeSet<Value> = BTreeSet::new();
        while let Some(next) = pending.pop() {
            if !seen.insert(next) || next != value && claimed(next) {
                continue;
            }
            match self.values[next as usize] {
                Origin::Entry(_) => {}
                Origin::Join(..) => {
                    let itself = BTreeSet::from([next]);
                    if next != value && !self.computed_any([next].into_iter(), &itself) {
                        return true;
                    }
                    if next != value {
                        pending.extend(self.sources(next));
                    }
                }
                Origin::Set(at, _) => pending.extend(
                    (self.before[at].iter().flatten().enumerate())
                        .filter(|(register, held)| {
                            *register != FLAGS
                                && self.reads[at] >> register & 1 != 0
                                && (!self.calls(at) || self.passed(**held))
                        })
                        .map(|(_, held)| *held),
                ),
            }
        }
        false
    }

    /// Whether `value`, in a register a call may take, was put there: what an
    /// earlier call left is nothing of this one's.
    fn passed(&self, value: Value) -> bool {
        match self.values[value as usize] {
            Origin::Entry(_) => false,
            Origin::Set(at, _) => !self.calls(at),
            Origin::Join(..) => (self.inputs.get(&value).into_iter().flatten()).all(|input| {
                matches!(self.values[*input as usize], Origin::Set(at, _) if !self.calls(at))
            }),
        }
    }

    fn calls(&self, at: usize) -> bool {
        matches!(
            self.code[at].flow_control(),
            FlowControl::Call | FlowControl::IndirectCall
        )
    }

    /// Whether one of `values` is still read where a step from it to another
    /// one of them is made: the compiler took the step early, and the variable
    /// of the source has the older value there.
    fn early(&self, values: &BTreeSet<Value>) -> bool {
        let steps: Vec<(Value, BTreeSet<Value>)> = (values.iter())
            .filter(|value| matches!(self.values[**value as usize], Origin::Set(..)))
            .map(|&new| {
                let old = (values.iter().copied())
                    .filter(|&old| {
                        old != new && self.computed([new].into_iter(), &BTreeSet::from([old]))
                    })
                    .collect();
                (new, old)
            })
            .collect();
        steps.iter().any(|(new, old)| {
            !old.is_empty()
                && (0..self.code.len()).any(|at| {
                    copy(&self.code[at]).is_none()
                        && self.held(at).any(|held| held == *new)
                        && (self.before[at].iter().flatten().enumerate()).any(|(register, held)| {
                            old.contains(held) && self.reads[at] >> register & 1 != 0
                        })
                })
        })
    }

    /// Whether `value`, in a variable of `size` bytes, may be the low part of
    /// a variable or have more than one: for `int n = f(); unsigned char low =
    /// n;` the record may call the byte `n`, and what a register holds beside
    /// a `short` is no part of it.
    fn cut(&self, value: Value, size: Option<&u32>, narrow: Option<(u32, bool)>) -> bool {
        use Mnemonic as M;
        let Origin::Set(at, _) = self.values[value as usize] else {
            return narrow.is_some();
        };
        let instruction = &self.code[at];
        let widened = match instruction.mnemonic() {
            M::Movzx | M::Movsx => {
                let from = match instruction.op1_kind() {
                    OpKind::Register => instruction.op1_register().size() as u32,
                    _ => instruction.memory_size().size() as u32,
                };
                Some((from, instruction.mnemonic() == M::Movsx))
            }
            _ => None,
        };
        let Some((bytes, signed)) = narrow else {
            return widened.is_some() && instruction.op1_kind() == OpKind::Register;
        };
        let constant = instruction.op_count() == 2
            && (!matches!(instruction.op1_kind(), OpKind::Register | OpKind::Memory)
                && instruction.mnemonic() == M::Mov
                || matches!(instruction.mnemonic(), M::Xor | M::Sub)
                    && instruction.op1_kind() == OpKind::Register
                    && instruction.op0_register() == instruction.op1_register());
        !(size == Some(&bytes)
            || constant
            || widened.is_some_and(|(from, sign)| {
                from == bytes && sign == signed || from < bytes && (!sign || signed)
            }))
    }

    /// The values registers hold before the instruction at `at` that
    /// something may still read.
    fn held(&self, at: usize) -> impl Iterator<Item = Value> + '_ {
        let live = self.live[at];
        (self.before[at].iter().flatten().enumerate())
            .filter(move |(register, _)| *register < FLAGS && live >> register & 1 != 0)
            .map(|(_, value)| *value)
    }

    /// The value the instruction at `at` leaves in `register`.
    fn set(&self, at: usize, register: usize) -> Option<Value> {
        self.known.get(&Origin::Set(at, register)).copied()
    }
}

/// What an instruction does whose terms may be taken in any order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Step {
    Sum,
    Product,
    Bits,
}

fn made_by(instruction: &Instruction) -> Option<Step> {
    use Mnemonic as M;
    match instruction.mnemonic() {
        M::Add | M::Sub | M::Inc | M::Dec | M::Neg | M::Lea => Some(Step::Sum),
        M::Imul | M::Shl => Some(Step::Product),
        M::And | M::Or | M::Xor | M::Not => Some(Step::Bits),
        _ => None,
    }
}

/// Whether `instruction` only goes on with the `step` that made the values in
/// the registers of `read`: of a sum `v + x`, `v[2]` and `v < 5`.
fn goes_on(instruction: &Instruction, step: Step, read: impl Fn(usize) -> bool) -> bool {
    use Mnemonic as M;
    let of = |register| index(register).is_some_and(&read);
    let mnemonic = instruction.mnemonic();
    let (base, scaled) = (instruction.memory_base(), instruction.memory_index());
    if of(base) || of(scaled) {
        let times = instruction.memory_index_scale() > 1 || base == scaled;
        // `v[v]`, or a value stored where another one of it says.
        let twice = (0..instruction.op_count()).any(|operand| {
            instruction.op_kind(operand) == OpKind::Register
                && of(instruction.op_register(operand))
                && !(operand == 0 && matches!(mnemonic, M::Lea | M::Mov | M::Movsxd | M::Movzx))
        });
        return !twice
            && match step {
                Step::Sum => {
                    instruction.memory_displacement64() != 0
                        || !times && base != Register::None && scaled != Register::None
                }
                Step::Product => mnemonic == M::Lea && times,
                Step::Bits => false,
            };
    }
    match step {
        Step::Sum => {
            matches!(mnemonic, M::Inc | M::Dec | M::Neg | M::Add | M::Sub)
                || mnemonic == M::Cmp
                    && !matches!(instruction.op1_kind(), OpKind::Register | OpKind::Memory)
        }
        Step::Product => matches!(mnemonic, M::Imul | M::Shl | M::Neg),
        Step::Bits => {
            matches!(mnemonic, M::And | M::Or | M::Xor | M::Not)
                || mnemonic == M::Test && instruction.op0_register() != instruction.op1_register()
        }
    }
}

/// A local variable of the function the text calls `was`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Named {
    /// The variable's number in the stored text.
    pub was: String,
    pub name: String,
    /// How many definitions it has there, each of them known.
    pub writes: usize,
}

/// The names of a function's text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Names {
    pub named: Vec<Named>,
    /// Every name the record has for a variable of the function itself.
    pub own: BTreeSet<String>,
}

/// The variables of the stored text `lines` that are locals the PDB names.
pub(crate) fn plan(
    entry: u64,
    registers: &Json,
    lines: &[SourceLine],
    provenance: &Provenance,
    graph: &FunctionGraph,
) -> Names {
    let Some(locals) = from_json(entry, registers) else {
        return Names::default();
    };
    let mut names = Names {
        named: Vec::new(),
        own: locals.iter().map(|local| local.name.clone()).collect(),
    };
    let Some(flow) = Flow::of(graph) else {
        return names;
    };
    // The locals each value is, and the values that one may be.
    let mut claims: HashMap<Value, BTreeSet<usize>> = HashMap::new();
    let mut doubted: BTreeSet<Value> = BTreeSet::new();
    let mut split: BTreeSet<usize> = BTreeSet::new();
    let mut places: Vec<BTreeMap<usize, Value>> = vec![BTreeMap::new(); locals.len()];
    let mut order: Vec<(u64, usize)> = flow.at.iter().map(|(&at, &index)| (at, index)).collect();
    order.sort_unstable();
    for (local, record) in locals.iter().enumerate() {
        let mut held: HashMap<usize, Value> = HashMap::new();
        for range in &record.ranges {
            for &(start, end) in &range.live {
                let from = order.partition_point(|(at, _)| *at < start);
                for &(at, index) in &order[from..] {
                    if at >= end {
                        break;
                    }
                    let Some(state) = &flow.before[index] else {
                        continue;
                    };
                    let value = state[range.register];
                    // Two registers that hold it and differ: one of the two
                    // is said wrongly, even where it only may hold it.
                    if *held.entry(index).or_insert(value) != value {
                        split.insert(local);
                    }
                    if range.doubtful {
                        doubted.insert(value);
                        continue;
                    }
                    claims.entry(value).or_default().insert(local);
                    places[local].insert(index, value);
                }
            }
        }
    }
    let mut info = InstructionInfoFactory::new();
    // What each variable of the text is given: a value, or one not known.
    let mut given: BTreeMap<String, BTreeSet<Option<Value>>> = BTreeMap::new();
    let mut writes: BTreeMap<String, usize> = BTreeMap::new();
    let mut floats: BTreeSet<String> = BTreeSet::new();
    let mut sizes: BTreeMap<String, u32> = BTreeMap::new();
    for line in lines {
        let mut last_type = None;
        let mut tokens: Vec<_> = line.tokens.iter().collect();
        tokens.sort_by_key(|token| token.start);
        for (number, token) in tokens.iter().enumerate() {
            let (start, end) = (
                token.start as usize,
                token.start as usize + usize::from(token.len),
            );
            let Some(text) = line.text.get(start..end) else {
                continue;
            };
            if token.kind == TokenKind::Type {
                last_type = Some((text, end));
            }
            if token.kind != TokenKind::Local
                || !matches!(token.entity, Some(EntityRef::Variable { .. }))
            {
                continue;
            }
            if let Some((ty, _)) = last_type
                && line.text.trim_start().starts_with(ty)
                && !line.text[..start].contains('=')
            {
                sizes.entry(text.to_owned()).or_insert(match ty {
                    "bool" | "char" | "uint8_t" | "int8_t" => 1,
                    "uint16_t" | "int16_t" => 2,
                    _ => 4,
                });
            }
            let declared = last_type.is_some_and(|(_, to)| line.text[to..start].trim().is_empty());
            if last_type.is_some_and(|(ty, _)| {
                line.text.trim_start().starts_with(ty) && matches!(ty, "float" | "double")
            }) && !line.text[..start].contains('=')
            {
                floats.insert(text.to_owned());
            }
            // `/* rdx=v3? */` says what a register still holds there.
            let comment = line.text[..start].rfind("/*") > line.text[..start].rfind("*/");
            if comment || !written(&line.text, start, end, declared) {
                continue;
            }
            // Only `v = expression;`: no step, no part of a call.
            let after = line.text[end..].trim_start();
            let value = after
                .strip_prefix('=')
                .filter(|rest| !rest.starts_with('='))
                .and_then(|right| {
                    let members = provenance.members(token.origin);
                    if members.is_empty() {
                        // A parameter as it came.
                        let next = tokens.get(number + 1..)?.iter().find(|next| {
                            next.start as usize > end && next.kind != TokenKind::Operator
                        })?;
                        let to = next.start as usize + usize::from(next.len);
                        let name = line.text.get(next.start as usize..to)?;
                        let alone = right.trim_start().strip_prefix(name)?;
                        return (next.kind == TokenKind::Param && matches!(alone.trim(), ";"))
                            .then(|| self::number(name))
                            .flatten()
                            .and_then(|register| {
                                flow.known.get(&Origin::Entry(register)).copied()
                            });
                    }
                    if provenance.truncated_origins.contains(&token.origin) {
                        return None;
                    }
                    let members: BTreeSet<usize> = members
                        .iter()
                        .map(|member| {
                            let row = provenance.instructions.get(*member as usize)?;
                            flow.at.get(&row.0).copied()
                        })
                        .collect::<Option<_>>()?;
                    result(
                        &flow,
                        &mut info,
                        &members,
                        floats.contains(text),
                        header(right),
                    )
                });
            given.entry(text.to_owned()).or_default().insert(value);
            *writes.entry(text.to_owned()).or_default() += 1;
        }
    }
    let mut found: Vec<(&String, usize, BTreeSet<Value>)> = Vec::new();
    for (was, values) in &given {
        let Some(values) = values.iter().copied().collect::<Option<BTreeSet<Value>>>() else {
            continue;
        };
        let joined = flow.joined(&values);
        let candidates: BTreeSet<usize> = (joined.iter())
            .filter_map(|value| claims.get(value))
            .flatten()
            .copied()
            .collect();
        // Every value is the variable's from where it is set.
        let is: Vec<usize> = (candidates.into_iter())
            .filter(|local| {
                (values.iter()).all(|value| claims.get(value).is_some_and(|of| of.contains(local)))
            })
            .collect();
        let [local] = is[..] else {
            continue;
        };
        if locals[local].parameter || split.contains(&local) {
            continue;
        }
        // A value that is another variable's too is read as this one alone.
        let apart = (values.iter())
            .filter(|value| claims.get(value).is_some_and(|of| of.len() > 1))
            .any(|value| {
                (0..flow.code.len()).any(|at| {
                    copy(&flow.code[at]).is_none()
                        && places[local].get(&at) != Some(value)
                        && (flow.before[at].iter().flatten().enumerate()).any(|(register, held)| {
                            held == value && flow.reads[at] >> register & 1 != 0
                        })
                })
            });
        if apart {
            continue;
        }
        // A loop that counts its rounds down is not the counter of the source,
        // whose name it can still have.
        let steps = joined.iter().any(|value| {
            let itself = BTreeSet::from([*value]);
            flow.computed([*value].into_iter(), &itself)
                && (flow.counts_down(*value)
                    || flow.sources(*value).into_iter().any(|source| {
                        !joined.contains(&source)
                            && !claims.get(&source).is_some_and(|of| of.contains(&local))
                            && matches!(flow.values[source as usize], Origin::Join(..))
                            && flow.computed([source].into_iter(), &itself)
                    }))
        });
        if steps {
            continue;
        }
        // The compiler lets a variable begin at a step of the expression it is
        // set to, and end at a value computed from it in its register: of two
        // values, one from the other, either may be no value of the variable.
        let others: BTreeSet<Value> = (places[local].values().copied())
            .filter(|value| !joined.contains(value))
            .collect();
        if flow.computed(others.iter().copied(), &joined)
            || flow.computed(joined.iter().copied(), &others)
        {
            continue;
        }
        // What changes in memory is not what a register still holds. Arms
        // that end alike share the code and the record of one of them.
        let claimed = |value| claims.contains_key(&value) || doubted.contains(&value);
        if locals[local].memory
            || (locals[local].block).is_some_and(|block| !flow.one_entry(block))
            || (values.iter()).any(|value| flow.of_arms(*value, claimed))
            || (values.iter()).any(|value| flow.cut(*value, sizes.get(was), locals[local].narrow))
            || flow.early(&joined)
            || !flow.read_as_is(&joined)
        {
            continue;
        }
        found.push((was, local, joined));
    }
    // Two values of one variable, both still to be read: the name would say
    // of neither which.
    let both = |one: &BTreeSet<Value>, two: &BTreeSet<Value>| {
        (0..flow.code.len()).any(|at| {
            flow.held(at)
                .any(|held| one.contains(&held) && !two.contains(&held))
                && flow
                    .held(at)
                    .any(|held| two.contains(&held) && !one.contains(&held))
        })
    };
    let mut named = Vec::new();
    for (was, local, joined) in &found {
        let name = &locals[*local].name;
        let newer = places[*local].iter().any(|(at, value)| {
            !joined.contains(value) && flow.held(*at).any(|held| joined.contains(&held))
        });
        let alone = found
            .iter()
            .all(|(other, of, values)| of != local || other == was || !both(joined, values));
        if alone && !newer {
            named.push(Named {
                was: (*was).clone(),
                name: name.clone(),
                writes: writes[*was],
            });
        }
    }
    names.named = named;
    names
}

/// Of `for (v = first; ...` or `v = v + 1) {`, the expression.
fn header(right: &str) -> &str {
    let mut depth = 0usize;
    for (at, byte) in right.bytes().enumerate() {
        match byte {
            b'(' | b'[' => depth += 1,
            b')' | b']' if depth == 0 => return &right[..at],
            b')' | b']' => depth -= 1,
            b';' if depth == 0 => return &right[..at],
            _ => {}
        }
    }
    right
}

/// What an expression computes last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A variable or a parameter by its name.
    Name,
    Number,
    Call,
    Load,
    Address,
    Sum,
    Product,
    Quotient,
    Left,
    Right,
    And,
    Or,
    Xor,
    Not,
    Negative,
    Compared,
    Chosen,
}

/// An expression without its casts: what it computes last, whether it was
/// cast, and every number in it.
struct Shape {
    kind: Kind,
    cast: bool,
    numbers: Vec<u64>,
    scaled: bool,
    /// What a sum adds, brackets taken as one.
    terms: usize,
}

fn shape(text: &str) -> Option<Shape> {
    let mut plain = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("/*") {
        plain.push_str(&rest[..at]);
        rest = &rest[at + rest[at..].find("*/")? + 2..];
    }
    plain.push_str(rest);
    if plain.contains(['"', '\'']) {
        return None;
    }
    let mut code = plain.trim();
    let mut cast = false;
    loop {
        if !code.starts_with('(') {
            break;
        }
        let close = closing(code)?;
        let (inside, after) = (&code[1..close], &code[close + 1..]);
        if after.is_empty() {
            code = inside.trim();
        } else if inside
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_ *:".contains(&byte))
            && after
                .bytes()
                .next()
                .is_some_and(|byte| byte.is_ascii_alphanumeric() || b"_(*&-~!".contains(&byte))
        {
            // Of the whole expression only where no operator follows outside.
            if binary(after)?.is_some() {
                break;
            }
            code = after;
            cast = true;
        } else {
            break;
        }
    }
    let kind = match binary(code)? {
        Some(kind) => kind,
        None => match code.bytes().next()? {
            b'*' => Kind::Load,
            b'&' => Kind::Address,
            b'-' if code[1..]
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'.') =>
            {
                Kind::Number
            }
            b'-' => Kind::Negative,
            b'~' => Kind::Not,
            b'!' => Kind::Compared,
            byte if byte.is_ascii_digit() => Kind::Number,
            byte if byte.is_ascii_alphabetic() || byte == b'_' || byte == b'(' => {
                if code.ends_with(')') {
                    Kind::Call
                } else if code.contains(['.', '[']) || code.contains("->") {
                    Kind::Load
                } else {
                    Kind::Name
                }
            }
            _ => return None,
        },
    };
    let mut numbers = Vec::new();
    for word in code.split(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
        let word = word.trim_end_matches(['u', 'U', 'l', 'L']);
        let number = match word.strip_prefix("0x") {
            Some(hex) => u64::from_str_radix(hex, 16).ok(),
            None => word.parse().ok(),
        };
        numbers.extend(number);
    }
    Some(Shape {
        kind,
        cast,
        numbers,
        scaled: code.contains(" * ") || code.contains(" << "),
        terms: terms(code),
    })
}

/// How many terms the sum `code` has outside every bracket.
fn terms(code: &str) -> usize {
    let mut depth = 0usize;
    let mut terms = 1;
    for (at, byte) in code.bytes().enumerate() {
        match byte {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.saturating_sub(1),
            b' ' if depth == 0 => {
                terms +=
                    usize::from(code[at..].starts_with(" + ") || code[at..].starts_with(" - "));
            }
            _ => {}
        }
    }
    terms
}

/// Whether a `lea` with a register in it computes the whole of `shape` and
/// nothing more. One instruction is a product and a sum or two: where the
/// text adds `all` only when it reads `i * 0x18`, a variable has the product
/// alone, and the register the address.
fn whole(instruction: &Instruction, shape: &Shape) -> bool {
    let (base, scaled) = (instruction.memory_base(), instruction.memory_index());
    let more = instruction.memory_displacement64() != 0;
    let times = instruction.memory_index_scale() > 1;
    match shape.kind {
        Kind::Product | Kind::Left => !more && (base == Register::None || base == scaled),
        Kind::Sum => {
            let two = base != Register::None && scaled != Register::None && base != scaled;
            // `x + 16` of `[all + x + 16]` may itself read `a + b + 16`.
            shape.terms > usize::from(two) + usize::from(more) && (times || !two || !more)
        }
        _ => false,
    }
}

/// The bracket that closes the one `code` starts with.
fn closing(code: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (at, byte) in code.bytes().enumerate() {
        match byte {
            b'(' | b'[' => depth += 1,
            b')' | b']' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// The operator that `code` applies last outside every bracket; the printer
/// puts a space on both sides of each.
fn binary(code: &str) -> Option<Option<Kind>> {
    let mut depth = 0usize;
    let mut found: Option<(u8, Kind)> = None;
    let bytes = code.as_bytes();
    for (at, byte) in code.bytes().enumerate() {
        match byte {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.checked_sub(1)?,
            b' ' if depth == 0 => {
                let word: &[u8] = bytes[at + 1..].split(|byte| *byte == b' ').next()?;
                let operator = match word {
                    b"?" => (0, Kind::Chosen),
                    b"||" | b"&&" => (1, Kind::Compared),
                    b"|" => (2, Kind::Or),
                    b"^" => (3, Kind::Xor),
                    b"&" => (4, Kind::And),
                    b"==" | b"!=" | b"<" | b">" | b"<=" | b">=" => (5, Kind::Compared),
                    b"<<" => (6, Kind::Left),
                    b">>" => (6, Kind::Right),
                    b"+" | b"-" => (7, Kind::Sum),
                    b"*" => (8, Kind::Product),
                    b"/" | b"%" => (8, Kind::Quotient),
                    // Sets a variable besides what it computes.
                    b"=" | b"+=" | b"-=" | b"*=" | b"/=" | b"%=" | b"&=" | b"|=" | b"^="
                    | b"<<=" | b">>=" => return None,
                    _ => continue,
                };
                if found.is_none_or(|(level, _)| operator.0 <= level) {
                    found = Some(operator);
                }
            }
            _ => {}
        }
    }
    Some(found.map(|(_, kind)| kind))
}

/// Whether `instruction` may compute what `shape` says.
fn computes(instruction: &Instruction, shape: &Shape) -> bool {
    use Mnemonic as M;
    let kind = shape.kind;
    let memory = |operand: u32| instruction.op_kind(operand) == OpKind::Memory;
    let registers = instruction.op_count() >= 2
        && (0..2).all(|operand| instruction.op_kind(operand) == OpKind::Register);
    let itself = registers && instruction.op0_register() == instruction.op1_register();
    let immediate = instruction.op_count() == 2
        && !matches!(instruction.op1_kind(), OpKind::Register | OpKind::Memory);
    let named = |number: i64| {
        let same = |value: u64| shape.numbers.contains(&value);
        number == 0
            || same(number.unsigned_abs())
            || same(number as u64)
            || same(u64::from(number as u32))
    };
    let constant = !immediate || named(instruction.immediate(1) as i64);
    match instruction.mnemonic() {
        M::Mov if immediate => matches!(kind, Kind::Number | Kind::Address | Kind::Name),
        M::Mov
        | M::Movss
        | M::Movsd
        | M::Movaps
        | M::Movups
        | M::Movdqa
        | M::Movdqu
        | M::Movq
        | M::Movd
        | M::Movzx
        | M::Movsx
        | M::Movsxd
            if memory(1) =>
        {
            kind == Kind::Load
                || kind == Kind::Name && instruction.is_ip_rel_memory_operand()
                || kind == Kind::Number && instruction.is_ip_rel_memory_operand()
        }
        M::Movzx | M::Movsx | M::Movsxd => shape.cast,
        M::Lea => {
            let address = matches!(kind, Kind::Address | Kind::Name);
            if instruction.is_ip_rel_memory_operand() {
                return address;
            }
            whole(instruction, shape)
                && named(instruction.memory_displacement64() as i64)
                && (instruction.memory_index_scale() == 1 || shape.scaled)
        }
        M::Inc | M::Dec => kind == Kind::Sum && named(1),
        M::Add if itself => matches!(kind, Kind::Sum | Kind::Product | Kind::Left),
        M::Sub if itself => kind == Kind::Number,
        M::Add | M::Sub => kind == Kind::Sum && constant,
        M::Addss | M::Addsd | M::Subss | M::Subsd => {
            kind == Kind::Sum || itself && kind == Kind::Product
        }
        M::Imul => {
            matches!(kind, Kind::Product | Kind::Left)
                && (instruction.op_count() < 3 || named(instruction.immediate(2) as i64))
        }
        M::Mulss | M::Mulsd => kind == Kind::Product,
        M::Divss | M::Divsd => kind == Kind::Quotient,
        M::Shl => matches!(kind, Kind::Left | Kind::Product),
        M::Shr | M::Sar => matches!(kind, Kind::Right | Kind::Quotient) && constant,
        M::And => kind == Kind::And && constant || shape.cast && kind != Kind::Name,
        M::Or => kind == Kind::Or && constant || kind == Kind::Number,
        M::Xor | M::Xorps | M::Xorpd | M::Pxor if itself => kind == Kind::Number,
        M::Xor => kind == Kind::Xor && constant,
        M::Not => kind == Kind::Not,
        M::Neg => kind == Kind::Negative,
        M::Cvtsi2ss | M::Cvtsi2sd | M::Cvttss2si | M::Cvttsd2si | M::Cvtss2sd | M::Cvtsd2ss => {
            shape.cast
        }
        mnemonic => {
            let name = format!("{mnemonic:?}");
            if name.starts_with("Set") {
                matches!(kind, Kind::Compared)
            } else if name.starts_with("Cmov") {
                kind == Kind::Chosen
            } else {
                false
            }
        }
    }
}

/// The value the instructions `members` compute: of those no other of them
/// reads. A value may be cited by the moves of its register alone. `right` is
/// the expression printed for it.
fn result(
    flow: &Flow,
    info: &mut InstructionInfoFactory,
    members: &BTreeSet<usize>,
    float: bool,
    right: &str,
) -> Option<Value> {
    let shape = shape(right)?;
    let mut read: BTreeSet<usize> = BTreeSet::new();
    for &member in members {
        let before = flow.before[member].as_ref()?;
        for register in effects(info, &flow.code[member]).0 {
            if let Origin::Set(at, _) = flow.values[before[register] as usize]
                && at != member
            {
                read.insert(at);
            }
        }
    }
    let result = if float { XMM0 } else { RAX };
    let calls = |at: usize| {
        matches!(
            flow.code[at].flow_control(),
            FlowControl::Call | FlowControl::IndirectCall
        )
    };
    let mut found: Option<Value> = None;
    for &last in members.iter().filter(|member| !read.contains(member)) {
        let instruction = &flow.code[last];
        let value = if let Some((from, _)) = copy(instruction) {
            let value = flow.before[last].as_ref()?[from];
            // What the moved value is has to be what the text says.
            let fits = match flow.values[value as usize] {
                Origin::Set(at, register) if calls(at) => {
                    shape.kind == Kind::Name || shape.kind == Kind::Call && register == result
                }
                Origin::Set(at, _) => shape.kind == Kind::Name || computes(&flow.code[at], &shape),
                _ => shape.kind == Kind::Name,
            };
            fits.then_some(value)?
        } else if calls(last) {
            (shape.kind == Kind::Call).then_some(())?;
            flow.set(last, result)?
        } else {
            computes(instruction, &shape).then_some(())?;
            let (_, writes) = effects(info, instruction);
            let mut set = writes.iter().filter(|&&register| register < FLAGS);
            let (&register, None) = (set.next()?, set.next()) else {
                return None;
            };
            flow.set(last, register)?
        };
        if found.replace(value).is_some_and(|known| known != value) {
            return None;
        }
    }
    found
}

/// Names that a header of the platform defines as macros, or that the text
/// would no longer say what they are.
const MACROS: &[&str] = &[
    "min",
    "max",
    "near",
    "far",
    "small",
    "interface",
    "errno",
    "EOF",
    "TRUE",
    "FALSE",
    "assert",
    "offsetof",
    "stdin",
    "stdout",
    "stderr",
    "IN",
    "OUT",
    "OPTIONAL",
    "CONST",
    "VOID",
    "UNICODE",
    "_UNICODE",
    "I",
    "frame",
];

/// Every word of a line but those of strings and numbers, and whether it
/// stands in a comment, which names variables too (`/* rdx=v4? */`). The
/// apostrophe of a name such as `` T::`scalar deleting destructor' `` starts
/// no character.
fn words(line: &str) -> Vec<(std::ops::Range<usize>, bool)> {
    let bytes = line.as_bytes();
    let part = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$' | 0x80..);
    let mut all = Vec::new();
    let (mut at, mut ticks, mut comment) = (0, 0usize, bytes.len()..bytes.len());
    while at < bytes.len() {
        let inside = comment.contains(&at);
        match bytes[at] {
            quote @ (b'"' | b'\'') if !inside && !(quote == b'\'' && ticks > 0) => {
                at += 1;
                while at < bytes.len() && bytes[at] != quote {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
                at += 1;
            }
            b'/' if !inside && matches!(bytes.get(at + 1), Some(b'/' | b'*')) => {
                let end = match bytes[at + 1] {
                    b'/' => None,
                    _ => line[at + 2..].find("*/").map(|end| at + 2 + end + 2),
                };
                comment = at..end.unwrap_or(bytes.len());
                at += 2;
            }
            byte if part(byte) => {
                let start = at;
                let number = byte.is_ascii_digit();
                while at < bytes.len() && (part(bytes[at]) || number && bytes[at] == b'.') {
                    at += 1;
                }
                if !number {
                    all.push((start..at, inside));
                }
            }
            byte => {
                match byte {
                    b'`' if !inside => ticks += 1,
                    b'\'' if !inside => ticks -= 1,
                    _ => {}
                }
                at += 1;
            }
        }
    }
    all
}

/// How often `lines` give `name` a value or show its address. `x += k` and
/// `x++`, as the readable view writes `x = x + k`, are one time each.
fn writes(lines: &[String], name: &str) -> usize {
    lines
        .iter()
        .flat_map(|line| words(line).into_iter().map(move |word| (line, word)))
        .filter(|(line, (range, comment))| {
            !comment
                && &line[range.clone()] == name
                && !member(&line[..range.start])
                && written(line, range.start, range.end, declares(&line[..range.start]))
        })
        .count()
}

/// Whether what stands before a name says that it is a member's.
fn member(before: &str) -> bool {
    let before = before.trim_end();
    before.ends_with('.') || before.ends_with("->")
}

/// Whether what stands before a name is a type alone: `    struct T *`.
fn declares(before: &str) -> bool {
    let before = before.trim_start();
    let before = before.strip_prefix("for (").unwrap_or(before);
    !before.is_empty()
        && before.ends_with([' ', '*', '&'])
        && before
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && !before.contains(['(', ')', '=', '[', ';', '"'])
}

/// Show `names` in the finished text `lines` of a whole function: the last
/// step, after every other one has read the numbered variables. Returns the
/// rows of what is shown.
///
/// A step before this one may have made one variable of two, and what was
/// known of the one is not known of the other. A variable that is not written
/// as often as its definitions were keeps its number.
pub(crate) fn rename(lines: &mut [String], names: &Names) -> Vec<Json> {
    let mut chosen: BTreeMap<&str, String> = BTreeMap::new();
    let mut spelled: BTreeSet<String> = BTreeSet::new();
    let mut order: Vec<&Named> = Vec::new();
    for line in lines.iter() {
        for (range, comment) in words(line) {
            if comment {
                continue;
            }
            let word = &line[range.clone()];
            if let Some(local) = names.named.iter().find(|local| local.was == word)
                && !order.iter().any(|known| known.was == word)
            {
                order.push(local);
            }
            // A member of that name is another thing, and says so.
            if !member(&line[..range.start]) {
                spelled.insert(word.to_owned());
            }
        }
    }
    for local in order {
        if spelled.contains(&local.name)
            || !acceptable(&local.name)
            || MACROS.contains(&local.name.as_str())
            || printer_name(&local.name)
            || writes(lines, &local.was) != local.writes
        {
            continue;
        }
        let mut name = local.name.clone();
        let mut number = 1;
        while chosen.values().any(|used| *used == name)
            || number > 1 && (spelled.contains(&name) || names.own.contains(&name))
        {
            number += 1;
            name = format!("{}_{number}", local.name);
        }
        chosen.insert(&local.was, name);
    }
    if chosen.is_empty() {
        return Vec::new();
    }
    for line in lines.iter_mut() {
        let mut out = String::with_capacity(line.len() + 16);
        let mut last = 0;
        for (range, _) in words(line) {
            if let Some(name) = chosen.get(&line[range.clone()])
                && !member(&line[..range.start])
            {
                out.push_str(&line[last..range.start]);
                out.push_str(name);
                last = range.end;
            }
        }
        if last > 0 {
            out.push_str(&line[last..]);
            *line = out;
        }
    }
    (chosen.iter())
        .map(|(was, name)| json!({"name": name, "was": was, "source": "debug_info"}))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `text` with the variables `named` (stored name, name, definitions) of
    /// a function whose record has the names `own`.
    fn shown(text: &str, named: &[(&str, &str, usize)], own: &[&str]) -> String {
        let names = Names {
            named: (named.iter())
                .map(|&(was, name, writes)| Named {
                    was: was.into(),
                    name: name.into(),
                    writes,
                })
                .collect(),
            own: own.iter().map(|&name| name.into()).collect(),
        };
        let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
        let rows = rename(&mut lines, &names);
        assert_eq!(rows.is_empty(), lines.join("\n") == text);
        lines.join("\n")
    }

    #[test]
    fn every_mention_has_the_name() {
        assert_eq!(
            shown(
                "    int v1 = f(a);\n    g(v11, v1 /* rdx=v1? */, \"v1\", p->v1);",
                &[("v1", "sum", 1)],
                &["sum"]
            ),
            "    int sum = f(a);\n    g(v11, sum /* rdx=sum? */, \"v1\", p->v1);"
        );
    }

    #[test]
    fn an_apostrophe_of_a_name_starts_no_character() {
        assert_eq!(
            shown(
                "    int v1 = f('\"', a);\n    T::`scalar deleting destructor'(v1, 'v1');",
                &[("v1", "sum", 1)],
                &["sum"]
            ),
            "    int sum = f('\"', a);\n    T::`scalar deleting destructor'(sum, 'v1');"
        );
        let text = "    int v1 = f(a);\n    T::`vftable'::g(v1, sum);";
        assert_eq!(shown(text, &[("v1", "sum", 1)], &["sum"]), text);
    }

    #[test]
    fn a_name_that_stands_in_the_text_is_not_given() {
        for text in [
            "    int v1 = f(a);\n    g(sum);",
            "    int v1 = sum(a);",
            "    struct sum *v1 = f(a);",
            "sum:\n    int v1 = f(a);",
        ] {
            assert_eq!(shown(text, &[("v1", "sum", 1)], &["sum"]), text);
        }
        // A member of that name reads as one.
        assert_eq!(
            shown(
                "    int v1 = p->sum + q.sum;",
                &[("v1", "sum", 1)],
                &["sum"]
            ),
            "    int sum = p->sum + q.sum;"
        );
    }

    #[test]
    fn a_name_that_says_something_else_is_not_given() {
        let text = "    int v1 = f(a);";
        for name in [
            "max", "NULL", "int", "class", "this", "v7", "stack_28", "rax", "uint32_t", "sub_10",
            "<sum>", "$S1", "a b", "", "frame",
        ] {
            assert_eq!(shown(text, &[("v1", name, 1)], &[name]), text, "{name}");
        }
    }

    #[test]
    fn a_second_variable_of_the_name_has_a_number_nothing_else_has() {
        assert_eq!(
            shown(
                "    int v1 = f(sum_2);\n    int v2 = f(v1);\n    int v3 = f(v2);",
                &[("v1", "sum", 1), ("v2", "sum", 1), ("v3", "sum_4", 1)],
                &["sum", "sum_3", "sum_4"]
            ),
            "    int sum = f(sum_2);\n    int sum_5 = f(sum);\n    int sum_4 = f(sum_5);"
        );
    }

    /// A step before made one variable of two: `v1` is set where another was.
    #[test]
    fn a_variable_with_other_definitions_than_known_keeps_its_number() {
        let text = "    int v1 = 0;\n    if (a) v1 = f(a);\n    v1++;";
        assert_eq!(shown(text, &[("v1", "sum", 2)], &["sum"]), text);
        assert_ne!(shown(text, &[("v1", "sum", 3)], &["sum"]), text);
        assert_eq!(shown(text, &[("v1", "sum", 4)], &["sum"]), text);
        let text = "    int v1 = 0;\n    f(&v1);";
        assert_eq!(shown(text, &[("v1", "sum", 1)], &["sum"]), text);
    }

    /// Each short form is one write, as the long one is; it reads the
    /// variable too, so nothing else counts beside it.
    #[test]
    fn a_short_assignment_is_one_write() {
        for step in [
            "v1++;",
            "v1--;",
            "++v1;",
            "--v1;",
            "v1 += 2;",
            "v1 -= v2;",
            "v1 *= 3;",
            "v1 /= 3;",
            "v1 %= 3;",
            "v1 &= v2;",
            "v1 |= 1;",
            "v1 ^= v1;",
            "v1 <<= 1;",
            "v1 >>= 1;",
        ] {
            for before in ["", "if (v2 > 3) ", "} else ", "case 3: ", "v2 = 1; "] {
                let line = format!("    {before}{step}");
                assert_eq!(writes(std::slice::from_ref(&line), "v1"), 1, "{line}");
                let text = format!("    int v1 = 0;\n{line}");
                let named = text.replace("v1", "sum");
                assert_eq!(shown(&text, &[("v1", "sum", 2)], &["sum"]), named);
                assert_eq!(shown(&text, &[("v1", "sum", 1)], &["sum"]), text);
            }
        }
        for step in ["v1++", "v1--", "v1 += 4", "v1 >>= 1", "v1 = v1 + 1"] {
            let line = format!("    for (v1 = 0; v1 <= v2; {step}) {{");
            assert_eq!(writes(std::slice::from_ref(&line), "v1"), 2, "{line}");
            assert_eq!(writes(&[line], "v2"), 0);
        }
    }

    #[test]
    fn what_only_reads_a_variable_is_no_write() {
        for line in [
            "    if (v1 <= v2) return;",
            "    if (v1 >= v2) return;",
            "    if (v1 != v2) return;",
            "    if (v1 == v2) return;",
            "    v2 = v1 << 1;",
            "    v2 = v1 >> 1;",
            "    v2 += v1;",
            "    v2 <<= v1;",
            "    v2 -= -v1;",
            "    p->v1++;",
            "    p->v1 += 2;",
            "    v3[v1]++;",
            "    v3[v1] += v1;",
            "    *v1 += 1;",
            "    v1[2]++;",
            "    v1->count--;",
            "    ((struct T *)v1)->count++;",
            "    // v1 += 1;",
            "    v2 = 3 /* v1 += 1; */;",
        ] {
            assert_eq!(writes(&[line.to_owned()], "v1"), 0, "{line}");
        }
    }

    /// Nothing is known of a value that sets something on its way.
    #[test]
    fn a_short_assignment_is_no_expression() {
        for operator in [
            "=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>=",
        ] {
            assert_eq!(binary(&format!("v1 {operator} v2 + 1")), None, "{operator}");
        }
        for operator in ["<=", ">=", "!=", "=="] {
            let known = binary(&format!("v1 {operator} v2"));
            assert_eq!(known, Some(Some(Kind::Compared)), "{operator}");
        }
    }

    /// `[rdi+rax*8]` and the like are the values of whole expressions only.
    #[test]
    fn a_lea_is_no_part_of_what_it_computes() {
        let fits = |bytes: &[u8], text: &str| {
            let mut decoder = Decoder::with_ip(64, bytes, 0x1000, DecoderOptions::NONE);
            computes(&decoder.decode(), &shape(text).unwrap())
        };
        let all_scaled = [0x48, 0x8d, 0x1c, 0xc7]; // lea rbx, [rdi + rax * 8]
        assert!(fits(&all_scaled, "all + (uint64_t)v1 * 8"));
        assert!(!fits(&all_scaled, "(uint64_t)(v[v1] & 3) * 0x18"));
        assert!(!fits(&all_scaled, "v1 << 3"));
        let three = [0x48, 0x8d, 0x04, 0x40]; // lea rax, [rax + rax * 2]
        assert!(fits(&three, "v1 * 3") && fits(&three, "v1 * 2 + v1"));
        let member = [0x48, 0x8d, 0x5c, 0xc7, 0x10]; // lea rbx, [rdi + rax * 8 + 16]
        assert!(fits(&member, "all + v1 * 8 + 0x10"));
        assert!(!fits(&member, "v1 * 8 + 0x10") && !fits(&member, "v1 * 8"));
        let sum = [0x48, 0x8d, 0x5c, 0x07, 0x10]; // lea rbx, [rdi + rax + 16]
        assert!(!fits(&sum, "v1 + v2 + 0x10"));
        let next = [0x48, 0x8d, 0x5f, 0x10]; // lea rbx, [rdi + 16]
        assert!(fits(&next, "all + 0x10") && !fits(&next, "all * 0x10"));
    }
}
