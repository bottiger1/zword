//! The names of local variables the optimiser keeps in registers.
//!
//! A PDB says in which code a register holds a variable (`S_LOCAL` with
//! `S_DEFRANGE_REGISTER`). At an instruction of such a range the register has
//! one value, set by one instruction, by the function's caller or by the join
//! of several ways; a move from register to register makes no new one. So the
//! record names values, wherever else they are held, and a variable of the
//! text that is only ever given values of `n` is `n`.

mod proof;

use std::collections::{BTreeMap, BTreeSet, HashMap};

use iced_x86::{
    Code, Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory, Mnemonic,
    OpAccess, OpKind, Register,
};
use serde_json::{Value as Json, json};

use self::proof::{Machine, ROUNDS, Text, Type, results, understood};
use super::model::{RegisterKind, RegisterLocal};
use crate::analysis::FunctionGraph;
use crate::annotations::inferred_names::{acceptable, written};
use crate::decompile::SourceLine;
use crate::decompile::literals::printer_name;
use crate::decompile::provenance::Provenance;
use crate::decompile::tokens::{EntityRef, Token, TokenKind};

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
        let kind = match local.kind {
            RegisterKind::Pointer => "pointer",
            RegisterKind::Float => "float",
            RegisterKind::Integer => "integer",
            RegisterKind::Other => "other",
        };
        let mut row = json!({"name": local.name, "kind": kind, "size": local.size,
            "ranges": ranges.collect::<Vec<_>>()});
        if local.parameter {
            row["parameter"] = json!(true);
        }
        if local.memory {
            row["memory"] = json!(true);
        }
        if local.signed {
            row["signed"] = json!(true);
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
    kind: RegisterKind,
    size: u32,
    signed: bool,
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
            kind: match row["kind"].as_str()? {
                "pointer" => RegisterKind::Pointer,
                "float" => RegisterKind::Float,
                "integer" => RegisterKind::Integer,
                _ => RegisterKind::Other,
            },
            size: row["size"].as_u64()? as u32,
            signed: row["signed"] == true,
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
    /// The registers each instruction writes.
    writes: Vec<u64>,
    /// Whether the low half of a register is another value than the whole.
    wide: bool,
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

/// `mov r, r` of a whole or a vector register, or, where values are no more
/// than four bytes (not `wide`), of a zero-extended one: from and to.
fn copy(instruction: &Instruction, wide: bool) -> Option<(usize, usize)> {
    let half = matches!(instruction.code(), Code::Mov_r32_rm32 | Code::Mov_rm32_r32);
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
        && !(wide && half)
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
        writes.retain(|register| *register != 4);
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
    fn of(graph: &FunctionGraph, wide: bool) -> Option<Self> {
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
            if let Some((from, to)) = copy(&code[at], wide) {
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
            writes: masks.iter().map(|(_, writes)| *writes).collect(),
            wide,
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
            if self.copy(at).is_some() || self.saves(at) || !(0..FLAGS).any(read) {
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

    /// `copy` of the instruction at `at`.
    fn copy(&self, at: usize) -> Option<(usize, usize)> {
        copy(&self.code[at], self.wide)
    }

    /// Whether the instruction at `at` only puts a register on the stack:
    /// what is read there later is read then.
    fn saves(&self, at: usize) -> bool {
        let instruction = &self.code[at];
        instruction.mnemonic() == Mnemonic::Push
            || instruction.op_count() == 2
                && instruction.op0_kind() == OpKind::Memory
                && instruction.op1_kind() == OpKind::Register
                && instruction.memory_base() == Register::RSP
                && instruction.memory_index() == Register::None
                && format!("{:?}", instruction.mnemonic()).starts_with("Mov")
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
                    self.copy(at).is_none()
                        && self.held(at).any(|held| held == *new)
                        && (self.before[at].iter().flatten().enumerate()).any(|(register, held)| {
                            old.contains(held) && self.reads[at] >> register & 1 != 0
                        })
                })
        })
    }

    /// Whether a value of `values` made from another one of them is used, and
    /// more than compared, on the way back to where it is made: in a loop
    /// `use(n + 1); ... n++;` may be one step made at the front, and nothing
    /// shows that it is not.
    fn ahead(&self, values: &BTreeSet<Value>) -> bool {
        values.iter().any(|&new| {
            let Origin::Set(made, _) = self.values[new as usize] else {
                return false;
            };
            let old = (values.iter().copied()).filter(|old| *old != new).collect();
            if !self.computed([new].into_iter(), &old) {
                return false;
            }
            let after = self.reachable(made, |at| self.follows(at));
            let ahead = self.reachable(made, |at| self.leads(at));
            after.intersection(&ahead).any(|&at| {
                let compares = matches!(
                    self.code[at].mnemonic(),
                    Mnemonic::Cmp | Mnemonic::Test | Mnemonic::Comiss | Mnemonic::Ucomiss
                );
                let steps = (0..FLAGS).any(|register| {
                    (self.set(at, register)).is_some_and(|value| values.contains(&value))
                });
                at != made
                    && !compares
                    && !steps
                    && !self.saves(at)
                    && self.copy(at).is_none()
                    && (self.before[at].iter().flatten().enumerate())
                        .any(|(register, held)| *held == new && self.reads[at] >> register & 1 != 0)
            })
        })
    }

    /// The instructions that run right after the one at `at`.
    fn follows(&self, at: usize) -> Vec<usize> {
        let mut next: Vec<usize> = (self.edges.iter())
            .filter(|(from, _)| *from == at)
            .map(|(_, to)| *to)
            .collect();
        if at + 1 < self.code.len() && !self.edges.iter().any(|(_, to)| *to == at + 1) {
            next.push(at + 1);
        }
        next
    }

    /// The instructions that run right before the one at `at`.
    fn leads(&self, at: usize) -> Vec<usize> {
        let mut before: Vec<usize> = (self.edges.iter())
            .filter(|(_, to)| *to == at)
            .map(|(from, _)| *from)
            .collect();
        if before.is_empty() && at > 0 {
            before.push(at - 1);
        }
        before
    }

    fn reachable(&self, from: usize, next: impl Fn(usize) -> Vec<usize>) -> BTreeSet<usize> {
        let mut found = BTreeSet::new();
        let mut open = next(from);
        while let Some(at) = open.pop() {
            if found.insert(at) {
                open.extend(next(at));
            }
        }
        found
    }

    /// Whether `value`, in a variable of `size` bytes, may be the low part of
    /// a variable or have more than one: for `int n = f(); unsigned char low =
    /// n;` the record may call the byte `n`, and what a register holds beside
    /// a `short` is no part of it.
    fn cut(&self, value: Value, size: Option<u32>, narrow: Option<(u32, bool)>) -> bool {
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
        !(size == Some(bytes)
            || constant
            || widened.is_some_and(|(from, sign)| {
                from == bytes && sign == signed || from < bytes && (!sign || signed)
            }))
    }

    /// The values computed from one of `values` in its own register.
    fn steps_on(&self, values: &BTreeSet<Value>) -> BTreeSet<Value> {
        let mut found = BTreeSet::new();
        for at in 0..self.code.len() {
            let Some(before) = self.before[at] else {
                continue;
            };
            if self.calls(at) {
                continue;
            }
            for (register, held) in before.iter().enumerate().take(FLAGS) {
                if (self.reads[at] & self.writes[at]) >> register & 1 != 0 && values.contains(held)
                {
                    found.extend(self.set(at, register));
                }
            }
        }
        found.retain(|value| !values.contains(value));
        found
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

/// One place where the text gives a variable a value.
struct Definition<'a> {
    line: &'a str,
    tokens: Vec<&'a Token>,
    /// Where the expression stands in the line.
    right: std::ops::Range<usize>,
    /// The instructions it comes from; none for a parameter as it came.
    members: BTreeSet<usize>,
}

/// A variable of the text and all the places that set it.
#[derive(Default)]
struct Variable<'a> {
    ty: Option<Type>,
    /// `None` for one that is no `v = expression`.
    set: Vec<Option<Definition<'a>>>,
}

/// The names a line declares and sets to nothing, and their types.
fn declarations(line: &str) -> Vec<(&str, Type)> {
    let declared = || {
        let names = line.trim().strip_suffix(';')?;
        let (first, more) = names.split_once(',').unwrap_or((names, ""));
        let start = first.rfind(|c: char| !c.is_ascii_alphanumeric() && c != '_')? + 1;
        let ty = Type::read(&first[..start])?;
        let mut all = vec![(&first[start..], ty.clone())];
        all.extend((more.split(',').map(str::trim)).map(|name| (name, ty.clone())));
        let plain =
            |name: &str| (name.bytes()).all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
        all.retain(|(name, _)| !name.is_empty());
        all.iter().all(|(name, _)| plain(name)).then_some(all)
    };
    declared().unwrap_or_default()
}

/// The type in front of a name that is set where it is declared.
fn declared_type(before: &str) -> Option<Type> {
    let start = before.rfind(['(', ';', '{']).map_or(0, |at| at + 1);
    Type::read(&before[start..])
}

/// The variables of the text and the types of its parameters.
fn variables<'a>(
    lines: &'a [SourceLine],
    provenance: &Provenance,
    at: &HashMap<u64, usize>,
) -> (BTreeMap<&'a str, Variable<'a>>, HashMap<&'a str, Type>) {
    let mut variables: BTreeMap<&str, Variable> = BTreeMap::new();
    let mut parameters: HashMap<&str, Type> = HashMap::new();
    for line in lines {
        for (name, ty) in declarations(&line.text) {
            variables.entry(name).or_default().ty.get_or_insert(ty);
        }
        // A cast that is not shown has a token of no length.
        let mut tokens: Vec<&Token> = (line.tokens.iter()).filter(|token| token.len > 0).collect();
        tokens.sort_by_key(|token| token.start);
        let mut last_type = None;
        for token in &tokens {
            let (start, end) = (
                token.start as usize,
                token.start as usize + usize::from(token.len),
            );
            let Some(text) = line.text.get(start..end) else {
                continue;
            };
            match token.kind {
                TokenKind::Type => {
                    last_type = Some(end);
                    continue;
                }
                TokenKind::Param => {
                    if !parameters.contains_key(text)
                        && let Some(ty) = parameter_type(&line.text[..start])
                    {
                        parameters.insert(text, ty);
                    }
                    continue;
                }
                TokenKind::Local if matches!(token.entity, Some(EntityRef::Variable { .. })) => {}
                _ => continue,
            }
            let variable = variables.entry(text).or_default();
            let before = &line.text[..start];
            if last_type.is_some() && !before.contains('=') && variable.ty.is_none() {
                variable.ty = declared_type(before);
            }
            let declared = last_type.is_some_and(|to| {
                line.text[to..start]
                    .trim()
                    .trim_matches('*')
                    .trim()
                    .is_empty()
            });
            // `/* rdx=v3? */` says what a register still holds there.
            let comment = before.rfind("/*") > before.rfind("*/");
            if comment || !written(&line.text, start, end, declared) {
                continue;
            }
            // Only `v = expression;`: no step, no part of a call.
            let after = line.text[end..].trim_start();
            let definition = after
                .strip_prefix('=')
                .filter(|rest| !rest.starts_with('='))
                .and_then(|right| {
                    let from = line.text.len() - right.len();
                    let right = from..from + header(right).len();
                    let truncated = provenance.truncated_origins.contains(&token.origin);
                    (!truncated).then_some(())?;
                    let members = (provenance.members(token.origin).iter())
                        .map(|member| {
                            let row = provenance.instructions.get(*member as usize)?;
                            at.get(&row.0).copied()
                        })
                        .collect::<Option<_>>()?;
                    Some(Definition {
                        line: &line.text,
                        tokens: tokens.clone(),
                        right,
                        members,
                    })
                });
            variable.set.push(definition);
        }
    }
    (variables, parameters)
}

/// The type in front of a parameter in the function's header, where `before`
/// ends with it.
fn parameter_type(before: &str) -> Option<Type> {
    let start = before.rfind(['(', ','])? + 1;
    Type::read(&before[start..])
}

/// The values a variable is set to, one for each place that sets it.
type Given = Vec<BTreeSet<Value>>;

/// What the variables of a text are given: for each place the values of the
/// code the expression there is proven to be.
struct Solver<'a, 't> {
    flow: &'a Flow,
    machines: Vec<Machine<'a>>,
    variables: &'a BTreeMap<&'t str, Variable<'t>>,
    parameters: &'a HashMap<&'t str, Type>,
    given: BTreeMap<&'t str, Given>,
}

impl<'a, 't> Solver<'a, 't> {
    fn new(
        flow: &'a Flow,
        variables: &'a BTreeMap<&'t str, Variable<'t>>,
        parameters: &'a HashMap<&'t str, Type>,
    ) -> Self {
        let mut given = BTreeMap::new();
        for (name, variable) in variables {
            let is_float = matches!(variable.ty, Some(Type::Float(_)));
            let sets = (variable.set.iter())
                .map(|definition| {
                    let Some(definition) = definition else {
                        return BTreeSet::new();
                    };
                    if definition.members.is_empty() {
                        return entered(flow, definition).into_iter().collect();
                    }
                    let mut values = results(flow, &definition.members, is_float);
                    // `v2 = v1` may have no instruction but what reads it.
                    let right = definition.line[definition.right.clone()].trim();
                    if right.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
                        values.extend(readings(flow, &definition.members));
                    }
                    values
                })
                .collect();
            given.insert(*name, sets);
        }
        Self {
            flow,
            machines: (0..ROUNDS).map(|round| Machine::new(flow, round)).collect(),
            variables,
            parameters,
            given,
        }
    }

    /// Keep of the values of every place those its expression is, given what
    /// the variables in it may be, until nothing changes.
    fn solve(&mut self) {
        for _ in 0..6 {
            let mut changed = false;
            let names: Vec<&'t str> = self.given.keys().copied().collect();
            for name in names {
                for number in 0..self.given[name].len() {
                    let kept = self.kept(name, number);
                    if kept != self.given[name][number] {
                        self.given.get_mut(name).expect("a known name")[number] = kept;
                        changed = true;
                    }
                }
            }
            if !changed {
                return;
            }
        }
        self.given.clear();
    }

    /// Everything the variable `name` may be where one of `near` is read.
    fn choices(&self, name: &str, near: &BTreeSet<Value>) -> Vec<Value> {
        let Some(given) = self.given.get(name) else {
            return Vec::new();
        };
        let all: BTreeSet<Value> = given.iter().flatten().copied().collect();
        (self.flow.joined(&all).intersection(near))
            .copied()
            .collect()
    }

    fn kept(&self, name: &str, number: usize) -> BTreeSet<Value> {
        let variable = &self.variables[name];
        let known = &self.given[name][number];
        let (Some(definition), Some(ty)) = (&variable.set[number], &variable.ty) else {
            return BTreeSet::new();
        };
        if definition.members.is_empty() || known.is_empty() {
            return known.clone();
        }
        let flow = self.flow;
        let mut near = readings(flow, &definition.members);
        for is_float in [false, true] {
            near.extend(results(flow, &definition.members, is_float));
        }
        let mut words: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
        for token in &definition.tokens {
            let start = token.start as usize;
            if !definition.right.contains(&start) || token.kind != TokenKind::Local {
                continue;
            }
            let word = &definition.line[start..start + usize::from(token.len)];
            words
                .entry(word)
                .or_insert_with(|| self.choices(word, &near));
        }
        // What only an argument of a call names is not asked for.
        words.retain(|_, values| !values.is_empty());
        let ways: usize = words.values().map(Vec::len).product();
        if ways > 24 {
            return BTreeSet::new();
        }
        let mut found = BTreeSet::new();
        for way in 0..ways {
            let mut rest = way;
            let chosen: BTreeMap<&str, Value> = (words.iter())
                .map(|(word, values)| {
                    let value = values[rest % values.len()];
                    rest /= values.len();
                    (*word, value)
                })
                .collect();
            for signs in [true, false] {
                found.extend(self.equal(definition, ty, known, &chosen, &near, signs));
            }
        }
        // Of a value and one computed from it that is the same number, the
        // last.
        let last = |value: &Value| {
            let itself = BTreeSet::from([*value]);
            !flow.computed(
                found.iter().copied().filter(|other| other != value),
                &itself,
            )
        };
        found.iter().copied().filter(last).collect()
    }

    /// Those of `values` that are the expression in every round.
    fn equal(
        &self,
        definition: &Definition,
        ty: &Type,
        values: &BTreeSet<Value>,
        chosen: &BTreeMap<&str, Value>,
        near: &BTreeSet<Value>,
        signs: bool,
    ) -> BTreeSet<Value> {
        let names = |name: &str| {
            if let Some(value) = chosen.get(name) {
                return Some((*value, self.variables.get(name)?.ty.clone()?));
            }
            // `rsp` is that of the entry, as a parameter is.
            let ty = match name {
                "rsp" => Type::Integer(8, false),
                _ => self.parameters.get(name)?.clone(),
            };
            let entry = Origin::Entry(number(name)?);
            Some((*self.flow.known.get(&entry)?, ty))
        };
        let mut left = values.clone();
        let bytes = match ty.size() {
            Some(bytes) if self.flow.wide => bytes,
            Some(bytes) => bytes.min(4),
            None => return BTreeSet::new(),
        };
        let cut = u64::MAX >> (64 - 8 * bytes);
        for machine in &self.machines {
            // First the code: it says how much is read from memory.
            let numbers: Vec<(Value, u64)> = (left.iter())
                .map(|value| (*value, machine.value(*value)))
                .collect();
            let mut text = Text {
                machine,
                flow: self.flow,
                line: definition.line,
                tokens: &definition.tokens,
                members: &definition.members,
                near,
                names: &names,
                signs,
                returns: match ty {
                    Type::Float(bytes) => Some(*bytes),
                    _ => None,
                },
                at: definition.right.start,
                end: definition.right.end,
            };
            let Some(said) = text.assigned(ty) else {
                return BTreeSet::new();
            };
            for (value, number) in numbers {
                if (number ^ said) & cut != 0 {
                    left.remove(&value);
                }
            }
            if left.is_empty() {
                break;
            }
        }
        left
    }
}

/// The values the instructions `members` read in registers.
fn readings(flow: &Flow, members: &BTreeSet<usize>) -> BTreeSet<Value> {
    let read = members.iter().filter_map(|&at| {
        let before = flow.before[at]?;
        let read = (0..FLAGS).filter(move |register| flow.reads[at] >> register & 1 != 0);
        Some(read.map(move |register| before[register]))
    });
    read.flatten().collect()
}

/// The value of `v = rcx;` where no instruction is behind it.
fn entered(flow: &Flow, definition: &Definition) -> Option<Value> {
    let name = definition.line[definition.right.clone()].trim();
    let token = (definition.tokens.iter()).find(|token| {
        definition.right.contains(&(token.start as usize)) && token.kind == TokenKind::Param
    })?;
    (name.len() == usize::from(token.len)).then_some(())?;
    flow.known.get(&Origin::Entry(number(name)?)).copied()
}

/// Whether a register that `value` is put in by the instructions can hold
/// what the type of `local` says.
fn of_type(flow: &Flow, local: &Local, value: Value) -> bool {
    use Mnemonic as M;
    // An address is no number, and a number is no address.
    let place = (0..flow.code.len()).any(|at| {
        let instruction = &flow.code[at];
        instruction.memory_index() == Register::None
            && instruction.mnemonic() != M::Lea
            && index(instruction.memory_base())
                .is_some_and(|base| flow.before[at].is_some_and(|state| state[base] == value))
    });
    if place && local.kind != RegisterKind::Pointer {
        return false;
    }
    let Origin::Set(at, register) = flow.values[value as usize] else {
        return true;
    };
    if flow.calls(at) {
        return (register == XMM0) == (local.kind == RegisterKind::Float);
    }
    let instruction = &flow.code[at];
    let mnemonic = instruction.mnemonic();
    if register >= XMM0 {
        let single = matches!(
            mnemonic,
            M::Movss | M::Addss | M::Subss | M::Mulss | M::Divss | M::Cvtsd2ss | M::Cvtsi2ss
        );
        let zero = matches!(mnemonic, M::Xorps | M::Xorpd | M::Pxor);
        let double = matches!(
            mnemonic,
            M::Movsd | M::Addsd | M::Subsd | M::Mulsd | M::Divsd | M::Cvtss2sd | M::Cvtsi2sd
        );
        return local.kind == RegisterKind::Float
            && (zero || single && local.size == 4 || double && local.size == 8);
    }
    let zero = matches!(mnemonic, M::Xor | M::Sub)
        && instruction.op1_kind() == OpKind::Register
        && instruction.op0_register() == instruction.op1_register();
    let constant = zero
        || mnemonic == M::Mov
            && !matches!(instruction.op1_kind(), OpKind::Register | OpKind::Memory);
    let bytes = instruction.op0_register().size() as u32;
    match local.kind {
        RegisterKind::Pointer => {
            zero || bytes == 8 && !constant && matches!(mnemonic, M::Mov | M::Lea | M::Add | M::Sub)
        }
        RegisterKind::Integer if local.size == 8 => constant || bytes == 8,
        RegisterKind::Integer => bytes <= 4,
        _ => false,
    }
}

/// A variable of the text that is a local of the record, so far as the two
/// alone say.
struct Found<'a> {
    was: &'a str,
    local: usize,
    values: BTreeSet<Value>,
}

/// What of the record one reading of the code explains.
struct Reading<'a> {
    found: Vec<Found<'a>>,
    /// For each local, its values and where a register has them.
    places: Vec<BTreeMap<usize, Value>>,
}

/// The variables of the stored text `lines` that are locals the PDB names.
///
/// A name needs a proof of its own for each of these:
/// - every expression that sets the variable is one value of the code, whole,
///   computed from the instructions ([`Solver`]);
/// - the record gives each of these values to the one local, and the local
///   has no value but those of variables of the same proof;
/// - what sets the values can set something of the local's type.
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
    let mut found: Vec<(String, usize, usize)> = Vec::new();
    // Where a range of a register ends another one's may start.
    let mut proven: BTreeSet<usize> = BTreeSet::new();
    for wide in [false, true] {
        let ours = |local: &Local| {
            !local.parameter
                && local.kind != RegisterKind::Other
                && local.ranges.iter().any(|range| !range.doubtful)
                && (local.size == 8 && local.kind != RegisterKind::Float) == wide
        };
        if !locals.iter().any(ours) {
            continue;
        }
        let Some(flow) = Flow::of(graph, wide) else {
            return names;
        };
        let (variables, parameters) = variables(lines, provenance, &flow.at);
        let reading = read(&flow, &locals, &variables, &parameters, ours);
        for local in 0..locals.len() {
            let of = || reading.found.iter().filter(|found| found.local == local);
            // The record of a local whose values are not all explained may be
            // that of another one in part.
            let whole = of().next().is_some()
                && (reading.places[local].values())
                    .all(|value| of().any(|found| found.values.contains(value)));
            if !whole {
                continue;
            }
            proven.insert(local);
            found.extend(of().map(|found| {
                let writes = variables[found.was].set.len();
                (found.was.to_owned(), local, writes)
            }));
        }
    }
    // A register that goes from one local to the next at one place: where it
    // does may be said wrongly, unless both are proven.
    loop {
        let doubtful: Vec<usize> = (proven.iter().copied())
            .filter(|&local| {
                locals.iter().enumerate().any(|(other, next)| {
                    other != local
                        && !next.parameter
                        && !proven.contains(&other)
                        && touches(&locals[local], next)
                })
            })
            .collect();
        if doubtful.is_empty() {
            break;
        }
        for local in doubtful {
            proven.remove(&local);
        }
    }
    found.retain(|(_, local, _)| proven.contains(local));
    for (was, local, writes) in &found {
        if found.iter().filter(|(other, _, _)| other == was).count() == 1 {
            names.named.push(Named {
                was: was.clone(),
                name: locals[*local].name.clone(),
                writes: *writes,
            });
        }
    }
    names
}

/// Whether a range of one local starts where one of the other's ends, in the
/// same register.
fn touches(one: &Local, two: &Local) -> bool {
    let live = |local: &Local| -> Vec<(usize, u64, u64)> {
        (local.ranges.iter())
            .flat_map(|range| {
                (range.live.iter()).map(|(start, end)| (range.register, *start, *end))
            })
            .collect()
    };
    let two = live(two);
    live(one).iter().any(|(register, start, end)| {
        (two.iter()).any(|(of, first, last)| of == register && (first == end || last == start))
    })
}

fn read<'t>(
    flow: &Flow,
    locals: &[Local],
    variables: &BTreeMap<&'t str, Variable<'t>>,
    parameters: &HashMap<&'t str, Type>,
    ours: impl Fn(&Local) -> bool,
) -> Reading<'t> {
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
    let mut solver = Solver::new(flow, variables, parameters);
    let candidate = (solver.given.values().flatten().flatten())
        .any(|value| (claims.get(value)).is_some_and(|of| of.iter().any(|&of| ours(&locals[of]))));
    if !candidate {
        return Reading {
            found: Vec::new(),
            places,
        };
    }
    solver.solve();
    let mut found: Vec<Found> = Vec::new();
    for (was, given) in &solver.given {
        let values: BTreeSet<Value> = given.iter().flatten().copied().collect();
        if given.iter().any(BTreeSet::is_empty) {
            continue;
        }
        let joined = flow.joined(&values);
        // Every value is the variable's from where it is set.
        let is: Vec<usize> = (0..locals.len())
            .filter(|local| {
                (values.iter()).all(|value| claims.get(value).is_some_and(|of| of.contains(local)))
            })
            .collect();
        let [local] = is[..] else {
            continue;
        };
        let record = &locals[local];
        if !ours(record) || split.contains(&local) {
            continue;
        }
        let size = variables[was].ty.as_ref().and_then(Type::size);
        let pointer = matches!(variables[was].ty, Some(Type::Pointer(_)));
        if size.is_none_or(|size| size < record.size)
            || pointer && record.kind != RegisterKind::Pointer
            || !joined.iter().all(|value| of_type(flow, record, *value))
        {
            continue;
        }
        // `int left = count--;`: the register is the parameter's, whatever the
        // record calls it.
        if joined
            .iter()
            .any(|value| matches!(flow.values[*value as usize], Origin::Entry(_)))
        {
            continue;
        }
        if !joined.iter().all(|value| understood(flow, *value)) {
            continue;
        }
        // A value that is another variable's too is read as this one alone.
        let apart = (values.iter())
            .filter(|value| claims.get(value).is_some_and(|of| of.len() > 1))
            .any(|value| {
                (0..flow.code.len()).any(|at| {
                    flow.copy(at).is_none()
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
        let narrow = (record.kind == RegisterKind::Integer && record.size < 4)
            .then_some((record.size, record.signed));
        if record.memory
            || (record.block).is_some_and(|block| !flow.one_entry(block))
            || (values.iter()).any(|value| flow.of_arms(*value, claimed))
            || (values.iter()).any(|value| flow.cut(*value, size, narrow))
        {
            continue;
        }
        if flow.early(&joined) {
            continue;
        }
        if !flow.read_as_is(&joined) {
            continue;
        }
        if flow.ahead(&joined) {
            continue;
        }
        // Read where the record does not have the local: for another one, that
        // starts with the same number.
        let outside = (0..flow.code.len()).any(|at| {
            flow.copy(at).is_none()
                && !flow.saves(at)
                && !flow.calls(at)
                && !(places[local].get(&at)).is_some_and(|value| joined.contains(value))
                && (flow.before[at].iter().flatten().enumerate()).any(|(register, held)| {
                    joined.contains(held) && flow.reads[at] >> register & 1 != 0
                })
        });
        if outside {
            continue;
        }
        // One of its values is one of another local's too, and this one has
        // more: which of the two a reader sees is not known.
        let divided = joined.len() > 1
            && joined.iter().any(|value| {
                (claims.get(value))
                    .is_some_and(|of| of.iter().any(|&of| of != local && !locals[of].parameter))
            });
        if divided {
            continue;
        }
        // The last value of one local may be a step to the next one's, under
        // whose name the record has it.
        let onward = flow
            .steps_on(&joined)
            .into_iter()
            .any(|value| (claims.get(&value)).is_some_and(|of| of.iter().any(|&of| of != local)));
        if onward {
            continue;
        }
        found.push(Found {
            was,
            local,
            values: joined,
        });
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
    let alone: Vec<bool> = (found.iter())
        .map(|one| {
            let newer = places[one.local].iter().any(|(at, value)| {
                !one.values.contains(value) && flow.held(*at).any(|held| one.values.contains(&held))
            });
            !newer
                && (found.iter()).all(|other| {
                    other.local != one.local
                        || other.was == one.was
                        || !both(&one.values, &other.values)
                })
        })
        .collect();
    let mut alone = alone.into_iter();
    found.retain(|_| alone.next() == Some(true));
    Reading { found, places }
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
}
