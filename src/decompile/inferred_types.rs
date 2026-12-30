//! Types inferred from use (semantic profiles with
//! `PassSet::INFERRED_TYPES`, the twin at id offset 0x2000000 over the
//! readable-text layer; docs/pseudocode-semantics.md "Inferred types").
//!
//! The analysis half of the layer: which variables and parameters the text
//! can declare narrower than their width, as `bool`, or as a pointer,
//! without changing a value. The printing half is `emit_text_inferred.rs`.
//!
//! - **Narrow integers.** A variable (or parameter) whose every printed read
//!   is a cut to its low N bits or fewer (N of 8, 16 or 32, below its
//!   width) is declared `uintN_t`. C converts what is assigned to it modulo
//!   2^N, which keeps exactly the bits the reads take; a read of N bits is
//!   then the variable itself.
//! - **Booleans.** A variable every assignment of which is 0 or 1 (a
//!   comparison, a one-bit value, a constant 0 or 1, an unsigned extension
//!   or cut of one of those, a join of them), and which is read only by
//!   comparisons, cuts, unsigned extensions, stores and returns, is declared
//!   `bool`. C converts 0 and 1 to `bool` and back unchanged.
//! - **Signed 32-bit variables.** A 32-bit variable whose 32-bit reads are
//!   signed comparisons and sign extensions (at least one), equalities with
//!   a constant, 32-bit stores and cuts is declared `int32_t`; those reads
//!   take the same 32 bits without an `(int32_t)` cast.
//!   `signed_types.rs` declares more so, and parameters.
//! - **Pointers.** A 64-bit variable or header parameter joined and
//!   stepped with others into a group is declared `uintN_t *` for the N
//!   that saves the most casts, when that is more than it costs: an access
//!   of N bits at the pointer or a step of whole elements saves its cast
//!   (`*p`, `p[k]`); a step of whole elements is printed in elements (C
//!   scales it by the element's size, so every address is the same byte
//!   address); a read as an integer costs a cast (`(uint64_t)p`), as does
//!   an access at a step that is no whole number of elements and an
//!   assignment that is not a load of the pointer (`*(uintN_t **)address`),
//!   a step or join of the group, or 0. A call argument and an equality
//!   with 0 take the pointer as it is.
//!
//! - **Frame slots and globals** (`Pass::named_memory`): a frame slot
//!   accessed at one offset and width, stored before every load, in a frame
//!   whose addresses are only accessed, stepped or let go of as whole
//!   objects, is `local_<offset>`; a constant address no symbol names,
//!   accessed at one width, is `extern uintN_t g_<address>`.
//!
//! Every type the layer gives is inferred; the reply's `library_types`
//! metadata lists each with its evidence (`inferred_from_use`). A variable
//! that a library type already types keeps its type.

use std::collections::HashMap;

use super::calls::CallTable;
use super::emit::{self, Node, Tree, VarIx};
use super::emit_text;
use super::hir::{Class, Function, Op, Pred, Target, Terminator, ValueId, VarId};
use crate::ir::BinaryOp;
pub use propagated::{PropagateInputs, STRING_TYPE, is_string_constant, string_choice};
pub use structs::{StructDef, StructField};

/// A declaration the layer infers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decl {
    /// `uintN_t`, narrower than the value.
    Uint(u16),
    /// `bool`, for a value that is only ever 0 or 1.
    Bool,
    /// `uintN_t *`: a pointer every access through which reads or writes N
    /// bits. The second number is its group: the variables, parameters and
    /// slots of one group point to elements of one type
    /// ([`Inferred::pointer_group`]).
    Pointer(u16, u16),
    /// `int32_t`: a 32-bit value read as a signed number.
    Int32,
    /// `int64_t`: a 64-bit value read as a signed number (the cast-types
    /// layer).
    Int64,
    /// `struct s_<entry>_<n> *`: a pointer to the structure of this index
    /// (`Inferred::structs`, the struct-types layer).
    Struct(u16),
    /// `const char *`: a variable given only strings and read only as a
    /// pointer (the propagated-types layer).
    String,
}

impl Decl {
    pub fn spelling(self) -> String {
        match self {
            Decl::Uint(bits) => format!("uint{bits}_t"),
            Decl::Bool => "bool".to_owned(),
            Decl::Pointer(bits, _) => format!("uint{bits}_t *"),
            Decl::Int32 => "int32_t".to_owned(),
            Decl::Int64 => "int64_t".to_owned(),
            // Spelled by `Inferred::spelling`, which knows the name.
            Decl::Struct(index) => format!("struct s_{index} *"),
            Decl::String => STRING_TYPE.to_owned(),
        }
    }

    /// What the reply's metadata says the type rests on.
    pub fn evidence(self) -> &'static str {
        match self {
            Decl::Uint(_) => "every read takes only these low bits",
            Decl::Bool => "every value given is 0 or 1",
            Decl::Pointer(..) => "every access through it is of this width",
            Decl::Int32 | Decl::Int64 => "its reads are signed comparisons and sign extensions",
            Decl::Struct(_) => "every access is a field at a constant offset",
            Decl::String => "every value given is a string and every read a pointer",
        }
    }
}

/// How far a pointer step goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// A constant number of elements (negative for a step back).
    Elements(i64),
    /// A byte pointer plus an integer value.
    Bytes(ValueId),
    /// A pointer plus an index scaled by exactly the size of its elements
    /// (the array-types layer): the value is the index, `p[i]`, `p + i`.
    Index(ValueId),
    /// The same scaled by this many elements, and as many more: a component
    /// of a row of floats, `p[i * 3 + 1]`.
    Row(ValueId, u64, i64),
}

/// What the layer infers for one function's tree.
#[derive(Debug, Clone, Default)]
pub struct Inferred {
    /// The inferred declaration of each variable of the tree, by index.
    pub vars: Vec<Option<Decl>>,
    /// The inferred declaration of each parameter, by its register.
    pub params: HashMap<VarId, Decl>,
    /// Arithmetic on a typed pointer, printed in its elements: the value,
    /// the pointer it steps from, and the step.
    pub steps: HashMap<ValueId, (ValueId, Step)>,
    /// Loads of the value of a typed pointer variable, with the width of
    /// the pointer's elements and its group (`*(uintN_t **)address`).
    pub pointer_loads: HashMap<ValueId, (u16, u16)>,
    /// The groups of typed pointers a slot or global joins: each group's
    /// parent in a forest ([`Self::pointer_group`]).
    group_parent: Vec<u16>,
    /// The groups with an access past the pointer itself: the first element
    /// is one of several (`p[0]`).
    stepped: std::collections::HashSet<u16>,
    /// The frame slots and globals the text names (`local_28`, `g_6b094`).
    pub named: Vec<Named>,
    /// The address values of their accesses, with the slot.
    pub named_at: HashMap<ValueId, usize>,
    /// The exact-casts layer: accesses of a frame slot reused at several
    /// widths, by address value and width, with the slot (`local_28_32`).
    pub split_at: HashMap<(ValueId, u16), usize>,
    /// Address values of slots passed to a call (`&local_20`).
    pub taken: std::collections::HashSet<ValueId>,
    /// Whether a frame object passed by address is declared as a byte
    /// array or a structure whose size only the frame layout bounds.
    pub layout_sized: bool,
    /// The struct-types layer: the accesses of frame objects declared as
    /// structures, by address value, with the object (`named`) and the
    /// field's offset in it.
    pub frame_fields: HashMap<ValueId, (usize, u64)>,
    /// Whether naming the frame rests on the assumption that a pointer the
    /// function indexes from a frame address (with an index proven never
    /// negative) stays below the register saves.
    pub arithmetic_assumed: bool,
    /// The structures the struct-types layer declares (`struct_types`).
    pub structs: Vec<StructDef>,
    /// The address values of their field accesses: the pointer the field
    /// is relative to, the structure and the field's offset.
    pub fields: HashMap<ValueId, (ValueId, usize, u64)>,
    /// The propagated-types layer: the declared types of named slots and
    /// globals that hold only strings or values of one library type, by
    /// slot.
    pub named_types: HashMap<usize, String>,
    /// The array-types layer: loads of a typed pointer's value from a
    /// named global only ever so loaded, which is declared that pointer
    /// (`extern uint16_t *g_6b094;`) and printed by its name.
    pub named_pointers: std::collections::HashSet<ValueId>,
    /// The width and group of the typed pointers those globals and the slots
    /// of `named_decls` hold, by slot.
    pub named_groups: HashMap<usize, (u16, u16)>,
    /// The array-types layer: arrays at fixed addresses no symbol names,
    /// each with the width of its elements (`extern uint64_t g_78bda0[];`).
    pub global_arrays: Vec<(u64, u16)>,
    /// The address values of their accesses: the array and the index
    /// (`g_78bda0[i]` for the 64 bits at `0x78bda0 + i * 8`).
    pub array_at: HashMap<ValueId, (usize, ValueId)>,
    /// The cast-types layer: named slots and globals that hold only one
    /// inferred pointer type, declared with it, by slot.
    pub named_decls: HashMap<usize, Decl>,
    /// The incoming stack-argument slots read and written as the
    /// parameters the header declares (`stack_28`).
    pub stack_params: super::home_space::StackParams,
}

impl Inferred {
    pub fn var(&self, var: VarIx) -> Option<Decl> {
        self.vars.get(var as usize).copied().flatten()
    }

    pub fn param(&self, var: VarId) -> Option<Decl> {
        self.params.get(&var).copied()
    }

    /// The named slot or global an access of `bits` at `address` reads or
    /// writes, with its index.
    pub fn named_access(&self, address: ValueId, bits: u16) -> Option<(usize, &Named)> {
        if let Some(&index) = self.split_at.get(&(address, bits)) {
            return Some((index, self.named.get(index)?));
        }
        let &index = self.named_at.get(&address)?;
        let named = self.named.get(index)?;
        (named.bits == bits).then_some((index, named))
    }

    /// The slot whose address `address` is, when it is passed to a call.
    pub fn taken_slot(&self, address: ValueId) -> Option<(usize, &Named)> {
        if !self.taken.contains(&address) {
            return None;
        }
        let &index = self.named_at.get(&address)?;
        Some((index, self.named.get(index)?))
    }

    /// The group that stands for `group` and every group a slot or global
    /// joins it with. Its pointers are declared alike.
    pub fn pointer_group(&self, mut group: u16) -> u16 {
        while let Some(&parent) = self.group_parent.get(usize::from(group))
            && parent != group
        {
            group = parent;
        }
        group
    }

    /// Whether the text reads or writes several elements of `group`.
    pub fn several(&self, group: u16) -> bool {
        self.stepped.contains(&group)
    }

    /// Declare the pointers of these groups alike.
    fn join_groups(&mut self, groups: &[u16]) {
        let Some((&first, rest)) = groups.split_first() else {
            return;
        };
        for &group in rest {
            let (a, b) = (self.pointer_group(first), self.pointer_group(group));
            if a != b
                && let Some(parent) = self.group_parent.get_mut(usize::from(a.max(b)))
            {
                *parent = a.min(b);
            }
        }
    }

    /// The pointer step `id` is, if any.
    pub fn step(&self, id: ValueId) -> Option<(ValueId, Step)> {
        self.steps.get(&id).copied()
    }

    /// The type a named slot or global is declared with.
    pub fn named_spelling(&self, index: usize) -> String {
        match self.named_types.get(&index) {
            Some(ty) => ty.clone(),
            None => self.named[index].spelling(),
        }
    }
}

/// Who reads a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum User {
    Value(ValueId),
    /// A terminator (by its block), a switch, a register set for a call
    /// (`u32::MAX`), or anything else that prints the value as it is.
    Whole(u32),
    /// A call that passes the value as an argument.
    Argument,
}

/// Steps of the 0-or-1 search per variable.
const MAX_BOOL_STEPS: usize = 64;

struct Pass<'a> {
    function: &'a Function,
    tree: &'a Tree,
    users: HashMap<ValueId, Vec<User>>,
    /// The readers the text prints: `users` without the operands the HIR
    /// keeps for state the text does not show (a call's or a return's
    /// stack pointer and preserved registers).
    printed: HashMap<ValueId, Vec<User>>,
    /// The exact-casts layer: a narrow declaration reads only the readers
    /// the text prints.
    exact: bool,
    /// The array-types layer: a step by an index scaled by the element
    /// size is a whole number of elements.
    arrays: bool,
    /// The cast-types layer: a signed variable may also be compared for
    /// equality with another value of its width.
    casts: bool,
}

/// A variable or a parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Owner {
    Var(VarIx),
    Param(VarId),
}

/// What one variable or parameter says about its pointer type.
#[derive(Debug, Default, Clone)]
struct Evidence {
    /// Its accesses at the pointer itself: their widths (bits).
    accesses: Vec<(u16, Stepped)>,
    /// Steps printed in place, with the widths of the accesses at them.
    steps: Vec<(Stepped, Vec<u16>)>,
    /// Reads printed as an integer, with a cast, if it is typed.
    casts: usize,
    /// A use or assignment the text could not print typed.
    refused: bool,
    /// An access moves a number an SSE operation takes or gives.
    lane: bool,
    /// Casts that count only where the group is no array of lanes: steps by
    /// rows, integer arithmetic then, and reads the text does not print.
    lane_free: usize,
    /// An assignment gives it 0.
    zero: bool,
    /// It holds something else than 0 and steps from it: a parameter, or an
    /// assignment of any other value.
    given: bool,
}

/// Infer the declarations of `tree`. `typed(var)` says whether a library
/// type already types a variable; `typed_param(register)` whether a
/// register's entry value cannot take a type: a library type types it, or
/// the header does not declare it as a parameter (any other entry value is
/// the register `include/zword.h` declares, whatever the text says).
pub fn infer(
    function: &Function,
    calls: &CallTable,
    tree: &Tree,
    typed: impl Fn(VarIx) -> bool,
    typed_param: impl Fn(VarId) -> bool,
    pointers: bool,
    frame: Option<FrameInputs<'_>>,
    exact: bool,
    structs: Option<u64>,
    propagate: Option<PropagateInputs<'_>>,
    arrays: bool,
    casts: bool,
) -> Inferred {
    let mut pass = Pass {
        function,
        tree,
        users: HashMap::new(),
        printed: HashMap::new(),
        exact,
        arrays,
        casts,
    };
    pass.index(calls);
    let mut members: Vec<Vec<ValueId>> = vec![Vec::new(); tree.vars.len()];
    for (id, _) in function.values.iter().enumerate() {
        if let Some(var) = tree.var(id as ValueId)
            && let Some(slot) = members.get_mut(var as usize)
        {
            slot.push(id as ValueId);
        }
    }
    let mut vars: Vec<Option<Decl>> = members
        .iter()
        .enumerate()
        .map(|(var, values)| {
            let info = tree.vars[var];
            if info.class != Class::Int || values.is_empty() || typed(var as VarIx) {
                return None;
            }
            if info.bits > 1 && pass.boolean(var as VarIx, values) {
                return Some(Decl::Bool);
            }
            pass.narrow(info.bits, values, Some(var as VarIx))
                .map(Decl::Uint)
        })
        .collect();
    // Signed 32-bit variables, among the 32-bit ones.
    for (var, values) in members.iter().enumerate() {
        let info = tree.vars[var];
        let width = match vars[var] {
            Some(Decl::Uint(32)) => 32,
            None if info.class == Class::Int && info.bits == 32 && !typed(var as VarIx) => 32,
            _ => continue,
        };
        if width == 32 && !values.is_empty() && pass.signed(var as VarIx, values, 32) {
            vars[var] = Some(Decl::Int32);
        }
    }
    // The cast-types layer: signed 64-bit variables, among the 64-bit ones
    // no rule above typed, by the same rule.
    if casts {
        for (var, values) in members.iter().enumerate() {
            let info = tree.vars[var];
            if vars[var].is_none()
                && info.class == Class::Int
                && info.bits == 64
                && !typed(var as VarIx)
                && !values.is_empty()
                && pass.signed(var as VarIx, values, 64)
            {
                vars[var] = Some(Decl::Int64);
            }
        }
    }
    let mut entry: Vec<(VarId, Vec<ValueId>)> = Vec::new();
    for (id, value) in function.values.iter().enumerate() {
        if let Op::LiveIn(var) = value.op
            && value.class == Class::Int
        {
            match entry.iter_mut().find(|(register, _)| *register == var) {
                Some((_, values)) => values.push(id as ValueId),
                None => entry.push((var, vec![id as ValueId])),
            }
        }
    }
    let mut inferred = Inferred::default();
    let mut low: Vec<VarId> = Vec::new();
    for (var, values) in &entry {
        if typed_param(*var) {
            continue;
        }
        let bits = function.value(values[0]).bits;
        if values.iter().any(|&id| function.value(id).bits != bits) {
            continue;
        }
        if let Some(width) = pass.narrow(bits, values, None) {
            inferred.params.insert(*var, Decl::Uint(width));
        } else if bits == 64
            && function.low_params.contains(var)
            && values.iter().all(|&id| pass.reads_low(id))
        {
            inferred.params.insert(*var, Decl::Uint(32));
            low.push(*var);
        }
    }
    // The cast-types layer: more signed 32-bit variables, and parameters.
    if casts {
        let mut nodes: Vec<(Owner, Vec<ValueId>)> = Vec::new();
        for (var, values) in members.iter().enumerate() {
            let info = tree.vars[var];
            let word = match vars[var] {
                Some(Decl::Uint(32) | Decl::Int32) => true,
                None => info.bits == 32,
                _ => false,
            };
            if word && info.class == Class::Int && !values.is_empty() && !typed(var as VarIx) {
                nodes.push((Owner::Var(var as VarIx), values.clone()));
            }
        }
        for (register, values) in &entry {
            // One narrow by its demand alone is read whole: no reader says a
            // sign, and it takes none from the variables it is copied to.
            if inferred.params.get(register) == Some(&Decl::Uint(32)) && !low.contains(register) {
                nodes.push((Owner::Param(*register), values.clone()));
            }
        }
        let owners = pass.signed_owners(&nodes);
        for owner in owners {
            match owner {
                Owner::Var(var) => vars[var as usize] = Some(Decl::Int32),
                Owner::Param(register) => {
                    inferred.params.insert(register, Decl::Int32);
                }
            }
        }
    }
    // Pointers, among the variables and parameters no rule above typed.
    let mut nodes: Vec<(Owner, Vec<ValueId>)> = Vec::new();
    for (var, values) in members.into_iter().enumerate() {
        let info = tree.vars[var];
        if info.class == Class::Int
            && info.bits == 64
            && vars[var].is_none()
            && !values.is_empty()
            && !typed(var as VarIx)
        {
            nodes.push((Owner::Var(var as VarIx), values));
        }
    }
    for (register, values) in entry {
        if !inferred.params.contains_key(&register)
            && !typed_param(register)
            && values.iter().all(|&id| function.value(id).bits == 64)
        {
            nodes.push((Owner::Param(register), values));
        }
    }
    if !pointers {
        nodes.clear();
    }
    // Pointers to structures (struct-types layer), before the pointer rule,
    // which then skips them. `structs` is the function's entry address,
    // which names them.
    if let Some(entry) = structs {
        for search in [Search::Plain, Search::Mixed] {
            if search == Search::Mixed && !casts {
                continue;
            }
            let typed = pass.structs(&nodes, entry, search, &mut inferred);
            for &(owner, index) in &typed {
                let decl = Decl::Struct(index as u16);
                match owner {
                    Owner::Var(var) => vars[var as usize] = Some(decl),
                    Owner::Param(register) => {
                        inferred.params.insert(register, decl);
                    }
                }
            }
            nodes.retain(|(owner, _)| !typed.iter().any(|(typed, _)| typed == owner));
        }
    }
    for (owner, bits, group) in pass.pointers(calls, &nodes, &mut inferred) {
        match owner {
            Owner::Var(var) => vars[var as usize] = Some(Decl::Pointer(bits, group)),
            Owner::Param(register) => {
                inferred.params.insert(register, Decl::Pointer(bits, group));
            }
        }
    }
    // Structures among what the pointer rule leaves (cast-types layer).
    if let Some(entry) = structs.filter(|_| casts) {
        nodes.retain(|(owner, _)| match owner {
            Owner::Var(var) => vars[*var as usize].is_none(),
            Owner::Param(register) => !inferred.params.contains_key(register),
        });
        for (owner, index) in pass.structs(&nodes, entry, Search::Rest, &mut inferred) {
            let decl = Decl::Struct(index as u16);
            match owner {
                Owner::Var(var) => vars[var as usize] = Some(decl),
                Owner::Param(register) => {
                    inferred.params.insert(register, decl);
                }
            }
        }
    }
    inferred.vars = vars;
    if pointers {
        let sp = (0..function.vars.len())
            .filter_map(|index| VarId::try_from(index).ok())
            .find(|&var| matches!(function.var_name(var).as_str(), "rsp" | "sp" | "esp"));
        pass.named_memory(calls, sp, frame.as_ref(), exact, structs, &mut inferred);
    }
    // The propagated-types layer, over what the rules above decided.
    if let Some(inputs) = propagate {
        pass.propagate(calls, &inputs, &typed, &mut inferred);
    }
    if arrays {
        pass.pointer_globals(&mut inferred);
        pass.global_arrays(calls, &mut inferred);
    }
    if casts && pointers {
        pass.pointer_slots(&mut inferred);
        if arrays {
            pass.pointee_globals(&mut inferred);
        }
    }
    inferred
}

#[path = "struct_types.rs"]
mod structs;
use structs::Search;

#[path = "propagated_types.rs"]
mod propagated;

#[path = "cast_slots.rs"]
mod cast_slots;

#[path = "signed_types.rs"]
mod signed;

/// Union-find root.
fn find(parent: &mut [usize], mut x: usize) -> usize {
    while parent[x] != x {
        parent[x] = parent[parent[x]];
        x = parent[x];
    }
    x
}

/// What reads a global as a pointer: the element width (0 once a store or a
/// second width rules it out), the loads of its value and the group of each.
type GlobalLoads = (Option<u16>, Vec<ValueId>, Vec<u16>);

impl Pass<'_> {
    fn index(&mut self, calls: &CallTable) {
        let function = self.function;
        let push = |users: &mut HashMap<ValueId, Vec<User>>, operand: ValueId, user: User| {
            let list = users.entry(operand).or_default();
            if !list.contains(&user) {
                list.push(user);
            }
        };
        let mut operands = Vec::new();
        for (index, block) in function.blocks.iter().enumerate() {
            for &id in block.phis.iter().chain(&block.body) {
                let value = function.value(id);
                value
                    .op
                    .for_each_operand(|operand| push(&mut self.users, operand, User::Value(id)));
                if let Op::Phi { inputs, .. } = &value.op {
                    for &(_, input) in inputs.iter() {
                        push(&mut self.users, input, User::Value(id));
                        push(&mut self.printed, input, User::Value(id));
                    }
                } else {
                    emit::printed_operands(function, calls, id, &mut operands);
                    for &operand in &operands {
                        push(&mut self.users, operand, User::Value(id));
                        push(&mut self.printed, operand, User::Value(id));
                    }
                }
            }
            // A tail call's arguments are arguments; anything else a
            // terminator reads it reads whole.
            let tail = match &block.term {
                Terminator::TailCall { site, .. } => Some((
                    calls.of_block(index as u32),
                    match site.target {
                        Target::Indirect { value } => Some(value),
                        Target::Direct { .. } => None,
                    },
                )),
                _ => None,
            };
            match tail {
                Some((call, target)) => {
                    if let Some(call) = call {
                        for arg in &call.args {
                            push(&mut self.users, arg.value, User::Argument);
                            push(&mut self.printed, arg.value, User::Argument);
                        }
                    }
                    if let Some(target) = target {
                        push(&mut self.users, target, User::Whole(index as u32));
                        push(&mut self.printed, target, User::Whole(index as u32));
                    }
                    let args: Vec<ValueId> = call
                        .map(|call| call.args.iter().map(|arg| arg.value).collect())
                        .unwrap_or_default();
                    block.term.for_each_operand(|operand| {
                        if !args.contains(&operand) {
                            push(&mut self.users, operand, User::Whole(index as u32));
                        }
                    });
                }
                None => {
                    block.term.for_each_operand(|operand| {
                        push(&mut self.users, operand, User::Whole(index as u32))
                    });
                    emit::terminator_operands(function, calls, index as u32, &mut operands);
                    for &operand in &operands {
                        push(&mut self.users, operand, User::Whole(index as u32));
                        push(&mut self.printed, operand, User::Whole(index as u32));
                    }
                }
            }
        }
        // A call whose arguments are hidden still passes them whole; a
        // register set for a call is no argument.
        for call in &calls.calls {
            for arg in call.args.iter().chain(call.rival_values()) {
                push(&mut self.users, arg.value, User::Argument);
                push(&mut self.printed, arg.value, User::Argument);
            }
            if let Some(arg) = call.carried {
                push(&mut self.users, arg.value, User::Whole(u32::MAX));
                push(&mut self.printed, arg.value, User::Whole(u32::MAX));
            }
        }
        let mut sels = Vec::new();
        switch_selectors(&self.tree.nodes, &mut sels);
        for sel in sels {
            push(&mut self.users, sel, User::Whole(u32::MAX));
            push(&mut self.printed, sel, User::Whole(u32::MAX));
        }
    }

    /// Whether the text shows this read of `id`.
    fn prints(&self, id: ValueId, user: User) -> bool {
        self.printed
            .get(&id)
            .is_some_and(|users| users.contains(&user))
    }

    fn users(&self, id: ValueId) -> &[User] {
        self.users.get(&id).map_or(&[][..], Vec::as_slice)
    }

    /// The width every read of `values` (the members of `var`, or a
    /// parameter's entry values) cuts them to, when it is a standard width
    /// below `bits`.
    fn narrow(&self, bits: u16, values: &[ValueId], var: Option<VarIx>) -> Option<u16> {
        if !matches!(bits, 16 | 32 | 64) {
            return None;
        }
        let mut widest = 0u16;
        for &member in values {
            let users = if self.exact {
                self.printed.get(&member).map_or(&[][..], Vec::as_slice)
            } else {
                self.users(member)
            };
            for &user in users {
                let User::Value(reader) = user else {
                    return None;
                };
                let value = self.function.value(reader);
                match value.op {
                    // A join into the variable itself.
                    Op::Phi { .. } if var.is_some() && self.tree.var(reader) == var => {}
                    // The exact-casts layer: a join the text gives no
                    // variable is never printed.
                    Op::Phi { .. } if self.exact && self.tree.var(reader).is_none() => {}
                    Op::Extract { lo: 0, v }
                        if v == member && matches!(value.bits, 8 | 16 | 32) =>
                    {
                        widest = widest.max(value.bits);
                    }
                    _ => return None,
                }
            }
        }
        (widest > 0 && widest < bits).then_some(widest)
    }

    /// Whether `id` is what a register of `Function::low_params` holds at the
    /// entry: a variable it is copied to is no pointer.
    fn low(&self, id: ValueId) -> bool {
        matches!(self.function.value(id).op,
            Op::LiveIn(var) if self.function.low_params.contains(&var))
    }

    /// Whether every place the text prints `id`, an entry value of 64 bits
    /// of which only the low 32 matter (`Function::low_params`), computes
    /// the bits that matter from a `uint32_t` too: arithmetic modulo 2^32,
    /// bit operations, shifts by a constant below 32 (one of 32 or more has
    /// no value in C), a cut inside the low 32 bits, a copy, an argument.
    fn reads_low(&self, id: ValueId) -> bool {
        let count = |by: ValueId| self.constant(by).is_some_and(|by| (0..32).contains(&by));
        let printed = self.printed.get(&id).map_or(&[][..], Vec::as_slice);
        printed.iter().all(|&user| {
            let reader = match user {
                User::Value(reader) => reader,
                User::Argument => return true,
                User::Whole(_) => return false,
            };
            let value = self.function.value(reader);
            match value.op {
                Op::Phi { .. } => value.bits == 64,
                // An argument: the target needs every bit.
                Op::Call(_) => true,
                Op::Extract { lo, .. } => u16::from(lo) + value.bits <= 32,
                Op::Bin(
                    BinaryOp::Add
                    | BinaryOp::Subtract
                    | BinaryOp::Multiply
                    | BinaryOp::And
                    | BinaryOp::Or
                    | BinaryOp::Xor,
                    ..,
                ) => value.bits == 64,
                Op::Bin(BinaryOp::ShiftLeft | BinaryOp::ShiftRight, a, b) => {
                    value.bits == 64 && a == id && b != id && count(b)
                }
                _ => false,
            }
        })
    }

    /// Whether `var` (`width` bits, or cut to them at every read) reads
    /// better as `int32_t` (`int64_t`): its reads at the width are signed
    /// comparisons and sign extensions (which then need no `(int32_t)`
    /// cast), equalities with a constant, stores of the width and cuts to
    /// fewer bits (which C computes on the same bits), and the first kind
    /// outnumbers none.
    fn signed(&self, var: VarIx, values: &[ValueId], width: u16) -> bool {
        let function = self.function;
        // The values that hold the variable's `width` bits.
        let mut reads: Vec<ValueId> = Vec::new();
        for &member in values {
            if function.value(member).bits == width {
                reads.push(member);
                continue;
            }
            for &user in self.users(member) {
                match user {
                    User::Value(reader) => match function.value(reader).op {
                        Op::Phi { .. } if self.tree.var(reader) == Some(var) => {}
                        Op::Extract { lo: 0, .. } if function.value(reader).bits == width => {
                            if self.tree.var(reader).is_some() {
                                return false;
                            }
                            reads.push(reader);
                        }
                        Op::Extract { lo: 0, .. } if function.value(reader).bits < width => {}
                        _ => return false,
                    },
                    _ => return false,
                }
            }
        }
        let mut saved = 0;
        for &read in &reads {
            for &user in self.users(read) {
                let reader = match user {
                    User::Value(reader) => reader,
                    // The cast-types layer: a return converts to the return
                    // type by the same bits; so does a 64-bit argument,
                    // which the call reads whole.
                    User::Whole(_) if self.casts && self.returned_only(read) => continue,
                    User::Argument if self.casts && width == 64 => continue,
                    _ => return false,
                };
                let value = function.value(reader);
                match &value.op {
                    Op::Phi { .. } if self.tree.var(reader) == Some(var) => {}
                    Op::Cmp {
                        pred: Pred::Slt | Pred::Sle | Pred::Sgt | Pred::Sge,
                        ..
                    } => saved += 1,
                    Op::Cmp {
                        pred: Pred::Eq | Pred::Ne,
                        a,
                        b,
                    } => {
                        let other = if *a == read { *b } else { *a };
                        // The cast-types layer: an equality compares the
                        // same bits whatever the other operand's type.
                        if (self.constant(other).is_none() && !self.casts) || *a == *b {
                            return false;
                        }
                    }
                    Op::Store { addr, v, .. } if *v == read && *addr != read => {}
                    Op::Extract { lo: 0, .. } if value.bits < width => {}
                    Op::Ext { signed: true, .. } if value.bits == 2 * width => saved += 1,
                    _ => return false,
                }
            }
        }
        saved > 0
    }

    /// Whether every assignment of `var` is 0 or 1 and every read of it
    /// takes it as a number.
    fn boolean(&self, var: VarIx, values: &[ValueId]) -> bool {
        let mut steps = 0;
        let mut memo = HashMap::new();
        for &member in values {
            let value = self.function.value(member);
            let defined = match &value.op {
                Op::Phi { inputs, .. } => inputs.iter().all(|&(_, input)| {
                    self.tree.var(input) == Some(var)
                        || self.zero_or_one(input, &mut steps, &mut memo)
                }),
                _ => self.zero_or_one(member, &mut steps, &mut memo),
            };
            if !defined {
                return false;
            }
        }
        values.iter().all(|&member| {
            self.users(member).iter().all(|&user| match user {
                User::Whole(_) => self.returned_only(member),
                User::Argument => false,
                User::Value(reader) => {
                    let value = self.function.value(reader);
                    match &value.op {
                        Op::Phi { .. } => self.tree.var(reader) == Some(var),
                        Op::Extract { lo: 0, .. } | Op::Ext { signed: false, .. } => true,
                        Op::Cmp { pred, .. } => matches!(pred, Pred::Eq | Pred::Ne),
                        Op::Store { v, addr, .. } => *v == member && *addr != member,
                        _ => false,
                    }
                }
            })
        })
    }

    /// Whether the only whole reads of `member` are returns of it.
    fn returned_only(&self, member: ValueId) -> bool {
        let function = self.function;
        let mut whole = false;
        for block in &function.blocks {
            let mut found = false;
            block
                .term
                .for_each_operand(|operand| found |= operand == member);
            if found {
                match &block.term {
                    Terminator::Return { values, .. }
                        if emit::returned(function, values) == Some(member) => {}
                    _ => return false,
                }
                whole = true;
            }
        }
        // A read outside the terminators (a switch, a register set for a
        // call).
        whole
            && !self
                .tree
                .nodes
                .iter()
                .any(|node| matches!(node, Node::Switch { sel, .. } if *sel == member))
    }

    /// Whether `id` is 0 or 1 whatever the inputs. `memo` holds what was
    /// decided, and `None` for a join being decided: a cycle of joins is
    /// 0 or 1 when every way into it is.
    fn zero_or_one(
        &self,
        id: ValueId,
        steps: &mut usize,
        memo: &mut HashMap<ValueId, Option<bool>>,
    ) -> bool {
        *steps += 1;
        if *steps > MAX_BOOL_STEPS {
            return false;
        }
        let value = self.function.value(id);
        if value.class != Class::Int {
            return false;
        }
        if value.bits == 1 {
            return true;
        }
        match memo.get(&id) {
            Some(Some(known)) => return *known,
            Some(None) => return true,
            None => {}
        }
        memo.insert(id, None);
        let one = |x: ValueId| matches!(self.function.value(x).op, Op::Const(c) if c.get() == 1);
        let result = match &value.op {
            Op::Const(_) => super::address_constants::number(self.function, id)
                .is_some_and(|constant| constant <= 1),
            Op::Cmp { .. } => true,
            Op::Ext { signed: false, v } | Op::Extract { lo: 0, v } => {
                self.zero_or_one(*v, steps, memo)
            }
            Op::Bin(BinaryOp::And, a, b) => {
                one(*a)
                    || one(*b)
                    || self.zero_or_one(*a, steps, memo)
                    || self.zero_or_one(*b, steps, memo)
            }
            Op::Bin(BinaryOp::Or | BinaryOp::Xor, a, b) => {
                self.zero_or_one(*a, steps, memo) && self.zero_or_one(*b, steps, memo)
            }
            Op::Select { t, f, .. } => {
                self.zero_or_one(*t, steps, memo) && self.zero_or_one(*f, steps, memo)
            }
            Op::Phi { inputs, .. } => inputs
                .iter()
                .all(|&(_, input)| self.zero_or_one(input, steps, memo)),
            _ => false,
        };
        memo.insert(id, Some(result));
        result
    }

    /// A constant printed as a literal, as a signed number of bytes.
    fn constant(&self, id: ValueId) -> Option<i64> {
        let constant = super::address_constants::number(self.function, id)?;
        (self.tree.var(id).is_none()).then_some(constant as u64 as i64)
    }

    /// Whether `id` is a constant known to be an address of the image.
    fn address(&self, id: ValueId) -> bool {
        let value = self.function.value(id);
        matches!(value.op, Op::Const(_)) && value.address & 1 == 1
    }

    /// How `reader` steps from `pointer`: a constant number of bytes, or
    /// an integer value added.
    fn step_of(
        &self,
        reader: ValueId,
        pointer: ValueId,
        node_of: &HashMap<ValueId, usize>,
    ) -> Option<Stepped> {
        match self.function.value(reader).op {
            Op::Bin(BinaryOp::Add, a, b) if (a == pointer) != (b == pointer) => {
                let other = if a == pointer { b } else { a };
                if node_of.contains_key(&other) {
                    return None;
                }
                Some(match self.constant(other) {
                    Some(bytes) => Stepped::Bytes(bytes),
                    None => Stepped::Integer(other),
                })
            }
            Op::Bin(BinaryOp::Subtract, a, b) if a == pointer && b != pointer => self
                .constant(b)
                .map(|bytes| Stepped::Bytes(bytes.wrapping_neg())),
            _ => None,
        }
    }

    /// The array-types layer: a named global every access of which is a
    /// load of a typed pointer's value, all of one element width, is
    /// declared that pointer; its loads print as its name, without the
    /// `*(uintN_t **)` they would need otherwise. A global any store
    /// writes, or loaded as pointers of two widths, is left as it is.
    fn pointer_globals(&self, inferred: &mut Inferred) {
        let mut loads: HashMap<usize, GlobalLoads> = HashMap::new();
        for (index, value) in self.function.values.iter().enumerate() {
            let id = index as ValueId;
            let (address, load) = match value.op {
                Op::Load { addr, .. } => (addr, true),
                Op::Store { addr, .. } => (addr, false),
                _ => continue,
            };
            let Some(&slot) = inferred.named_at.get(&address) else {
                continue;
            };
            let entry = loads.entry(slot).or_insert((None, Vec::new(), Vec::new()));
            match inferred.pointer_loads.get(&id) {
                Some(&(width, group)) if load && entry.0.is_none_or(|known| known == width) => {
                    entry.0 = Some(width);
                    entry.1.push(id);
                    entry.2.push(group);
                }
                // A store, a plain load or another width: refused.
                _ => entry.0 = Some(0),
            }
        }
        let mut slots: Vec<_> = loads.into_iter().collect();
        slots.sort_unstable_by_key(|(slot, _)| *slot);
        for (slot, (width, ids, groups)) in slots {
            let Some(width @ (8 | 16 | 32 | 64)) = width else {
                continue;
            };
            let Some(named) = inferred.named.get(slot) else {
                continue;
            };
            if !matches!(named.place, Place::Global(_))
                || named.bits != 64
                || named.split
                || inferred.named_types.contains_key(&slot)
                || inferred.split_at.values().any(|&other| other == slot)
            {
                continue;
            }
            inferred
                .named_types
                .insert(slot, format!("uint{width}_t *"));
            inferred.named_pointers.extend(ids);
            inferred.join_groups(&groups);
            inferred.named_groups.insert(slot, (width, groups[0]));
        }
    }

    /// The array-types layer: arrays at fixed addresses. An address
    /// `C + i * N/8` (N of 16, 32 or 64), where `C` is a constant no symbol
    /// or string names, every reader of the address is a load or store of
    /// N bits at it, and the sum and the scaled index are printed nowhere
    /// else, is element `i` of `extern uintN_t g_C[];`. Every access with
    /// one base must have one width, and no other constant address of the
    /// function may lie within 0x10000 bytes after `C` (the array's extent
    /// is unknown; another object there could be the same memory). A load
    /// of a typed pointer's value keeps its form.
    fn global_arrays(&self, calls: &CallTable, inferred: &mut Inferred) {
        const EXTENT: u64 = 0x10000;
        let function = self.function;
        // Every constant at a global address the function uses.
        let mut constants: Vec<u64> = Vec::new();
        for (index, value) in function.values.iter().enumerate() {
            if let Op::Const(constant) = value.op
                && value.bits == 64
            {
                let constant = constant.get();
                // A constant the names layer printed is still another
                // object's address here, as it was before that layer.
                if constant >= MIN_GLOBAL
                    && constant <= u128::from(u64::MAX)
                    && (calls.constants.get(index as ValueId).is_none()
                        || calls.constants.hooked(index as ValueId))
                {
                    constants.push(constant as u64);
                }
            }
        }
        for named in &inferred.named {
            if let Place::Global(address) = named.place {
                constants.push(address);
            }
        }
        constants.sort_unstable();
        constants.dedup();
        // (base, width, address, index) of each candidate access.
        let mut found: Vec<(u64, u16, ValueId, ValueId)> = Vec::new();
        let mut refused: Vec<u64> = Vec::new();
        for (index, value) in function.values.iter().enumerate() {
            let id = index as ValueId;
            let Op::Bin(BinaryOp::Add, a, b) = value.op else {
                continue;
            };
            if value.bits != 64 || self.tree.var(id).is_some() {
                continue;
            }
            let (base, other) = match (self.constant(a), self.constant(b)) {
                (Some(c), None) => (c as u64, b),
                (None, Some(c)) => (c as u64, a),
                _ => continue,
            };
            let constant_id = if self.constant(a).is_some() { a } else { b };
            if u128::from(base) < MIN_GLOBAL
                || calls.constants.get(constant_id).is_some()
                || !super::address_constants::may_be_address(function, constant_id)
                || inferred.named_at.contains_key(&id)
            {
                continue;
            }
            let readers = self.printed.get(&id).map_or(&[][..], Vec::as_slice);
            let mut widths: Vec<u16> = Vec::new();
            let mut plain = !readers.is_empty();
            for &reader in readers {
                match reader {
                    User::Value(access) => match self.access_width(access, id) {
                        Some(bits)
                            if matches!(bits, 8 | 16 | 32 | 64)
                                && function.value(access).class == Class::Int
                                && !inferred.pointer_loads.contains_key(&access) =>
                        {
                            let stored = match function.value(access).op {
                                Op::Store { v, .. } => function.value(v).class == Class::Int,
                                _ => true,
                            };
                            plain &= stored;
                            widths.push(bits);
                        }
                        _ => plain = false,
                    },
                    _ => plain = false,
                }
            }
            widths.sort_unstable();
            widths.dedup();
            let [bits] = widths[..] else {
                continue;
            };
            if !plain {
                refused.push(base);
                continue;
            }
            // Bytes are left alone: `C + x` may as well be a pointer `x`
            // plus a large offset `C`; a scaled index is an index.
            let element = self
                .scaled_index(other)
                .filter(|&(_, bytes)| bits > 8 && bytes == u64::from(bits / 8))
                .map(|(index, _)| index);
            match element {
                Some(element) => found.push((base, bits, id, element)),
                None => refused.push(base),
            }
        }
        let mut bases: Vec<(u64, u16)> = Vec::new();
        for &(base, bits, ..) in &found {
            match bases.iter_mut().find(|(known, _)| *known == base) {
                Some((_, known)) if *known != bits => refused.push(base),
                Some(_) => {}
                None => bases.push((base, bits)),
            }
        }
        bases.retain(|&(base, _)| {
            !refused.contains(&base)
                && !constants
                    .iter()
                    .any(|&other| other > base && other - base < EXTENT)
        });
        bases.sort_unstable();
        for &(base, bits, address, element) in &found {
            if let Some(index) = bases.iter().position(|&(known, _)| known == base) {
                debug_assert_eq!(bases[index].1, bits);
                inferred.array_at.insert(address, (index, element));
            }
        }
        inferred.global_arrays = bases;
    }

    /// The array-types layer: `value` as an index scaled by 2, 4 or 8 bytes
    /// (`i * 4`, `i << 2`), printed only where it is added to a pointer:
    /// the index and the scale. The scaled value has no variable and one
    /// printed reader, so printing `p[i]` leaves nothing of it out.
    fn scaled_index(&self, value: ValueId) -> Option<(ValueId, u64)> {
        self.scaled_row(value)
            .filter(|(_, bytes)| matches!(bytes, 2 | 4 | 8))
    }

    /// The same for an index scaled by any number of bytes: the rows of a
    /// matrix.
    fn scaled_row(&self, value: ValueId) -> Option<(ValueId, u64)> {
        if !self.arrays || self.tree.var(value).is_some() {
            return None;
        }
        let shown = self.function.value(value);
        if shown.class != Class::Int || shown.bits != 64 {
            return None;
        }
        let (index, bytes) = match shown.op {
            Op::Bin(BinaryOp::Multiply, a, b) => match (self.constant(a), self.constant(b)) {
                (None, Some(c)) => (a, c),
                (Some(c), None) => (b, c),
                _ => return None,
            },
            Op::Bin(BinaryOp::ShiftLeft | BinaryOp::X86ShiftLeft, a, b) => {
                match (self.constant(a), self.constant(b)) {
                    (None, Some(k @ 1..=12)) => (a, 1i64 << k),
                    _ => return None,
                }
            }
            _ => return None,
        };
        if !(2..=0x10000).contains(&bytes) || self.function.value(index).bits != 64 {
            return None;
        }
        match self.printed.get(&value).map(Vec::as_slice) {
            Some([User::Value(_)]) => Some((index, bytes as u64)),
            _ => None,
        }
    }

    /// Whether a value read as an address by `access` is its address (not
    /// the value stored), and the width of the access.
    fn access_width(&self, access: ValueId, address: ValueId) -> Option<u16> {
        let value = self.function.value(access);
        match value.op {
            Op::Load { addr, .. } if addr == address => Some(value.bits),
            Op::Store { addr, v, .. } if addr == address && v != address => {
                Some(self.function.value(v).bits)
            }
            _ => None,
        }
    }

    /// The range of constant offsets, from `frame`, of the pointers the
    /// function computes from `frame` through `reader`: `reader` adds a
    /// variable to `frame` (a pointer to an element at a variable index),
    /// compares it or subtracts it from another value (no pointer), or
    /// joins it into a variable; later steps add constants or further
    /// variables, and the pointers are accessed, compared, passed, kept or
    /// joined. Every variable added must be proven never negative
    /// ([`never_negative`]): one that may be (a sign-extended index, say)
    /// may point anywhere below the frame address too. A join is followed
    /// on: a pointer that comes back to it lower (a loop that walks it
    /// down) has no bound below. None for any other use, which could make a
    /// pointer below the frame address or one the function does not follow.
    fn derived(&self, reader: ValueId, frame: ValueId) -> Option<(i64, i64)> {
        const MAX_STEPS: usize = 64;
        let function = self.function;
        let constant = |id: ValueId| match function.value(id).op {
            Op::Const(constant) => Some(constant.get() as u64 as i64),
            _ => None,
        };
        match function.value(reader).op {
            Op::Cmp { .. } => return Some((0, 0)),
            Op::Phi { .. } => {}
            Op::Bin(BinaryOp::Subtract, a, b) if b == frame && a != frame => return Some((0, 0)),
            Op::Bin(BinaryOp::Add, a, b) if constant(if a == frame { b } else { a }).is_none() => {
                if !never_negative(function, if a == frame { b } else { a }) {
                    return None;
                }
            }
            _ => return None,
        }
        let mut range: Option<(i64, i64)> = None;
        let mut record = |at: i64| {
            range = Some(match range {
                None => (at, at),
                Some((low, high)) => (low.min(at), high.max(at)),
            });
        };
        let mut seen: Vec<(ValueId, i64)> = Vec::new();
        let mut work = vec![(reader, 0i64)];
        while let Some((id, at)) = work.pop() {
            if let Some(&(_, before)) = seen.iter().find(|&&(known, _)| known == id) {
                // Reached again: lower, it may go on down each time round.
                if at < before {
                    return None;
                }
                continue;
            }
            if seen.len() >= MAX_STEPS {
                return None;
            }
            seen.push((id, at));
            for &user in self.printed.get(&id).map_or(&[][..], Vec::as_slice) {
                let reader = match user {
                    User::Value(reader) => reader,
                    User::Argument | User::Whole(_) => {
                        record(at);
                        continue;
                    }
                };
                if self.access_width(reader, id).is_some() {
                    record(at);
                    continue;
                }
                match function.value(reader).op {
                    Op::Bin(BinaryOp::Add, a, b) => {
                        let other = if a == id { b } else { a };
                        let step = match constant(other) {
                            Some(step) => step,
                            None if never_negative(function, other) => 0,
                            None => return None,
                        };
                        work.push((reader, at.checked_add(step)?));
                    }
                    Op::Bin(BinaryOp::Subtract, a, b) if a == id && b != id => {
                        work.push((reader, at.checked_sub(constant(b)?)?));
                    }
                    Op::Cmp { .. } => record(at),
                    Op::Phi { .. } => {
                        record(at);
                        work.push((reader, at));
                    }
                    Op::Store { addr, v, .. } if v == id && addr != id => record(at),
                    _ if self.passes(reader, id) => record(at),
                    _ => return None,
                }
            }
        }
        Some(range.unwrap_or((0, 0)))
    }

    /// What the function reaches through frame addresses it keeps in its
    /// own frame and loads back (a pointer variable at -O0, a spill, a
    /// pointer to a pointer, a pointer kept in a frame structure): for each
    /// access through a loaded value, or a constant step of one, the entry
    /// offset of the address stored and the bytes reached (`[low, high)`);
    /// and for each variable index proven never negative
    /// ([`Pass::derived`]) added to a loaded value, pointing at or above
    /// the address stored, the range from that address to the highest
    /// offset reached, which keeps the memory from there up.
    ///
    /// A frame slot holds the frame addresses stored in it, at a constant
    /// frame address or through a loaded one; a 64-bit load of it, at a
    /// constant frame address or through a loaded one, is each of them.
    /// Joins and widenings of a loaded value are followed. Passing one to a
    /// call, comparing it, subtracting it from another value, cutting it or
    /// printing it whole reaches nothing more than the address let go of
    /// already does.
    ///
    /// None where the function may reach a frame slot by a way not
    /// followed: any other use of a loaded value (an index that may be
    /// negative, a variable subtracted, a mask, an intrinsic); a frame
    /// address stored at a variable frame address; a 64-bit load at a
    /// variable frame address while a frame slot holds a frame address; or
    /// a frame address stored anywhere but the frame (a global, a caller's
    /// object), when the function makes any 64-bit load that may read it
    /// back (one not at a frame address, nor at another constant address).
    ///
    /// Also whether a callee may be given a frame address (passed to a call
    /// other than a bounded copy, or stored anywhere but the frame).
    fn reloaded(&self, calls: &CallTable, sp: VarId) -> Option<Reloaded> {
        const MAX_RELOADS: usize = 256;
        let function = self.function;
        let offset = |id: ValueId| super::calls::entry_stack_offset(function, id, sp);
        let constant = |id: ValueId| match function.value(id).op {
            Op::Const(constant) => Some(constant.get() as u64 as i64),
            _ => None,
        };
        // The frame addresses each slot holds (offset stored, step), and
        // the 64-bit loads of each slot.
        let mut contents: HashMap<i64, Vec<(i64, i64)>> = HashMap::new();
        let mut loaders: HashMap<i64, Vec<ValueId>> = HashMap::new();
        for (index, value) in function.values.iter().enumerate() {
            if let Op::Load { addr, .. } = value.op
                && value.bits == 64
                && let Some(slot) = offset(addr)
            {
                loaders.entry(slot).or_default().push(index as ValueId);
            }
        }
        // (loaded value, offset of the address stored, step from it).
        let mut work: Vec<(ValueId, i64, i64)> = Vec::new();
        let spill = |contents: &mut HashMap<i64, Vec<(i64, i64)>>,
                     loaders: &HashMap<i64, Vec<ValueId>>,
                     work: &mut Vec<(ValueId, i64, i64)>,
                     slot: i64,
                     kept: (i64, i64)| {
            let held = contents.entry(slot).or_default();
            if held.contains(&kept) {
                return;
            }
            held.push(kept);
            for &load in loaders.get(&slot).map_or(&[][..], Vec::as_slice) {
                work.push((load, kept.0, kept.1));
            }
        };
        for value in &function.values {
            if let Op::Store { addr, v, .. } = value.op
                && let (Some(slot), Some(base)) = (offset(addr), offset(v))
            {
                spill(&mut contents, &loaders, &mut work, slot, (base, 0));
            }
        }
        // Where each loaded value may point.
        let mut known: HashMap<ValueId, Vec<(i64, i64)>> = HashMap::new();
        let mut reached: Vec<(i64, i64, i64)> = Vec::new();
        let mut indexed: Vec<(i64, i64)> = Vec::new();
        let mut steps = 0usize;
        while let Some((id, base, step)) = work.pop() {
            let at = known.entry(id).or_default();
            if at.contains(&(base, step)) {
                continue;
            }
            steps += 1;
            if steps > MAX_RELOADS {
                return None;
            }
            at.push((base, step));
            for &user in self.printed.get(&id).map_or(&[][..], Vec::as_slice) {
                let reader = match user {
                    User::Value(reader) => reader,
                    User::Argument | User::Whole(_) => continue,
                };
                if let Some(bits) = self.access_width(reader, id) {
                    let low = base.checked_add(step)?;
                    reached.push((base, low, low.checked_add(i64::from(bits.div_ceil(8)))?));
                    match function.value(reader).op {
                        // A load of the slot through its address.
                        Op::Load { .. } if bits == 64 => {
                            let list = loaders.entry(low).or_default();
                            if !list.contains(&reader) {
                                list.push(reader);
                                for &kept in contents.get(&low).map_or(&[][..], Vec::as_slice) {
                                    work.push((reader, kept.0, kept.1));
                                }
                            }
                        }
                        // A frame address stored through it.
                        Op::Store { v, .. } => {
                            let mut kept: Vec<(i64, i64)> =
                                known.get(&v).cloned().unwrap_or_default();
                            kept.extend(offset(v).map(|base| (base, 0)));
                            for kept in kept {
                                spill(&mut contents, &loaders, &mut work, low, kept);
                            }
                        }
                        _ => {}
                    }
                    continue;
                }
                match function.value(reader).op {
                    Op::Bin(BinaryOp::Add, a, b) => {
                        let other = if a == id { b } else { a };
                        match constant(other) {
                            Some(more) => work.push((reader, base, step.checked_add(more)?)),
                            None => {
                                let (low, high) = self.derived(reader, id)?;
                                if step.checked_add(low)? < 0 {
                                    return None;
                                }
                                indexed.push((base, base.checked_add(step)?.checked_add(high)?));
                            }
                        }
                    }
                    Op::Bin(BinaryOp::Subtract, a, b) if a == id && b != id => {
                        work.push((reader, base, step.checked_sub(constant(b)?)?));
                    }
                    // Kept in a frame slot, at a constant frame address or
                    // through a loaded one (the stores through one are
                    // followed from its side).
                    Op::Store { addr, v, .. } if v == id && addr != id => {
                        if let Some(slot) = offset(addr) {
                            spill(&mut contents, &loaders, &mut work, slot, (base, step));
                        } else {
                            let at: Vec<(i64, i64)> = known.get(&addr).cloned().unwrap_or_default();
                            for (other, more) in at {
                                let slot = other.checked_add(more)?;
                                spill(&mut contents, &loaders, &mut work, slot, (base, step));
                            }
                        }
                    }
                    // A join may be the loaded value; a widening (a move to
                    // a vector register) holds it in its low bits.
                    Op::Phi { .. } | Op::Ext { signed: false, .. } => {
                        work.push((reader, base, step))
                    }
                    // A distance from another pointer, a comparison, its low
                    // bits: no address.
                    Op::Bin(BinaryOp::Subtract, a, b) if b == id && a != id => {}
                    Op::Cmp { .. } | Op::Extract { .. } => {}
                    _ if self.passes(reader, id) => {}
                    _ => return None,
                }
            }
        }
        // What is not followed: a frame address stored at an address that
        // is neither a frame slot nor a loaded frame address.
        let followed = |id: ValueId| offset(id).is_some() || known.contains_key(&id);
        let frame_related = |id: ValueId| self.frame_related(id, sp, &known);
        // The constant addresses frame addresses were stored at (None for
        // another address).
        let mut escaped: Vec<Option<u128>> = Vec::new();
        for value in &function.values {
            if let Op::Store { addr, v, .. } = value.op
                && followed(v)
                && !followed(addr)
            {
                if frame_related(addr) {
                    return None;
                }
                escaped.push(match function.value(addr).op {
                    Op::Const(constant) => Some(constant.get()),
                    _ => None,
                });
            }
        }
        let held = contents.values().any(|kept| !kept.is_empty());
        for value in &function.values {
            let Op::Load { addr, .. } = value.op else {
                continue;
            };
            if value.bits != 64 || followed(addr) {
                continue;
            }
            if held && frame_related(addr) {
                return None;
            }
            let other_constant = match function.value(addr).op {
                Op::Const(constant) => escaped
                    .iter()
                    .all(|&at| at.is_some_and(|at| at != constant.get())),
                _ => false,
            };
            if !escaped.is_empty() && !other_constant {
                return None;
            }
        }
        // A callee may be given a frame address: one passed to a call (a
        // stack argument is one of its arguments) other than a bounded
        // copy, or stored anywhere but the frame.
        let handed = !escaped.is_empty()
            || function.values.iter().enumerate().any(|(id, value)| {
                matches!(value.op, Op::Call(_))
                    && self.given_frame(calls, id as ValueId, sp, &known)
            })
            || function.blocks.iter().enumerate().any(|(index, block)| {
                matches!(block.term, Terminator::TailCall { .. })
                    && calls
                        .of_block(index as u32)
                        .is_none_or(|call| call.args.iter().any(|arg| frame_related(arg.value)))
            });
        Some(Reloaded {
            reached,
            indexed,
            handed,
            loaded: known,
        })
    }

    /// Whether `id` is computed from the stack pointer or from a loaded
    /// frame address: a frame address, a sum, step or join of one. True too
    /// where the computation is too large to follow.
    fn frame_related(
        &self,
        id: ValueId,
        sp: VarId,
        known: &HashMap<ValueId, Vec<(i64, i64)>>,
    ) -> bool {
        const MAX_VALUES: usize = 64;
        let mut seen: Vec<ValueId> = Vec::new();
        let mut work = vec![id];
        while let Some(id) = work.pop() {
            if seen.contains(&id) {
                continue;
            }
            if seen.len() >= MAX_VALUES {
                return true;
            }
            seen.push(id);
            if known.contains_key(&id) {
                return true;
            }
            match &self.function.value(id).op {
                Op::LiveIn(var) if *var == sp => return true,
                Op::Bin(_, a, b) => work.extend([*a, *b]),
                Op::Ext { v, .. } | Op::Extract { v, .. } => work.push(*v),
                Op::Phi { inputs, .. } => work.extend(inputs.iter().map(|&(_, input)| input)),
                _ => {}
            }
        }
        false
    }

    /// Whether `id` is an integer operation the text prints as one: given to
    /// a pointer variable, it is converted by a cast.
    fn integer(&self, id: ValueId) -> bool {
        let value = self.function.value(id);
        value.class == Class::Int
            && value.bits == 64
            && matches!(
                value.op,
                Op::Bin(..)
                    | Op::Ext { .. }
                    | Op::Select { .. }
                    | Op::Const(_)
                    | Op::Load { .. }
                    | Op::LiveIn(_)
                    | Op::Not(_)
                    | Op::Neg(_)
                    | Op::Insert { .. }
            )
    }

    /// The frame bytes a call of the compiler's `memset`, `memcpy` or
    /// `memmove` reaches, where that is all it does: a constant size, a
    /// result nothing reads, and every frame address among its arguments a
    /// constant offset from the entry stack pointer given as one of its
    /// pointers. C defines these to touch exactly the bytes their size
    /// gives and to keep no pointer. None for any other call.
    fn bounded_copy(
        &self,
        calls: &CallTable,
        call: ValueId,
        sp: VarId,
        loaded: &HashMap<ValueId, Vec<(i64, i64)>>,
    ) -> Option<Vec<(ValueId, i64, i64)>> {
        const MAX_COPY: u128 = 1 << 20;
        let function = self.function;
        let recovered = calls.of_value(call)?;
        let pointers: &[usize] = match recovered.name.as_deref()? {
            "memset" => &[0],
            "memcpy" | "memmove" => &[0, 1],
            _ => return None,
        };
        if recovered.args.len() != 3 {
            return None;
        }
        let Op::Const(size) = function.value(recovered.args[2].value).op else {
            return None;
        };
        let size = size.get();
        if size == 0 || size > MAX_COPY {
            return None;
        }
        let read = function.values.iter().enumerate().any(|(id, value)| {
            matches!(value.op, Op::CallResult { call: of, .. } if of == call)
                && self
                    .printed
                    .get(&(id as ValueId))
                    .is_some_and(|users| !users.is_empty())
        });
        if read {
            return None;
        }
        let mut reached = Vec::new();
        for (index, arg) in recovered.args.iter().enumerate() {
            if !self.frame_related(arg.value, sp, loaded) {
                continue;
            }
            let offset = super::calls::entry_stack_offset(function, arg.value, sp)
                .filter(|_| pointers.contains(&index))?;
            reached.push((arg.value, offset, offset + size as i64));
        }
        Some(reached)
    }

    /// Whether a call may be given a frame address: one of its arguments is
    /// computed from the stack pointer or a loaded frame address (the stack
    /// pointer it is made with aside), and it is no [`Self::bounded_copy`].
    fn given_frame(
        &self,
        calls: &CallTable,
        call: ValueId,
        sp: VarId,
        loaded: &HashMap<ValueId, Vec<(i64, i64)>>,
    ) -> bool {
        if self.bounded_copy(calls, call, sp, loaded).is_some() {
            return false;
        }
        let Op::Call(site) = &self.function.value(call).op else {
            return false;
        };
        let shown = calls.of_value(call).map(|recovered| {
            recovered
                .args
                .iter()
                .map(|arg| arg.value)
                .collect::<Vec<_>>()
        });
        let args = shown.unwrap_or_else(|| {
            site.args
                .iter()
                .filter(|arg| arg.loc != super::hir::ArgLoc::Register(sp))
                .map(|arg| arg.value)
                .collect()
        });
        args.into_iter()
            .any(|arg| self.frame_related(arg, sp, loaded))
    }

    /// Whether an address may hold a pointer the function got from memory
    /// or a call (neither a constant nor computed from entry values alone):
    /// once a callee was given a frame address, such a pointer may point
    /// into the frame. True too where the computation is too large to
    /// follow.
    fn foreign(&self, id: ValueId) -> bool {
        const MAX_VALUES: usize = 64;
        let mut seen: Vec<ValueId> = Vec::new();
        let mut work = vec![id];
        while let Some(id) = work.pop() {
            if seen.contains(&id) {
                continue;
            }
            if seen.len() >= MAX_VALUES {
                return true;
            }
            seen.push(id);
            match &self.function.value(id).op {
                Op::Const(_) | Op::LiveIn(_) => {}
                Op::Bin(_, a, b) => work.extend([*a, *b]),
                Op::Ext { v, .. } | Op::Extract { v, .. } | Op::Not(v) | Op::Neg(v) => {
                    work.push(*v)
                }
                Op::Phi { inputs, .. } => work.extend(inputs.iter().map(|&(_, input)| input)),
                Op::Select { t, f, .. } => work.extend([*t, *f]),
                _ => return true,
            }
        }
        false
    }

    /// The entry offset of the lowest byte above the outgoing arguments of
    /// every call (the stack arguments it is given, and the 32-byte home
    /// space under Microsoft x64), where every call's stack pointer is
    /// known and the function returns: a routine that never does (a
    /// landing pad) runs in a frame another routine laid out.
    fn locals_bottom(&self, calls: &CallTable, sp: VarId) -> Option<i64> {
        let function = self.function;
        if !function
            .blocks
            .iter()
            .any(|block| matches!(block.term, Terminator::Return { .. }))
        {
            return None;
        }
        let mut bottom: Option<i64> = None;
        for (index, value) in function.values.iter().enumerate() {
            let Op::Call(site) = &value.op else {
                continue;
            };
            let at = site
                .args
                .iter()
                .find(|arg| arg.loc == super::hir::ArgLoc::Register(sp))
                .and_then(|arg| super::calls::entry_stack_offset(function, arg.value, sp))?;
            let recovered = calls.of_value(index as ValueId);
            let convention = recovered
                .and_then(|call| call.convention)
                .or(site.convention);
            let home = if convention == Some(crate::ir::CallConvention::MicrosoftX64) {
                0x20
            } else {
                0
            };
            let stack = recovered
                .into_iter()
                .flat_map(|call| &call.args)
                .filter_map(|arg| match arg.place {
                    super::calls::ArgPlace::Stack { offset } => Some(i64::from(offset) + 8),
                    super::calls::ArgPlace::Register(_) => None,
                })
                .max()
                .unwrap_or(0);
            let top = at + stack.max(home);
            bottom = Some(bottom.map_or(top, |bottom| bottom.max(top)));
        }
        bottom
    }

    /// The widths of the accesses at the step `address`, every reader of
    /// which is one.
    fn accesses_at(&self, address: ValueId) -> Option<Vec<u16>> {
        let users = self.users(address);
        let widths: Option<Vec<u16>> = users
            .iter()
            .map(|user| match user {
                User::Value(access) => self.access_width(*access, address),
                _ => None,
            })
            .collect();
        widths.filter(|widths| !widths.is_empty())
    }

    /// Whether `reader` passes `value` to a call, other than as the target.
    fn passes(&self, reader: ValueId, value: ValueId) -> bool {
        matches!(&self.function.value(reader).op, Op::Call(site)
            if !matches!(site.target, Target::Indirect { value: target } if target == value))
    }

    /// Whether the load or store `access` moves a number of its width that
    /// an SSE operation takes or gives.
    fn moves_lane(&self, access: ValueId) -> bool {
        let function = self.function;
        match function.value(access).op {
            Op::Store { v, .. } => {
                super::emit_text::lane_given(function, v) == Some(function.value(v).bits)
            }
            Op::Load { .. } => {
                let bits = function.value(access).bits;
                self.users(access).iter().any(|user| match user {
                    User::Value(reader) => {
                        super::emit_text::lane_taken(function, *reader) == Some(bits)
                    }
                    _ => false,
                })
            }
            _ => false,
        }
    }

    /// The step `pointer + index * k + c` that `reader` adds in place to
    /// the step `first` of `pointer`, itself in place.
    fn row_step(
        &self,
        first: Stepped,
        reader: ValueId,
        step: ValueId,
        node_of: &HashMap<ValueId, usize>,
    ) -> Option<Stepped> {
        if self.tree.var(reader).is_some() || node_of.contains_key(&reader) {
            return None;
        }
        match (first, self.step_of(reader, step, node_of)?) {
            (Stepped::Integer(index), Stepped::Bytes(bytes))
            | (Stepped::Bytes(bytes), Stepped::Integer(index)) => {
                self.scaled_row(index)?;
                Some(Stepped::Row(index, bytes))
            }
            _ => None,
        }
    }

    /// The variables and parameters printed as typed pointers, with the
    /// width of their elements; the steps and loads of their values go to
    /// `inferred`.
    ///
    /// Joins and steps of whole elements connect variables and parameters
    /// into groups typed alike. A group takes the element width that saves
    /// the most casts: an access of that width at a whole number of elements
    /// saves its cast (`*p`, `p[k]`); an access of another width at a whole
    /// number of elements keeps one (`*(uint64_t*)(p + 2)`); an access at a
    /// byte offset that is not one, and any read of the pointer as an
    /// integer (arithmetic, a comparison other than with 0, a store of it,
    /// a return), costs one (`(uint64_t)p`). Call arguments, comparisons
    /// with 0, joins and steps cost nothing. A group is typed only when the
    /// saving is positive and every assignment of its variables is a load
    /// of the pointer (printed `*(uintN_t **)address`), a step or join of
    /// the group, or 0; not where one is stepped by an address of the image,
    /// nor where nothing but 0 and its steps is given to any.
    fn pointers(
        &self,
        calls: &CallTable,
        nodes: &[(Owner, Vec<ValueId>)],
        inferred: &mut Inferred,
    ) -> Vec<(Owner, u16, u16)> {
        let _ = calls;
        let function = self.function;
        let mut node_of: HashMap<ValueId, usize> = HashMap::new();
        for (index, (_, values)) in nodes.iter().enumerate() {
            for &value in values {
                node_of.insert(value, index);
            }
        }
        let mut evidence: Vec<Evidence> = vec![Evidence::default(); nodes.len()];
        // Steps and joins between nodes: (from, to, how far).
        let mut links: Vec<(usize, usize, Stepped)> = Vec::new();
        // Steps printed in place: the step, its pointer, the node, how far.
        let mut inline: Vec<(ValueId, ValueId, usize, Stepped, Vec<u16>)> = Vec::new();
        // The same past a step by rows, `p + i * 12 + 4`.
        let mut rows: Vec<(ValueId, ValueId, usize, Stepped, Vec<u16>)> = Vec::new();
        let mut loads: Vec<(ValueId, usize)> = Vec::new();
        for (index, (owner, values)) in nodes.iter().enumerate() {
            let mut ev = Evidence {
                given: matches!(owner, Owner::Param(_)),
                ..Evidence::default()
            };
            for &member in values {
                // Assignments.
                if let Owner::Var(_) = owner {
                    match &function.value(member).op {
                        Op::Phi { inputs, .. } => {
                            for &(_, input) in inputs.iter() {
                                match node_of.get(&input) {
                                    Some(&other) => {
                                        links.push((other, index, Stepped::Bytes(0)));
                                    }
                                    None if self.constant(input) == Some(0) => ev.zero = true,
                                    None if self.low(input) => ev.refused = true,
                                    // Any other value is given to the
                                    // variable under a cast to its type.
                                    None if self.integer(input) => {
                                        ev.casts += 1;
                                        ev.given = true;
                                    }
                                    None => ev.refused = true,
                                }
                            }
                        }
                        Op::Load { .. } if function.value(member).bits == 64 => {
                            loads.push((member, index));
                            ev.given = true;
                        }
                        // The first result of a call, under a cast.
                        Op::CallResult {
                            loc: super::hir::RetLoc::Integer(_),
                            ..
                        } => {
                            ev.casts += 1;
                            ev.given = true;
                        }
                        // A step of another node, linked from its side; any
                        // other operation under a cast.
                        Op::Bin(_, a, b)
                            if [*a, *b].into_iter().any(|operand| {
                                node_of.contains_key(&operand)
                                    && self.step_of(member, operand, &node_of).is_some()
                            }) => {}
                        Op::Const(_) if self.constant(member) == Some(0) => {
                            ev.casts += 1;
                            ev.zero = true;
                        }
                        _ if self.integer(member) => {
                            ev.casts += 1;
                            ev.given = true;
                        }
                        _ => ev.refused = true,
                    }
                }
                // Reads.
                for &user in self.users(member) {
                    let reader = match user {
                        User::Argument => continue,
                        // State a caller could observe, which the text
                        // does not print: free for a pointer to lanes.
                        User::Whole(_) if !self.prints(member, user) => {
                            ev.lane_free += 1;
                            continue;
                        }
                        User::Whole(_) => {
                            ev.casts += 1;
                            continue;
                        }
                        User::Value(reader) => reader,
                    };
                    if let Some(width) = self.access_width(reader, member) {
                        ev.accesses.push((width, Stepped::Bytes(0)));
                        ev.lane |= self.moves_lane(reader);
                        continue;
                    }
                    match &function.value(reader).op {
                        Op::Cmp {
                            pred: Pred::Eq | Pred::Ne,
                            a,
                            b,
                        } if self.constant(if *a == member { *b } else { *a }) == Some(0) => {}
                        Op::Call(_) => {
                            // A call through the pointer would call through
                            // an integer.
                            if !self.passes(reader, member) {
                                ev.refused = true;
                            }
                        }
                        Op::Phi { .. } => match node_of.get(&reader) {
                            Some(&other) => links.push((index, other, Stepped::Bytes(0))),
                            // The exact-casts layer: a join the text gives
                            // no variable is never printed.
                            None if self.exact && self.tree.var(reader).is_none() => {}
                            None => ev.refused = true,
                        },
                        // `index + table`: the address is the pointer.
                        Op::Bin(BinaryOp::Add, a, b)
                            if self.address(if *a == member { *b } else { *a }) =>
                        {
                            ev.refused = true;
                        }
                        Op::Bin(..) => {
                            let Some(stepped) = self.step_of(reader, member, &node_of) else {
                                ev.casts += 1;
                                continue;
                            };
                            if let Some(&other) = node_of.get(&reader) {
                                links.push((index, other, stepped));
                                continue;
                            }
                            if self.tree.var(reader).is_some() {
                                // A step another rule keeps as an integer.
                                ev.casts += 1;
                                continue;
                            }
                            // A step printed in place: its own readers.
                            let mut widths = Vec::new();
                            for &next in self.users(reader) {
                                match next {
                                    User::Argument => {}
                                    User::Whole(_) => ev.casts += 1,
                                    User::Value(access) => {
                                        if let Some(width) = self.access_width(access, reader) {
                                            widths.push(width);
                                            ev.lane |= self.moves_lane(access);
                                        } else if let Some((stepped, widths)) = self
                                            .row_step(stepped, access, reader, &node_of)
                                            .and_then(|stepped| {
                                                Some((stepped, self.accesses_at(access)?))
                                            })
                                        {
                                            ev.lane_free += 1;
                                            ev.lane |= self
                                                .users(access)
                                                .iter()
                                                .any(|user| matches!(user, User::Value(user) if self.moves_lane(*user)));
                                            rows.push((access, member, index, stepped, widths));
                                        } else if !self.passes(access, reader) {
                                            ev.casts += 1;
                                        }
                                    }
                                }
                            }
                            ev.steps.push((stepped, widths.clone()));
                            inline.push((reader, member, index, stepped, widths));
                        }
                        _ => ev.casts += 1,
                    }
                }
            }
            evidence[index] = ev;
        }
        let mut parent: Vec<usize> = (0..nodes.len()).collect();
        for &(a, b, _) in &links {
            let (x, y) = (find(&mut parent, a), find(&mut parent, b));
            if x != y {
                parent[x.max(y)] = x.min(y);
            }
        }
        let mut groups: HashMap<usize, Evidence> = HashMap::new();
        for (index, ev) in evidence.iter().enumerate() {
            let root = find(&mut parent, index);
            let group = groups.entry(root).or_default();
            group.accesses.extend(ev.accesses.iter().copied());
            group.steps.extend(ev.steps.iter().cloned());
            group.casts += ev.casts;
            group.refused |= ev.refused;
            group.lane |= ev.lane;
            group.lane_free += ev.lane_free;
            group.zero |= ev.zero;
            group.given |= ev.given;
        }
        // Arrays of lanes: every access of a group moves one width, and some
        // of them a number.
        let mut lanes: HashMap<usize, u16> = HashMap::new();
        {
            let mut widths: HashMap<usize, Vec<u16>> = HashMap::new();
            for (index, ev) in evidence.iter().enumerate() {
                let all = widths.entry(find(&mut parent, index)).or_default();
                all.extend(ev.accesses.iter().map(|&(width, _)| width));
                all.extend(ev.steps.iter().flat_map(|(_, widths)| widths));
            }
            for (_, _, node, _, own) in &rows {
                let all = widths.entry(find(&mut parent, *node)).or_default();
                all.extend(own);
            }
            for (root, widths) in widths {
                if let Some(&width @ (32 | 64)) = widths.first()
                    && widths.iter().all(|&other| other == width)
                    && groups.get(&root).is_some_and(|group| group.lane)
                {
                    lanes.insert(root, width);
                }
            }
        }
        for (_, _, node, stepped, widths) in &rows {
            let root = find(&mut parent, *node);
            if lanes.contains_key(&root)
                && let Some(group) = groups.get_mut(&root)
            {
                group.steps.push((*stepped, widths.clone()));
            }
        }
        for (root, group) in &mut groups {
            if !lanes.contains_key(root) {
                group.casts += group.lane_free;
            }
        }
        let mut group_links: HashMap<usize, Vec<Stepped>> = HashMap::new();
        for &(a, _, stepped) in &links {
            let root = find(&mut parent, a);
            group_links.entry(root).or_default().push(stepped);
        }
        // Whether a step is a whole number of elements of `width` bits.
        // of an array of lanes also a step by rows.
        let whole = |stepped: Stepped, width: u16, lanes: Option<u16>| match stepped {
            Stepped::Bytes(bytes) => bytes % i64::from(width / 8) == 0,
            Stepped::Integer(value) => {
                width == 8
                    || self
                        .scaled_index(value)
                        .is_some_and(|(_, bytes)| bytes == u64::from(width / 8))
                    || lanes == Some(width)
                        && self
                            .scaled_row(value)
                            .is_some_and(|(_, bytes)| bytes % u64::from(width / 8) == 0)
            }
            Stepped::Row(value, plus) => {
                lanes == Some(width)
                    && plus % i64::from(width / 8) == 0
                    && self
                        .scaled_row(value)
                        .is_some_and(|(_, bytes)| bytes % u64::from(width / 8) == 0)
            }
        };
        let mut width_of: HashMap<usize, u16> = HashMap::new();
        for (&root, group) in &groups {
            // What starts at 0 and only steps from there is an offset, added
            // to an address each time it is used: as a pointer it would be
            // null, and C gives a step from null no value.
            if group.refused || group.zero && !group.given {
                continue;
            }
            let lane = lanes.get(&root).copied();
            let mut best: Option<(i64, u16)> = None;
            for width in [8u16, 16, 32, 64] {
                if group_links
                    .get(&root)
                    .is_some_and(|steps| steps.iter().any(|&step| !whole(step, width, lane)))
                {
                    continue;
                }
                // At the pointer itself an access of another width keeps
                // its cast (`*(uint64_t*)p`).
                let mut saved: i64 = 0;
                for &(access, _) in &group.accesses {
                    if access == width {
                        saved += 1;
                    }
                }
                // A step of whole elements prints in elements (`p + k`,
                // with its bytes in a comment); an access of the width there
                // saves its cast (`p[k]`), one of another width keeps it
                // (`*(uint64_t*)(p + 2 /* 0x10 */)`). Any other step is the
                // byte arithmetic of the integer the pointer converts to,
                // which costs a cast at each access
                // (`*(uint64_t*)((uint64_t)p + 3)`).
                for (stepped, widths) in &group.steps {
                    if whole(*stepped, width, lane) {
                        saved += widths.iter().filter(|&&access| access == width).count() as i64;
                    } else {
                        saved -= (widths.len() as i64).max(1);
                    }
                }
                saved -= group.casts as i64;
                if saved > 0 && best.is_none_or(|(most, _)| saved > most) {
                    best = Some((saved, width));
                }
            }
            if let Some((_, width)) = best {
                width_of.insert(root, width);
            }
        }
        let width_by_node: Vec<Option<u16>> = (0..nodes.len())
            .map(|index| width_of.get(&find(&mut parent, index)).copied())
            .collect();
        let step = |stepped: Stepped, width: u16| match stepped {
            Stepped::Bytes(bytes) => Step::Elements(bytes / i64::from(width / 8)),
            Stepped::Integer(value) => match self.scaled_index(value) {
                Some((index, bytes)) if width > 8 && bytes == u64::from(width / 8) => {
                    Step::Index(index)
                }
                _ => match self.scaled_row(value).filter(|_| width > 8) {
                    Some((index, bytes)) => Step::Row(index, bytes / u64::from(width / 8), 0),
                    None => Step::Bytes(value),
                },
            },
            Stepped::Row(value, plus) => match self.scaled_row(value) {
                Some((index, bytes)) => {
                    let size = i64::from(width / 8);
                    Step::Row(index, bytes / size as u64, plus / size)
                }
                None => Step::Bytes(value),
            },
        };
        let lane_by_node: Vec<Option<u16>> = (0..nodes.len())
            .map(|index| lanes.get(&find(&mut parent, index)).copied())
            .collect();
        for (value, pointer, node, stepped, _) in inline.iter().chain(&rows) {
            if let Some(width) = width_by_node[*node]
                && whole(*stepped, width, lane_by_node[*node])
            {
                inferred
                    .steps
                    .insert(*value, (*pointer, step(*stepped, width)));
            }
        }
        // Steps from one typed variable or parameter into another.
        for (index, (_, values)) in nodes.iter().enumerate() {
            let Some(width) = width_by_node[index] else {
                continue;
            };
            for &member in values {
                if let Op::Bin(_, a, b) = function.value(member).op
                    && let Some(pointer) = [a, b].into_iter().find(|operand| {
                        node_of
                            .get(operand)
                            .is_some_and(|&from| width_by_node[from] == Some(width))
                    })
                    && let Some(stepped) = self.step_of(member, pointer, &node_of)
                    && whole(stepped, width, lane_by_node[index])
                {
                    inferred
                        .steps
                        .insert(member, (pointer, step(stepped, width)));
                }
            }
        }
        // Number the typed groups in the order of their first node.
        let mut roots: Vec<usize> = Vec::new();
        let mut group_by_node: Vec<Option<u16>> = vec![None; nodes.len()];
        for (index, group) in group_by_node.iter_mut().enumerate() {
            if width_by_node[index].is_none() {
                continue;
            }
            let root = find(&mut parent, index);
            let position = roots.iter().position(|&known| known == root);
            let position = position.unwrap_or_else(|| {
                roots.push(root);
                roots.len() - 1
            });
            // Past the last number the groups share one, and are declared
            // alike.
            *group = Some(
                u16::try_from(position)
                    .unwrap_or(u16::MAX - 1)
                    .min(u16::MAX - 1),
            );
        }
        inferred.group_parent = (0..roots.len().min(usize::from(u16::MAX)))
            .map(|group| group as u16)
            .collect();
        for (_, _, node, _, widths) in inline.iter().chain(&rows) {
            if let (Some(width), Some(group)) = (width_by_node[*node], group_by_node[*node])
                && widths.contains(&width)
            {
                inferred.stepped.insert(group);
            }
        }
        for &(load, node) in &loads {
            if let (Some(width), Some(group)) = (width_by_node[node], group_by_node[node]) {
                inferred.pointer_loads.insert(load, (width, group));
            }
        }
        nodes
            .iter()
            .enumerate()
            .filter_map(|(index, (owner, _))| {
                Some((*owner, width_by_node[index]?, group_by_node[index]?))
            })
            .collect()
    }
}

/// How a pointer value steps from another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stepped {
    /// A constant number of bytes.
    Bytes(i64),
    /// An integer value added.
    Integer(ValueId),
    /// A scaled index added ([`Pass::scaled_row`]), and these bytes.
    Row(ValueId, i64),
}

/// The selectors of every switch of the tree.
fn switch_selectors(nodes: &[Node], out: &mut Vec<ValueId>) {
    for node in nodes {
        match node {
            Node::Switch {
                sel,
                cases,
                default,
                ..
            } => {
                out.push(*sel);
                for case in cases {
                    switch_selectors(&case.body, out);
                }
                if let Some(default) = default {
                    switch_selectors(default, out);
                }
            }
            Node::If { then_, else_, .. } => {
                switch_selectors(then_, out);
                switch_selectors(else_, out);
            }
            Node::While { prelude, body, .. } => {
                switch_selectors(prelude, out);
                switch_selectors(body, out);
            }
            Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => {
                switch_selectors(body, out)
            }
            _ => {}
        }
    }
}

/// A frame slot or a fixed-address global the text names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Named {
    /// Bytes from the entry stack pointer (negative), or the address.
    pub place: Place,
    /// The width of every access, in bits.
    pub bits: u16,
    /// Whether the slot's address is passed to a call (`&local_20`).
    pub taken: bool,
    /// The exact-casts layer: one of several widths a frame slot is reused
    /// at, every load of which reads the store of its own width; named
    /// with the width (`local_28_32`).
    pub split: bool,
    /// A frame object passed by address whose extent only the frame
    /// layout bounds: a `uint8_t` array of this many bytes, passed as
    /// `local_N`; 0 for a slot. The size of a structure object.
    pub array: u32,
    /// A frame object passed by address and accessed at several offsets:
    /// the structure (`Inferred::structs`) it is declared as, passed as
    /// `&local_N`, its accesses `local_N.field_8`.
    pub structure: Option<u16>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Frame(i64),
    Global(u64),
}

impl Named {
    /// `local_<hex>` (the bytes below the entry stack pointer),
    /// `home_<hex>` (the Microsoft x64 home space above the return
    /// address) or `g_<hex>` (the address).
    pub fn name(&self) -> String {
        match self.place {
            Place::Frame(offset) if self.split => {
                format!(
                    "{}_{:x}_{}",
                    frame_prefix(offset),
                    offset.unsigned_abs(),
                    self.bits
                )
            }
            Place::Frame(offset) => format!("{}_{:x}", frame_prefix(offset), offset.unsigned_abs()),
            Place::Global(address) => format!("g_{address:x}"),
        }
    }

    /// The declaration's type.
    pub fn spelling(&self) -> String {
        format!("uint{}_t", self.bits)
    }

    fn bytes(&self) -> (i128, i128) {
        let start = match self.place {
            Place::Frame(offset) => i128::from(offset),
            Place::Global(address) => i128::from(address),
        };
        if self.array > 0 {
            return (start, start + i128::from(self.array));
        }
        (start, start + i128::from(self.bits / 8))
    }
}

/// The prefix of a frame slot's name: `home` above the return address,
/// `local` below the entry stack pointer.
/// Whether `id`, read as a signed number of its width, is never negative:
/// its value is below 2^(width - 1) ([`value_bound`]).
pub(crate) fn never_negative(function: &Function, id: ValueId) -> bool {
    value_bound(function, id, 0).is_some_and(|bits| bits < u32::from(function.value(id).bits))
}

/// What [`Pass::reloaded`] finds.
struct Reloaded {
    /// The bytes reached through loaded frame addresses: offset stored,
    /// low, high.
    reached: Vec<(i64, i64, i64)>,
    /// The ranges indexed from loaded frame addresses.
    indexed: Vec<(i64, i64)>,
    /// A callee may be given a frame address.
    handed: bool,
    /// The loaded values that are frame addresses, with the (offset
    /// stored, step) each may be.
    loaded: HashMap<ValueId, Vec<(i64, i64)>>,
}

/// Recursion depth of [`value_bound`].
const MAX_BOUND_DEPTH: usize = 12;

/// A number of low bits that hold every value `id` may take (its value is
/// below 2^bits), from what computes it: a constant, a zero extension, a
/// mask, a logical right shift, and sums, products and left shifts of
/// such values. `None` where nothing bounds it: a parameter, a load, a
/// sign extension of a value that may be negative, a join (a loop's
/// counter may run on), or a computation too deep to follow.
fn value_bound(function: &Function, id: ValueId, depth: usize) -> Option<u32> {
    if depth > MAX_BOUND_DEPTH {
        return None;
    }
    let value = function.value(id);
    let width = u32::from(value.bits);
    let constant = |id: ValueId| match function.value(id).op {
        Op::Const(constant) => u64::try_from(constant.get()).ok(),
        _ => None,
    };
    let bits = |n: u64| 64 - n.leading_zeros();
    let bound = match value.op {
        Op::Const(constant) => bits(u64::try_from(constant.get()).ok()?),
        Op::Ext { signed: false, v } => value_bound(function, v, depth + 1)
            .unwrap_or(u32::from(function.value(v).bits))
            .min(u32::from(function.value(v).bits)),
        // The sign bit of the narrower value is clear: extended, it stays
        // the same number.
        Op::Ext { signed: true, v } => value_bound(function, v, depth + 1)
            .filter(|&bound| bound < u32::from(function.value(v).bits))?,
        Op::Bin(BinaryOp::And, a, b) => match (
            value_bound(function, a, depth + 1),
            value_bound(function, b, depth + 1),
        ) {
            (Some(a), Some(b)) => a.min(b),
            (Some(known), None) | (None, Some(known)) => known,
            (None, None) => return None,
        },
        Op::Bin(op @ (BinaryOp::ShiftRight | BinaryOp::X86ShiftRight), a, b) => {
            let shift = x86_count(op, constant(b)?, width).min(width);
            value_bound(function, a, depth + 1)
                .unwrap_or(width)
                .saturating_sub(shift)
        }
        Op::Bin(op @ (BinaryOp::ShiftLeft | BinaryOp::X86ShiftLeft), a, b) => {
            let shift = x86_count(op, constant(b)?, width);
            value_bound(function, a, depth + 1)?.checked_add(shift)?
        }
        Op::Bin(BinaryOp::Multiply, a, b) => value_bound(function, a, depth + 1)?
            .checked_add(value_bound(function, b, depth + 1)?)?,
        Op::Bin(BinaryOp::Add | BinaryOp::Or | BinaryOp::Xor, a, b) => {
            let (a, b) = (
                value_bound(function, a, depth + 1)?,
                value_bound(function, b, depth + 1)?,
            );
            if matches!(value.op, Op::Bin(BinaryOp::Add, ..)) {
                a.max(b) + 1
            } else {
                a.max(b)
            }
        }
        _ => return None,
    };
    // A bound above the width says nothing: the value may have wrapped.
    (bound <= width).then_some(bound)
}

/// The count a shift by `count` shifts by: an x86 shift masks it to 6
/// bits for a 64-bit operand and 5 bits otherwise.
fn x86_count(op: BinaryOp, count: u64, width: u32) -> u32 {
    match op {
        BinaryOp::X86ShiftLeft | BinaryOp::X86ShiftRight => {
            (count & if width == 64 { 63 } else { 31 }) as u32
        }
        _ => u32::try_from(count).unwrap_or(u32::MAX),
    }
}

fn frame_prefix(offset: i64) -> &'static str {
    if offset > 0 { "home" } else { "local" }
}

/// What the frame analysis needs from the library-types layer.
pub struct FrameInputs<'a> {
    /// Whether a frame address lies inside a declared stack buffer.
    pub in_buffer: &'a dyn Fn(ValueId) -> bool,
    /// The declared stack buffers: offset and size.
    pub buffers: Vec<(i64, u64)>,
    /// The width a typed pointer argument gives a stack slot.
    pub typed_slot: &'a dyn Fn(i64) -> Option<u16>,
    /// Whether a frame address value is passed to a call a library
    /// prototype types: the object is that prototype's, not laid out by
    /// its accesses.
    pub prototyped: &'a dyn Fn(ValueId) -> bool,
    /// The bytes above the return address the function owns as scratch:
    /// the 32-byte Microsoft x64 home space, from 8 to 0x28 bytes above the
    /// entry stack pointer, which the caller allocates for the callee to use
    /// for any purpose; 0 elsewhere.
    pub home: i64,
}

/// A sort key of a place.
fn place_key(place: Place) -> (u8, i128) {
    match place {
        Place::Frame(offset) => (0, i128::from(offset)),
        Place::Global(address) => (1, i128::from(address)),
    }
}

/// The layout of a frame object from `start` to `end` (bytes from the entry
/// stack pointer) as a structure, from the accesses of the frame (offset
/// and width): every access touching the object lies inside it, is an
/// integer of 8 to 64 bits at an offset from the start that is a multiple
/// of its width (C's natural alignment, so the layout needs no packing),
/// one width at each offset, no two overlapping; the object's size is a
/// multiple of the widest field's. None when nothing is accessed or the
/// accesses do not lay out so.
fn frame_structure(accesses: &[(i64, u16)], start: i64, end: i64) -> Option<Vec<StructField>> {
    let size = end.checked_sub(start)?;
    if size <= 0 || size > 0x10000 {
        return None;
    }
    let mut fields: Vec<StructField> = Vec::new();
    for &(at, bits) in accesses {
        let bytes = i64::from(bits / 8);
        if at >= end || at + bytes <= start {
            continue;
        }
        if at < start || at + bytes > end || !matches!(bits, 8 | 16 | 32 | 64) {
            return None;
        }
        let offset = at - start;
        if offset % bytes != 0 {
            return None;
        }
        let field = StructField {
            offset: offset as u64,
            bits,
            pointee: None,
        };
        if !fields.contains(&field) {
            fields.push(field);
        }
    }
    if fields.is_empty() || fields.len() > structs::MAX_FIELDS {
        return None;
    }
    fields.sort_by_key(|field| field.offset);
    let overlap = fields
        .windows(2)
        .any(|pair| pair[0].offset + u64::from(pair[0].bits / 8) > pair[1].offset);
    let widest = fields.iter().map(|field| i64::from(field.bits / 8)).max()?;
    (!overlap && size % widest == 0).then_some(fields)
}

/// Globals are named from this address up: lower constants are no data.
const MIN_GLOBAL: u128 = 0x1000;

impl Pass<'_> {
    /// The frame slots and fixed-address globals the text can name, and
    /// the address values that name them.
    ///
    /// Frame slots: every value the function computes from the entry stack
    /// pointer must be read only as the address of a load or store, as a
    /// further constant step (itself such a value), as an argument inside a
    /// declared stack buffer, or as an argument to a call whose prototype
    /// types the slot it points at (the slot is then `&local_N`, of that
    /// type's width). An address passed, stored or joined is the address of
    /// one object (below); one a variable is added to, compared, or
    /// subtracted from another value makes every byte from the lowest
    /// pointer computed from it up stay memory (`Pass::derived`). Any other use (a mask, a
    /// variable subtracted from it, an operation the text does not follow),
    /// or an instruction whose effects on memory are not modeled, leaves the
    /// whole frame as memory: it could reach any slot. A slot is
    /// named when it lies below the entry stack pointer or in the Microsoft
    /// x64 home space (`home_8` .. `home_20`), every access to
    /// it has one offset and width, no other access or buffer overlaps it,
    /// and (unless its address is taken) every path to a load of it stores
    /// it first: C leaves an automatic variable read before any assignment
    /// undefined, where the machine reads what the stack held.
    ///
    /// Globals: a load or store at a constant address no symbol names,
    /// every access to it of one width and no other access overlapping it,
    /// is `g_<address>`, declared `extern`: the name stands for the object
    /// at that address, so other code's accesses to it are still the same
    /// memory.
    fn named_memory(
        &self,
        calls: &CallTable,
        sp: Option<VarId>,
        frame: Option<&FrameInputs<'_>>,
        exact: bool,
        structs: Option<u64>,
        inferred: &mut Inferred,
    ) {
        let function = self.function;
        // (place, width, address value) of each access.
        let mut accesses: Vec<(Place, u16, ValueId)> = Vec::new();
        // (offset, width, address value, array bytes) of each slot passed
        // by address.
        let mut taken: Vec<(i64, u16, ValueId, u32)> = Vec::new();
        // Frame addresses passed to calls: the offset and the value.
        let mut escapes: Vec<(i64, ValueId)> = Vec::new();
        // Frame addresses a variable is added to or that are compared: the
        // lowest and highest offset of the pointers computed from them.
        let mut arith: Vec<(i64, i64)> = Vec::new();
        let mut frame_ok = sp.is_some() && frame.is_some();
        // Bytes reached through frame addresses loaded back from the frame:
        // the offset let go of and the range reached from it.
        let mut reloads: Vec<(i64, i64, i64)> = Vec::new();
        // A callee may be given a frame address: it may write any byte of
        // the frame, as nothing bounds the object it is given.
        let mut handed = false;
        // The bytes bounded copies reach: memory.
        let mut copied: Vec<(i64, i64)> = Vec::new();
        // The loaded values that are frame addresses.
        let mut loaded: HashMap<ValueId, Vec<(i64, i64)>> = HashMap::new();
        let mut seen: HashMap<ValueId, ()> = HashMap::new();
        for block in &function.blocks {
            for &id in block.phis.iter().chain(&block.body) {
                let value = function.value(id);
                let (address, bits) = match value.op {
                    Op::Load { addr, .. } => (addr, value.bits),
                    Op::Store { addr, v, .. } => (addr, function.value(v).bits),
                    _ => continue,
                };
                if !matches!(bits, 8 | 16 | 32 | 64) {
                    continue;
                }
                if let Op::Const(constant) = function.value(address).op
                    && self.tree.var(address).is_none()
                    && calls.constants.get(address).is_none()
                    && super::address_constants::may_be_address(function, address)
                {
                    let constant = constant.get();
                    if constant >= MIN_GLOBAL && constant <= u128::from(u64::MAX) {
                        accesses.push((Place::Global(constant as u64), bits, address));
                    }
                }
            }
        }
        // Frame addresses variables start from, and those compared with.
        let mut walked: Vec<i64> = Vec::new();
        let mut ends: Vec<i64> = Vec::new();
        // Every frame address and how it is used.
        if let (Some(sp), Some(frame)) = (sp, frame) {
            // A frame address kept in a frame slot and loaded back (a pointer
            // variable at -O0): what is reached through the loaded value
            // must stay inside the object the address was let go of as, or
            // be the memory from it up.
            match self.reloaded(calls, sp) {
                Some(found) => {
                    reloads = found.reached;
                    arith.extend(found.indexed);
                    handed = found.handed;
                    loaded = found.loaded;
                }
                None => frame_ok = false,
            }
            // Frame addresses given only to bounded copies: the bytes each
            // reaches stay memory, and no object is let go of.
            let mut copies: HashMap<ValueId, Option<i64>> = HashMap::new();
            for (index, value) in function.values.iter().enumerate() {
                let id = index as ValueId;
                if !matches!(value.op, Op::Call(_)) {
                    continue;
                }
                let Some(recovered) = calls.of_value(id) else {
                    continue;
                };
                let bounded = self.bounded_copy(calls, id, sp, &loaded);
                for arg in &recovered.args {
                    let size = bounded.as_ref().and_then(|reached| {
                        reached
                            .iter()
                            .find(|&&(value, ..)| value == arg.value)
                            .map(|&(_, low, high)| high - low)
                    });
                    let entry = copies.entry(arg.value).or_insert(size);
                    *entry = match (*entry, size) {
                        (Some(a), Some(b)) => Some(a.max(b)),
                        _ => None,
                    };
                }
            }
            for (index, _) in function.values.iter().enumerate() {
                let id = index as ValueId;
                let Some(offset) = super::calls::entry_stack_offset(function, id, sp) else {
                    continue;
                };
                if seen.insert(id, ()).is_some() {
                    continue;
                }
                for &user in self.printed.get(&id).map_or(&[][..], Vec::as_slice) {
                    match user {
                        User::Value(reader) => {
                            if let Some(bits) = self.access_width(reader, id) {
                                if matches!(bits, 8 | 16 | 32 | 64) {
                                    accesses.push((Place::Frame(offset), bits, id));
                                } else {
                                    // A vector access: the slot stays memory.
                                    accesses.push((Place::Frame(offset), bits, id));
                                }
                                continue;
                            }
                            let step = matches!(function.value(reader).op, Op::Bin(..))
                                && super::calls::entry_stack_offset(function, reader, sp).is_some();
                            if step {
                                continue;
                            }
                            // Joined into a variable: the address of one
                            // object unless the variable walks down from it.
                            if matches!(function.value(reader).op, Op::Phi { .. }) {
                                match self.derived(reader, id) {
                                    Some((low, _)) if low >= 0 => {
                                        walked.push(offset);
                                        if !(frame.in_buffer)(id) {
                                            escapes.push((offset, id));
                                        }
                                    }
                                    Some((low, high)) => arith.push((offset + low, offset + high)),
                                    None => frame_ok = false,
                                }
                                continue;
                            }
                            // Passed to a call or stored: the address of one
                            // object.
                            let kept = match function.value(reader).op {
                                Op::Store { addr, v, .. } => v == id && addr != id,
                                _ => self.passes(reader, id),
                            };
                            if kept {
                                let stored = matches!(function.value(reader).op, Op::Store { .. });
                                if let Some(&Some(size)) = copies.get(&id).filter(|_| !stored) {
                                    copied.push((offset, offset + size));
                                } else if !(frame.in_buffer)(id) {
                                    escapes.push((offset, id));
                                }
                                continue;
                            }
                            if matches!(function.value(reader).op, Op::Cmp { .. }) {
                                ends.push(offset);
                            }
                            // Arithmetic or a comparison: only the object
                            // the computed pointers point into stays
                            // memory. Anything else may reach any slot.
                            match self.derived(reader, id) {
                                Some((low, high)) => arith.push((offset + low, offset + high)),
                                None => frame_ok = false,
                            }
                        }
                        User::Argument => {
                            if let Some(&Some(size)) = copies.get(&id) {
                                copied.push((offset, offset + size));
                            } else if !(frame.in_buffer)(id) {
                                escapes.push((offset, id));
                            }
                        }
                        User::Whole(_) => arith.push((offset, offset)),
                    }
                }
            }
            // `for (p = a; p != a + 4; p++)`: where a pointer stops is no
            // other object, and it may read there before it does. No name
            // stands for bytes the comparison counts from the stack pointer.
            for &end in &ends {
                if let Some(&start) = walked.iter().filter(|&&start| start <= end).min() {
                    arith.push((start, end));
                }
            }
            // A slot promoted to a value of its own is no plain memory, and
            // an instruction whose effects on memory are not modeled may
            // write any. One that changes registers only reaches no slot.
            if function.values.iter().any(|value| {
                matches!(
                    value.op,
                    Op::SlotAddr(_) | Op::OpaqueEffect { memory: true, .. }
                )
            }) {
                frame_ok = false;
            }
        }
        // A frame address loaded back reaches only an object the function
        // let go of.
        if reloads
            .iter()
            .any(|&(base, ..)| !escapes.iter().any(|&(offset, _)| offset == base))
        {
            frame_ok = false;
        }
        if !frame_ok {
            accesses.retain(|(place, ..)| matches!(place, Place::Global(_)));
            escapes.clear();
            arith.clear();
            reloads.clear();
        }
        // A frame address passed to a call, stored or kept in a variable is
        // the address of one object. Where a prototype gives the pointer a
        // sized type, the object is that type's bytes. Otherwise it may be an
        // aggregate the callee fills: it reaches up to the next frame address
        // the function lets go of, the next slot of a hidden save, or the
        // entry stack pointer (the end of the home space for an address in
        // it). Every byte of it stays memory, unless it is exactly the slot
        // at the address (one width, the next object starting right after
        // it, or padding up to it): that slot is the object, `&local_N`; or
        // nothing accesses it, and it is a byte array of its whole extent,
        // `uint8_t local_N[size]` (the size is bounded only by the frame
        // layout, which the text's assumptions say). Where a callee may be
        // given a frame address, nothing bounds what it reads and writes:
        // every object let go of stays memory, and so does every slot whose
        // value may live across such a call (`read_across_call`).
        let mut refused: Vec<(i128, i128)> = copied
            .iter()
            .map(|&(low, high)| (i128::from(low), i128::from(high)))
            .collect();
        // The struct-types layer: frame objects passed by address and
        // accessed at several offsets, laid out as structures: start, end,
        // the address values passed and fields.
        let mut objects: Vec<(i64, i64, Vec<ValueId>, Vec<StructField>)> = Vec::new();
        // A frame address loaded back reaches bytes outside the object it
        // was let go of as: the whole frame stays memory.
        let mut overrun = false;
        if !escapes.is_empty() || !arith.is_empty() {
            let mut lets_go: Vec<i64> = escapes
                .iter()
                .map(|&(offset, _)| offset)
                .chain(arith.iter().map(|&(low, _)| low))
                .collect();
            lets_go.sort_unstable();
            lets_go.dedup();
            let frame_accesses: Vec<(i64, u16)> = accesses
                .iter()
                .filter_map(|&(place, bits, _)| match place {
                    Place::Frame(offset) => Some((offset, bits)),
                    Place::Global(_) => None,
                })
                .collect();
            // The top of the object an address in the frame points into:
            // the entry stack pointer, or the end of the home space.
            let home = frame.map_or(0, |frame| frame.home);
            let top = |offset: i64| {
                if home > 0 && (8..8 + home).contains(&offset) {
                    8 + home
                } else {
                    0
                }
            };
            // The slots of hidden saves and spills: no object reaches over
            // them.
            let saves: Vec<i64> = function
                .values
                .iter()
                .enumerate()
                .filter(|&(id, _)| self.tree.kind.get(id) == Some(&emit::Kind::HiddenSave))
                .filter_map(|(_, value)| match value.op {
                    Op::Store { addr, .. } => {
                        sp.and_then(|sp| super::calls::entry_stack_offset(function, addr, sp))
                    }
                    _ => None,
                })
                .collect();
            let bottom = sp.and_then(|sp| self.locals_bottom(calls, sp));
            for &(offset, address) in &escapes {
                let typed = frame
                    .and_then(|frame| (frame.typed_slot)(offset))
                    .map(|bits| i64::from(bits / 8));
                let reach = lets_go
                    .iter()
                    .copied()
                    .find(|&other| other > offset)
                    .unwrap_or(top(offset))
                    .min(top(offset));
                let end = match typed {
                    Some(bytes) => offset + bytes,
                    None => saves
                        .iter()
                        .copied()
                        .filter(|&save| save > offset)
                        .fold(reach, i64::min),
                };
                overrun |= reloads
                    .iter()
                    .any(|&(base, low, high)| base == offset && (low < offset || high > end));
                // An object a callee may be given stays memory: the callee
                // may reach beyond it. Unless it is all of the function's
                // locals: the only object let go of, from the lowest byte
                // above the outgoing arguments of every call (which hold no
                // object) up to a save or the top of its frame part, with
                // every access to the frame inside it. A callee can then
                // reach no byte the text keeps elsewhere.
                let sole = typed.is_none()
                    && offset < 0
                    && arith.is_empty()
                    && reloads.is_empty()
                    && escapes.iter().all(|&(other, _)| other == offset)
                    && bottom == Some(offset)
                    && frame_accesses
                        .iter()
                        .all(|&(at, bits)| at >= offset && at + i64::from(bits / 8) <= end);
                if handed && !sole {
                    refused.push((i128::from(offset), i128::from(end.max(offset + 1))));
                    continue;
                }
                let mut widths: Vec<u16> = Vec::new();
                let mut elsewhere = false;
                for &(at, bits) in &frame_accesses {
                    let last = at + i64::from(bits / 8);
                    if at == offset {
                        widths.push(bits);
                    } else if at < end && last > offset {
                        elsewhere = true;
                    }
                }
                widths.sort_unstable();
                widths.dedup();
                match widths[..] {
                    // An address in the home space whose object reaches
                    // the end of it may be a variadic function's
                    // `va_start`: the callee reads on into the incoming
                    // stack arguments.
                    _ if typed.is_none() && home > 0 && offset > 0 && reach == top(offset) => {
                        refused.push((i128::from(offset), i128::from(end.max(offset + 1))));
                    }
                    // The slot is the whole object: C passes the address
                    // of an object of exactly the bytes the callee may use.
                    [bits] if !elsewhere && offset + i64::from(bits / 8) == end => {
                        taken.push((offset, bits, address, 0));
                    }
                    // Bytes up to the next 8-byte boundary that nothing
                    // accesses may be the padding after a narrower slot or
                    // the rest of a wider object the callee fills: the
                    // object is laid out to its whole extent, never
                    // declared narrower than the callee may use.
                    [_] if !elsewhere
                        && typed.is_none()
                        && end.rem_euclid(8) == 0
                        && end - offset <= 8 =>
                    {
                        match structs.and_then(|_| frame_structure(&frame_accesses, offset, end)) {
                            Some(fields) => {
                                match objects.iter_mut().find(|object| object.0 == offset) {
                                    Some(object) => object.2.push(address),
                                    None => objects.push((offset, end, vec![address], fields)),
                                }
                            }
                            None => {
                                refused.push((i128::from(offset), i128::from(end.max(offset + 1))))
                            }
                        }
                    }
                    // Nothing accesses the object and it is one 8-byte
                    // slot up to the next address let go of: the slot.
                    [] if !elsewhere
                        && typed.is_none()
                        && end - offset == 8
                        && end != top(offset)
                        && offset.rem_euclid(8) == 0 =>
                    {
                        taken.push((offset, 64, address, 0));
                    }
                    // Nothing accesses the object: its extent is unknown
                    // but for the frame layout, which bounds it by the next
                    // address let go of, a save, or the top of the frame
                    // part it lies in. It is that many bytes, never a
                    // narrower slot a callee could overrun.
                    [] if !elsewhere && typed.is_none() && end > offset => {
                        taken.push((offset, 8, address, (end - offset) as u32));
                    }
                    _ => match structs.and_then(|_| {
                        frame_structure(&frame_accesses, offset, end).filter(|_| {
                            typed.is_none()
                                && !frame.is_some_and(|frame| (frame.prototyped)(address))
                        })
                    }) {
                        Some(fields) => {
                            match objects.iter_mut().find(|object| object.0 == offset) {
                                Some(object) => object.2.push(address),
                                None => objects.push((offset, end, vec![address], fields)),
                            }
                        }
                        None => refused.push((i128::from(offset), i128::from(end.max(offset + 1)))),
                    },
                }
            }
            // A pointer computed from a frame address with a variable may
            // point anywhere from the lowest of them up: a constant folded
            // into the index (`buf[n - 1]` at `buf - 1 + n`) puts the lowest
            // below the object it indexes, so no address let go of bounds
            // it. Everything from there to the top of the frame part stays
            // memory.
            for &(low, high) in &arith {
                let end = top(low).max(high + 16);
                refused.push((i128::from(low), i128::from(end)));
            }
            if overrun {
                accesses.retain(|(place, ..)| matches!(place, Place::Global(_)));
                taken.clear();
                objects.clear();
            } else {
                inferred.arithmetic_assumed = !arith.is_empty();
            }
        }
        // The candidate places, each with one width.
        let mut named: Vec<Named> = Vec::new();
        // Further widths of frame places (exact casts).
        let mut multi: Vec<(Place, u16)> = Vec::new();
        let mut add = |place: Place, bits: u16, is_taken: bool, array: u32| {
            let candidate = Named {
                place,
                bits,
                taken: is_taken,
                split: false,
                array,
                structure: None,
            };
            match named.iter_mut().find(|known| known.place == place) {
                Some(known) if known.bits == bits && known.array == array => {
                    known.taken |= is_taken
                }
                Some(known) => {
                    // The exact-casts layer: a frame slot reused at several
                    // integer widths is decided below, by what each load
                    // reads.
                    let reused = exact
                        && matches!(place, Place::Frame(_))
                        && !is_taken
                        && !known.taken
                        && matches!(bits, 8 | 16 | 32 | 64)
                        && matches!(known.bits, 8 | 16 | 32 | 64);
                    if reused {
                        multi.push((place, bits));
                    } else {
                        refused.push(known.bytes());
                        refused.push(candidate.bytes());
                    }
                }
                None => named.push(candidate),
            }
        };
        let inside = |place: Place| match place {
            Place::Frame(at) => objects
                .iter()
                .any(|&(start, end, ..)| (start..end).contains(&at)),
            Place::Global(_) => false,
        };
        for &(place, bits, _) in &accesses {
            if !inside(place) {
                add(place, bits, false, 0);
            }
        }
        for &(offset, bits, _, array) in &taken {
            add(Place::Frame(offset), bits, true, array);
        }
        // A place reused at several widths: each width is a slot of its
        // own, provided no access of it is taken and every load reads the
        // store of its own width (`reads_other_writes`, below).
        multi.sort_unstable_by_key(|&(place, bits)| (place_key(place), bits));
        multi.dedup();
        let mut splits: Vec<Named> = Vec::new();
        for known in named.iter_mut() {
            let extra: Vec<u16> = multi
                .iter()
                .filter(|&&(place, bits)| place == known.place && bits != known.bits)
                .map(|&(_, bits)| bits)
                .collect();
            if extra.is_empty() {
                continue;
            }
            // A call may read the slot whole (a stack argument): one name
            // per width would hide that a narrower store leaves the bytes
            // above it as they were.
            let called = sp.is_some_and(|sp| {
                let widest = extra.iter().copied().fold(known.bits, u16::max);
                let Place::Frame(offset) = known.place else {
                    return false;
                };
                accesses.iter().any(|&(place, bits, address)| {
                    place == known.place
                        && bits < widest
                        && self.function.values.iter().enumerate().any(|(id, value)| {
                            matches!(value.op, Op::Store { addr, v, .. }
                                if addr == address && self.function.value(v).bits == bits)
                                && call_may_read(self.function, sp, id as ValueId, offset, widest)
                        })
                })
            });
            if known.taken || called {
                refused.push(known.bytes());
                for &bits in &extra {
                    refused.push(Named { bits, ..*known }.bytes());
                }
                continue;
            }
            known.split = true;
            for bits in extra {
                splits.push(Named {
                    place: known.place,
                    bits,
                    taken: false,
                    split: true,
                    array: 0,
                    structure: None,
                });
            }
        }
        named.extend(splits);
        // Structure objects, numbered after the struct-types layer's
        // structures when they are kept (below).
        for (index, (start, end, ..)) in objects.iter().enumerate() {
            named.push(Named {
                place: Place::Frame(*start),
                bits: 8,
                taken: true,
                split: false,
                array: (end - start) as u32,
                structure: Some(index as u16),
            });
        }
        if let Some(frame) = frame {
            for &(offset, size) in &frame.buffers {
                refused.push((i128::from(offset), i128::from(offset) + i128::from(size)));
            }
        }
        let overlaps = |a: (i128, i128), b: (i128, i128)| a.0 < b.1 && b.0 < a.1;
        let frame_part = |named: &Named| matches!(named.place, Place::Frame(_));
        let all = named.clone();
        let home = i128::from(frame.map_or(0, |frame| frame.home));
        named.retain(|candidate| {
            // A place reused at several widths is named at all of them or
            // at none: a load of the wide one that stays memory does not
            // read what a narrow store left in a variable.
            let bytes = all
                .iter()
                .filter(|other| other.place == candidate.place)
                .map(Named::bytes)
                .max_by_key(|bytes| bytes.1)
                .unwrap_or_else(|| candidate.bytes());
            let below = match candidate.place {
                Place::Frame(_) => {
                    bytes.1 <= 0 || (home > 0 && bytes.0 >= 8 && bytes.1 <= 8 + home)
                }
                Place::Global(_) => true,
            };
            below
                && matches!(candidate.bits, 8 | 16 | 32 | 64)
                && !refused.iter().any(|&other| overlaps(bytes, other))
                && !all.iter().any(|other| {
                    other.place != candidate.place
                        && frame_part(other) == frame_part(candidate)
                        && overlaps(bytes, other.bytes())
                })
        });
        // A place of several widths is named at all of them or at none: a
        // load of a width that stays memory may read a store of another.
        let partly: Vec<Place> = all
            .iter()
            .filter(|known| {
                known.split
                    && !named
                        .iter()
                        .any(|kept| kept.place == known.place && kept.bits == known.bits)
            })
            .map(|known| known.place)
            .collect();
        named.retain(|candidate| !candidate.split || !partly.contains(&candidate.place));
        // Every load of a slot whose address is not taken is preceded on
        // every path by a store to it.
        let uninitialised = if exact {
            self.reads_other_writes(&named, sp)
        } else {
            self.read_before_written(&named, sp)
        };
        named.retain(|candidate| candidate.taken || !uninitialised.contains(&candidate.place));
        // A callee given a frame address may read and write any byte of the
        // frame: a slot whose value may live across such a call stays
        // memory.
        if handed {
            let clobbered = self.read_across_call(calls, &named, sp, &loaded);
            named.retain(|candidate| {
                candidate.taken
                    || candidate.structure.is_some()
                    || !clobbered.contains(&candidate.place)
            });
        }
        // The structure objects kept: their definitions and field accesses.
        for (index, candidate) in named.iter_mut().enumerate() {
            let (Some(object), Some(entry)) = (candidate.structure, structs) else {
                continue;
            };
            let (start, _, addresses, fields) = &objects[usize::from(object)];
            for &address in addresses {
                inferred.named_at.insert(address, index);
                inferred.taken.insert(address);
            }
            let number = inferred.structs.len();
            inferred.structs.push(StructDef {
                name: format!("s_{entry:x}_{}", number + 1),
                fields: fields.clone(),
                accesses: 0,
                size: Some(u64::from(candidate.array)),
            });
            candidate.structure = u16::try_from(number).ok();
            for &(place, _, address) in &accesses {
                if let Place::Frame(at) = place
                    && at >= *start
                    && at < start + i64::from(candidate.array)
                {
                    inferred
                        .frame_fields
                        .insert(address, (index, (at - start) as u64));
                }
            }
            if let Some(structure) = inferred.structs.last_mut() {
                structure.accesses = accesses
                    .iter()
                    .filter(|&&(place, ..)| {
                        matches!(place, Place::Frame(at)
                            if at >= *start && at < start + i64::from(candidate.array))
                    })
                    .count();
            }
        }
        for (index, candidate) in named.iter().enumerate() {
            if candidate.structure.is_some() {
                continue;
            }
            for &(place, bits, address) in &accesses {
                if place == candidate.place && bits == candidate.bits {
                    if candidate.split {
                        inferred.split_at.insert((address, bits), index);
                    } else {
                        inferred.named_at.insert(address, index);
                    }
                }
            }
            for &(offset, _, address, _) in &taken {
                if Place::Frame(offset) == candidate.place {
                    inferred.named_at.insert(address, index);
                    inferred.taken.insert(address);
                }
            }
        }
        inferred.layout_sized = named.iter().any(|candidate| candidate.array > 0);
        inferred.named = named;
    }

    /// The exact-casts layer's form of [`Pass::read_before_written`]: the
    /// frame places among `named` some load of which reads, on some path,
    /// no store, or a last store to the place of another width. A place
    /// passes when every load of each width reads, on every path, a last
    /// store to the place made at that width: its widths then hold the
    /// values of separate objects, one per width.
    fn reads_other_writes(&self, named: &[Named], sp: Option<VarId>) -> Vec<Place> {
        const NONE: u16 = 0;
        const CONFLICT: u16 = u16::MAX;
        let Some(sp) = sp else {
            return Vec::new();
        };
        let function = self.function;
        // The places, each with its widths.
        let mut places: Vec<(i64, Vec<u16>)> = Vec::new();
        for candidate in named.iter().filter(|candidate| !candidate.taken) {
            if let Place::Frame(offset) = candidate.place {
                match places.iter_mut().find(|(at, _)| *at == offset) {
                    Some((_, widths)) => widths.push(candidate.bits),
                    None => places.push((offset, vec![candidate.bits])),
                }
            }
        }
        if places.is_empty() {
            return Vec::new();
        }
        let place_of = |address: ValueId, bits: u16| {
            let offset = super::calls::entry_stack_offset(function, address, sp)?;
            places
                .iter()
                .position(|(at, widths)| *at == offset && widths.contains(&bits))
        };
        // The width of the last store to each place, NONE before any, and
        // CONFLICT where paths disagree.
        let blocks = &function.blocks;
        let mut out: Vec<Option<Vec<u16>>> = vec![None; blocks.len()];
        let mut bad = vec![false; places.len()];
        for round in 0..=blocks.len() + 1 {
            let mut changed = false;
            for (index, block) in blocks.iter().enumerate() {
                let mut current = if index == 0 {
                    vec![NONE; places.len()]
                } else {
                    let mut meet: Option<Vec<u16>> = None;
                    for &pred in &block.preds {
                        if let Some(Some(set)) = out.get(pred as usize) {
                            meet = Some(match meet {
                                None => set.clone(),
                                Some(known) => known
                                    .iter()
                                    .zip(set)
                                    .map(|(a, b)| if a == b { *a } else { CONFLICT })
                                    .collect(),
                            });
                        }
                    }
                    match meet {
                        Some(meet) => meet,
                        None => continue,
                    }
                };
                for &id in &block.body {
                    let value = function.value(id);
                    match value.op {
                        Op::Store { addr, v, .. } => {
                            let bits = function.value(v).bits;
                            if let Some(place) = place_of(addr, bits) {
                                current[place] = bits;
                            }
                        }
                        Op::Load { addr, .. } => {
                            if let Some(place) = place_of(addr, value.bits)
                                && current[place] != value.bits
                                && round > 0
                            {
                                bad[place] = true;
                            }
                        }
                        _ => {}
                    }
                }
                if out[index].as_ref() != Some(&current) {
                    out[index] = Some(current);
                    changed = true;
                }
            }
            if !changed && round > 0 {
                break;
            }
        }
        places
            .iter()
            .zip(bad)
            .filter(|(_, bad)| *bad)
            .map(|(&(offset, _), _)| Place::Frame(offset))
            .collect()
    }

    /// The frame slots among `named` some load reads on a path that has
    /// not stored them.
    /// The frame slots of `named` a call that may reach the frame may read
    /// or write: a slot a store may reach such a call with, or a load may
    /// read after one with no store to the whole slot since. A call may
    /// reach the frame when it is given a frame address (other than a
    /// bounded copy, [`Self::bounded_copy`]), or once a frame address was
    /// passed to a call or stored outside the frame on a path to it. From
    /// then on an access through a pointer the function got from memory or
    /// a call ([`Self::foreign`]) may be one into the frame a callee handed
    /// back: a load counts as a call reading every slot, a store as one
    /// writing every slot.
    fn read_across_call(
        &self,
        calls: &CallTable,
        named: &[Named],
        sp: Option<VarId>,
        loaded: &HashMap<ValueId, Vec<(i64, i64)>>,
    ) -> Vec<Place> {
        let Some(sp) = sp else {
            return Vec::new();
        };
        let function = self.function;
        let slots: Vec<(i64, i64)> = named
            .iter()
            .filter_map(|candidate| match candidate.place {
                Place::Frame(offset) => Some((offset, offset + i64::from(candidate.bits / 8))),
                Place::Global(_) => None,
            })
            .collect();
        if slots.is_empty() {
            return Vec::new();
        }
        let frame_address = |id: ValueId| self.frame_related(id, sp, loaded);
        let overlaps = |address: ValueId, bits: u16| {
            let at = super::calls::entry_stack_offset(function, address, sp);
            slots.iter().map(move |&(low, high)| {
                at.map(|at| {
                    let last = at + i64::from(bits / 8);
                    (at < high && last > low, at <= low && last >= high)
                })
                .unwrap_or((false, false))
            })
        };
        // Per slot: a store since the last call that may reach the frame
        // (`stored`), and such a call since the last store to the whole
        // slot (`called`).
        #[derive(Clone, PartialEq)]
        struct State {
            gone: bool,
            stored: Vec<bool>,
            called: Vec<bool>,
        }
        let blocks = &function.blocks;
        let mut out: Vec<Option<State>> = vec![None; blocks.len()];
        let mut bad = vec![false; slots.len()];
        for _ in 0..=blocks.len() + 1 {
            let mut changed = false;
            for (index, block) in blocks.iter().enumerate() {
                let mut state = if index == 0 {
                    State {
                        gone: false,
                        stored: vec![false; slots.len()],
                        called: vec![false; slots.len()],
                    }
                } else {
                    let mut meet: Option<State> = None;
                    for &pred in &block.preds {
                        if let Some(Some(set)) = out.get(pred as usize) {
                            meet = Some(match meet {
                                None => set.clone(),
                                Some(known) => State {
                                    gone: known.gone || set.gone,
                                    stored: known
                                        .stored
                                        .iter()
                                        .zip(&set.stored)
                                        .map(|(a, b)| *a || *b)
                                        .collect(),
                                    called: known
                                        .called
                                        .iter()
                                        .zip(&set.called)
                                        .map(|(a, b)| *a || *b)
                                        .collect(),
                                },
                            });
                        }
                    }
                    match meet {
                        Some(meet) => meet,
                        None => continue,
                    }
                };
                for &id in &block.body {
                    let value = function.value(id);
                    match &value.op {
                        Op::Store { addr, v, .. } => {
                            for (slot, (touches, covers)) in
                                overlaps(*addr, function.value(*v).bits).enumerate()
                            {
                                state.stored[slot] |= touches;
                                if covers {
                                    state.called[slot] = false;
                                }
                            }
                            // Kept in the frame, a frame address reaches a
                            // callee only when the function passes it on.
                            let in_frame = super::calls::entry_stack_offset(function, *addr, sp)
                                .is_some()
                                || frame_address(*addr);
                            state.gone |= frame_address(*v) && !in_frame;
                            // A write through a pointer a callee may have
                            // handed back may change any slot.
                            if state.gone && !in_frame && self.foreign(*addr) {
                                state.called.fill(true);
                            }
                        }
                        Op::Load { addr, .. } => {
                            for (slot, (touches, _)) in overlaps(*addr, value.bits).enumerate() {
                                bad[slot] |= touches && state.called[slot];
                            }
                            // A read through such a pointer may read any.
                            let in_frame = super::calls::entry_stack_offset(function, *addr, sp)
                                .is_some()
                                || frame_address(*addr);
                            if state.gone && !in_frame && self.foreign(*addr) {
                                for (bad, &stored) in bad.iter_mut().zip(&state.stored) {
                                    *bad |= stored;
                                }
                            }
                        }
                        Op::Call(_) => {
                            if self.bounded_copy(calls, id, sp, loaded).is_some() {
                                continue;
                            }
                            state.gone |= self.given_frame(calls, id, sp, loaded);
                            if state.gone {
                                for (bad, stored) in bad.iter_mut().zip(&mut state.stored) {
                                    *bad |= std::mem::take(stored);
                                }
                                state.called.fill(true);
                            }
                        }
                        _ => {}
                    }
                }
                let state = Some(state);
                if out[index] != state {
                    out[index] = state;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        slots
            .iter()
            .zip(bad)
            .filter(|(_, bad)| *bad)
            .map(|(&(offset, _), _)| Place::Frame(offset))
            .collect()
    }

    fn read_before_written(&self, named: &[Named], sp: Option<VarId>) -> Vec<Place> {
        let Some(sp) = sp else {
            return Vec::new();
        };
        let function = self.function;
        let slots: Vec<(i64, u16)> = named
            .iter()
            .filter(|candidate| !candidate.taken)
            .filter_map(|candidate| match candidate.place {
                Place::Frame(offset) => Some((offset, candidate.bits)),
                Place::Global(_) => None,
            })
            .collect();
        if slots.is_empty() {
            return Vec::new();
        }
        let slot_of = |address: ValueId, bits: u16| {
            let offset = super::calls::entry_stack_offset(function, address, sp)?;
            slots.iter().position(|&slot| slot == (offset, bits))
        };
        let blocks = &function.blocks;
        let mut out: Vec<Option<Vec<bool>>> = vec![None; blocks.len()];
        let mut bad = vec![false; slots.len()];
        for round in 0..=blocks.len() + 1 {
            let mut changed = false;
            for (index, block) in blocks.iter().enumerate() {
                let mut current = if index == 0 {
                    vec![false; slots.len()]
                } else {
                    let mut meet: Option<Vec<bool>> = None;
                    for &pred in &block.preds {
                        if let Some(Some(set)) = out.get(pred as usize) {
                            meet = Some(match meet {
                                None => set.clone(),
                                Some(known) => {
                                    known.iter().zip(set).map(|(a, b)| *a && *b).collect()
                                }
                            });
                        }
                    }
                    match meet {
                        Some(meet) => meet,
                        None => continue,
                    }
                };
                for &id in &block.body {
                    let value = function.value(id);
                    match value.op {
                        Op::Store { addr, v, .. } => {
                            if let Some(slot) = slot_of(addr, function.value(v).bits) {
                                current[slot] = true;
                            }
                        }
                        Op::Load { addr, .. } => {
                            if let Some(slot) = slot_of(addr, value.bits)
                                && !current[slot]
                                && round > 0
                            {
                                bad[slot] = true;
                            }
                        }
                        _ => {}
                    }
                }
                if out[index].as_ref() != Some(&current) {
                    out[index] = Some(current);
                    changed = true;
                }
            }
            if !changed && round > 0 {
                break;
            }
        }
        slots
            .iter()
            .zip(bad)
            .filter(|(_, bad)| *bad)
            .map(|(&(offset, _), _)| Place::Frame(offset))
            .collect()
    }
}

/// Whether a call (or a tail call) may read what `store` wrote into the
/// frame slot of `bits` at entry offset `offset`: walking back from the
/// memory it is given reaches the store before a store that writes the
/// whole slot again (`calls::may_follow`).
fn call_may_read(function: &Function, sp: VarId, store: ValueId, offset: i64, bits: u16) -> bool {
    let bytes = (offset, i64::from(bits.div_ceil(8)));
    let reads = |memory: ValueId| super::calls::may_follow(function, sp, memory, store, bytes);
    function.values.iter().any(|value| match &value.op {
        Op::Call(site) => reads(site.mem),
        _ => false,
    }) || function.blocks.iter().any(|block| match &block.term {
        super::hir::Terminator::TailCall { site, .. } => reads(site.mem),
        _ => false,
    })
}
