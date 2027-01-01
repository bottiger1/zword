//! The names of local variables the optimiser keeps in registers.
//!
//! A PDB says in which code a register holds a variable (`S_LOCAL` with
//! `S_DEFRANGE_REGISTER`). At an instruction of such a range the register has
//! one value, set by one instruction, by the function's caller or by the join
//! of several ways; a move from register to register makes no new one. So the
//! record names values, wherever else they are held, and a variable of the
//! text that is only ever given values of `n` is `n`.
//!
//! One thing no reader of code and record can see: for `t = a; a = b; b = t;`
//! the compiler moves nothing and writes nothing, and the record is that of
//! the function without the three. The names are then those from before the
//! exchange. The same goes for `old = n; n = x;` where `old` stays in the
//! register of `n` and has no record.
//! A step without an instruction is not seen either: of `n = -n; k = n + 1;`
//! the text may say `k = 1 - n`, with the `n` from before the step.
//! Two locals with one value, as after `k = n;`, may have either name.
//!
//! A record can also be wrong: for `room = cap - used; if (room < 0) room = 0;`
//! it may say `cap` of the difference. A variable that one of the checks at
//! the end of `read` finds keeps its number.

mod proof;

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use iced_x86::{
    Code, Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory, Mnemonic,
    OpAccess, OpKind, Register,
};
use serde_json::{Value as Json, json};

use self::proof::{Machine, ROUNDS, Text, Type, results, understood};
use super::model::{RegisterKind, RegisterLocal};
use super::store;
use crate::analysis::FunctionGraph;
use crate::annotations::inferred_names::acceptable;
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
const RSP: usize = 4;
const XMM0: usize = 16;
/// The registers a function of x64 Windows takes its arguments in.
const ARGUMENTS: [usize; 8] = [1, 2, 8, 9, XMM0, XMM0 + 1, XMM0 + 2, XMM0 + 3];

/// The `registers` of a function's stored signature: the ranges as offsets
/// from its entry `low`. Those that give no name, the locals of inlined
/// functions and the parameters of a function without a local of its own, are
/// one row for each type, with every place that holds one ([`held`]): `in`.
pub(super) fn to_json(low: u64, locals: &[RegisterLocal]) -> Json {
    let named = locals.iter().any(|one| !one.parameter && !one.inlined);
    let (own, others): (Vec<_>, Vec<_>) =
        (locals.iter()).partition(|local| named && !local.inlined);
    let mut unnamed: Vec<(Json, BTreeMap<&str, Vec<(u64, u64)>>)> = Vec::new();
    // One of fewer bytes holds no address.
    for local in others.into_iter().filter(|one| !(1..8).contains(&one.size)) {
        let ty =
            (local.ty.as_ref().filter(|_| !local.parameter)).map_or(Json::Null, store::ty_to_json);
        let at = unnamed.iter().position(|(of, _)| *of == ty);
        let at = at.unwrap_or_else(|| {
            unnamed.push((ty, BTreeMap::new()));
            unnamed.len() - 1
        });
        for range in &local.ranges {
            let places = unnamed[at].1.entry(range.register.as_ref()).or_default();
            places.extend(range.live.iter().copied());
        }
    }
    let unnamed = unnamed.into_iter().map(|(ty, places)| {
        let ranges = places.into_iter().map(|(register, mut live)| {
            live.sort_unstable();
            live.dedup_by(|next, last| {
                let meets = next.0 <= last.1;
                if meets {
                    last.1 = last.1.max(next.1);
                }
                meets
            });
            let mut row = vec![json!(register), json!(0)];
            for (start, end) in live {
                row.push(json!(start.wrapping_sub(low) as i64));
                row.push(json!(end.saturating_sub(start)));
            }
            Json::Array(row)
        });
        let mut row = json!({"in": ranges.collect::<Vec<_>>()});
        if !ty.is_null() {
            row["type"] = ty;
        }
        row
    });
    let rows = own.into_iter().map(|local| {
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
        if local.to != 0 {
            row["to"] = json!(local.to);
        }
        // A parameter has its type in the signature.
        if let Some(ty) = local.ty.as_ref().filter(|_| !local.parameter) {
            row["type"] = store::ty_to_json(ty);
        }
        if let Some((start, end)) = local.block {
            row["block"] = json!([start.wrapping_sub(low) as i64, end.saturating_sub(start)]);
        }
        row
    });
    Json::Array(rows.chain(unnamed).collect())
}

/// A variable of the function and the code in which registers hold it.
struct Local {
    name: String,
    parameter: bool,
    /// A row without a name, for [`held`] alone.
    inlined: bool,
    memory: bool,
    kind: RegisterKind,
    size: u32,
    signed: bool,
    /// The bytes of what a pointer points to, where they are known.
    to: u64,
    /// The stored type; null in an import of an older zword.
    ty: Json,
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
        let unnamed = row.get("in");
        for range in unnamed.unwrap_or(&row["ranges"]).as_array()? {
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
        if unnamed.is_some() {
            locals.push(Local {
                name: String::new(),
                parameter: false,
                inlined: true,
                memory: false,
                kind: RegisterKind::Other,
                size: 8,
                signed: false,
                to: 0,
                ty: row["type"].clone(),
                block: None,
                ranges,
            });
            continue;
        }
        locals.push(Local {
            name: row["name"].as_str()?.to_owned(),
            parameter: row["parameter"] == true,
            inlined: false,
            memory: row["memory"] == true,
            kind: match row["kind"].as_str()? {
                "pointer" => RegisterKind::Pointer,
                "float" => RegisterKind::Float,
                "integer" => RegisterKind::Integer,
                _ => RegisterKind::Other,
            },
            size: row["size"].as_u64()? as u32,
            signed: row["signed"] == true,
            to: row["to"].as_u64().unwrap_or(0),
            ty: row["type"].clone(),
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
    /// The joins each value is brought to.
    joins_of: HashMap<Value, Vec<Value>>,
    /// The registers each instruction reads.
    reads: Vec<u64>,
    /// Those of them it computes with: not the stack pointer, the flags or
    /// what only gives the address of an operand in memory.
    terms: OnceCell<Vec<u64>>,
    /// The registers each instruction writes.
    writes: Vec<u64>,
    /// Whether the low half of a register is another value than the whole.
    wide: bool,
    /// Every way from one instruction to the next that is no plain step, in
    /// the order of the first.
    edges: Vec<(usize, usize)>,
    /// The same, to and from, in the order of the first.
    ways_in: Vec<(usize, usize)>,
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

/// Of ways in the order of their first ends, the other ends of those of `at`.
fn ways(all: &[(usize, usize)], at: usize) -> impl Iterator<Item = usize> + '_ {
    let first = all.partition_point(|(one, _)| *one < at);
    (all[first..].iter())
        .take_while(move |(one, _)| *one == at)
        .map(|(_, other)| *other)
}

/// Whether an instruction reads or writes an operand in memory.
fn loads(instruction: &Instruction) -> bool {
    instruction.mnemonic() != Mnemonic::Lea
        && (0..instruction.op_count()).any(|op| instruction.op_kind(op) == OpKind::Memory)
}

/// The registers an instruction reads only as the address of such an operand.
fn address(info: &mut InstructionInfoFactory, instruction: &Instruction) -> Vec<usize> {
    if !loads(instruction) {
        return Vec::new();
    }
    let used = info.info(instruction);
    let read: Vec<usize> = (0..instruction.op_count())
        .filter(|&op| {
            instruction.op_kind(op) == OpKind::Register
                && !matches!(used.op_access(op), OpAccess::Write | OpAccess::CondWrite)
        })
        .filter_map(|op| index(instruction.op_register(op)))
        .collect();
    [instruction.memory_base(), instruction.memory_index()]
        .into_iter()
        .filter_map(index)
        .filter(|register| !read.contains(register))
        .collect()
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
        writes.retain(|register| *register != RSP);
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

/// The warnings of a graph some code of which may be missing.
const UNSEEN: [&str; 5] = [
    "block limit",
    "branch target",
    "control flow",
    "instruction at",
    "instruction limit",
];

/// Whether the block `code` ends in a jump to one of several places of the
/// function: not to a function an object or a variable has, `jmp [rax+8]`.
fn dispatches(code: &[Instruction]) -> bool {
    let Some((last, code)) = code.split_last() else {
        return false;
    };
    let loads = |instruction: &Instruction| {
        instruction.mnemonic() == Mnemonic::Mov
            && instruction.op1_kind() == OpKind::Memory
            && instruction.memory_index() == Register::None
    };
    last.flow_control() == FlowControl::IndirectBranch
        && match last.op0_kind() {
            OpKind::Memory => last.memory_index() != Register::None,
            _ => !(code.iter().rev())
                .find(|instruction| {
                    instruction.op0_kind() == OpKind::Register
                        && index(instruction.op0_register()) == index(last.op0_register())
                })
                .is_some_and(loads),
        }
}

impl Flow {
    fn of(graph: &FunctionGraph, wide: bool) -> Option<Self> {
        if graph.architecture != "x86_64"
            || graph.format != "pe"
            || graph.instruction_count > MAX_INSTRUCTIONS
            || (graph.warnings.iter())
                .any(|warning| (UNSEEN.iter()).any(|unseen| warning.starts_with(unseen)))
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
            // Code that may go on anywhere in the function may bring any value
            // to a block.
            if block.successors.is_empty() && dispatches(&code[first..]) {
                return None;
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
        let mut joins_of: HashMap<Value, Vec<Value>> = HashMap::new();
        for (join, inputs) in &inputs {
            for input in inputs {
                joins_of.entry(*input).or_default().push(*join);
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
        let mut edges: Vec<(usize, usize)> = (blocks.iter())
            .filter(|block| block.end > block.first)
            .flat_map(|block| (block.next.iter()).map(|&next| (block.end - 1, blocks[next].first)))
            .collect();
        edges.sort_by_key(|(from, _)| *from);
        let mut ways_in: Vec<(usize, usize)> = edges.iter().map(|&(from, to)| (to, from)).collect();
        ways_in.sort_by_key(|(to, _)| *to);
        Some(Self {
            edges,
            ways_in,
            code,
            at,
            before,
            values: numbers.values,
            known: numbers.known,
            live,
            inputs,
            joins_of,
            reads: masks.iter().map(|(reads, _)| *reads).collect(),
            terms: OnceCell::new(),
            writes: masks.iter().map(|(_, writes)| *writes).collect(),
            wide,
        })
    }

    /// `values` and the joins of nothing but them.
    fn joined(&self, values: &BTreeSet<Value>) -> BTreeSet<Value> {
        let mut out: BTreeSet<Value> = (self.inputs.iter())
            .filter(|(_, inputs)| {
                (inputs.iter())
                    .any(|input| !values.contains(input) && !self.inputs.contains_key(input))
            })
            .map(|(join, _)| *join)
            .collect();
        let mut pending: Vec<Value> = out.iter().copied().collect();
        while let Some(join) = pending.pop() {
            if values.contains(&join) {
                continue;
            }
            for &user in self.joins_of.get(&join).into_iter().flatten() {
                if out.insert(user) {
                    pending.push(user);
                }
            }
        }
        let mut all: BTreeSet<Value> = (self.inputs.keys())
            .filter(|join| !out.contains(join))
            .copied()
            .collect();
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

    /// Whether memory before or behind the `size` bytes that one of the
    /// addresses `values` is of is read by it, where no value steps from one
    /// to the next: for `at++; f(at->a);` the compiler may leave `at` as it is
    /// and read behind it, and the record says nothing of that.
    fn beyond(&self, values: &BTreeSet<Value>, size: u64) -> bool {
        let steps = (values.iter()).any(|value| {
            let itself = BTreeSet::from([*value]);
            self.computed([*value].into_iter(), &itself)
        });
        !steps
            && (0..self.code.len()).any(|at| {
                let instruction = &self.code[at];
                let base = index(instruction.memory_base());
                base.zip(self.before[at])
                    .is_some_and(|(base, state)| values.contains(&state[base]))
                    && instruction.memory_index() == Register::None
                    && instruction.memory_displacement64() >= size
            })
    }

    /// Whether the instruction at `at` reads one of `values`.
    fn reads_one(&self, at: usize, values: &BTreeSet<Value>) -> bool {
        (self.before[at].iter().flatten().enumerate())
            .any(|(register, held)| self.reads[at] >> register & 1 != 0 && values.contains(held))
    }

    /// Whether the instruction at `at` computes a value that is none of
    /// `values` from one of them that nothing reads after it.
    fn last_term(&self, at: usize, values: &BTreeSet<Value>) -> bool {
        matches!(self.code[at].mnemonic(), Mnemonic::Lea | Mnemonic::Imul)
            && self.reads_one(at, values)
            && !(0..FLAGS).any(|to| self.set(at, to).is_some_and(|new| values.contains(&new)))
            && !(self.follows(at).into_iter())
                .any(|next| self.held(next).any(|held| values.contains(&held)))
    }

    /// Whether something reads a place of the stack where one of `values` was
    /// put.
    fn read_back(&self, values: &BTreeSet<Value>) -> bool {
        let place = |at: usize| {
            let displacement = self.code[at].memory_displacement64();
            self.before[at].map(|state| (state[RSP], displacement))
        };
        let on_stack = |at: &usize| {
            self.code[*at].memory_base() == Register::RSP
                && self.code[*at].memory_index() == Register::None
        };
        let put: BTreeSet<_> = (0..self.code.len())
            .filter(|at| on_stack(at) && self.saves(*at))
            .filter(|&at| {
                let register = index(self.code[at].op1_register());
                (register.zip(self.before[at]))
                    .is_some_and(|(register, state)| values.contains(&state[register]))
            })
            .filter_map(place)
            .collect();
        (0..self.code.len())
            .filter(|at| on_stack(at) && !self.saves(*at))
            .any(|at| place(at).is_some_and(|place| put.contains(&place)))
    }

    /// Whether a register goes from one of two locals to the other at a place
    /// the code does not say too. A record that changes the name where the
    /// register changes its value has no value in two names.
    fn unclear(&self, one: &Local, two: &Local) -> bool {
        let live = |local: &Local| -> Vec<(usize, u64, u64)> {
            (local.ranges.iter())
                .flat_map(|range| {
                    (range.live.iter()).map(|(start, end)| (range.register, *start, *end))
                })
                .collect()
        };
        let two = live(two);
        live(one).into_iter().any(|(register, start, end)| {
            (two.iter().filter(|(of, ..)| *of == register)).any(|(_, first, last)| {
                *first == end && !self.turns(register, end)
                    || *last == start && !self.turns(register, start)
            })
        })
    }

    /// Whether the value of `register` from the address `place` on is another
    /// one than that before the instruction in front of it. One that this
    /// instruction computes from the old one in the same register does not
    /// count: the compiler may say one step of an expression of the next or of
    /// the last variable.
    fn turns(&self, register: usize, place: u64) -> bool {
        let front = (self.code.iter()).position(|instruction| instruction.next_ip() == place);
        let Some((front, here)) = front.zip(self.at.get(&place).copied()) else {
            return false;
        };
        let step = (self.reads[front] & self.writes[front]) >> register & 1 != 0;
        !step
            && (self.before[front].zip(self.before[here]))
                .is_some_and(|(old, new)| old[register] != new[register])
    }

    /// Whether one of `values` is compared with another value and the greater
    /// or the smaller of the two goes on. For `if (a < b) a = b;` the compiler
    /// may begin with the other one, and the record then says `a` of the
    /// register of `b` and `b` of that of `a`.
    fn greater(&self, values: &BTreeSet<Value>) -> bool {
        use Mnemonic as M;
        // The values of the two registers an instruction names.
        let pair = |at: usize| {
            let instruction = &self.code[at];
            let state = self.before[at]?;
            if instruction.op0_kind() != OpKind::Register
                || instruction.op1_kind() != OpKind::Register
            {
                return None;
            }
            let one = state[index(instruction.op0_register())?];
            let two = state[index(instruction.op1_register())?];
            Some([one.min(two), one.max(two)])
        };
        (0..self.code.len()).any(|at| {
            let mnemonic = self.code[at].mnemonic();
            let two = match mnemonic {
                M::Maxss | M::Minss | M::Maxsd | M::Minsd => pair(at),
                _ if format!("{mnemonic:?}").starts_with("Cmov") => {
                    let flags = self.before[at].map(|state| self.values[state[FLAGS] as usize]);
                    match flags {
                        Some(Origin::Set(compared, _))
                            if self.code[compared].mnemonic() == M::Cmp =>
                        {
                            pair(at).filter(|two| pair(compared) == Some(*two))
                        }
                        _ => None,
                    }
                }
                _ => None,
            };
            two.is_some_and(|two| two.iter().any(|value| values.contains(value)))
        })
    }

    /// The registers the instruction at `at` computes with.
    fn computes_with(&self, at: usize) -> u64 {
        self.terms.get_or_init(|| {
            let mut info = InstructionInfoFactory::new();
            (self.code.iter().zip(&self.reads))
                .map(|(instruction, reads)| {
                    (address(&mut info, instruction).into_iter())
                        .fold(reads & !(1 << RSP | 1 << FLAGS), |of, one| of & !(1 << one))
                })
                .collect()
        })[at]
    }

    /// The values the instruction at `at` computes with.
    fn terms(&self, at: usize) -> impl Iterator<Item = Value> + '_ {
        let terms = self.computes_with(at);
        (self.before[at].iter().flatten().enumerate())
            .filter(move |(register, _)| terms >> register & 1 != 0)
            .map(|(_, value)| *value)
    }

    /// What `value` is made of: values that come from outside or from a call,
    /// and places in memory; then all values on the way, with `value`. `None`
    /// where one of `values` goes into it.
    fn made_of(
        &self,
        value: Value,
        values: &BTreeSet<Value>,
    ) -> Option<(BTreeSet<Leaf>, BTreeSet<Value>)> {
        let mut leaves = BTreeSet::new();
        let mut seen = BTreeSet::from([value]);
        let mut pending = vec![value];
        while let Some(value) = pending.pop() {
            let sources: Vec<Value> = match self.values[value as usize] {
                Origin::Join(..) => self.sources(value),
                Origin::Set(at, _) if !self.calls(at) => {
                    leaves.extend(self.place_read(at));
                    self.terms(at).collect()
                }
                _ => {
                    leaves.insert(Leaf::Value(value));
                    continue;
                }
            };
            for source in sources {
                if values.contains(&source) {
                    return None;
                }
                if seen.insert(source) {
                    pending.push(source);
                }
            }
        }
        Some((leaves, seen))
    }

    /// The place in memory the instruction at `at` reads.
    fn place_read(&self, at: usize) -> Option<Leaf> {
        let instruction = &self.code[at];
        let held = |register| Some(self.before[at]?[index(register)?]);
        loads(instruction).then(|| Leaf::Place {
            base: held(instruction.memory_base()),
            index: held(instruction.memory_index()),
            scale: instruction.memory_index_scale(),
            displacement: instruction.memory_displacement64(),
        })
    }

    /// Whether `record` has `values` in nothing but registers of arguments,
    /// up to a call or a jump out of the function. For `if (LOG) f(0); else
    /// f(x + 1); int n = p->n; f(n);` with a `LOG` that is known to be 0, that
    /// record may be of `n`.
    fn lent(&self, record: &Local, values: &BTreeSet<Value>) -> bool {
        let mut call = false;
        for (ip, &at) in &self.at {
            let Some(state) = &self.before[at] else {
                continue;
            };
            let mut has = (record.ranges.iter())
                .filter(|range| !range.doubtful && values.contains(&state[range.register]))
                .filter(|range| {
                    range
                        .live
                        .iter()
                        .any(|&(start, end)| (start..end).contains(ip))
                })
                .peekable();
            if has.peek().is_none() {
                continue;
            }
            if has.any(|range| !ARGUMENTS.contains(&range.register)) {
                return false;
            }
            let leaves = match self.code[at].flow_control() {
                FlowControl::UnconditionalBranch => self.follows(at).is_empty(),
                flow => flow == FlowControl::IndirectBranch,
            };
            call |= leaves || self.calls(at);
        }
        call
    }

    /// Whether a computed one of `values` is what a conditional move, a
    /// minimum, a maximum or a mask made of a sign or of flags takes or
    /// leaves, or has one value for both operands. The record of `int area = side * side; if (area >
    /// 99) area = 0;` may say `side` of the product.
    fn selected(&self, values: &BTreeSet<Value>) -> bool {
        let computed: BTreeSet<Value> = (values.iter().copied())
            .filter(|&value| self.computes(value).is_some())
            .collect();
        let name = |at: usize| format!("{:?}", self.code[at].mnemonic());
        let masks = |value: Value| {
            let mut seen = BTreeSet::from([value]);
            let mut pending = vec![value];
            while let Some(value) = pending.pop() {
                let Some(at) = self.computes(value) else {
                    continue;
                };
                if ["Sbb", "Sar", "Set", "Cdq", "Cqo"]
                    .iter()
                    .any(|of| name(at).starts_with(of))
                {
                    return true;
                }
                pending.extend(self.terms(at).filter(|term| seen.insert(*term)));
            }
            false
        };
        (computed.iter().filter_map(|&value| self.computes(value))).any(|at| self.twice(at))
            || (0..self.code.len()).any(|at| {
                if !self.terms(at).any(|term| computed.contains(&term)) {
                    return false;
                }
                let name = name(at);
                ["Cmov", "Min", "Max", "Pmin", "Pmax"]
                    .iter()
                    .any(|of| name.starts_with(of))
                    || name.starts_with("And")
                        && self
                            .terms(at)
                            .any(|term| !values.contains(&term) && masks(term))
            })
    }

    /// The instruction that computes `value`: no call and no load alone.
    fn computes(&self, value: Value) -> Option<usize> {
        match self.values[value as usize] {
            Origin::Set(at, _) => (!self.calls(at)
                && !(loads(&self.code[at])
                    && format!("{:?}", self.code[at].mnemonic()).starts_with("Mov")))
            .then_some(at),
            _ => None,
        }
    }

    /// Whether both operands of the instruction at `at` are one value.
    fn twice(&self, at: usize) -> bool {
        let instruction = &self.code[at];
        let last = instruction.op_count().saturating_sub(1);
        let pair = match instruction.mnemonic() {
            Mnemonic::Lea => [instruction.memory_base(), instruction.memory_index()],
            _ if last > 0
                && instruction.op_kind(last) == OpKind::Register
                && instruction.op_kind(last - 1) == OpKind::Register =>
            {
                [last - 1, last].map(|op| instruction.op_register(op))
            }
            _ => return false,
        };
        let held = pair.map(|register| {
            let register = index(register).filter(|of| self.computes_with(at) >> of & 1 != 0)?;
            Some(self.before[at]?[register])
        });
        held[0].is_some() && held[0] == held[1]
    }

    /// Whether, once one of `values` is computed, there is another value made
    /// of nothing else than what that one is made of. For `int room = cap -
    /// used; if (room < 0) room = 0;` the record may say `cap` of the
    /// difference while the variable stays in another register, or is read
    /// again, without a record.
    fn beside_source(&self, values: &BTreeSet<Value>) -> bool {
        values.iter().any(|&new| {
            let Some(at) = self.computes(new) else {
                return false;
            };
            let mut from: BTreeSet<Leaf> = self.place_read(at).into_iter().collect();
            let mut before = BTreeSet::new();
            for term in self.terms(at).filter(|term| !values.contains(term)) {
                if let Some((leaves, way)) = self.made_of(term, &BTreeSet::new()) {
                    from.extend(leaves);
                    before.extend(way);
                }
            }
            let beside = |value: Value| {
                !values.contains(&value)
                    && !matches!(self.values[value as usize], Origin::Set(made, _) if made == at)
                    && (self.made_of(value, values))
                        .is_some_and(|(leaves, _)| !leaves.is_empty() && leaves.is_subset(&from))
            };
            let next = self.follows(at);
            let later = self.reachable(at, |at| self.follows(at));
            next.into_iter()
                .flat_map(|next| self.held(next))
                .any(beside)
                || (self.values.iter().enumerate()).any(|(value, origin)| {
                    matches!(origin, Origin::Set(made, register)
                        if *register < FLAGS && later.contains(made))
                        && !before.contains(&(value as Value))
                        && beside(value as Value)
                })
                || (0..self.code.len()).any(|at| self.saves(at) && self.terms(at).any(beside))
        })
    }

    /// Whether each reader of the addresses `values` adds a register: for
    /// `T *at = p->all + n;` the compiler may add `n` only where `at` is read,
    /// and the record gives `at` the register of `p->all`.
    fn only_indexed(&self, values: &BTreeSet<Value>) -> bool {
        let mut readers = (0..self.code.len())
            .filter(|&at| self.copy(at).is_none() && !self.saves(at) && !self.calls(at))
            .filter(|&at| self.reads_one(at, values))
            .peekable();
        readers.peek().is_some()
            && readers.all(|at| {
                let instruction = &self.code[at];
                let of = |register: Register| {
                    (index(register).zip(self.before[at]))
                        .is_some_and(|(register, state)| values.contains(&state[register]))
                };
                let (base, second) = (instruction.memory_base(), instruction.memory_index());
                second != Register::None && (of(base) || of(second))
                    || matches!(instruction.mnemonic(), Mnemonic::Add | Mnemonic::Sub)
                        && instruction.op1_kind() == OpKind::Register
            })
    }

    /// The same for numbers, and none of `values` is passed or returned as it
    /// is: for `at = 3 * n; at += p->n;` read as `at + 1` and `at + 5` the
    /// compiler may add `3 * n + 1` and `3 * n + 5` to `p->n`, and the record
    /// says `at` of `p->n`.
    fn only_added(&self, values: &BTreeSet<Value>) -> bool {
        let whole = |at: usize| {
            let registers = match self.code[at].flow_control() {
                FlowControl::Return => &[RAX][..],
                _ if self.calls(at) => &ARGUMENTS[..],
                _ => return false,
            };
            self.before[at]
                .is_some_and(|state| registers.iter().any(|of| values.contains(&state[*of])))
        };
        self.only_indexed(values) && !(0..self.code.len()).any(whole)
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

    /// Whether one of `values` is still read where another value, that is no
    /// variable's (`claimed`), waits to become the next of them: for
    /// `old = n; n = p->a; f(old, n); n += 2;` the record only has the last.
    fn led(&self, values: &BTreeSet<Value>, claimed: impl Fn(Value) -> bool) -> bool {
        values.iter().any(|&new| {
            let mut chain = BTreeSet::from([new]);
            let mut pending = vec![new];
            while let Some(next) = pending.pop() {
                let loads = match self.values[next as usize] {
                    Origin::Set(at, _) => {
                        self.code[at].op1_kind() == OpKind::Memory
                            && self.code[at].mnemonic() != Mnemonic::Lea
                    }
                    _ => true,
                };
                if loads {
                    continue;
                }
                for source in self.sources(next) {
                    if !values.contains(&source) && !claimed(source) && chain.insert(source) {
                        pending.push(source);
                    }
                }
            }
            let older: BTreeSet<Value> = values.iter().copied().filter(|old| *old != new).collect();
            chain.len() > 1
                && (0..self.code.len()).any(|at| {
                    self.copy(at).is_none()
                        && !self.saves(at)
                        && self.reads_one(at, &older)
                        && self
                            .held(at)
                            .any(|held| held != new && chain.contains(&held))
                        && !(0..FLAGS)
                            .any(|to| self.set(at, to).is_some_and(|value| chain.contains(&value)))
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
        let mut next: Vec<usize> = ways(&self.edges, at).collect();
        if at + 1 < self.code.len() && ways(&self.ways_in, at + 1).next().is_none() {
            next.push(at + 1);
        }
        next
    }

    /// The instructions that run right before the one at `at`.
    fn leads(&self, at: usize) -> Vec<usize> {
        let mut before: Vec<usize> = ways(&self.ways_in, at).collect();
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

    /// Whether `value` may be an address: `at->size` in the register of `at`
    /// is none.
    fn wide(&self, value: Value) -> bool {
        let Origin::Set(at, _) = self.values[value as usize] else {
            return true;
        };
        let instruction = &self.code[at];
        instruction.op0_kind() != OpKind::Register || instruction.op0_register().size() == 8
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

/// What a value is made of in the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Leaf {
    Value(Value),
    Place {
        base: Option<Value>,
        index: Option<Value>,
        scale: u32,
        displacement: u64,
    },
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
    /// The type the record has for the variables of `named`, by their number,
    /// where that is a pointer or an `enum` of the variable's size.
    pub types: BTreeMap<String, Json>,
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
    /// The line of each of `set`.
    lines: Vec<usize>,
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
    let defines = defines(lines.iter().map(|line| line.text.as_str()));
    for (number, (line, defines)) in lines.iter().zip(defines).enumerate() {
        if defines {
            continue;
        }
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
            variable.lines.push(number);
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
    /// The values of `given` and the joins of nothing but them, as far as
    /// asked for.
    joined: BTreeMap<&'t str, BTreeSet<Value>>,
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
            joined: BTreeMap::new(),
        }
    }

    /// Keep of the values of every place those its expression is, given what
    /// the variables in it may be, until nothing changes.
    fn solve(&mut self) {
        // The pass in which the values of a variable changed last.
        let mut changes: HashMap<&'t str, usize> = HashMap::new();
        let names: Vec<&'t str> = self.given.keys().copied().collect();
        for pass in 0..6 {
            let mut changed = false;
            for name in &names {
                for number in 0..self.given[name].len() {
                    // Nothing it is computed from is another since the last
                    // pass: neither is what it keeps.
                    let words = self.words(name, number);
                    if pass > 0
                        && !(words.iter())
                            .any(|word| changes.get(word).is_some_and(|last| last + 1 >= pass))
                    {
                        continue;
                    }
                    for word in words {
                        if let Some((word, given)) = self.given.get_key_value(word)
                            && !self.joined.contains_key(word)
                        {
                            let all = given.iter().flatten().copied().collect();
                            self.joined.insert(word, self.flow.joined(&all));
                        }
                    }
                    let kept = self.kept(name, number);
                    if kept != self.given[name][number] {
                        self.given.get_mut(name).expect("a known name")[number] = kept;
                        self.joined.remove(name);
                        changes.insert(name, pass);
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

    /// The variables of the text the value is computed from.
    fn words(&self, name: &str, number: usize) -> BTreeSet<&'t str> {
        let Some(definition) = &self.variables[name].set[number] else {
            return BTreeSet::new();
        };
        (definition.tokens.iter())
            .map(|token| (token, token.start as usize))
            .filter(|(token, start)| {
                definition.right.contains(start) && token.kind == TokenKind::Local
            })
            .map(|(token, start)| &definition.line[start..start + usize::from(token.len)])
            .collect()
    }

    /// Everything the variable `name` may be where one of `near` is read.
    fn choices(&self, name: &str, near: &BTreeSet<Value>) -> Vec<Value> {
        let joined = self.joined.get(name).into_iter().flatten();
        joined
            .filter(|value| near.contains(value))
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
        let mut words: BTreeMap<&str, Vec<Value>> = (self.words(name, number).into_iter())
            .map(|word| (word, self.choices(word, &near)))
            .collect();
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
                let open: BTreeSet<Value> = known.difference(&found).copied().collect();
                if !open.is_empty() {
                    found.extend(self.equal(definition, ty, &open, &chosen, &near, signs));
                }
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
    let Some(mut locals) = from_json(entry, registers) else {
        return Names::default();
    };
    locals.retain(|local| !local.inlined);
    let mut names = Names {
        named: Vec::new(),
        own: locals.iter().map(|local| local.name.clone()).collect(),
        types: BTreeMap::new(),
    };
    let mut found: Vec<(String, usize, usize)> = Vec::new();
    let mut sizes: BTreeMap<String, Option<u32>> = BTreeMap::new();
    // Where a range of a register ends another one's may start.
    let mut proven: BTreeSet<usize> = BTreeSet::new();
    let mut unclear: BTreeSet<(usize, usize)> = BTreeSet::new();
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
            unclear.extend(
                (locals.iter().enumerate())
                    .filter(|(other, next)| {
                        *other != local && !next.parameter && flow.unclear(&locals[local], next)
                    })
                    .map(|(other, _)| (local, other)),
            );
            found.extend(of().map(|found| {
                let variable = &variables[found.was];
                let size = variable.ty.as_ref().and_then(Type::size);
                sizes.insert(found.was.to_owned(), size);
                (found.was.to_owned(), local, variable.set.len())
            }));
        }
    }
    // Where a register goes from one local to the next, and the code does not
    // say where too, the place may be wrong unless both are proven.
    loop {
        let doubtful: Vec<usize> = (unclear.iter())
            .filter(|(local, other)| proven.contains(local) && !proven.contains(other))
            .map(|(local, _)| *local)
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
            let local = &locals[*local];
            names.named.push(Named {
                was: was.clone(),
                name: local.name.clone(),
                writes: *writes,
            });
            if !local.ty.is_null() && sizes.get(was) == Some(&Some(local.size)) {
                names.types.insert(was.clone(), local.ty.clone());
            }
        }
    }
    names
}

/// The types of the locals each value may be that a line of the stored text
/// `lines` gives a variable, by the number of the line; null for one the
/// record says no type of. A line whose value the code does not show is not
/// in it, and there is nothing at all where the code is not followed.
///
/// `low` is where the function of the record starts, of which `graph` may be a
/// part. Any register that holds the value counts, and so does a value it is
/// joined into.
pub(crate) fn held(
    low: u64,
    registers: &Json,
    lines: &[SourceLine],
    provenance: &Provenance,
    graph: &FunctionGraph,
) -> Option<BTreeMap<usize, Vec<Json>>> {
    let locals = from_json(low, registers)?;
    let flow = Flow::of(graph, true)?;
    let mut order: Vec<(u64, usize)> = flow.at.iter().map(|(&at, &index)| (at, index)).collect();
    order.sort_unstable();
    let mut claims: HashMap<Value, BTreeSet<usize>> = HashMap::new();
    for (local, record) in locals.iter().enumerate() {
        // One of fewer bytes holds no address.
        if (1..8).contains(&record.size) {
            continue;
        }
        for range in &record.ranges {
            for &(start, end) in &range.live {
                let from = order.partition_point(|(at, _)| *at < start);
                for &(at, index) in &order[from..] {
                    if at >= end {
                        break;
                    }
                    if let Some(state) = &flow.before[index] {
                        let value = state[range.register];
                        claims.entry(value).or_default().insert(local);
                    }
                }
            }
        }
    }
    let (variables, parameters) = variables(lines, provenance, &flow.at);
    let mut solver = Solver::new(&flow, &variables, &parameters);
    solver.solve();
    let mut out: BTreeMap<usize, Vec<Json>> = BTreeMap::new();
    let mut unknown: BTreeSet<usize> = BTreeSet::new();
    for (name, variable) in &variables {
        let given = solver.given.get(name);
        for (number, line) in variable.lines.iter().enumerate() {
            let values = given.and_then(|given| given.get(number));
            let Some(values) = values.filter(|values| !values.is_empty()) else {
                unknown.insert(*line);
                continue;
            };
            let mut all = values.clone();
            let mut pending: Vec<Value> = values.iter().copied().collect();
            while let Some(value) = pending.pop() {
                for join in flow.joins_of.get(&value).into_iter().flatten() {
                    if all.insert(*join) {
                        pending.push(*join);
                    }
                }
            }
            let types = out.entry(*line).or_default();
            for local in all.iter().filter_map(|value| claims.get(value)).flatten() {
                if !types.contains(&locals[*local].ty) {
                    types.push(locals[*local].ty.clone());
                }
            }
        }
    }
    out.retain(|line, _| !unknown.contains(line));
    Some(out)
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
                    // The record goes on where the block of the variable is
                    // over, and another one has the value.
                    if (record.block).is_some_and(|(first, last)| !(first..last).contains(&at)) {
                        continue;
                    }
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
        // What nothing sets has no value to prove its name by.
        if given.is_empty() || given.iter().any(BTreeSet::is_empty) {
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
        if flow.led(&joined, claimed) {
            continue;
        }
        if !flow.read_as_is(&joined) {
            continue;
        }
        if flow.ahead(&joined) {
            continue;
        }
        // Read where the record does not have the local: for another one, that
        // starts with the same number. The arguments of a call are read by the
        // moves to their registers.
        let has = |at| (places[local].get(&at)).is_some_and(|value| joined.contains(value));
        let outside = (0..flow.code.len()).any(|at| {
            let moves = flow.copy(at).is_some() || flow.saves(at);
            !flow.calls(at)
                && !(has(at) || moves && has(at + 1))
                && (flow.before[at].iter().flatten().enumerate()).any(|(register, held)| {
                    joined.contains(held) && flow.reads[at] >> register & 1 != 0
                })
        });
        if outside {
            continue;
        }
        if record.to != 0 && flow.beyond(&joined, record.to) {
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
        // `n += x; f(n);` may compute the new value for `f` alone: the record
        // ends there, as it does for `f(n + x)`.
        let integer = record.kind == RegisterKind::Integer;
        let pointer = record.kind == RegisterKind::Pointer;
        let goes_on =
            (flow.steps_on(&joined).into_iter()).any(|value| !pointer || flow.wide(value));
        if goes_on || integer && (0..flow.code.len()).any(|at| flow.last_term(at, &joined)) {
            continue;
        }
        // Read back from the stack, the value may be that of another local,
        // `int old = n; n = x; f(old);`.
        if flow.read_back(&joined) {
            continue;
        }
        if record.kind == RegisterKind::Pointer && flow.only_indexed(&joined) {
            continue;
        }
        if flow.greater(&joined) {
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
    // The doubts come last, so that a name less brings no other one.
    let mut alone = alone.into_iter();
    found.retain(|one| {
        alone.next() == Some(true)
            && !(locals[one.local].kind == RegisterKind::Integer && flow.only_added(&one.values))
            && !flow.lent(&locals[one.local], &one.values)
            && !flow.selected(&one.values)
            && !flow.beside_source(&one.values)
    });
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

/// What a word of a line is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// It may be a variable: nothing beside it says otherwise.
    Variable,
    /// A member: `x.v1`, `p->v1`.
    Member,
    /// A label, the tag of a type, a part of a longer name (`v1::f`, `T::v1`,
    /// `Box<v1>`, `` `v1::f'::`2'::count ``, `v1@8`), or what a comment names
    /// beside an argument (`/* &v1 */`).
    Name,
}

/// A word of a line: where it stands, whether in a comment, and what it is.
struct Word {
    range: std::ops::Range<usize>,
    comment: bool,
    place: Place,
}

/// Every word of a line but those of strings and numbers. A comment names
/// variables too (`/* rdx=v4? */`). The apostrophe of a name such as
/// `` T::`scalar deleting destructor' `` starts no character.
///
/// This alone says which words are variables: what reads the text here and
/// what renames in it agree.
fn words(line: &str) -> Vec<Word> {
    let bytes = line.as_bytes();
    let part = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$' | 0x80..);
    let mut all: Vec<Word> = Vec::new();
    let (mut at, mut ticks, mut comment) = (0, 0usize, bytes.len()..bytes.len());
    // Where the outermost template arguments passed last end.
    let mut arguments = 0;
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
                    let place = match place(&line[..start], &line[at..]) {
                        Place::Variable if start < arguments || ticks > 0 => Place::Name,
                        place => place,
                    };
                    all.push(Word {
                        range: start..at,
                        comment: inside,
                        place,
                    });
                }
            }
            byte => {
                match byte {
                    b'<' if at >= arguments => {
                        arguments = template(line, at).unwrap_or(arguments);
                    }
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

/// What a word is by what stands `before` and `after` it.
fn place(before: &str, after: &str) -> Place {
    if member(before) {
        return Place::Member;
    }
    let (left, right) = (before.trim_end(), after.trim_start());
    let destructor = left
        .strip_suffix('~')
        .is_some_and(|of| member(of) || of.ends_with("::"));
    let last = left.rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_');
    let qualified = left.ends_with("::") || right.starts_with("::");
    let noted = left.trim_end_matches('&').ends_with("/* ") || left.ends_with("/*");
    let noted = noted && right.starts_with("*/");
    let label = left.is_empty() && after.starts_with(':');
    // `\u{2d}` stands for a character of a name that C does not have.
    let escape = before
        .strip_suffix('}')
        .and_then(|of| of.rsplit_once("\\u{"))
        .is_some_and(|(_, code)| code.bytes().all(|byte| byte.is_ascii_hexdigit()));
    let decorated = before.ends_with('@') || after.starts_with(['@', '\\']) || escape;
    let of_a_word = matches!(
        last.into_iter().next(),
        Some("goto" | "struct" | "class" | "union" | "enum" | "operator")
    );
    if qualified || destructor || label || decorated || noted || of_a_word {
        Place::Name
    } else {
        Place::Variable
    }
}

/// Where the template arguments end that the `<` at `open` starts. The text
/// has a space behind each `<` that compares, and none behind this one.
fn template(line: &str, open: usize) -> Option<usize> {
    let (before, after) = (&line[..open], &line[open + 1..]);
    if after.starts_with([' ', '=', '<']) || after.starts_with("(") && operator(before) {
        return None;
    }
    let (mut depth, mut round) = (1usize, 0usize);
    for (at, byte) in after.bytes().enumerate() {
        match byte {
            b'<' => depth += 1,
            // `->` is no end.
            b'>' if at > 0 && after.as_bytes()[at - 1] == b'-' => {}
            b'>' if round == 0 => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + 1 + at);
                }
            }
            b'(' => round += 1,
            b')' => round = round.checked_sub(1)?,
            b';' | b'"' => return None,
            _ => {}
        }
    }
    None
}

/// Whether `before` ends in the name of an operator, `operator` or
/// `operator<`, so that a `<` behind it is of the name too.
fn operator(before: &str) -> bool {
    before.trim_end_matches('<').ends_with("operator")
}

/// Of each line whether it is one of a structure's definition, `struct T {` to
/// `};` at the left margin: the names there are members, not variables.
fn defines<'a>(lines: impl Iterator<Item = &'a str>) -> Vec<bool> {
    let mut inside = false;
    lines
        .map(|line| {
            let opens = line.starts_with("struct ") && line.ends_with('{') && !line.contains('(');
            let defines = inside || opens;
            inside = defines && !line.starts_with('}');
            defines
        })
        .collect()
}

/// Whether the variable at `start..end` of `text` is given a value or shown by
/// its address there. `&v1->next` is the address of what `v1` points to, and
/// `v1` stays as it is.
fn written(text: &str, start: usize, end: usize, declared: bool) -> bool {
    let through = text[end..].starts_with("->") && !text[..start].ends_with(['+', '-']);
    !through && crate::annotations::inferred_names::written(text, start, end, declared)
}

/// How often `lines` give `name` a value or show its address. `x += k` and
/// `x++`, as the readable view writes `x = x + k`, are one time each.
fn writes<T: AsRef<str>>(lines: &[T], name: &str) -> usize {
    lines
        .iter()
        .map(AsRef::as_ref)
        .flat_map(|line| words(line).into_iter().map(move |word| (line, word)))
        .filter(|(line, word)| {
            let range = &word.range;
            !word.comment
                && word.place == Place::Variable
                && &line[range.clone()] == name
                && written(line, range.start, range.end, declares(&line[..range.start]))
        })
        .count()
}

/// How often each numbered variable of the text `lines` is given a value, as
/// [`rename`] counts it.
pub(crate) fn all_writes(lines: &[String]) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for line in lines {
        for word in words(line) {
            let (start, end) = (word.range.start, word.range.end);
            if !word.comment
                && word.place == Place::Variable
                && crate::decompile::tail_copies::numbered(&line[start..end])
                && written(line, start, end, declares(&line[..start]))
            {
                *out.entry(line[start..end].to_owned()).or_default() += 1;
            }
        }
    }
    out
}

/// Whether the text reads `name` with a number added where the variable of
/// the source may have that sum itself: for `n += 3; f(n);` the compiler
/// writes `f(n + 3)` and never changes the register, and the record still
/// calls what is in it `n`. A variable the text counts by one is the
/// source's, and `n + 1` its neighbour.
fn moved_on<T: AsRef<str>>(lines: &[T], name: &str) -> bool {
    let (mut steps, mut sums) = (BTreeSet::new(), false);
    for line in lines.iter().map(AsRef::as_ref) {
        for word in words(line) {
            let range = word.range;
            if word.comment || word.place != Place::Variable || &line[range.clone()] != name {
                continue;
            }
            let (before, after) = (line[..range.start].trim_end(), &line[range.end..]);
            let after = after.trim_start();
            if after.starts_with("++")
                || after.starts_with("--")
                || before.ends_with("++")
                || before.ends_with("--")
            {
                steps.insert(1);
                continue;
            }
            if let Some(by) = after.strip_prefix("+=").or(after.strip_prefix("-=")) {
                steps.extend(constant(by, ";){"));
                continue;
            }
            // `n = n + 1`, before another step makes `n++` of it.
            if let Some(set) = before.strip_suffix('=')
                && set.trim_end().ends_with(name)
                && let Some(by) = after.strip_prefix(['+', '-'])
                && let Some(by) = constant(by, ";){")
            {
                steps.insert(by);
                continue;
            }
            sums |= !before.ends_with(['*', '/', '%', '&']) && offset(after);
        }
    }
    sums && steps != BTreeSet::from([1])
}

/// Whether what follows a value in its line adds a number to it, at once or
/// after other names.
fn offset(mut after: &str) -> bool {
    loop {
        after = after.trim_start();
        if let Some(index) = after.strip_prefix('[') {
            return constant(index, "]").is_some_and(|index| index != 0);
        }
        let Some(term) = after.strip_prefix(['+', '-']) else {
            return false;
        };
        let term = term.trim_start();
        if term.starts_with(|c: char| c.is_ascii_digit()) {
            // `n + 2 * m` adds no number.
            let end = term.find(|c: char| !c.is_ascii_alphanumeric());
            let rest = term[end.unwrap_or(term.len())..].trim_start();
            return !rest.starts_with(['*', '/', '%', '.']);
        }
        let end = term.find(|c: char| !c.is_ascii_alphanumeric() && c != '_');
        match end {
            Some(end) if end > 0 => after = &term[end..],
            _ => return false,
        }
    }
}

/// The number `text` starts with, where one of `ends` follows it.
fn constant(text: &str, ends: &str) -> Option<u64> {
    let text = text.trim_start();
    let end = text.find(|c: char| !c.is_ascii_alphanumeric())?;
    (text[end..].trim_start().starts_with(|c| ends.contains(c))).then_some(())?;
    let digits = text[..end].trim_end_matches(['u', 'U', 'l', 'L']);
    match digits.strip_prefix("0x") {
        Some(digits) => u64::from_str_radix(digits, 16).ok(),
        None => digits.parse().ok(),
    }
}

/// Whether what stands before a name says that it is a member's.
fn member(before: &str) -> bool {
    let before = before.trim_end();
    before.ends_with('.') || before.ends_with("->")
}

/// Whether what stands before a name is a type alone: `    struct T *`, or
/// `    struct Map<int,bool (__cdecl*)(int)> *`.
fn declares(before: &str) -> bool {
    let before = before.trim_start();
    let before = before.strip_prefix("for (").unwrap_or(before);
    !before.is_empty()
        && before.ends_with([' ', '*', '&'])
        && before
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && outside_arguments(before)
            .is_some_and(|mut outside| !outside.any(|byte| b"()=[;\"".contains(&byte)))
}

/// What of `text` is in no arguments of a template: a `<` right behind a name
/// starts them, where an operator has a space before it. None where they do
/// not end.
fn outside_arguments(text: &str) -> Option<impl Iterator<Item = u8>> {
    let (mut depth, mut out, mut last) = (0usize, Vec::new(), b' ');
    for byte in text.bytes() {
        match byte {
            b'<' if depth > 0 || last.is_ascii_alphanumeric() || last == b'_' => depth += 1,
            b'>' if depth > 0 && last != b'-' => depth -= 1,
            _ if depth == 0 => out.push(byte),
            _ => {}
        }
        last = byte;
    }
    (depth == 0).then(|| out.into_iter())
}

/// Whether the variable `local` is of is written in `lines` as often as its
/// definitions were, `joined` of which went into others, and may have the name.
fn fits<T: AsRef<str>>(lines: &[T], local: &Named, joined: usize) -> bool {
    writes(lines, &local.was) + joined == local.writes && !moved_on(lines, &local.was)
}

/// What to call the one variable that `gone` and `kept` of `lines` become
/// where `copies` assignments of one to the other go, so that no name of
/// `named` is lost. None where one would be. `kept` where neither has a name
/// that [`rename`] gives it.
pub(crate) fn joined_name<'n>(
    lines: &[String],
    named: &[Named],
    (gone, kept): (&'n str, &'n str),
    copies: usize,
) -> Option<&'n str> {
    let known = |was: &str| {
        (named.iter().find(|local| local.was == was)).filter(|local| fits(lines, local, 0))
    };
    let (first, second) = (known(kept), known(gone));
    let name = match (first, second) {
        (None, None) => return Some(kept),
        (Some(one), Some(other)) if one.name != other.name => return None,
        (None, Some(other)) if other.name == kept => return Some(kept),
        _ => first.or(second)?,
    };
    let all = writes(lines, gone) + writes(lines, kept) - copies;
    [first, second]
        .into_iter()
        .flatten()
        .find(|local| local.writes == all)
        .filter(|local| local.name == name.name)
        .map(|local| if local.was == gone { gone } else { kept })
}

/// Show `names` in the finished text `lines` of a whole function: the last
/// step, after every other one has read the numbered variables. Returns the
/// rows of what is shown.
///
/// A step before this one may have made one variable of two, and what was
/// known of the one is not known of the other. A variable that is not written
/// as often as its definitions were keeps its number. `joined` says how many
/// of them went into another that is equal to them.
pub(crate) fn rename(
    lines: &mut [String],
    names: &Names,
    joined: &BTreeMap<String, usize>,
) -> Vec<Json> {
    let defines = defines(lines.iter().map(String::as_str));
    let body: Vec<&str> = (lines.iter().zip(&defines))
        .filter(|(_, defines)| !**defines)
        .map(|(line, _)| line.as_str())
        .collect();
    let mut chosen: BTreeMap<&str, String> = BTreeMap::new();
    let mut spelled: BTreeSet<String> = BTreeSet::new();
    let mut order: Vec<&Named> = Vec::new();
    for line in &body {
        for Word {
            range,
            comment,
            place,
        } in words(line)
        {
            // A member of that name is another thing, and says so.
            if comment || place == Place::Member {
                continue;
            }
            let word = &line[range];
            if place == Place::Variable
                && let Some(local) = names.named.iter().find(|local| local.was == word)
                && !order.iter().any(|known| known.was == word)
            {
                order.push(local);
            }
            spelled.insert(word.to_owned());
        }
    }
    for local in order {
        if spelled.contains(&local.name)
            || !acceptable(&local.name)
            || MACROS.contains(&local.name.as_str())
            || printer_name(&local.name)
            || !fits(&body, local, joined.get(&local.was).copied().unwrap_or(0))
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
    for (line, defines) in lines.iter_mut().zip(defines) {
        if defines {
            continue;
        }
        let mut out = String::with_capacity(line.len() + 16);
        let mut last = 0;
        for Word { range, place, .. } in words(line) {
            if place == Place::Variable
                && let Some(name) = chosen.get(&line[range.clone()])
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

    use crate::decompile::origin::Basis;

    /// The names `code` gets at 0x1000 with the record `rows`. Each of `lines`
    /// has the offsets of the instructions its value comes from.
    fn given(code: &[u8], rows: Json, lines: &[(&str, &[u64])]) -> Vec<(String, String)> {
        let mut graph = crate::analysis::test_x64_graph(code, 0x1000, 0x1000);
        graph.format = "pe".to_owned();
        let at: Vec<u64> = (graph.blocks.iter())
            .flat_map(|block| block.instructions.iter().map(|record| record.address))
            .collect();
        let mut origins = vec![Vec::new()];
        let header = (
            "uint32_t of(uint64_t rcx, uint64_t rdx, uint64_t rsi) {",
            &[][..],
        );
        let lines: Vec<SourceLine> = ([header].iter().chain(lines))
            .map(|(text, from)| {
                origins.push(
                    (from.iter())
                        .map(|offset| {
                            let of = at.iter().position(|at| *at == 0x1000 + offset);
                            of.expect("an instruction") as u32
                        })
                        .collect(),
                );
                let tokens = (words(text).into_iter())
                    .map(|Word { range, .. }| {
                        let word = &text[range.clone()];
                        let variable = word.starts_with('v');
                        Token {
                            start: range.start as u32,
                            len: range.len() as u16,
                            kind: match variable {
                                true => TokenKind::Local,
                                false if word.ends_with("_t") => TokenKind::Type,
                                false if word.starts_with("sub_") => TokenKind::Function,
                                false => TokenKind::Param,
                            },
                            origin: origins.len() as u32 - 1,
                            basis: Basis::Observed,
                            origin_truncated: false,
                            entity: variable.then_some(EntityRef::Variable { id: 0 }),
                            assumption: None,
                        }
                    })
                    .collect();
                SourceLine {
                    text: (*text).to_owned(),
                    source: None,
                    call_sites: Vec::new(),
                    stack_accesses: Vec::new(),
                    tokens,
                    frame_store: None,
                }
            })
            .collect();
        let provenance = serde_json::from_value(json!({
            "schema_version": 1,
            "source_schema_version": 1,
            "entry": 0x1000,
            "status": "complete",
            "boundary_confidence": graph.boundary_confidence,
            "instructions": at.iter().map(|at| (at, 1, 0)).collect::<Vec<_>>(),
            "origins": origins,
            "counts": { "blocks": 0, "values": 0, "phis": 0, "variables": 0, "tokens": 0 },
        }));
        let provenance: Provenance = provenance.expect("a provenance");
        (plan(0x1000, &rows, &lines, &provenance, &graph)
            .named
            .into_iter())
        .map(|named| (named.was, named.name))
        .collect()
    }

    /// The row of an `int` that `ranges` (register, offset, bytes) have.
    fn int(name: &str, ranges: &[(&str, i64, u64)]) -> Json {
        let ranges: Vec<Json> = (ranges.iter())
            .map(|(register, start, length)| json!([register, 0, start, length]))
            .collect();
        json!({ "name": name, "kind": "integer", "size": 4, "signed": true, "ranges": ranges })
    }

    fn one(was: &str, name: &str) -> Vec<(String, String)> {
        vec![(was.to_owned(), name.to_owned())]
    }

    #[test]
    fn the_last_step_of_a_value_may_be_the_next_one() {
        // call f; mov ebx,eax; mov ecx,ebx; call f; ...
        let start = b"\xe8\xfb\xff\xff\xff\x89\xc3\x89\xd9\xe8\xf2\xff\xff\xff";
        let with = |end: &[u8], length: u64| {
            let code = [start, end].concat();
            given(
                &code,
                json!([int("n", &[("ebx", 7, length)])]),
                &[("uint32_t v1 = sub_1000(rcx);", &[0])],
            )
        };
        // mov eax,ebx; ret
        assert_eq!(with(b"\x89\xd8\xc3", 9), one("v1", "n"));
        // `n += k; return n;` is no other code than `return n + k;`:
        // add ebx,esi; mov eax,ebx; ret, and lea eax,[rbx+rsi]; ret
        assert_eq!(with(b"\x01\xf3\x89\xd8\xc3", 9), []);
        assert_eq!(with(b"\x8d\x04\x33\xc3", 10), []);
    }

    #[test]
    fn a_value_read_back_from_the_stack_may_be_another_variable() {
        // call f; mov [rsp+0x30],eax; mov ecx,eax; call f;
        // mov ebx,[rsp+0x30]; mov ecx,ebx; call f; ret
        let code = b"\xe8\xfb\xff\xff\xff\x89\x44\x24\x30\x89\xc1\xe8\xf0\xff\xff\xff\
            \x8b\x5c\x24\x30\x89\xd9\xe8\xe5\xff\xff\xff\xc3";
        let n = int("n", &[("eax", 5, 11)]);
        let with = |code: &[u8], rows| given(code, rows, &[("uint32_t v1 = sub_1000(rcx);", &[0])]);
        // The same with [rsp+0x20] read, where nothing of `n` is.
        let mut other = *code;
        other[19] = 0x20;
        assert_eq!(with(&other, json!([n.clone()])), one("v1", "n"));
        // `int old = n++;`, and nothing says that `n` is no longer there.
        assert_eq!(with(code, json!([n.clone()])), []);
        assert_eq!(with(code, json!([n, int("old", &[("ebx", 20, 8)])])), []);
    }

    #[test]
    fn an_address_no_reader_has_alone_has_no_name() {
        let upto = |code: &[u8], to: u64, end: usize| {
            let at = json!({ "name": "at", "kind": "pointer", "size": 8, "to": to,
                "ranges": [["rbx", 0, 4, end - 4]] });
            given(
                code,
                json!([at]),
                &[("uint64_t v1 = *(uint64_t*)(rcx + 8);", &[0])],
            )
        };
        let with = |code: &[u8], to| upto(code, to, code.len());
        // mov rbx,[rcx+8]; mov ecx,[rbx]; mov eax,[rbx+rdx*8]; ret
        let both = b"\x48\x8b\x59\x08\x8b\x0b\x8b\x04\xd3\xc3";
        assert_eq!(with(both, 8), one("v1", "at"));
        // `at = p->all + i; return at->first;`: the same without the second.
        let sum = b"\x48\x8b\x59\x08\x8b\x04\xd3\xc3";
        assert_eq!(with(sum, 8), []);
        // mov rbx,[rcx+8]; mov ecx,[rbx+0x10]; mov eax,[rbx+0x18]; ret
        let far = b"\x48\x8b\x59\x08\x8b\x4b\x10\x8b\x43\x18\xc3";
        assert_eq!(with(far, 0x20), one("v1", "at"));
        assert_eq!(with(far, 0), one("v1", "at"));
        // Of 24 bytes, the last is read behind it, as after `at++`.
        assert_eq!(with(far, 0x18), []);
        // mov rbx,[rcx+8]; mov ecx,[rbx]; mov ebx,[rbx+0x10]; ret: what is
        // read there is no address, with mov rbx,[rbx+0x10] it may be `at`.
        let number = b"\x48\x8b\x59\x08\x8b\x0b\x8b\x5b\x10\xc3";
        assert_eq!(upto(number, 0x20, 9), one("v1", "at"));
        // The record has `at` for the number too, so one of the two is wrong.
        assert_eq!(with(number, 0x20), []);
        let next = b"\x48\x8b\x59\x08\x8b\x0b\x48\x8b\x5b\x10\xc3";
        assert_eq!(upto(next, 0x20, 10), []);
    }

    #[test]
    fn a_value_is_read_only_where_the_record_has_the_variable() {
        // call f; mov ebx,eax; mov ecx,ebx; call f; cmp ebx,5; je 1f;
        // mov ecx,ebx; call f; 1: mov ecx,ebx; call f; ret
        let code = b"\xe8\xfb\xff\xff\xff\x89\xc3\x89\xd9\xe8\xf2\xff\xff\xff\
            \x83\xfb\x05\x74\x07\x89\xd9\xe8\xe6\xff\xff\xff\
            \x89\xd9\xe8\xdf\xff\xff\xff\xc3";
        let with = |rows: Json| given(code, rows, &[("uint32_t v1 = sub_1000(rcx);", &[0])]);
        let n = int("n", &[("ebx", 7, 27)]);
        assert_eq!(with(json!([n.clone()])), one("v1", "n"));
        // The record ends before the last two readers, or its block does.
        assert_eq!(with(json!([int("n", &[("ebx", 7, 12)])])), []);
        let mut inner = n;
        inner["block"] = json!([7, 12]);
        assert_eq!(with(json!([inner])), []);
    }

    #[test]
    fn a_value_another_variable_has_too_divides_one_of_two() {
        // call f; mov ebx,eax; cmp edx,5; je 1f; call f; mov ebx,eax;
        // mov edi,esi; 1: mov ecx,ebx; call f; mov eax,ebx; ret
        let code = b"\xe8\xfb\xff\xff\xff\x89\xc3\x83\xfa\x05\x74\x09\xe8\xef\xff\xff\xff\
            \x89\xc3\x89\xf7\x89\xd9\xe8\xe4\xff\xff\xff\x89\xd8\xc3";
        let with = |rows: Json| {
            let lines: [(&str, &[u64]); 4] = [
                ("uint32_t v1 = sub_1000(rcx);", &[0]),
                ("if (rdx != 5) {", &[7, 10]),
                ("v1 = sub_1000(rcx);", &[12]),
                ("}", &[]),
            ];
            given(code, rows, &lines)
        };
        let n = int("n", &[("ebx", 7, 10), ("ebx", 19, 12)]);
        assert_eq!(with(json!([n.clone()])), one("v1", "n"));
        // `int n = first; if (c != 5) n = f(); g(n);`
        assert_eq!(with(json!([n, int("first", &[("ebx", 7, 5)])])), []);
    }

    /// The one local has a name whether or not the other is proven, where the
    /// record goes from one to the other as the register does.
    #[test]
    fn a_register_set_anew_goes_to_the_next_variable() {
        // call f; mov ebx,eax; mov ecx,ebx; call f; X; mov ecx,ebx; call f; ret
        let with = |x: [u8; 2], first: (i64, u64), second: (i64, u64)| {
            let mut code = b"\xe8\xfb\xff\xff\xff\x89\xc3\x89\xd9\xe8\xf2\xff\xff\xff".to_vec();
            code.extend(x);
            code.extend(b"\x89\xd9\xe8\xe9\xff\xff\xff\xc3");
            let rows = json!([
                int("first", &[("ebx", first.0, first.1)]),
                int("second", &[("ebx", second.0, second.1)]),
            ]);
            given(&code, rows, &[("uint32_t v1 = sub_1000(rcx);", &[0])])
        };
        // X: mov ebx,edi
        let set = [0x89, 0xfb];
        assert_eq!(with(set, (7, 9), (16, 7)), one("v1", "first"));
        // The record is an instruction early or late.
        assert_eq!(with(set, (7, 7), (14, 9)), []);
        assert_eq!(with(set, (7, 11), (18, 5)), []);
        // X: add ebx,edi, which may be a part of what either is set to.
        assert_eq!(with([0x01, 0xfb], (7, 9), (16, 7)), []);
        // X: two instructions of one byte that leave the register alone.
        assert_eq!(with([0x90, 0x90], (7, 9), (16, 7)), []);
    }

    /// With one local in the record, what has no value at all is no other's.
    #[test]
    fn what_nothing_sets_has_no_name() {
        // call f; mov ebx,eax; mov ecx,ebx; call f; mov ecx,ebx; call f; ret
        let code = b"\xe8\xfb\xff\xff\xff\x89\xc3\x89\xd9\xe8\xf2\xff\xff\xff\
            \x89\xd9\xe8\xeb\xff\xff\xff\xc3";
        let rows = json!([int("n", &[("ebx", 7, 21)])]);
        let set = ("uint32_t v1 = sub_1000(rcx);", &[0][..]);
        for other in ["uint32_t v2;", "uint32_t v2, v3;"] {
            let lines = [(other, &[][..]), set];
            assert_eq!(given(code, rows.clone(), &lines), one("v1", "n"), "{other}");
        }
        // A member has neither a name nor a say in the type of `v1`.
        let lines = [
            ("struct s_1000_1 {", &[][..]),
            ("    uint32_t field_0;", &[]),
            ("    uint8_t v1;", &[]),
            ("};", &[]),
            set,
        ];
        assert_eq!(given(code, rows, &lines), one("v1", "n"));
    }

    #[test]
    fn a_value_put_on_the_stack_is_read_there() {
        // call f; mov ebx,eax; mov ecx,ebx; call f; mov [rsp+0x20],ebx;
        // call f; ret
        let code = b"\xe8\xfb\xff\xff\xff\x89\xc3\x89\xd9\xe8\xf2\xff\xff\xff\
            \x89\x5c\x24\x20\xe8\xe9\xff\xff\xff\xc3";
        let with = |length| {
            let rows = json!([int("n", &[("ebx", 7, length)])]);
            given(code, rows, &[("uint32_t v1 = sub_1000(rcx);", &[0])])
        };
        assert_eq!(with(16), one("v1", "n"));
        assert_eq!(with(2), []);
    }

    #[test]
    fn code_behind_a_jump_that_is_not_followed_may_read_anything() {
        // call f; mov ebx,eax; mov ecx,ebx; call f; mov ecx,ebx; ...
        let start = b"\xe8\xfb\xff\xff\xff\x89\xc3\x89\xd9\xe8\xf2\xff\xff\xff\x89\xd9";
        let with = |end: &[u8]| {
            let code = [start, end].concat();
            let rows = json!([int("n", &[("ebx", 7, 14)])]);
            given(&code, rows, &[("uint32_t v1 = sub_1000(rcx);", &[0])])
        };
        // mov rax,[rsi]; jmp rax: a function of an object.
        assert_eq!(with(b"\x48\x8b\x06\xff\xe0"), one("v1", "n"));
        // add rax,rsi; jmp rax: a way of a `switch`.
        assert_eq!(with(b"\x48\x01\xf0\xff\xe0"), []);
    }

    #[test]
    fn a_copy_of_a_parameter_is_the_parameter() {
        // mov ebx,ecx; mov ecx,ebx; call f; mov eax,ebx; ret
        let code = b"\x89\xcb\x89\xd9\xe8\xf7\xff\xff\xff\x89\xd8\xc3";
        // `int left = count--;` has no code but that for `count`.
        let rows = json!([int("left", &[("ebx", 2, 10)])]);
        let text = [("uint32_t v1 = (uint32_t)rcx;", &[0][..])];
        assert_eq!(given(code, rows, &text), []);
    }

    /// What a loop around `call f` with `v1` gets for `code`, whose step is at
    /// `at`.
    fn turned(code: &[u8], step: &str, at: u64) -> Vec<(String, String)> {
        let rows = json!([int("n", &[("ebx", 7, code.len() as u64 - 7)])]);
        let lines: [(&str, &[u64]); 5] = [
            ("uint32_t v1 = sub_1000(rcx);", &[0]),
            ("do {", &[]),
            ("sub_1000(v1);", &[11]),
            (step, &[at]),
            ("} while (v1 < 9);", &[]),
        ];
        given(code, rows, &lines)
    }

    #[test]
    fn a_loop_that_may_count_otherwise_has_no_name() {
        // call f; mov ebx,eax; mov edi,esi; 1: mov ecx,ebx; call f; ...
        let start = b"\xe8\xfb\xff\xff\xff\x89\xc3\x89\xf7\x89\xd9\xe8\xf0\xff\xff\xff";
        let with = |end: &[u8], step| turned(&[start, end].concat(), step, 16);
        // add ebx,1; cmp ebx,9; jl 1b; ret
        let up = with(b"\x83\xc3\x01\x83\xfb\x09\x7c\xf1\xc3", "v1 = v1 + 1;");
        assert_eq!(up, one("v1", "n"));
        // sub ebx,1; jne 1b; ret: the rounds that are left.
        let down = with(b"\x83\xeb\x01\x75\xf4\xc3", "v1 = v1 - 1;");
        assert_eq!(down, []);
        // lea edi,[rbx+1]; cmp ebx,9; mov ebx,edi; jl 1b; ret: `n` is stepped
        // while the older value is still read.
        let early = with(
            b"\x8d\x7b\x01\x83\xfb\x09\x89\xfb\x7c\xef\xc3",
            "v1 = v1 + 1;",
        );
        assert_eq!(early, []);
        // add ebx,1; mov [rsi],ebx; cmp ebx,9; jl 1b; ret: it may store
        // `n + 1`, and `n++` be behind it.
        let ahead = with(
            b"\x83\xc3\x01\x89\x1e\x83\xfb\x09\x7c\xef\xc3",
            "v1 = v1 + 1;",
        );
        assert_eq!(ahead, []);
    }

    #[test]
    fn a_value_read_beside_what_becomes_the_next_one_may_be_an_old_copy() {
        // call f; mov ebx,eax; mov edi,esi; 1: mov ecx,ebx; call f;
        // mov [rdi],...; lea ebx,[rax+2]; cmp ebx,9; jl 1b; xor eax,eax; ret
        let with = |stored: u8| {
            let code = [
                b"\xe8\xfb\xff\xff\xff\x89\xc3\x89\xf7\x89\xd9\xe8\xf0\xff\xff\xff\x89",
                &[stored][..],
                b"\x8d\x58\x02\x83\xfb\x09\x7c\xef\x31\xc0\xc3",
            ]
            .concat();
            let rows = json!([int("n", &[("ebx", 7, code.len() as u64 - 7)])]);
            let lines: [(&str, &[u64]); 4] = [
                ("uint32_t v1 = sub_1000(rcx);", &[0]),
                ("do {", &[]),
                ("v1 = sub_1000(v1) + 2;", &[11, 18]),
                ("} while (v1 < 9);", &[]),
            ];
            given(&code, rows, &lines)
        };
        // edi
        assert_eq!(with(0x3f), one("v1", "n"));
        // ebx: `old = n; n = f(n); *p = old; n += 2;` as well.
        assert_eq!(with(0x1f), []);
    }

    #[test]
    fn a_sum_only_other_sums_read_may_be_a_part_of_the_variable() {
        // call f; lea ebx,[rax+rsi]; cmp ebx,8; ...
        let start = b"\xe8\xfb\xff\xff\xff\x8d\x1c\x30\x83\xfb\x08";
        let with = |end: &[u8]| {
            let code = [start, end].concat();
            let rows = json!([int("n", &[("ebx", 8, code.len() as u64 - 8)])]);
            let text = [("uint32_t v1 = sub_1000(rcx) + (uint32_t)rsi;", &[0, 5][..])];
            given(&code, rows, &text)
        };
        // mov ecx,ebx; call f; ret
        let whole = with(b"\x89\xd9\xe8\xee\xff\xff\xff\xc3");
        assert_eq!(whole, one("v1", "n"));
        // setl al; ret: `n = f() + rsi - 1; return n <= 6;` as well.
        assert_eq!(with(b"\x0f\x9c\xc0\xc3"), []);
    }

    #[test]
    fn a_value_the_record_goes_on_from_has_no_name() {
        // call f; mov ebx,eax; mov ecx,ebx; call f; mov esi,[rsi+rbx*4];
        // mov ebx,edi; mov ecx,esi; call f; ret
        let code = b"\xe8\xfb\xff\xff\xff\x89\xc3\x89\xd9\xe8\xf2\xff\xff\xff\x8b\x34\x9e\
            \x89\xfb\x89\xf1\xe8\xe6\xff\xff\xff\xc3";
        let with = |rows| given(code, rows, &[("uint32_t v1 = sub_1000(rcx);", &[0])]);
        let n = ("ebx", 7, 10);
        assert_eq!(with(json!([int("n", &[n])])), one("v1", "n"));
        // Of `n = all[f()]`, the record has the number too.
        assert_eq!(with(json!([int("n", &[n, ("esi", 17, 8)])])), []);
    }

    #[test]
    fn one_of_two_the_greater_of_which_goes_on_may_be_the_other() {
        // call f; mov ebx,eax; mov ecx,ebx; call f; cmp ebx,esi; mov ecx,...;
        // cmovg ecx,ebx; call f; ret
        let with = |other: u8| {
            let code = [
                b"\xe8\xfb\xff\xff\xff\x89\xc3\x89\xd9\xe8\xf2\xff\xff\xff\x39\xf3\x89",
                &[other][..],
                b"\x0f\x4f\xcb\xe8\xe6\xff\xff\xff\xc3",
            ]
            .concat();
            let rows = json!([int("n", &[("ebx", 7, 14)])]);
            given(&code, rows, &[("uint32_t v1 = sub_1000(rcx);", &[0])])
        };
        // ecx,edi: `f(n > m ? n : k)`.
        assert_eq!(with(0xf9), one("v1", "n"));
        // ecx,esi: of `if (n < m) n = m;`, the record may have `n` for `m`.
        assert_eq!(with(0xf1), []);
    }

    #[test]
    fn a_value_beside_what_it_is_made_of_may_be_another_variable() {
        // `code` computes edi and reads it; the byte `XX` says what else is read.
        let with = |code: [&[u8]; 2], byte: u8, made: i64, line, from: &[u64]| {
            let code = [code[0], &[byte], code[1]].concat();
            let rows = json!([int("n", &[("edi", made, code.len() as u64 - made as u64)])]);
            given(&code, rows, &[(line, from)])
        };
        let sum = "uint32_t v1 = sub_1000(rcx) + 3;";
        // call f; lea edi,[rax+3]; mov ebx,XX; mov ecx,edi; call f;
        // mov ecx,ebx; call f; ret
        let moved: [&[u8]; 2] = [
            b"\xe8\xfb\xff\xff\xff\x8d\x78\x03\x89",
            b"\x89\xf9\xe8\xef\xff\xff\xff\x89\xd9\xe8\xe8\xff\xff\xff\xc3",
        ];
        // esi
        assert_eq!(with(moved, 0xf3, 8, sum, &[0, 5]), one("v1", "n"));
        // eax: `m = f() + 3; g(m); g(n);`, whose record may say `n` of `m`.
        assert_eq!(with(moved, 0xc3, 8, sum, &[0, 5]), []);
        // call f; movsx ebx,XX; lea edi,[rax+3]; mov ecx,edi; call f;
        // mov ecx,ebx; call f; ret
        let half: [&[u8]; 2] = [
            b"\xe8\xfb\xff\xff\xff\x0f\xbf",
            b"\x8d\x78\x03\x89\xf9\xe8\xee\xff\xff\xff\x89\xd9\xe8\xe7\xff\xff\xff\xc3",
        ];
        // si, ax
        assert_eq!(with(half, 0xde, 11, sum, &[0, 8]), one("v1", "n"));
        assert_eq!(with(half, 0xd8, 11, sum, &[0, 8]), []);
        // call f; mov [rsp+0x20],XX; lea edi,[rax+3]; mov ecx,edi; call f;
        // ret
        let saved: [&[u8]; 2] = [
            b"\xe8\xfb\xff\xff\xff\x89",
            b"\x24\x20\x8d\x78\x03\x89\xf9\xe8\xed\xff\xff\xff\xc3",
        ];
        // esi, eax
        assert_eq!(with(saved, 0x74, 12, sum, &[0, 9]), one("v1", "n"));
        assert_eq!(with(saved, 0x44, 12, sum, &[0, 9]), []);
        // mov rbx,rcx; mov eax,[rbx]; lea edi,[rax+3]; mov ecx,edi; call f;
        // mov ecx,[rbx+XX]; call f; ret
        let read: [&[u8]; 2] = [
            b"\x48\x89\xcb\x8b\x03\x8d\x78\x03\x89\xf9\xe8\xf1\xff\xff\xff\x8b\x4b",
            b"\xe8\xe9\xff\xff\xff\xc3",
        ];
        let line = "uint32_t v1 = *(uint32_t*)rcx + 3;";
        assert_eq!(with(read, 4, 8, line, &[3, 5]), one("v1", "n"));
        assert_eq!(with(read, 0, 8, line, &[3, 5]), []);
    }

    #[test]
    fn a_computed_value_with_a_limit_may_be_another_variable() {
        // call f; ...; ...; mov ecx,...; call f; ret
        let with = |made: &[u8], line, read: &[u8]| {
            let after = 5 + made.len() as i64;
            let code = [b"\xe8\xfb\xff\xff\xff", made, read].concat();
            let back = (-(code.len() as i32) - 5).to_le_bytes();
            let code = [&code, &b"\xe8"[..], &back, b"\xc3"].concat();
            let rows = json!([int(
                "n",
                &[("edi", after, code.len() as u64 - after as u64)]
            )]);
            given(&code, rows, &[(line, &[0, 5])])
        };
        let sum = "uint32_t v1 = sub_1000(rcx) + 3;";
        // lea edi,[rax+3]; mov ecx,edi
        let add = b"\x8d\x78\x03";
        assert_eq!(with(add, sum, b"\x89\xf9"), one("v1", "n"));
        // xor ecx,ecx; cmp edi,8; cmovl ecx,edi
        assert_eq!(with(add, sum, b"\x31\xc9\x83\xff\x08\x0f\x4c\xcf"), []);
        // cmp edi,8; sbb ecx,ecx; and ecx,edi
        assert_eq!(with(add, sum, b"\x83\xff\x08\x19\xc9\x21\xf9"), []);
        // lea edi,[rax+rax]; mov ecx,edi
        let double = "uint32_t v1 = sub_1000(rcx) * 2;";
        assert_eq!(with(b"\x8d\x3c\x00", double, b"\x89\xf9"), []);
    }

    #[test]
    fn a_record_of_an_argument_alone_may_be_of_another_variable() {
        // call f; mov ecx,eax; call f; ret
        let copied = b"\xe8\xfb\xff\xff\xff\x89\xc1\xe8\xf4\xff\xff\xff\xc3";
        let line = "uint32_t v1 = sub_1000(rcx);";
        let with = |register, from: i64| {
            let rows = json!([int("n", &[(register, from, 12 - from as u64)])]);
            given(copied, rows, &[(line, &[0])])
        };
        assert_eq!(with("eax", 5), one("v1", "n"));
        assert_eq!(with("ecx", 7), []);
        // call f; lea ecx,[rax+3]; call f; ret
        let made = b"\xe8\xfb\xff\xff\xff\x8d\x48\x03\xe8\xf3\xff\xff\xff\xc3";
        let rows = json!([int("n", &[("ecx", 8, 5)])]);
        let line = "uint32_t v1 = sub_1000(rcx) + 3;";
        assert_eq!(given(made, rows, &[(line, &[0, 5])]), []);
    }

    #[test]
    fn a_number_each_reader_adds_to_may_be_part_of_the_variable() {
        // mov ebx,[rcx]; lea ecx,[rdi+3]; add ecx,ebx; call f; ...; call f; ret
        let with = |second: &[u8]| {
            let first = b"\x8b\x19\x8d\x4f\x03\x01\xd9\xe8\xf4\xff\xff\xff";
            let code = [first, second, b"\xe8\xea\xff\xff\xff\xc3"].concat();
            let line = "uint32_t v1 = *(uint32_t*)rcx;";
            given(&code, json!([int("n", &[("ebx", 2, 21)])]), &[(line, &[0])])
        };
        // lea ecx,[rdi+5]; add ecx,ebx
        assert_eq!(with(b"\x8d\x4f\x05\x01\xd9"), []);
        // mov ecx,ebx; nop
        assert_eq!(with(b"\x89\xd9\x0f\x1f\x00"), one("v1", "n"));
    }

    #[test]
    fn an_assignment_that_went_into_an_equal_one_counts() {
        // Two definitions, and one of the two lines was a copy.
        let names = Names {
            named: vec![Named {
                was: "v1".into(),
                name: "n".into(),
                writes: 2,
            }],
            own: ["n".into()].into(),
            types: BTreeMap::new(),
        };
        let shown = |joined: &[(&str, usize)]| {
            let mut lines = vec!["v1 = 0;".to_owned(), "g(v1);".to_owned()];
            let joined = (joined.iter())
                .map(|&(name, count)| (name.to_owned(), count))
                .collect();
            rename(&mut lines, &names, &joined);
            lines.join(" ")
        };
        assert_eq!(shown(&[("v1", 1)]), "n = 0; g(n);");
        assert_eq!(shown(&[]), "v1 = 0; g(v1);");
        assert_eq!(shown(&[("v2", 1)]), "v1 = 0; g(v1);");
    }

    #[test]
    fn a_step_the_text_adds_where_it_is_read_takes_the_name() {
        let text = "int v1 = f(a);\ng(v1);\ng(v1 + 3);";
        assert_eq!(shown(text, &[("v1", "n", 1)], &["n"]), text);
        // `n + 1` beside `n++` is the next one.
        assert_eq!(
            shown("v1 = 0;\ng(v1 + 1);\nv1 += 1;", &[("v1", "n", 2)], &["n"]),
            "n = 0;\ng(n + 1);\nn += 1;"
        );
    }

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
            types: BTreeMap::new(),
        };
        let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
        let rows = rename(&mut lines, &names, &BTreeMap::new());
        assert_eq!(rows.is_empty(), lines.join("\n") == text);
        lines.join("\n")
    }

    /// The parentheses of a function's type in the arguments of a template.
    #[test]
    fn a_template_of_a_function_type_declares_too() {
        for ty in [
            "struct Map<int,bool (__cdecl*)(int const &),Pool<int> > *",
            "struct Box<bool (*)(int)>::Node *",
        ] {
            assert_eq!(
                shown(
                    &format!("    {ty}v1 = f(a);\n    g(v1);"),
                    &[("v1", "map", 1)],
                    &["map"]
                ),
                format!("    {ty}map = f(a);\n    g(map);")
            );
        }
        // Stores through the variable, which is given a value once.
        for store in [
            "if (a<b(c)> *v1 = 0",
            "h(a < b, *v1 = 0);",
            "a < (*v1 = 0);",
        ] {
            assert!(!declares(&store[..store.find("v1").unwrap()]), "{store}");
        }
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

    /// Members, labels, macros and strings of the old name, and a member of
    /// the new one.
    #[test]
    fn only_the_variable_changes_its_name() {
        let text = "\
// partial: 1 of 2
struct s_1000_1 {
    uint32_t v1;
    uint32_t sum;
    uint32_t v11[4];
    struct s_1000_1 *v2;
};
int f(struct s_1000_1 *p) {
    int VAR = p->v1;
    if (VAR > 3) goto v1;
    p->sum = MAX_v1(VAR, 2);
    log(\"v1 %d\", VAR);
    VAR = p->v2->v1 + p->v11[1];
v1:
    return VAR + p->sum;
}";
        let with = |name: &str| text.replace("VAR", name);
        assert_eq!(
            shown(&with("v1"), &[("v1", "sum", 2)], &["sum"]),
            with("sum")
        );
        // The qualifiers and members of the names of C++.
        for of in [
            "lib::v1::len(VAR);",
            "VAR = v1::len(VAR) + T::v1(VAR);",
            "VAR = a ? ::v1(VAR) : ::v1::f(VAR);",
            "extern int lib::v1::total;",
            "struct lib::v1::Box *b = f(VAR);",
            "p->T::v1(VAR);",
            "Box<v1>::get(VAR);",
            "Box<v1::T, 3> *b = f<int, v1 *>(VAR);",
            "Fn<int (*)(v1), Box<v1> >::call(p->Box<v1>::at, VAR);",
            "T::`v1::f'::`2'::count = VAR;",
            "T::<unnamed-type-v1>::f(VAR);",
            r"lib::\u{3c}unnamed\u{2d}type\u{2d}v1\u{3e}::f(&g, VAR);",
            r"v1\u{3e}(VAR);",
            "f<(v1)3>(VAR);",
            "v1::~v1(p, VAR);",
            "p->~v1(VAR);",
            "T::operator v1(VAR);",
            "T::operator<(VAR, VAR); T::operator<<(VAR, 2); T::operator<=>(VAR, 1);",
            "T::operator<<v1::A>(VAR, 1); T::operator<<<v1>(VAR); T::operator->(VAR);",
            "f((struct v1 *)VAR, (enum v1)2, (class v1 *)p);",
            "f(?v1@lib@@YAXXZ, _v1@8, v1@8, VAR);",
            "f(VAR /* v1 */, p /* &v1 */); // virtual: lib::v1::f, VAR",
            "f(VAR /* rdx=VAR?, r8=(uint64_t)VAR */, \"v1::f(v1)\", 'v1'); /*~ VAR */",
            "if (VAR < 3 && 4 > VAR) f(1 << VAR, VAR >> 2, VAR <= 3, ~VAR);",
            "VAR = VAR ? VAR : ~VAR;",
        ] {
            let text = format!("    int VAR = 3;\n    {of}");
            let with = |name: &str| text.replace("VAR", name);
            let written = 1 + usize::from(of.starts_with("VAR = "));
            assert_eq!(
                shown(&with("v1"), &[("v1", "sum", written)], &["sum"]),
                with("sum")
            );
        }
        // A name no variable has stays where it is.
        let of = with("v3");
        let names = [("v1", "sum", 0), ("v2", "low", 0), ("v11", "all", 0)];
        assert_eq!(shown(&of, &names, &["sum", "low", "all"]), of);
        // The function called through a variable is the variable's.
        assert_eq!(
            shown("    v1 = f(a);\n    v1(a);", &[("v1", "sum", 1)], &["sum"]),
            "    sum = f(a);\n    sum(a);"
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
            "    v2 = &v1->count;",
            "    f(&v1->next->count);",
            "    ((struct T *)v1)->count++;",
            "    // v1 += 1;",
            "    v2 = 3 /* v1 += 1; */;",
        ] {
            assert_eq!(writes(&[line.to_owned()], "v1"), 0, "{line}");
        }
    }
}
