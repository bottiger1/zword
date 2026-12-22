//! Parameter spills to the Microsoft x64 home space.
//!
//! The caller of a Microsoft x64 function allocates 32 bytes above the
//! return address, one 8-byte slot for each register parameter (RCX, RDX,
//! R8 and R9 at entry RSP plus 8, 0x10, 0x18 and 0x20), which the callee
//! may use for any purpose (Microsoft Learn, "x64 calling convention",
//! "Parameter passing" and "Stack allocation"). Compilers spill a register
//! parameter to its own slot and read it back later. Such a slot holds the
//! parameter's entry value wherever it is read, so the text prints the
//! parameter there and leaves the spill out, as it leaves out the saves of
//! preserved registers.
//!
//! A slot qualifies when every store that touches its bytes is a 64-bit
//! store of the entry value of the slot's own register at the slot, every
//! load that touches it is a 64-bit load at the slot that a store reaches
//! on every path, no address in the home space at or below the slot,
//! nor the one just past it, is used as a value (a callee given one could
//! reach the slot), no stack
//! address is computed with an index (`[rsp + rcx*4 + 16]`
//! reads an array or union kept there), and the function has no instruction
//! whose effects are not modeled. Like a hidden save, this rests on no
//! access through another pointer reaching the slot.

use std::collections::{HashMap, HashSet};

use super::calls::entry_stack_offset;
use super::hir::{Function, Op, ValueId, VarId};
use crate::ir::CallConvention;
use crate::ssa::Variable;

/// The register parameters of the Microsoft x64 convention, by home slot.
const HOME_REGISTERS: [&str; 4] = ["rcx", "rdx", "r8", "r9"];

/// The spills of register parameters to their home slots.
#[derive(Debug, Default, Clone)]
pub struct Homes {
    /// Each load of a qualifying slot, with the entry value it reads.
    pub loads: HashMap<ValueId, ValueId>,
    /// The spills, which the text leaves out.
    pub stores: Vec<ValueId>,
    /// The registers spilled, in slot order.
    pub registers: Vec<String>,
}

/// The home-slot spills of `function`, whose entry stack pointer is `sp`.
/// Call only for the Microsoft x64 convention.
pub fn parameter_homes(function: &Function, sp: VarId) -> Homes {
    let mut homes = Homes::default();
    if function
        .values
        .iter()
        .any(|value| matches!(value.op, Op::SlotAddr(_) | Op::OpaqueEffect { .. }))
    {
        return homes;
    }
    let (accesses, let_go) = frame_uses(function, sp);
    for (slot, root) in HOME_REGISTERS.iter().enumerate() {
        let start = 8 + 8 * slot as i64;
        let end = start + 8;
        // A callee handed an address at or below the slot (up to the
        // return address) could reach it, and so could one handed the
        // address just past it, as the end of the range `&a .. &a + 1`.
        if let_go.iter().any(|&offset| (0..=end).contains(&offset)) {
            continue;
        }
        let touching: Vec<&(i64, i64, ValueId, bool)> = accesses
            .iter()
            .filter(|&&(offset, bytes, ..)| offset < end && start < offset.saturating_add(bytes))
            .collect();
        let mut entry: Option<ValueId> = None;
        let mut ok = !touching.is_empty();
        for &&(offset, bytes, id, store) in &touching {
            if offset != start || bytes != 8 {
                ok = false;
                break;
            }
            if store {
                let Op::Store { v, .. } = function.value(id).op else {
                    ok = false;
                    break;
                };
                let own = matches!(function.value(v).op, Op::LiveIn(var)
                    if is_register(function, var, root))
                    && function.value(v).bits == 64;
                if !own || entry.is_some_and(|known| known != v) {
                    ok = false;
                    break;
                }
                entry = Some(v);
            }
        }
        let Some(entry) = entry.filter(|_| ok) else {
            continue;
        };
        let stores: Vec<ValueId> = touching
            .iter()
            .filter(|access| access.3)
            .map(|access| access.2)
            .collect();
        let loads: Vec<ValueId> = touching
            .iter()
            .filter(|access| !access.3)
            .map(|access| access.2)
            .collect();
        if !stored_before_every_load(function, &stores, &loads) {
            continue;
        }
        for load in loads {
            homes.loads.insert(load, entry);
        }
        homes.stores.extend(stores);
        homes.registers.push((*root).to_owned());
    }
    homes
}

/// The spills of a Microsoft x64 variadic function's variable arguments
/// to the home space for `va_start`.
#[derive(Debug, Default, Clone)]
pub struct VariadicSpills {
    /// The spills, which the text leaves out.
    pub stores: Vec<ValueId>,
    /// The registers spilled, in slot order.
    pub registers: Vec<String>,
    /// The evidence: the function steps the va_start pointer as va_arg
    /// does (true), or else spills registers past the first that nothing
    /// else uses (false).
    pub stepped: bool,
}

/// The home-slot spills of `function` (Microsoft x64, entry stack pointer
/// `sp`) that only hand its variable arguments to `va_start`. Exactly one
/// home address is used as a value (stored, passed to a call, handed on
/// at an exit), RDX's or R8's slot; that slot and every one above it hold
/// only a 64-bit spill of their own register's entry value; nothing loads
/// any of them at a fixed offset, so every later access goes through the
/// pointer; the register just below the first, the last named parameter,
/// is read from the register itself; and there is evidence of a va_list:
/// the function steps the pointer as va_arg does, or the registers above
/// the first are used by nothing but their spills. Those registers are
/// what a caller passes or not; the spills are no evidence of a parameter.
///
/// A fixed function compiles to none of this: an optimising build spills
/// a parameter only to take its address (`&c` and `&d` escape both) or
/// read it back, and an MSVC /Od build spills every parameter and reads
/// the named ones from their slots, not from the registers.
pub fn variadic_spills(
    function: &Function,
    sp: VarId,
    may_read: &mut dyn FnMut(&super::hir::CallSite, CallAt, &str) -> bool,
) -> VariadicSpills {
    const HOME: i64 = 8;
    const SLOT: i64 = 8;
    let end = HOME + SLOT * HOME_REGISTERS.len() as i64;
    // Offsets from the entry stack pointer, through any chain of
    // adjustments (a prologue's `sub rsp` included).
    let offsets = super::callee_reads::entry_offsets(function, usize::from(sp));
    let offset_of = |id: ValueId| offsets.get(id as usize).copied().flatten();
    // The home addresses used as a value: an operand of anything but a
    // load's or store's address or an offset computed from it (a call's
    // operands included, whether or not its arguments are known yet), or
    // handed on at an exit.
    let mut let_go: Vec<i64> = Vec::new();
    let mut escape = |id: ValueId| {
        if let Some(offset) = offset_of(id).filter(|offset| (HOME..end).contains(offset)) {
            let_go.push(offset);
        }
    };
    for (id, value) in function.values.iter().enumerate() {
        match &value.op {
            Op::Load { .. } => {}
            Op::Store { v, .. } => escape(*v),
            Op::Bin(..) | Op::Phi { .. } if offset_of(id as ValueId).is_some() => {}
            op => op.for_each_operand(&mut escape),
        }
    }
    for block in &function.blocks {
        block.term.for_each_operand(&mut escape);
    }
    // Exactly one home address is let go of: the va_list's start. A fixed
    // function handing on `&c` and `&d` lets go of two.
    let_go.sort_unstable();
    let_go.dedup();
    let [first] = let_go[..] else {
        return VariadicSpills::default();
    };
    if !matches!(first, 0x10 | 0x18) {
        return VariadicSpills::default();
    }
    // The evidence of a va_list: the function walks the pointer as va_arg
    // does (kept in a frame variable or carried around a loop, stepped by
    // whole slots), or, checked below, the slots above the first hold
    // spills nothing else uses. An optimising compiler spills a fixed
    // parameter only to take its address or read it back, and /Od reads
    // the named one from its slot; so a dead spill above the escaped slot
    // is what a compiler emits only for va_start.
    let stepped = walks_va_list(function, &offsets, first);
    // The last named parameter is read from its register: its entry value
    // has a use besides a store of it to its own home slot.
    let named = HOME_REGISTERS[((first - HOME) / SLOT) as usize - 1];
    let named_slot = first - SLOT;
    let spill_of = |store: &Op, id: ValueId, slot: i64| {
        matches!(*store, Op::Store { addr, v, mem_in }
            if v == id && addr != id && mem_in != id && offset_of(addr) == Some(slot))
    };
    let read_by_value = function.values.iter().enumerate().any(|(id, value)| {
        let id = id as ValueId;
        if !matches!(value.op, Op::LiveIn(var) if is_register(function, var, named)) {
            return false;
        }
        let mut used = false;
        for value in &function.values {
            if !spill_of(&value.op, id, named_slot) {
                value.op.for_each_operand(|operand| used |= operand == id);
            }
        }
        for block in &function.blocks {
            block.term.for_each_operand(|operand| used |= operand == id);
        }
        used
    });
    if !read_by_value {
        return VariadicSpills::default();
    }
    // Nothing reads the area at a fixed offset.
    let loads_area = function.values.iter().any(|value| {
        matches!(value.op, Op::Load { addr, .. }
        if offset_of(addr).is_some_and(|offset| {
            offset < end && first < offset + i64::from(value.bits.div_ceil(8))
        }))
    });
    if loads_area {
        return VariadicSpills::default();
    }
    let mut spills = VariadicSpills::default();
    let mut slot = first;
    while slot < end {
        let root = HOME_REGISTERS[((slot - HOME) / SLOT) as usize];
        let mut stores: Vec<ValueId> = Vec::new();
        for (id, value) in function.values.iter().enumerate() {
            let Op::Store { addr, v, .. } = value.op else {
                continue;
            };
            let Some(offset) = offset_of(addr) else {
                continue;
            };
            let bytes = i64::from(function.value(v).bits.div_ceil(8));
            if offset < slot + SLOT && slot < offset + bytes {
                // One spill of the slot's own register, whole.
                let own = offset == slot
                    && function.value(v).bits == 64
                    && matches!(function.value(v).op, Op::LiveIn(var) if is_register(function, var, root));
                if !own {
                    return VariadicSpills::default();
                }
                stores.push(id as ValueId);
            }
        }
        if stores.is_empty() {
            return VariadicSpills::default();
        }
        spills.stores.extend(stores);
        spills.registers.push(root.to_owned());
        slot += SLOT;
    }
    spills.stepped = stepped;
    if !stepped {
        // Every register above the first is used only by its spill.
        let dead = spills.registers.iter().skip(1).all(|root| {
            function.values.iter().enumerate().all(|(entry, value)| {
                !matches!(value.op, Op::LiveIn(var) if is_register(function, var, root))
                    || !computed_with(function, entry as ValueId, &spills.stores, may_read)
            })
        });
        if !dead || spills.registers.len() < 2 {
            return VariadicSpills::default();
        }
    }
    spills
}

/// Where a call stands: the value of a call, or the block a tail call
/// ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CallAt {
    Value(ValueId),
    Block(super::hir::BlockId),
}

/// Whether `function` uses value `id` anywhere but in the stores
/// `except`: an operand of an operation, a store, a call's target or stack
/// argument, a branch or an exit's target, or a call's (or tail call's)
/// candidate argument register that `may_read` says the callee may read
/// (an unknown or indirect callee may). The registers standing at a
/// return or an unrecovered exit are no use.
/// Whether the call at `at` may read `root`, from the calls `calls`
/// recovered: a callee through a pointer may, and so does one of the
/// image that reads it or has no answer ([`super::calls::CallTable::callee_reads`]),
/// as `callee_reads` reckons for the callers.
pub fn call_may_read(
    calls: &super::calls::CallTable,
    site: &super::hir::CallSite,
    at: CallAt,
    root: &str,
) -> bool {
    if matches!(site.target, super::hir::Target::Indirect { .. }) {
        return true;
    }
    let registers = super::calls::argument_registers(CallConvention::MicrosoftX64);
    let Some(bit) = registers.iter().position(|name| *name == root) else {
        return false;
    };
    calls
        .callee_reads(at)
        .is_none_or(|reads| reads & 1 << bit != 0)
}

pub fn computed_with(
    function: &Function,
    id: ValueId,
    except: &[ValueId],
    may_read: &mut dyn FnMut(&super::hir::CallSite, CallAt, &str) -> bool,
) -> bool {
    let mut used = false;
    let mut site_uses = |site: &super::hir::CallSite, at: CallAt, used: &mut bool| {
        if let super::hir::Target::Indirect { value } = site.target {
            *used |= value == id;
        }
        *used |= site.stack.contains(&id);
        for arg in &site.args {
            let super::hir::ArgLoc::Register(var) = arg.loc;
            if arg.value != id {
                continue;
            }
            let root = match function.vars.get(usize::from(var)).map(|var| &var.variable) {
                Some(Variable::Register { root }) => root.as_str(),
                _ => "",
            };
            *used |= may_read(site, at, root);
        }
    };
    for (index, value) in function.values.iter().enumerate() {
        if except.contains(&(index as ValueId)) {
            continue;
        }
        match &value.op {
            Op::Call(site) => site_uses(site, CallAt::Value(index as ValueId), &mut used),
            op => op.for_each_operand(|operand| used |= operand == id),
        }
    }
    for (index, block) in function.blocks.iter().enumerate() {
        match &block.term {
            super::hir::Terminator::Return { target, .. } => used |= *target == Some(id),
            super::hir::Terminator::TailCall { site, .. } => {
                site_uses(site, CallAt::Block(index as super::hir::BlockId), &mut used)
            }
            super::hir::Terminator::IndirectJump { target, .. } => used |= *target == id,
            super::hir::Terminator::Unrecovered { .. } => {}
            term => term.for_each_operand(|operand| used |= operand == id),
        }
    }
    used
}

/// Whether `function` steps a pointer that starts at entry offset `start`
/// by a whole number of 8-byte slots after keeping it in a frame variable
/// or carrying it through a join: `ap += 8` of va_arg. `offsets` holds the
/// entry offset of each value that has one.
fn walks_va_list(function: &Function, offsets: &[Option<i64>], start: i64) -> bool {
    /// Passes over the values; a cursor stored and loaded back, or joined,
    /// spreads one step a pass.
    const MAX_PASSES: usize = 8;
    let offset_of = |id: ValueId| offsets.get(id as usize).copied().flatten();
    let mut cursor: Vec<bool> = (0..function.values.len())
        .map(|id| {
            offset_of(id as ValueId) == Some(start)
                && !matches!(function.values[id].op, Op::LiveIn(_))
        })
        .collect();
    let mut cells: Vec<i64> = Vec::new();
    for _ in 0..MAX_PASSES {
        let mut changed = false;
        for (id, value) in function.values.iter().enumerate() {
            let now = match &value.op {
                Op::Store { addr, v, .. } => {
                    if cursor[*v as usize]
                        && let Some(cell) = offset_of(*addr)
                        && !cells.contains(&cell)
                    {
                        cells.push(cell);
                        changed = true;
                    }
                    false
                }
                Op::Load { addr, .. } => offset_of(*addr).is_some_and(|cell| cells.contains(&cell)),
                Op::Phi { .. } => {
                    let mut any = false;
                    value.op.for_each_operand(|operand| {
                        any |= cursor.get(operand as usize).copied().unwrap_or(false);
                    });
                    any
                }
                Op::Bin(crate::ir::BinaryOp::Add, a, b) => {
                    (step(function, *b).is_some() && cursor[*a as usize])
                        || (step(function, *a).is_some() && cursor[*b as usize])
                }
                _ => false,
            };
            if now && !cursor[id] {
                cursor[id] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    // A step of a cursor whose offset is not known: one that went through
    // memory or a join, not `&c + 8` computed from the stack pointer.
    function.values.iter().enumerate().any(|(id, value)| {
        offset_of(id as ValueId).is_none()
            && matches!(value.op, Op::Bin(crate::ir::BinaryOp::Add, a, b)
                if (step(function, b).is_some() && cursor[a as usize])
                    || (step(function, a).is_some() && cursor[b as usize]))
    })
}

/// A positive constant that is a whole number of 8-byte slots.
fn step(function: &Function, id: ValueId) -> Option<u128> {
    match function.value(id).op {
        Op::Const(constant) => {
            let value = constant.get() as u64 as i64;
            (value > 0 && value % 8 == 0).then_some(constant.get())
        }
        _ => None,
    }
}

/// An access of the frame: its offset from the entry stack pointer, its
/// bytes, the load or store, and whether it is a store.
type Access = (i64, i64, ValueId, bool);

/// The accesses of `function` at constant offsets from the entry stack
/// pointer, and the offsets of the frame addresses it uses as a value:
/// stored, passed to a call, or anything else but the address of an access
/// or a constant step (the rule of `calls::Frame`).
fn frame_uses(function: &Function, sp: VarId) -> (Vec<Access>, Vec<i64>) {
    let mut accesses: Vec<Access> = Vec::new();
    let mut let_go: Vec<i64> = Vec::new();
    let ids = function
        .blocks
        .iter()
        .flat_map(|block| block.phis.iter().chain(&block.body).copied());
    for id in ids {
        let value = function.value(id);
        match value.op {
            Op::Load { addr, .. } => {
                if let Some(offset) = entry_stack_offset(function, addr, sp) {
                    accesses.push((offset, i64::from(value.bits.div_ceil(8)), id, false));
                }
            }
            Op::Store { addr, v, .. } => {
                if let Some(offset) = entry_stack_offset(function, addr, sp) {
                    let bits = function.value(v).bits;
                    accesses.push((offset, i64::from(bits.div_ceil(8)), id, true));
                }
            }
            _ => {}
        }
        let mut escape = |operand: ValueId| {
            if let Some(offset) = entry_stack_offset(function, operand, sp)
                && !matches!(function.value(operand).op, Op::LiveIn(_))
            {
                let_go.push(offset);
            }
        };
        match &value.op {
            Op::Load { .. } => {}
            Op::Store { v, .. } => escape(*v),
            Op::Call(site) => {
                for arg in &site.args {
                    let super::hir::ArgLoc::Register(var) = arg.loc;
                    if var != sp {
                        escape(arg.value);
                    }
                }
            }
            Op::Bin(crate::ir::BinaryOp::Add | crate::ir::BinaryOp::Subtract, a, b)
                if matches!(function.value(*b).op, Op::Const(_))
                    || matches!(function.value(*a).op, Op::Const(_)) => {}
            op => op.for_each_operand(escape),
        }
    }
    if indexed_above(function, sp) {
        let_go.push(0);
    }
    (accesses, let_go)
}

/// Whether `function` uses an address that is the entry stack pointer plus
/// an index, with a constant or without: it may be any byte of the home
/// space and the stack arguments. The constant says nothing about which: an
/// index may be negative, and `((char *)&a)[a - 10]` takes 10 off the
/// slot's offset.
/// A sum below another sum is no use of its own.
fn indexed_above(function: &Function, sp: VarId) -> bool {
    let sum = |op: &Op| {
        matches!(
            op,
            Op::Bin(crate::ir::BinaryOp::Add | crate::ir::BinaryOp::Subtract, ..)
        )
    };
    let on_stack = stack_sums(function, sp);
    let mut found = false;
    let mut check = |id: ValueId| {
        found = found || (on_stack.contains(&id) && indexed_offset(function, id, sp).is_some());
    };
    for block in &function.blocks {
        for &id in block.phis.iter().chain(&block.body) {
            match &function.value(id).op {
                op if sum(op) => {}
                Op::Call(site) => {
                    for arg in &site.args {
                        check(arg.value);
                    }
                    site.stack.iter().copied().for_each(&mut check);
                }
                op => op.for_each_operand(&mut check),
            }
        }
        block.term.for_each_operand(&mut check);
    }
    found
}

/// The sums and differences the entry stack pointer is a term of.
fn stack_sums(function: &Function, sp: VarId) -> HashSet<ValueId> {
    let mut readers: HashMap<ValueId, Vec<ValueId>> = HashMap::new();
    let mut work = Vec::new();
    for (id, value) in (0..).zip(&function.values) {
        match value.op {
            Op::LiveIn(var) if var == sp => work.push(id),
            Op::Bin(crate::ir::BinaryOp::Add | crate::ir::BinaryOp::Subtract, a, b) => {
                readers.entry(a).or_default().push(id);
                readers.entry(b).or_default().push(id);
            }
            _ => {}
        }
    }
    let mut sums = HashSet::new();
    while let Some(id) = work.pop() {
        if sums.insert(id)
            && let Some(readers) = readers.get(&id)
        {
            work.extend(readers);
        }
    }
    sums
}

/// The constant part of `id`, a sum of the entry stack pointer, constants
/// and at least one value that is not known. Zero for a sum too long to
/// follow; None for anything else.
fn indexed_offset(function: &Function, id: ValueId, sp: VarId) -> Option<i64> {
    const MAX_TERMS: usize = 64;
    let mut work = vec![(id, false)];
    let (mut constant, mut index, mut base) = (0i64, false, false);
    let mut terms = 0;
    while let Some((term, negative)) = work.pop() {
        terms += 1;
        if terms > MAX_TERMS {
            return Some(0);
        }
        match function.value(term).op {
            Op::LiveIn(var) if var == sp && !negative => base = true,
            Op::Const(value) => {
                let value = value.get() as u64 as i64;
                constant = constant.wrapping_add(if negative {
                    value.wrapping_neg()
                } else {
                    value
                });
            }
            Op::Bin(crate::ir::BinaryOp::Add, a, b) => work.extend([(a, negative), (b, negative)]),
            Op::Bin(crate::ir::BinaryOp::Subtract, a, b) => {
                work.extend([(a, negative), (b, !negative)])
            }
            _ => index = true,
        }
    }
    (base && index).then_some(constant)
}

/// A stack parameter the header declares whose slot the text reads and
/// writes as the parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackParam {
    /// Bytes above the entry stack pointer.
    pub offset: i64,
    /// The header's name (`stack_28`).
    pub name: String,
    /// The width it is declared with: that of its stores, or of its widest
    /// load when nothing stores it.
    pub bits: u16,
}

/// The loads and stores of incoming stack-argument slots that print as the
/// parameters the header declares.
#[derive(Debug, Default, Clone)]
pub struct StackParams {
    pub params: Vec<StackParam>,
    /// Each load or store of such a slot, with its parameter.
    pub accesses: HashMap<ValueId, usize>,
}

impl StackParams {
    /// The parameter a load or store `id` reads or writes, if any.
    pub fn access(&self, id: ValueId) -> Option<&StackParam> {
        self.params.get(*self.accesses.get(&id)?)
    }

    /// The parameter declared at `offset`, if it is read as one.
    pub fn at(&self, offset: i64) -> Option<&StackParam> {
        self.params.iter().find(|param| param.offset == offset)
    }
}

/// The incoming stack-argument slots of `function` (entry stack pointer
/// `sp`) that read and write as the parameters `declared` (offset and
/// name) of the header, on x86-64, where a slot is 8 bytes.
///
/// A parameter in a slot is the slot's memory under another name: every
/// load of it reads the last store to it, or the caller's value before
/// any. That holds for the slot's bytes as a variable when every access
/// touching them is a load or store of 1, 2, 4 or 8 bytes at its start,
/// every store is of one width and no load is wider (a load then reads the
/// low bits of what the variable holds; the bytes above the widest access
/// are never read), no frame address from the return address up to the
/// slot's end, that one included, is used as a value (a callee given one
/// could reach the slot, from its end as `&a + 1`; a `va_start` in the home space is such a use), the function has
/// no instruction whose effects on memory are not modeled, and, if the
/// slot is stored, no tail call (whose callee takes its stack arguments
/// from the same slots, so the store may be the callee's argument rather
/// than an assignment to the parameter). Like the
/// names of locals, it rests on no access through another pointer
/// reaching the slot.
pub fn stack_parameters(function: &Function, sp: VarId, declared: &[(i64, String)]) -> StackParams {
    let mut found = StackParams::default();
    if declared.is_empty()
        || function.values.iter().any(|value| {
            matches!(
                value.op,
                Op::SlotAddr(_) | Op::OpaqueEffect { memory: true, .. }
            )
        })
    {
        return found;
    }
    let (accesses, let_go) = frame_uses(function, sp);
    let tail_calls = function
        .blocks
        .iter()
        .any(|block| matches!(block.term, super::hir::Terminator::TailCall { .. }));
    for (offset, name) in declared {
        let (start, end) = (*offset, *offset + 8);
        if let_go.iter().any(|&other| (0..=end).contains(&other)) {
            continue;
        }
        let touching: Vec<&Access> = accesses
            .iter()
            .filter(|&&(at, bytes, ..)| at < end && start < at.saturating_add(bytes))
            .collect();
        if touching.is_empty()
            || touching
                .iter()
                .any(|&&(at, bytes, ..)| at != start || !matches!(bytes, 1 | 2 | 4 | 8))
        {
            continue;
        }
        let mut stores = touching
            .iter()
            .filter(|access| access.3)
            .map(|access| access.1);
        let widest = touching.iter().map(|access| access.1).max().unwrap_or(8);
        let bytes = match stores.next() {
            // A store before a tail call may be the callee's argument.
            Some(_) if tail_calls => continue,
            Some(first) if stores.all(|other| other == first) && first == widest => first,
            Some(_) => continue,
            None => widest,
        };
        let index = found.params.len();
        found.params.push(StackParam {
            offset: start,
            name: name.clone(),
            bits: (bytes * 8) as u16,
        });
        for access in touching {
            found.accesses.insert(access.2, index);
        }
    }
    found
}

fn is_register(function: &Function, var: VarId, root: &str) -> bool {
    matches!(
        function.vars.get(usize::from(var)).map(|var| &var.variable),
        Some(Variable::Register { root: name }) if name == root
    )
}

/// Whether every path from the entry to each of `loads` passes one of
/// `stores` first.
fn stored_before_every_load(function: &Function, stores: &[ValueId], loads: &[ValueId]) -> bool {
    if loads.is_empty() {
        return true;
    }
    let blocks = &function.blocks;
    // Whether a store is behind on every path into each block's end.
    let mut out: Vec<Option<bool>> = vec![None; blocks.len()];
    let mut bad = false;
    for round in 0..=blocks.len() + 1 {
        let mut changed = false;
        for (index, block) in blocks.iter().enumerate() {
            let mut current = if index == 0 {
                false
            } else {
                let mut meet: Option<bool> = None;
                for &pred in &block.preds {
                    if let Some(Some(stored)) = out.get(pred as usize) {
                        meet = Some(meet.unwrap_or(true) && *stored);
                    }
                }
                match meet {
                    Some(meet) => meet,
                    None => continue,
                }
            };
            for &id in &block.body {
                if stores.contains(&id) {
                    current = true;
                } else if loads.contains(&id) && !current && round > 0 {
                    bad = true;
                }
            }
            if out[index] != Some(current) {
                out[index] = Some(current);
                changed = true;
            }
        }
        if !changed && round > 0 {
            break;
        }
    }
    // A load in a block never reached from the entry is not checked.
    !bad && !loads.iter().any(|&load| {
        blocks
            .iter()
            .enumerate()
            .any(|(index, block)| block.body.contains(&load) && out[index].is_none())
    })
}
