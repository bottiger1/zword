//! What an x86-64 ELF landing pad's routine starts with, in the terms of
//! its function's text.
//!
//! The unwinder enters a landing pad in its function's frame: the stack
//! pointer and the registers the System V AMD64 convention preserves hold
//! what they held at the call that raised the exception (Itanium C++ ABI,
//! "Exception Handling", phase 2; the frame's unwind rules restore them).
//! A pad's routine is decompiled on its own (`pe_catch`), so without more
//! it shows those registers by name (`rbx`, `rbp - 0x48`).
//!
//! The function's build records, at each call an exception table
//! protects, what those registers hold (`CallSite::preserved`). After the
//! function's text is made, each recorded value is described as the text
//! shows it ([`Held`]):
//!
//! - the entry stack pointer plus a constant: a place in the frame, which
//!   the text prints relative to `rsp`;
//! - a constant;
//! - a parameter the header lists, or a variable the text assigns once and
//!   on every way to the call, declared as a 64-bit integer or a pointer,
//!   plus a constant. A pointer is read as the integer `(uint64_t)name`,
//!   since C scales what it adds to a pointer.
//!
//! Anything else (a variable assigned on several paths, or only on some of
//! the ways to the call, a value the text does not name, a name of a
//! narrower type) is not described, and the pad keeps the register's name.
//! The values of the calls whose exceptions go to one pad are joined
//! register by register: a register is described only when every such call
//! is recorded and all agree.
//!
//! The pad's routine is then built with its entry values replaced
//! ([`apply`]): its stack pointer becomes the function's entry stack
//! pointer minus the depth at those calls, less the stack-argument bytes
//! the unwinder pops there ([`at_pad`]), so that its frame accesses read
//! as the function's (`rsp - 0x58`, `local_58`); a register holding a
//! place in the frame becomes that place, and one holding a named value
//! prints that name. The routine lists no register parameters: the
//! unwinder defines only the preserved registers, `rax` (the exception
//! object) and `rdx` (the type selector); a pad has no caller.
//!
//! A routine's own protected calls (a try inside a handler) are recorded
//! the same way, in the terms its entry gave it ([`observed_in`]), and so
//! is what it leaves where it goes on in code shown once as a routine of
//! its own ([`exits`]): such a routine starts with what all the routines
//! that go on in it agree on. A preserved register a routine never names
//! holds its entry value throughout.
//!
//! A name the text declares a pointer to an unsigned integer type
//! (`uint64_t *`) is given to the routine as such a pointer, so that it
//! reads through it as the text does (`p[2]`, `p + 4 /* 0x20 bytes */`);
//! where it adds bytes to it or reads it as an integer, it converts it.
//!
//! An argument register is not preserved, so what a routine sets in it
//! has no name in the function's text. When every routine that goes on in
//! a shared one wrote it, the shared routine's calls that read it are
//! given that value as an argument they were set ([`Held::Written`]), not
//! the register's value at an entry that has no caller.
//!
//! A name the routine also prints for one of its own entry registers would
//! be read as one variable: the pipeline renders such a routine again
//! without that name (`clashes`).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::ir::BinaryOp;
use crate::ssa::Variable;

use super::SourceLine;
use super::dom::Ancestry;
use super::emit::{Node, Stmt, Tree, VarIx};
use super::hir::{
    ArgLoc, BlockId, Class, Const128, Function, Op, RetLoc, Terminator, Value, ValueId, VarId,
};
use super::origin::{Basis, EMPTY_ORIGIN};
use super::pipeline::Emitted;
use super::tokens::TokenKind;

/// What a preserved register holds at a protected call, as the function's
/// text shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Held {
    /// The entry stack pointer plus this.
    Frame(i64),
    /// This 64-bit constant, and `Value::address` of it.
    Const(u64, u8),
    /// A parameter or variable of the text, plus this. `converted`: the
    /// text declares it a pointer, which the pad reads as the integer
    /// `(uint64_t)name`, since C scales what it adds to a pointer.
    Named {
        name: String,
        offset: i64,
        converted: bool,
        /// The width of the elements of a pointer the text declares to an
        /// unsigned integer type (`uint64_t *`): the routine reads it as
        /// such a pointer, as the function's text does.
        pointee: Option<u16>,
    },
    /// An argument register the code before wrote, with a value the
    /// function's text does not name: a call that reads it is given what
    /// was set for it, not the register's value at some entry.
    Written,
}

/// The System V AMD64 integer argument registers, which a routine's code
/// may set for a call made where it goes on.
const ARGUMENT_REGISTERS: [&str; 6] = ["rdi", "rsi", "rdx", "rcx", "r8", "r9"];

/// What a pad's routine starts with: each register described, by name,
/// and the number after which the text numbers its own variables.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Entry {
    pub registers: Vec<(String, Held)>,
    pub var_number_base: u32,
}

impl Entry {
    /// The names this entry gives values.
    pub fn names(&self) -> BTreeSet<String> {
        self.registers
            .iter()
            .filter_map(|(_, held)| match held {
                Held::Named { name, .. } => Some(name.clone()),
                _ => None,
            })
            .collect()
    }

    /// This entry without the names in `names`.
    pub fn without(&self, names: &BTreeSet<String>) -> Self {
        Self {
            registers: self
                .registers
                .iter()
                .filter(
                    |(_, held)| !matches!(held, Held::Named { name, .. } if names.contains(name)),
                )
                .cloned()
                .collect(),
            var_number_base: self.var_number_base,
        }
    }
}

/// The text of a function, as the descriptions need it.
pub(crate) struct Text<'a> {
    pub function: &'a Function,
    pub tree: &'a Tree,
    pub var_numbers: &'a [u32],
    pub var_types: &'a [Option<String>],
    pub params_shown: &'a [(VarId, String, String)],
    places: Vec<Option<(BlockId, usize)>>,
    dominators: Ancestry,
    order: Order,
}

/// Where the statements stand, counted in the order of the text.
#[derive(Default)]
struct Order {
    count: usize,
    /// Of each variable, what writes it.
    writes: HashMap<VarIx, Vec<usize>>,
    /// Of each value that is a statement of its own, the statement.
    runs: HashMap<ValueId, Vec<usize>>,
}

impl Order {
    fn read(&mut self, tree: &Tree, nodes: &[Node]) {
        for node in nodes {
            self.count += 1;
            if let Node::Stmt(statement) = node {
                let written = match statement {
                    Stmt::Assign { var, .. } | Stmt::Copy { var, .. } => vec![*var],
                    Stmt::Move { dst, .. } => vec![*dst],
                    Stmt::Effect { binds, .. } => {
                        binds.iter().filter_map(|&bind| tree.var(bind)).collect()
                    }
                    _ => Vec::new(),
                };
                for var in written {
                    self.writes.entry(var).or_default().push(self.count);
                }
                if let Stmt::Assign { value, .. } | Stmt::Effect { value, .. } = statement {
                    self.runs.entry(*value).or_default().push(self.count);
                }
            }
            for list in super::block_order::lists(node) {
                self.read(tree, list);
            }
        }
    }

    /// Whether each copy of `call` in the text stands behind a write of
    /// `var`, with no other copy of the call in between when `near`.
    fn written_before(&self, var: VarIx, call: ValueId, near: bool) -> bool {
        let (Some(writes), Some(calls)) = (self.writes.get(&var), self.runs.get(&call)) else {
            return false;
        };
        let mut from = 0;
        calls.iter().all(|&call| {
            let set = writes.iter().any(|&at| from < at && at < call);
            if near {
                from = call;
            }
            set
        })
    }
}

/// Where `function` computes each value: its block, and the position there.
fn places(function: &Function) -> Vec<Option<(BlockId, usize)>> {
    let mut places = vec![None; function.values.len()];
    for (index, block) in function.blocks.iter().enumerate() {
        for (position, &id) in block.phis.iter().chain(&block.body).enumerate() {
            if let Some(place) = places.get_mut(id as usize) {
                *place = Some((index as BlockId, position));
            }
        }
    }
    places
}

/// Whether C reads a name declared with `ty` as a 64-bit integer, to which
/// a constant adds bytes.
fn integer64(ty: &str) -> bool {
    matches!(ty, "uint64_t" | "int64_t" | "size_t")
}

/// Whether a name declared with `ty` holds a whole 64-bit register: a
/// 64-bit integer, or a pointer (`Some(true)`, read through a conversion).
fn whole(ty: &str) -> Option<bool> {
    if integer64(ty) {
        Some(false)
    } else {
        ty.ends_with('*').then_some(true)
    }
}

/// The width of the elements of a pointer declared with `ty` to an
/// unsigned integer type of 8 to 64 bits (`uint64_t *`), which `p[k]`
/// reads with exactly the type of the routine's own `*(uint64_t*)(...)`.
fn pointee(ty: &str) -> Option<u16> {
    let element = ty.strip_suffix('*')?.trim_end();
    ["uint8_t", "uint16_t", "uint32_t", "uint64_t"]
        .iter()
        .position(|name| *name == element)
        .map(|index| 8 << index)
}

impl<'a> Text<'a> {
    pub fn new(function: &'a Function, emitted: &'a Emitted) -> Self {
        let mut order = Order::default();
        order.read(&emitted.tree, &emitted.tree.nodes);
        Self {
            function,
            tree: &emitted.tree,
            var_numbers: &emitted.var_numbers,
            var_types: &emitted.var_types,
            params_shown: &emitted.params_shown,
            places: places(function),
            dominators: Ancestry::new(function.blocks.iter().map(|block| block.idom).collect()),
            order,
        }
    }

    /// The register an HIR variable is, by name.
    fn root(&self, var: VarId) -> Option<&str> {
        match &self.function.vars.get(usize::from(var))?.variable {
            Variable::Register { root } => Some(root),
            _ => None,
        }
    }

    /// The highest number the text gives a variable.
    pub fn last_var_number(&self) -> u32 {
        self.var_numbers.iter().copied().max().unwrap_or(0)
    }

    /// How the text shows `id`, when it shows it in a way a pad entered from
    /// `call` can name.
    fn describe(&self, id: ValueId, call: ValueId, depth: usize) -> Option<Held> {
        let value = self.function.values.get(id as usize)?;
        if value.class != Class::Int || value.bits != 64 {
            return None;
        }
        match &value.op {
            Op::LiveIn(var) => {
                if self.root(*var) == Some("rsp") {
                    return Some(Held::Frame(0));
                }
                let (_, name, ty) = self
                    .params_shown
                    .iter()
                    .find(|(param, _, _)| param == var)?;
                whole(ty).map(|converted| Held::Named {
                    name: name.clone(),
                    offset: 0,
                    converted,
                    pointee: pointee(ty),
                })
            }
            Op::Const(constant) => Some(Held::Const(constant.get() as u64, value.address)),
            Op::Bin(op @ (BinaryOp::Add | BinaryOp::Subtract), a, b) if depth < 4 => {
                let constant = |id: ValueId| match &self.function.values.get(id as usize)?.op {
                    Op::Const(constant) => Some(constant.get() as u64 as i64),
                    _ => None,
                };
                let (base, step) = match (constant(*a), constant(*b)) {
                    (_, Some(step)) => (*a, step),
                    (Some(step), None) if *op == BinaryOp::Add => (*b, step),
                    _ => return self.variable(id, call),
                };
                let step = if *op == BinaryOp::Subtract {
                    step.wrapping_neg()
                } else {
                    step
                };
                match self.describe(base, call, depth + 1) {
                    Some(Held::Frame(offset)) => Some(Held::Frame(offset.wrapping_add(step))),
                    Some(Held::Named {
                        name,
                        offset,
                        converted,
                        pointee,
                    }) => Some(Held::Named {
                        name,
                        offset: offset.wrapping_add(step),
                        converted,
                        pointee,
                    }),
                    _ => self.variable(id, call),
                }
            }
            _ => self.variable(id, call),
        }
    }

    /// The variable the text assigns `id` to, when it is assigned once, on
    /// every way to `call`, and declared as a 64-bit integer or a pointer.
    fn variable(&self, id: ValueId, call: ValueId) -> Option<Held> {
        let var = self.tree.var(id)?;
        let info = self.tree.vars.get(var as usize)?;
        let number = *self.var_numbers.get(var as usize)?;
        let declared = self.var_types.get(var as usize)?.as_deref()?;
        if info.web || number == 0 || !self.set_before(id, var, call) {
            return None;
        }
        whole(declared).map(|converted| Held::Named {
            pointee: pointee(declared),
            name: format!("v{number}"),
            offset: 0,
            converted,
        })
    }

    /// Whether the text computes `id` on every way to `call`, before it. A
    /// recorded value is no operand of the call, so a pass that computes a
    /// value closer to its readers (`loop_steps`), or writes it to `var` only
    /// when what it is made from is overwritten, does not count the call as
    /// one of them.
    fn set_before(&self, id: ValueId, var: VarIx, call: ValueId) -> bool {
        let place = |id: ValueId| self.places.get(id as usize).copied().flatten();
        let (Some(set), Some(at)) = (place(id), place(call)) else {
            return false;
        };
        if set.0 == at.0 {
            return set.1 < at.1 && self.order.written_before(var, call, true);
        }
        // A call that is part of a later statement has no place of its own.
        self.dominators.is_ancestor(set.0, at.0)
            && (!self.order.runs.contains_key(&call) || self.order.written_before(var, call, false))
    }

    /// What each protected call recorded, described: by call instruction
    /// address, each register by name. A call whose registers no value
    /// describes is listed with none.
    pub fn observed(&self) -> BTreeMap<u64, Vec<(String, Held)>> {
        let mut observed = BTreeMap::new();
        for (id, value) in self.function.values.iter().enumerate() {
            let Op::Call(site) = &value.op else {
                continue;
            };
            if site.preserved.is_empty() {
                continue;
            }
            let [instruction] = self.function.origins.members(value.origin) else {
                continue;
            };
            let Some(insn) = self.function.insns.get(*instruction as usize) else {
                continue;
            };
            let mut held = Vec::new();
            for arg in site.preserved.iter() {
                let super::hir::ArgLoc::Register(var) = arg.loc;
                let Some(root) = self.root(var) else {
                    continue;
                };
                // A preserved register that still holds its own entry value
                // is what the pad's register is as well.
                if matches!(self.function.values.get(arg.value as usize),
                    Some(Value { op: Op::LiveIn(same), .. }) if *same == var && root != "rsp")
                {
                    continue;
                }
                if let Some(description) = self.describe(arg.value, id as ValueId, 0) {
                    held.push((root.to_owned(), description));
                }
            }
            observed.insert(insn.address, held);
        }
        observed
    }
}

/// What `held`, recorded at a protected call, is where the unwinder enters
/// a landing pad from that call: the stack pointer the call leaves plus the
/// stack-argument bytes its unwind row states there (`bytes`,
/// `DW_CFA_GNU_args_size`). The stack pointer is not described when the
/// row leaves them unknown.
pub(crate) fn at_pad(held: &mut Vec<(String, Held)>, bytes: Option<u64>) {
    held.retain_mut(|(root, value)| {
        if root != "rsp" {
            return true;
        }
        match (bytes, value) {
            (Some(0), _) => true,
            (Some(bytes), Held::Frame(depth)) => {
                *depth = depth.wrapping_add(bytes as i64);
                true
            }
            _ => false,
        }
    });
}

/// What the calls `sites` (call instruction addresses) recorded, joined
/// register by register: a register every site describes alike. `None`
/// when some site recorded nothing or nothing is joined.
pub(crate) fn join(
    observed: &BTreeMap<u64, Vec<(String, Held)>>,
    sites: &[u64],
) -> Option<Vec<(String, Held)>> {
    let (first, rest) = sites.split_first()?;
    let mut joined = observed.get(first)?.clone();
    for site in rest {
        let held = observed.get(site)?;
        joined.retain(|entry| held.contains(entry));
    }
    (!joined.is_empty()).then_some(joined)
}

/// The variable of `function` that is the register `root`.
fn register(function: &Function, root: &str) -> Option<VarId> {
    function
        .vars
        .iter()
        .position(|var| matches!(&var.variable, Variable::Register { root: name } if name == root))
        .map(|index| index as VarId)
}

/// The entry value of `var`, when the function reads it.
fn live_in(function: &Function, var: VarId) -> Option<ValueId> {
    function
        .values
        .iter()
        .position(|value| matches!(value.op, Op::LiveIn(same) if same == var))
        .map(|index| index as ValueId)
}

fn push(function: &mut Function, op: Op, positioned: bool) -> ValueId {
    let id = function.values.len() as ValueId;
    function.values.push(Value {
        op,
        bits: 64,
        class: Class::Int,
        origin: EMPTY_ORIGIN,
        basis: Basis::Assumed,
        uses: 0,
        tainted: false,
        address: 0,
        for_effect: false,
        rule: None,
    });
    if positioned && let Some(entry) = function.blocks.first_mut() {
        entry.body.insert(0, id);
    }
    id
}

fn plus(function: &mut Function, base: ValueId, offset: i64) -> ValueId {
    if offset == 0 {
        return base;
    }
    let constant = push(
        function,
        Op::Const(Const128::new(u128::from(offset as u64))),
        false,
    );
    push(function, Op::Bin(BinaryOp::Add, base, constant), true)
}

/// What [`apply`] built a routine to start with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Started {
    /// Whether its stack pointer has its place in the function's frame.
    placed: bool,
    registers: Vec<(String, Held)>,
    /// Whether its own code names the stack pointer, which holds its entry
    /// value throughout where it does not.
    names_sp: bool,
}

/// Build `function`, a landing pad's routine just constructed, as starting
/// in `entry`. Returns whether anything changed.
pub(crate) fn apply(function: &mut Function, entry: &Entry) -> bool {
    let held = |root: &str| {
        entry
            .registers
            .iter()
            .find(|(name, _)| name == root)
            .map(|(_, held)| held)
    };
    // A routine that calls nothing and reaches the frame through `rbp` may
    // not name the stack pointer.
    let named_sp = register(function, "rsp");
    let sp = named_sp.unwrap_or_else(|| {
        function.vars.push(super::hir::Var {
            variable: Variable::Register {
                root: "rsp".to_owned(),
            },
            bits: 64,
            class: Class::Int,
        });
        (function.vars.len() - 1) as VarId
    });
    // Without the depth at the calls the routine's stack pointer is not
    // placed in the frame, and neither is anything held relative to it.
    let depth = match held("rsp") {
        Some(Held::Frame(depth)) => Some(*depth),
        _ => None,
    };
    let count = function.values.len();
    let mut replaced: BTreeMap<ValueId, ValueId> = BTreeMap::new();
    // The function's entry stack pointer: the routine's own entry value,
    // which from here on stands for it.
    let mut entry_sp = live_in(function, sp);
    if let Some(depth) = depth
        && let Some(own) = entry_sp
    {
        let at_call = plus(function, own, depth);
        if at_call != own {
            replaced.insert(own, at_call);
        }
    }
    let mut base = 0u32;
    for (root, held) in &entry.registers {
        if root == "rsp" {
            continue;
        }
        let Some(var) = register(function, root) else {
            continue;
        };
        let Some(own) = live_in(function, var).filter(|&own| (own as usize) < count) else {
            continue;
        };
        if *held == Held::Written {
            // The calls that read the register read what was set for them.
            for value in function.values.iter_mut().take(count) {
                if let Op::Call(site) = &mut value.op {
                    for arg in &mut site.args {
                        if arg.loc == ArgLoc::Register(var) && arg.value == own {
                            arg.written = true;
                        }
                    }
                }
            }
            continue;
        }
        let replacement = match held {
            Held::Frame(offset) => {
                if depth.is_none() {
                    continue;
                }
                let sp_value = match entry_sp {
                    Some(value) => value,
                    None => {
                        let value = push(function, Op::LiveIn(sp), false);
                        entry_sp = Some(value);
                        value
                    }
                };
                plus(function, sp_value, *offset)
            }
            Held::Const(constant, address) => {
                let id = push(
                    function,
                    Op::Const(Const128::new(u128::from(*constant))),
                    false,
                );
                function.values[id as usize].address = *address;
                id
            }
            Held::Written => continue,
            Held::Named {
                name,
                offset,
                converted,
                pointee,
            } => {
                let synthetic = function.vars.len() as VarId;
                function.vars.push(super::hir::Var {
                    variable: Variable::Register {
                        root: format!("@{name}"),
                    },
                    bits: 64,
                    class: Class::Int,
                });
                function
                    .entry_names
                    .push((synthetic, name.clone(), *converted, *pointee));
                if name.starts_with('v') {
                    base = entry.var_number_base;
                }
                let leaf = push(function, Op::LiveIn(synthetic), false);
                plus(function, leaf, *offset)
            }
        };
        replaced.insert(own, replacement);
    }
    if replaced.is_empty() {
        if named_sp.is_none() {
            function.vars.pop();
        }
        return false;
    }
    function.entry_held = Some(Started {
        placed: placed(Some(entry)),
        registers: entry.registers.clone(),
        names_sp: named_sp.is_some(),
    });
    function.var_number_base = function.var_number_base.max(base);
    let map = |id: ValueId| replaced.get(&id).copied().unwrap_or(id);
    for value in function.values.iter_mut().take(count) {
        value.op.map_operands(map);
    }
    for block in &mut function.blocks {
        block.term.map_operands(map);
    }
    function.recount();
    true
}

/// What `function`, a routine built with `entry` ([`apply`]), leaves in
/// the registers where it goes on in another routine of its function: by
/// that routine's start, each register its exits all leave described
/// alike. Its values are described in its function's terms only through
/// what `entry` gave it: a name, the function's entry stack pointer (when
/// `entry` placed the routine's), a constant, plus a constant.
pub(crate) fn exits(
    function: &Function,
    entry: Option<&Entry>,
) -> BTreeMap<u64, Vec<(String, Held)>> {
    let placed = placed(entry);
    let mut exits: BTreeMap<u64, Vec<(String, Held)>> = BTreeMap::new();
    for block in &function.blocks {
        let Terminator::Unrecovered {
            target: Some(target),
            targets,
            values,
        } = &block.term
        else {
            continue;
        };
        if !targets.is_empty()
            || !function
                .routine_exits
                .iter()
                .any(|(start, _)| start == target)
        {
            continue;
        }
        let held: Vec<(String, Held)> = values
            .iter()
            .filter_map(|&(loc, value)| {
                let (RetLoc::Preserved(var) | RetLoc::Live(var) | RetLoc::Integer(var)) = loc
                else {
                    return None;
                };
                let Variable::Register { root } = &function.vars.get(usize::from(var))?.variable
                else {
                    return None;
                };
                let held = left(function, value, placed, 0)
                    .or_else(|| written(function, entry, root, var, value))?;
                Some((root.clone(), held))
            })
            .chain(untouched(function, entry))
            .collect();
        match exits.get_mut(target) {
            Some(joined) => joined.retain(|entry| held.contains(entry)),
            None => {
                exits.insert(*target, held);
            }
        }
    }
    exits
}

/// Whether `value`, which a routine built with [`apply`] leaves in the
/// register `root` at an exit, is what the routine started with there, as
/// its function's text shows it: the register is then not handed over.
pub(crate) fn keeps_entry(function: &Function, root: &str, value: ValueId) -> bool {
    let Some(started) = &function.entry_held else {
        return false;
    };
    started.registers.iter().any(|(name, held)| {
        name == root
            && *held != Held::Written
            && left(function, value, started.placed, 0).as_ref() == Some(held)
    })
}

/// What `function`, a routine built with `entry` ([`apply`]), recorded at
/// its protected calls, described as [`exits`] describes what it leaves:
/// by call instruction address.
pub(crate) fn observed_in(
    function: &Function,
    entry: Option<&Entry>,
) -> BTreeMap<u64, Vec<(String, Held)>> {
    let placed = placed(entry);
    let mut observed = BTreeMap::new();
    for value in &function.values {
        let Op::Call(site) = &value.op else {
            continue;
        };
        if site.preserved.is_empty() {
            continue;
        }
        let [instruction] = function.origins.members(value.origin) else {
            continue;
        };
        let Some(insn) = function.insns.get(*instruction as usize) else {
            continue;
        };
        let held = site
            .preserved
            .iter()
            .filter_map(|arg| {
                let super::hir::ArgLoc::Register(var) = arg.loc;
                let Variable::Register { root } = &function.vars.get(usize::from(var))?.variable
                else {
                    return None;
                };
                Some((root.clone(), left(function, arg.value, placed, 0)?))
            })
            .chain(untouched(function, entry))
            .collect();
        observed.insert(insn.address, held);
    }
    observed
}

/// What `entry` gives the registers `function` never names, which hold
/// it throughout: the stack pointer and those a call preserves (no
/// instruction of the routine, and no callee, changes them).
fn untouched(function: &Function, entry: Option<&Entry>) -> Vec<(String, Held)> {
    let Some(entry) = entry else {
        return Vec::new();
    };
    let names = |root: &str| {
        register(function, root).is_some()
            && (root != "rsp" || (function.entry_held.as_ref()).is_none_or(|one| one.names_sp))
    };
    entry
        .registers
        .iter()
        .filter(|(root, held)| {
            (super::ssa_build::OBSERVED_PRESERVED.contains(&root.as_str())
                || *held == Held::Written)
                && !names(root)
        })
        .cloned()
        .collect()
}

/// An argument register a routine leaves `value` in at an exit, when the
/// routine wrote it, or left it as written by the code before
/// (`Held::Written` in `entry`).
fn written(
    function: &Function,
    entry: Option<&Entry>,
    root: &str,
    var: VarId,
    value: ValueId,
) -> Option<Held> {
    if !ARGUMENT_REGISTERS.contains(&root) {
        return None;
    }
    match &function.values.get(value as usize)?.op {
        Op::Unknown { .. } => None,
        Op::LiveIn(same) if *same == var => entry
            .is_some_and(|entry| {
                entry
                    .registers
                    .iter()
                    .any(|(name, held)| name == root && *held == Held::Written)
            })
            .then_some(Held::Written),
        _ => Some(Held::Written),
    }
}

/// Whether `entry` places a routine's stack pointer in its function's
/// frame.
pub(crate) fn placed(entry: Option<&Entry>) -> bool {
    entry.is_some_and(|entry| {
        entry
            .registers
            .iter()
            .any(|(root, held)| root == "rsp" && matches!(held, Held::Frame(_)))
    })
}

/// How the function's text shows `id`, a value of a routine built with
/// what [`apply`] gave it.
fn left(function: &Function, id: ValueId, placed: bool, depth: usize) -> Option<Held> {
    let value = function.values.get(id as usize)?;
    if value.class != Class::Int || value.bits != 64 {
        return None;
    }
    match &value.op {
        Op::LiveIn(var) => {
            if let Some((_, name, converted, pointee)) =
                function.entry_names.iter().find(|(named, ..)| named == var)
            {
                return Some(Held::Named {
                    name: name.clone(),
                    offset: 0,
                    converted: *converted,
                    pointee: *pointee,
                });
            }
            let placed_sp = placed
                && matches!(&function.vars.get(usize::from(*var))?.variable,
                    Variable::Register { root } if root == "rsp");
            placed_sp.then_some(Held::Frame(0))
        }
        Op::Const(constant) => Some(Held::Const(constant.get() as u64, value.address)),
        Op::Bin(op @ (BinaryOp::Add | BinaryOp::Subtract), a, b) if depth < 4 => {
            let step = match &function.values.get(*b as usize)?.op {
                Op::Const(constant) => constant.get() as u64 as i64,
                _ => return None,
            };
            let step = if *op == BinaryOp::Subtract {
                step.wrapping_neg()
            } else {
                step
            };
            Some(match left(function, *a, placed, depth + 1)? {
                Held::Frame(offset) => Held::Frame(offset.wrapping_add(step)),
                Held::Const(constant, address) => {
                    Held::Const(constant.wrapping_add(step as u64), address)
                }
                Held::Named {
                    name,
                    offset,
                    converted,
                    pointee,
                } => Held::Named {
                    name,
                    offset: offset.wrapping_add(step),
                    converted,
                    pointee,
                },
                Held::Written => return None,
            })
        }
        _ => None,
    }
}

/// What the routines that go on in one routine leave it, joined register
/// by register; `None` when one of them is not described.
pub(crate) fn join_exits(left: &[Option<&Vec<(String, Held)>>]) -> Option<Vec<(String, Held)>> {
    let (first, rest) = left.split_first()?;
    let mut joined = (*first)?.clone();
    for held in rest {
        let held = (*held)?;
        joined.retain(|entry| held.contains(entry));
    }
    (!joined.is_empty()).then_some(joined)
}

/// The note that says how a routine of an x86-64 ELF function, built with
/// `entry`, shows the registers and frame it starts with.
pub(crate) fn note(entry: Option<&Entry>) -> String {
    let registers = if entry.is_some_and(|entry| {
        entry
            .registers
            .iter()
            .any(|(root, held)| root != "rsp" && *held != Held::Written)
    }) {
        "registers it reads before writing hold what the code before it left: shown as the text above shows that value where all such code agrees, else by the register's name"
    } else {
        "registers it reads before writing hold what the code before it left, shown by their names"
    };
    let frame = if placed(entry) {
        "rsp is this function's entry stack pointer, as above"
    } else {
        "frame slots are read through the registers that address the frame"
    };
    format!("// inferred: {registers}; {frame}")
}

/// The names of `entry` that the lines of a routine built with it also
/// print for one of the routine's own values: a token of another kind
/// spelled alike.
pub(crate) fn clashes(lines: &[SourceLine], entry: &Entry) -> BTreeSet<String> {
    let names = entry.names();
    let mut clashes = BTreeSet::new();
    for line in lines {
        for token in &line.tokens {
            let start = token.start as usize;
            let Some(text) = line.text.get(start..start + usize::from(token.len)) else {
                continue;
            };
            if matches!(
                token.kind,
                TokenKind::Param | TokenKind::Local | TokenKind::String
            ) {
                continue;
            }
            // `&table` and `(uint64_t)start` are one token.
            clashes.extend(
                text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .filter(|word| names.contains(*word))
                    .map(str::to_owned),
            );
        }
    }
    clashes
}

#[cfg(test)]
#[path = "pad_entry_tests.rs"]
mod tests;
