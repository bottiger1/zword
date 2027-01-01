//! Statement tree of the C-like emitter.
//!
//! The emitter turns simplified HIR into a tree of statements and control
//! constructs, which `emit_text` prints and `eval::run_tree` executes. The
//! tree is the single description of the output: text and evaluation both
//! walk it, so a test that runs the tree runs the structure that is
//! printed.
//!
//! Three decisions shape the tree.
//!
//! Variables. A value read more than once, read in another block, or
//! merged at a join gets a variable. A join's value (phi) is one variable
//! that every incoming path assigns: either the value flowing in is
//! computed straight into it, when the two can share a variable without
//! one overwriting the other while it is still needed, or a copy is placed
//! on the edge. Copies of one edge are parallel: they are ordered so that
//! none reads a variable an earlier one wrote, through fresh temporaries
//! when they form a cycle.
//!
//! Expressions. A pure value with exactly one reader in its own block is
//! folded into that reader, up to a size bound. Folding moves evaluation
//! later, so a folded tree that loads from memory is written out before
//! the next call or other memory write, and before the next store unless
//! that store writes none of the bytes the tree's loads read
//! (`condense_alias`); a folded tree that reads a join variable is written
//! out before that variable is assigned. Nothing is ever moved across a
//! call or a store it could depend on.
//!
//! Control. Blocks are laid out along the dominator tree. A two-way branch
//! whose arms rejoin becomes `if`/`else`; one whose arms never rejoin
//! nests the arm it dominates and continues with the other. A natural loop
//! becomes `while`, `do`/`while` or `while (true)` with `break` and
//! `continue`. A jump-table dispatch whose guard bounds its selector
//! (`switch::recover`) becomes `switch`, whose cases fall into one another
//! where the layout has them meet and `break` to the switch's join
//! otherwise; the guard's out-of-range arm becomes its `default`. Every
//! other edge is a `goto`. No block is emitted twice.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::ir::{Aarch64PacOp, BinaryOp, CallConvention, Effect};
use crate::ssa::Variable;

use super::calls::{
    CallTable, Frame, entry_stack_offset, entry_stack_offset_through, stack_pointer,
};
use super::dom::{self, DomTree, NONE};
use super::hir::{
    ArgLoc, BlockId, Class, Function, IntrinsicDef, Op, RetLoc, Target, Terminator, ValueId,
    ValueOp, VarId,
};
use super::limits::{Budget, LimitHit, Stage};
use super::liveness::{self, BitMatrix};
use super::rides::Riders;
use super::summary::returned_value;
use super::switch::Switches;

/// Steps the loop form rewrites (`loop_forms`) take per function at most.
const LOOP_FORM_STEPS: u64 = 1 << 18;
/// Nodes of one folded expression.
pub const MAX_TREE_NODES: u32 = 24;
/// Nesting depth of control constructs. Deeper regions stay flat.
pub const MAX_NESTING: usize = 64;
/// Folded values waiting for their reader in one block.
const MAX_PENDING: usize = 48;
/// Values folded into a return statement that is printed again wherever
/// a `goto` to it would be. Two values and their operands stay far below
/// the size at which a folded tree is split, so the statement is the same
/// text at every place.
const MAX_REPEATED_RETURN_NODES: u32 = 2;
/// Join values and their inputs considered for sharing a variable.
const MAX_WEB_CANDIDATES: usize = 4_096;
/// Values that may share one variable.
const MAX_WEB_MEMBERS: usize = 32;
/// Total members of all natural loops.
const MAX_LOOP_MEMBERS: usize = 4_000_000;

pub type VarIx = u32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmitError {
    Limit(LimitHit),
    /// The planner and the tree builder disagreed. A bug, reported instead
    /// of emitting wrong text.
    Internal(&'static str),
}

impl From<LimitHit> for EmitError {
    fn from(limit: LimitHit) -> Self {
        Self::Limit(limit)
    }
}

/// A branch condition: the 1-bit `value`, inverted when `negate` is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cond {
    pub value: ValueId,
    pub negate: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stmt {
    /// `var = <the operation of value>`.
    Assign { var: VarIx, value: ValueId },
    /// `var = <source as an operand>`: a copy on a control-flow edge.
    Copy { var: VarIx, source: ValueId },
    /// `dst = src` between two variables.
    Move { dst: VarIx, src: VarIx },
    /// A store, call, opaque effect or effect intrinsic, run for what it
    /// does. `binds` are its results in the order they are defined.
    Effect { value: ValueId, binds: Vec<ValueId> },
    /// The memory state at a join. Nothing is printed for it.
    MemJoin { phi: ValueId },
    /// A store that saves a preserved register in the function's own
    /// frame, where nothing printed reads it. It runs; it is not printed.
    HiddenSave { value: ValueId },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    Stmt(Stmt),
    /// Start of a block: a label when a `goto` names it.
    Label(BlockId),
    If {
        block: BlockId,
        cond: Cond,
        then_: Vec<Node>,
        else_: Vec<Node>,
    },
    /// `prelude; while (cond) { body; prelude }`. The prelude holds only
    /// the header's label and memory joins.
    While {
        header: BlockId,
        prelude: Vec<Node>,
        cond: Cond,
        body: Vec<Node>,
    },
    DoWhile {
        latch: BlockId,
        body: Vec<Node>,
        cond: Cond,
    },
    /// `while (true) { body }`.
    Loop {
        header: BlockId,
        body: Vec<Node>,
    },
    /// `do { body } while (0);`: the body runs once, and a `break` in it
    /// that no loop or switch of its own holds goes on after it
    /// (`structure_merge::break_forward_jumps`).
    Once {
        body: Vec<Node>,
    },
    Break {
        block: BlockId,
    },
    Continue {
        block: BlockId,
    },
    Goto {
        block: BlockId,
        target: BlockId,
    },
    /// Where an indirect jump out of `block` lands when it goes to
    /// `target` and values must be copied on the way. The copies and a
    /// `goto` to the target follow.
    Landing {
        block: BlockId,
        target: BlockId,
    },
    /// The block's own terminator: a return, tail call, indirect jump,
    /// unrecovered continuation or trap.
    Exit {
        block: BlockId,
    },
    /// `switch (sel) { case ...: body ... }`: the jump table dispatch that
    /// ends `block`. The cases are laid out in order and control falls from
    /// one into the next unless it leaves; a `break` inside leaves the
    /// switch. Without a default, a value no case lists continues after
    /// the switch, which the guard before the dispatch never lets happen.
    Switch {
        block: BlockId,
        sel: ValueId,
        cases: Vec<SwitchCase>,
        default: Option<Vec<Node>>,
    },
}

/// One `case` of a switch: every selector value that continues in `target`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchCase {
    pub values: Vec<u64>,
    pub target: BlockId,
    pub body: Vec<Node>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VarInfo {
    pub bits: u16,
    pub class: Class,
    /// A join variable: assigned on more than one path.
    pub web: bool,
}

/// How a value appears in the output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Nothing printed reads it.
    Skip,
    /// A constant, entry value or unknown: printed by name.
    Leaf,
    /// An entry value plus or minus a constant: always printed in place.
    Trivial,
    /// Folded into its reader, or written to a temporary if that fails.
    Fold,
    /// Assigned to a variable where it is defined.
    Var,
    /// A statement run for its effect.
    Effect,
    /// A result of an effect statement.
    Bound,
    /// A memory state.
    Mem,
    Phi,
    /// A register save that is not printed.
    HiddenSave,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TreeStats {
    pub ifs: u32,
    pub loops: u32,
    pub gotos: u32,
    pub breaks: u32,
    pub continues: u32,
    pub edge_copies: u32,
    pub variables: u32,
    pub join_variables: u32,
    pub folded: u32,
    /// Returns printed again where a `goto` to a bare return would be.
    pub repeated_returns: u32,
    /// Short tails ending the function, printed again where a `goto` to
    /// them would be.
    pub duplicated_tails: u32,
    /// Short blocks that pass control on, printed again where a `goto` to
    /// them would be.
    pub duplicated_blocks: u32,
    /// Jump table dispatches laid out as `switch` statements.
    pub switches: u32,
    /// Equality chains on one value printed as `switch` statements
    /// (`switch_chains`); not counted in `switches`.
    pub chain_switches: u32,
    /// Copies of a tail printed once and jumped to instead
    /// (`structure_merge`): each is one of the `gotos`.
    pub merged_tails: u32,
}

/// Why the layout left an edge as a `goto`. Recorded beside the tree for
/// measurement only: nothing printed reads it, and the stored coverage
/// counts it (`Coverage::goto_causes`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum GotoCause {
    /// An indirect jump's landing continues at its destination.
    Landing,
    /// The control constructs are nested as deep as the layout allows.
    NestingLimit,
    /// The edge goes back to a block that comes earlier and is no header
    /// of an enclosing loop the layout can `continue`: a cycle with more
    /// than one entry, or a back edge to an outer loop's header.
    Retreating,
    /// The edge continues or leaves a loop that encloses the innermost one.
    OuterLoop,
    /// The edge leaves the innermost loop for a block other than the one
    /// its `break` reaches.
    LoopExit,
    /// The edge enters a loop at a block other than its header.
    IntoLoop,
    /// The target is reached from several places and its region holds a
    /// loop, so it cannot be copied.
    SharedLoop,
    /// The target is reached from several places and its region is too
    /// long to copy.
    SharedLarge,
    /// Any other edge.
    Other,
    /// The jump replaces another copy of a tail printed once
    /// (`structure_merge`).
    SharedTail,
}

impl GotoCause {
    /// The cause's name in `Coverage::goto_causes`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Landing => "landing",
            Self::NestingLimit => "nesting_limit",
            Self::Retreating => "retreating",
            Self::OuterLoop => "outer_loop",
            Self::LoopExit => "loop_exit",
            Self::IntoLoop => "into_loop",
            Self::SharedLoop => "shared_loop",
            Self::SharedLarge => "shared_large",
            Self::Other => "other",
            Self::SharedTail => "shared_tail",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Tree {
    pub nodes: Vec<Node>,
    /// The cause of each `goto` the tree holds, in the order the layout
    /// made them; a jump a later pass dropped is not counted.
    pub goto_causes: Vec<GotoCause>,
    /// Each `goto` the layout made: its block, its target and why; read
    /// into `goto_causes` once the tree is finished.
    goto_records: Vec<(BlockId, BlockId, GotoCause)>,
    /// Variable of each value, or `NONE`.
    pub var_of: Vec<u32>,
    pub kind: Vec<Kind>,
    pub vars: Vec<VarInfo>,
    /// Blocks some `goto` or indirect jump names.
    pub label_used: Vec<bool>,
    /// Preserved registers whose saves to the frame are not printed, in
    /// the order of their saves.
    pub hidden_saves: Vec<String>,
    /// Printed stores only the compiler's own code reads ([`PrivateStore`]).
    pub private_stores: Vec<PrivateStore>,
    /// Printed stores through a frame address that may write the return
    /// address (`hide_saves`), which leave the function partial.
    pub return_slot_stores: u32,
    /// Printed indexed stores from an address below the saves, taken to
    /// stay below them (`hide_saves`), which the text states.
    pub bounded_stores: u32,
    /// Whether that rests on a call's result being made from what the
    /// call is handed, which the text states too.
    pub bounded_through_calls: bool,
    /// Printed stores of unknown reach taken to stay within the object of
    /// the frame their address starts in (`hide_saves`), which the text
    /// states.
    pub stores_within_objects: u32,
    /// Printed stores of unknown reach through an address no frame address
    /// is found in, taken to stay within the object it points into
    /// (`hide_saves`), which the text states.
    pub stores_not_found: u32,
    /// Those of [`Self::return_slot_stores`] that would be counted there if
    /// the function were known to have its frame to itself
    /// (`Function::own_frame`).
    pub lone_frame_stores: u32,
    /// Frame addresses with an index, and the slots shown apart from the
    /// frame (`indexed_frame`).
    pub indexed: super::indexed_frame::IndexedFrame,
    /// Microsoft x64 parameter spills to their home slots, which are not
    /// printed, and the loads of those slots, printed as the parameter.
    pub homes: super::home_space::Homes,
    /// A Microsoft x64 variadic function's spills of its variable
    /// arguments to the home space for `va_start`, which are not printed.
    pub variadic: super::home_space::VariadicSpills,
    pub stats: TreeStats,
    /// Headers of the `while` loops that print as `for` loops with the
    /// statement before them and the last statement of their body
    /// (`loop_forms::counted`), which runs the same statements either way.
    pub for_loops: Vec<BlockId>,
    /// Sorted loads the text reads in the test of a `while` the code tests
    /// at the end of its body: first with the memory the loop starts with.
    pub early_loads: Vec<ValueId>,
    /// The loops of the function, for the passes that write them as `while`
    /// and `for`.
    shapes: std::rc::Rc<super::loop_forms::Shapes>,
    /// Jump table bytes the switches of the tree take as the image's
    /// read-only memory, and the bytes of `constant_loads`, by address.
    pub image: Vec<(u64, u8)>,
    /// Loads of read-only image data printed at each reader as the literal
    /// they read (`condense_loads::read_only_floats`), sorted: the text
    /// states that read-only image data is not modified at run time.
    pub constant_loads: Vec<ValueId>,
    /// Whether cleanup-chain merges or inverted tails
    /// (`structure_merge::Chains`, `tail_inversion`) would change this
    /// tree, made without them.
    would_shorten: bool,
    /// [`text_costs`] of the tree as it stands, once asked for: whoever
    /// changes the tree after that empties it.
    lines: std::cell::Cell<Option<(u32, u32)>>,
    /// The assignments the layout may count on in a test.
    pub(super) riders: std::rc::Rc<Riders>,
    /// Kept for the trees made from this one.
    returned: std::rc::Rc<ReturnedOnce>,
    /// The tree made without those passes, where they changed this one:
    /// the printer keeps it instead unless this one prints fewer lines,
    /// by at least one for each `goto` it adds (`emit_text`).
    pub(crate) unshortened: Option<Box<Tree>>,
}

impl Tree {
    pub fn var(&self, value: ValueId) -> Option<VarIx> {
        self.var_of
            .get(value as usize)
            .copied()
            .filter(|&var| var != NONE)
    }
}

/// The old values of x86 atomic operations (`x86_atomic`) that something
/// besides the operation reads, itself or through a value the operation
/// computes from it (the new value, the flags of its result): each is
/// assigned the builtin's result, and those readers read the variable, so
/// the text never loads the destination again after the operation.
fn kept_atomic_olds(function: &Function, uses: &[u32]) -> HashSet<ValueId> {
    let mut kept = HashSet::new();
    for form in &function.atomics {
        let Some(old) = form.old else {
            continue;
        };
        let mut computed: HashSet<ValueId> = form.chain.iter().copied().collect();
        computed.insert(old);
        computed.remove(&form.store);
        let mut inner = 0u32;
        for &id in computed.iter().chain(std::iter::once(&form.store)) {
            function.value(id).op.for_each_operand(|operand| {
                if computed.contains(&operand) {
                    inner += 1;
                }
            });
        }
        let all: u32 = computed
            .iter()
            .map(|&id| uses.get(id as usize).copied().unwrap_or(0))
            .sum();
        if all > inner {
            kept.insert(old);
        }
    }
    kept
}

/// The loads an x86 atomic operation's operands are computed from, where
/// something reads a value the operation computes from its old value
/// (`kept_atomic_olds`): that value prints behind the operation and names
/// the operands again, `v1 == (*p ^ a)`. The memory may hold something else
/// by then, so each load has a variable set before the operation. `folds`
/// tells the values printed inside their one reader; any other has a
/// variable of its own, which keeps what it was computed from.
fn atomic_operand_loads(
    function: &Function,
    olds: &HashSet<ValueId>,
    folds: impl Fn(ValueId) -> bool,
) -> HashSet<ValueId> {
    let mut loads = HashSet::new();
    let mut seen = HashSet::new();
    let mut pending = Vec::new();
    for form in &function.atomics {
        if form.old.is_none_or(|old| !olds.contains(&old)) {
            continue;
        }
        pending.extend(form.operand.into_iter().chain(form.expected));
        while let Some(id) = pending.pop() {
            if form.chain.contains(&id) || !seen.insert(id) {
                continue;
            }
            match &function.value(id).op {
                Op::Load { .. } => {
                    loads.insert(id);
                }
                Op::Phi { .. } | Op::Call(_) => {}
                _ if !folds(id) => {}
                op => op.for_each_operand(|operand| pending.push(operand)),
            }
        }
    }
    loads
}

pub(super) struct RenderedMipsDivision {
    pub left: ValueId,
    pub right: ValueId,
    pub signed: bool,
    pub remainder: bool,
    pub undefined: bool,
    pub check_zero: bool,
    pub check_overflow: bool,
}

impl RenderedMipsDivision {
    pub(super) fn guarded(&self) -> bool {
        self.check_zero || self.check_overflow
    }
}

/// An x86 quotient or remainder printed as C's operator: whether signed,
/// whether the remainder, and the dividend and divisor.
pub(super) fn x86_division(
    function: &Function,
    id: ValueId,
) -> Option<(bool, bool, ValueId, ValueId)> {
    let Op::Intrinsic { name, args } = &function.value(id).op else {
        return None;
    };
    let IntrinsicDef::Value {
        op: ValueOp::Divide { signed, remainder },
    } = function.intrinsics.get(*name as usize)?
    else {
        return None;
    };
    let [left, right] = args.as_ref() else {
        return None;
    };
    Some((*signed, *remainder, *left, *right))
}

/// Decide which exceptional inputs remain possible after constant propagation.
pub(super) fn mips_division(function: &Function, id: ValueId) -> Option<RenderedMipsDivision> {
    let Op::Intrinsic { name, args } = &function.value(id).op else {
        return None;
    };
    let IntrinsicDef::Value {
        op: ValueOp::MipsDivide { signed, remainder },
    } = function.intrinsics.get(*name as usize)?
    else {
        return None;
    };
    let [left, right] = args.as_ref() else {
        return None;
    };
    let constant = |id: ValueId| match function.value(id).op {
        Op::Const(value) => Some(value.get() as u32),
        _ => None,
    };
    let left_word = constant(*left);
    let right_word = constant(*right);
    let min = i32::MIN as u32;
    let signed_overflow = *signed && left_word == Some(min) && right_word == Some(u32::MAX);
    let undefined = right_word == Some(0) || signed_overflow;
    Some(RenderedMipsDivision {
        left: *left,
        right: *right,
        signed: *signed,
        remainder: *remainder,
        undefined,
        check_zero: right_word.is_none() && !undefined,
        check_overflow: *signed
            && !undefined
            && left_word.is_none_or(|word| word == min)
            && right_word.is_none_or(|word| word == u32::MAX),
    })
}

/// The operands of a value that the output shows, in print order.
pub fn printed_operands(
    function: &Function,
    calls: &CallTable,
    id: ValueId,
    out: &mut Vec<ValueId>,
) {
    out.clear();
    let value = function.value(id);
    match &value.op {
        Op::Call(site) => {
            let call = calls.of_value(id);
            if let Target::Indirect { value } = site.target
                && call.is_none_or(|call| call.name.is_none())
            {
                out.push(value);
            }
            if let Some(call) = call {
                out.extend(call.args.iter().map(|arg| arg.value));
                out.extend(call.beside().map(|arg| arg.value));
            }
        }
        Op::CallResult { .. }
        | Op::Result { .. }
        | Op::Phi { .. }
        | Op::OpaqueEffect { .. }
        | Op::Const(_)
        | Op::LiveIn(_)
        | Op::Unknown { .. }
        | Op::SlotAddr(_) => {}
        Op::Load { addr, .. } => out.push(*addr),
        Op::Store { addr, v, .. } => out.extend([*addr, *v]),
        Op::Intrinsic { name, args } => {
            if let Some(divide) = mips_division(function, id) {
                let (left, right) = (divide.left, divide.right);
                // Match the occurrences printed by the guards and both arms,
                // so a computation reused by the checks can get a variable.
                if divide.check_zero {
                    out.push(right);
                }
                if divide.check_overflow {
                    out.extend([left, right]);
                }
                if divide.guarded() {
                    out.extend([left, right]);
                }
                out.extend([left, right]);
            } else {
                out.extend(
                    args.iter()
                        .copied()
                        .filter(|&arg| function.value(arg).class != Class::Mem),
                );
                // MINSS and MAXSS print as `a < b ? a : b`: each operand
                // twice.
                if let Some(IntrinsicDef::Value {
                    op:
                        ValueOp::X86Float {
                            op: crate::ir::X86FloatOp::Minimum | crate::ir::X86FloatOp::Maximum,
                            ..
                        },
                }) = function.intrinsics.get(*name as usize)
                {
                    out.extend_from_slice(&args[..]);
                }
            }
        }
        // The compare intrinsic holds the operands of the relation.
        Op::FloatCmp { compare, .. } => {
            if let Op::Intrinsic { args, .. } = &function.value(*compare).op {
                out.extend(
                    args.iter()
                        .copied()
                        .filter(|&arg| function.value(arg).class != Class::Mem),
                );
            }
        }
        op => op.for_each_operand(|operand| out.push(operand)),
    }
}

/// The operands of a block's terminator that the output shows.
pub fn terminator_operands(
    function: &Function,
    calls: &CallTable,
    block: BlockId,
    out: &mut Vec<ValueId>,
) {
    out.clear();
    match &function.blocks[block as usize].term {
        Terminator::Unrecovered {
            target: Some(target),
            targets,
            values,
        } if targets.is_empty() && routine_exit(function, *target) => {
            out.extend(handed_over(function, *target, values).map(|(_, value)| value));
        }
        Terminator::Jump(_) | Terminator::Unrecovered { .. } | Terminator::NoReturn => {}
        Terminator::Branch { cond, then_, else_ } => {
            if then_ != else_ {
                out.push(*cond);
            }
        }
        Terminator::Switch { sel, .. } => out.push(*sel),
        Terminator::Return { target, values, .. } => {
            out.extend(pac_lr_return_target(function, *target));
            out.extend(
                changed_preserved(function, values)
                    .into_iter()
                    .map(|(_, value)| value),
            );
            match pair_returned(function, values).filter(|_| target.is_none()) {
                Some(parts) => out.extend(parts.map(|(value, _)| value)),
                None => out.extend(returned(function, values)),
            }
        }
        Terminator::TailCall { site, .. } => {
            let call = calls.of_block(block);
            if let Target::Indirect { value } = site.target
                && call.is_none_or(|call| call.name.is_none())
            {
                out.push(value);
            }
            if let Some(call) = call {
                out.extend(
                    call.args
                        .iter()
                        .chain(call.rival_values())
                        .map(|arg| arg.value),
                );
            }
        }
        Terminator::IndirectJump { target, .. } => out.push(*target),
    }
}

/// The values the text reads at the end of a block: a dispatch laid out as
/// a `switch` shows its selector, not the computed address.
pub(super) fn shown_at_end(
    function: &Function,
    calls: &CallTable,
    switches: &Switches,
    block: BlockId,
    out: &mut Vec<ValueId>,
) {
    match switches.get(&block) {
        Some(switch) => {
            out.clear();
            out.push(switch.sel);
        }
        None => terminator_operands(function, calls, block, out),
    }
}

/// Every value the statement `id` reads: the operands of the operation and
/// those the text shows for it. The two differ where the text looks through
/// a wrapper: a call shows the scalar in an XMM argument register, while the
/// operation reads the 128-bit register around it, which may be computed
/// long before the call.
fn statement_reads(function: &Function, calls: &CallTable, id: ValueId, out: &mut Vec<ValueId>) {
    printed_operands(function, calls, id, out);
    function
        .value(id)
        .op
        .for_each_operand(|operand| out.push(operand));
}

/// Whether anything the tree prints reads the variable `var`, other than
/// the selector of the `switch` that ends `but`. Yes where that takes too
/// long to tell.
pub(super) fn reads_var(
    function: &Function,
    calls: &CallTable,
    tree: &Tree,
    var: VarIx,
    but: BlockId,
) -> bool {
    let mut lists = vec![tree.nodes.as_slice()];
    let mut left: Vec<ValueId> = Vec::new();
    let mut operands = Vec::new();
    let mut seen = std::collections::HashSet::new();
    while let Some(nodes) = lists.pop() {
        for node in nodes {
            match node {
                Node::Stmt(Stmt::Assign { value, .. } | Stmt::Effect { value, .. }) => {
                    printed_operands(function, calls, *value, &mut operands);
                    left.append(&mut operands);
                }
                Node::Stmt(Stmt::Copy { source, .. }) => left.push(*source),
                Node::Stmt(Stmt::Move { src, .. }) if *src == var => return true,
                Node::Stmt(_) | Node::Label(_) | Node::Break { .. } | Node::Continue { .. } => {}
                Node::Goto { .. } => {}
                Node::Landing { block, .. } | Node::Exit { block } => {
                    terminator_operands(function, calls, *block, &mut operands);
                    left.append(&mut operands);
                }
                Node::If {
                    cond, then_, else_, ..
                } => {
                    left.push(cond.value);
                    lists.extend([then_.as_slice(), else_]);
                }
                Node::While {
                    prelude,
                    cond,
                    body,
                    ..
                } => {
                    left.push(cond.value);
                    lists.extend([prelude.as_slice(), body]);
                }
                Node::DoWhile { body, cond, .. } => {
                    left.push(cond.value);
                    lists.push(body);
                }
                Node::Loop { body, .. } | Node::Once { body } => lists.push(body),
                Node::Switch {
                    block,
                    sel,
                    cases,
                    default,
                } => {
                    if *block != but {
                        left.push(*sel);
                    }
                    lists.extend(cases.iter().map(|case| case.body.as_slice()));
                    lists.extend(default.as_deref());
                }
            }
            while let Some(id) = left.pop() {
                match tree.var(id) {
                    Some(read) if read == var => return true,
                    Some(_) => {}
                    None if !seen.insert(id) => {}
                    None if seen.len() > MAX_SCANNED_READS => return true,
                    None => {
                        printed_operands(function, calls, id, &mut operands);
                        left.append(&mut operands);
                    }
                }
            }
        }
    }
    false
}

/// Values [`reads_var`] looks at.
const MAX_SCANNED_READS: usize = 1 << 16;

/// Every value the end of a block reads, as [`statement_reads`]: a return
/// shows the scalar in XMM0, a switch its selector.
fn terminator_reads(
    function: &Function,
    calls: &CallTable,
    switches: &Switches,
    block: BlockId,
    out: &mut Vec<ValueId>,
) {
    terminator_operands(function, calls, block, out);
    out.extend(switches.get(&block).map(|switch| switch.sel));
    function.blocks[block as usize]
        .term
        .for_each_operand(|operand| out.push(operand));
}

/// A PAC-LR authentication that still determines the return target after
/// simplification. Keep its target observable in the symbolic decompilation.
pub(super) fn pac_lr_return_target(
    function: &Function,
    target: Option<ValueId>,
) -> Option<ValueId> {
    let target = target?;
    let Op::Result { of, index: 0 } = function.value(target).op else {
        return None;
    };
    let Op::Intrinsic { name, .. } = function.value(of).op else {
        return None;
    };
    let IntrinsicDef::Effect { effect, .. } = function.intrinsics.get(name as usize)? else {
        return None;
    };
    matches!(
        effect.as_ref(),
        Effect::Aarch64PointerAuth {
            op: Aarch64PacOp::Authenticate,
            modifier2: Some(_),
            ..
        }
    )
    .then_some(target)
}

/// The value a return statement shows: what reaches the integer return
/// register, when the function itself produced it, or what reaches XMM0
/// where the return observes it (see [`returned_at`]).
/// Whether an exit to `target` goes on in the function's own body: a
/// routine (a landing pad or continuation) jumping back into the code the
/// function's body shows (`__continue_in_body`).
pub fn body_exit(function: &Function, target: u64) -> bool {
    function
        .routine_exits
        .iter()
        .any(|(start, name)| *start == target && name == super::pe_catch::BODY_EXIT_NAME)
}

/// Whether an exit to `target` goes on in other code of the function: its
/// body ([`body_exit`]) or another routine (`__continue_in`).
pub fn routine_exit(function: &Function, target: u64) -> bool {
    function
        .routine_exits
        .iter()
        .any(|(start, _)| *start == target)
}

/// The registers a routine hands over where it goes on in the body's code
/// or in another routine, with their values: each register the routine
/// changed (its value is not the one it was entered with, nor what a
/// landing pad's routine started with there in its function's terms,
/// `pad_entry::keeps_entry`), apart from the stack pointer. The code there
/// may read any of them. One that holds only what calls left in it is listed
/// where the body reads it behind `target` (`handler_entries::is_read`); a
/// register a routine does not list is otherwise not read there, or keeps the
/// value it was entered with (what the routine before it handed over, or what
/// it held at the throw).
pub fn handed_over<'a>(
    function: &'a Function,
    target: u64,
    values: &'a [(RetLoc, ValueId)],
) -> impl Iterator<Item = (&'a str, ValueId)> + 'a {
    values.iter().filter_map(move |&(loc, value)| {
        let (RetLoc::Integer(var)
        | RetLoc::Vector(var)
        | RetLoc::Preserved(var)
        | RetLoc::Live(var)) = loc
        else {
            return None;
        };
        let Variable::Register { root } = &function.vars.get(usize::from(var))?.variable else {
            return None;
        };
        (!matches!(root.as_str(), "rsp" | "esp" | "sp")
            && function.value(value).op != Op::LiveIn(var)
            && (!left_by_calls(function, var, value)
                || super::handler_entries::is_read(&function.handed_reads, target, root))
            && !super::pad_entry::keeps_entry(function, root, value))
        .then_some((root.as_str(), value))
    })
}

/// The registers [`changed_preserved`] considers: those both x86-64
/// conventions preserve. The HIR does not say which convention the
/// function itself follows, so Microsoft x64's RSI, RDI and XMM6-XMM15 are
/// left out; other targets restore through forms (swaps, pairs, link
/// registers) the restore test does not follow.
const CHANGED_PRESERVED: [&str; 6] = ["rbx", "rbp", "r12", "r13", "r14", "r15"];

/// The registers the caller relies on being preserved that a return
/// leaves changed, with their values: each of [`CHANGED_PRESERVED`] whose
/// value is not the one it was entered with, nor what calls left in it,
/// nor what may be a restore of the function's own save of it
/// ([`restores_save`]). The text lists them after the return, as it lists
/// a routine's handed-over registers (`return rdi; // rbp = rdi`): the
/// caller reads them as they are left.
pub fn changed_preserved<'a>(
    function: &'a Function,
    values: &'a [(RetLoc, ValueId)],
) -> Vec<(&'a str, ValueId)> {
    // A part or a routine runs in its function's frame: what it restores
    // was saved by the code before it, which its text does not show.
    if function.entry_registers_declared {
        return Vec::new();
    }
    values
        .iter()
        .filter_map(move |&(loc, value)| {
            let RetLoc::Preserved(var) = loc else {
                return None;
            };
            let Variable::Register { root } = &function.vars.get(usize::from(var))?.variable else {
                return None;
            };
            (CHANGED_PRESERVED.contains(&root.as_str())
                && function.value(value).op != Op::LiveIn(var)
                && !left_by_calls(function, var, value)
                && !restores_save(function, var, value))
            .then_some((root.as_str(), value))
        })
        .collect()
}

/// Whether `value` of the register `var` may be its entry value restored,
/// on every path that joins into it: the entry value itself, or a load
/// that may read the function's save of it back. Only a value that is no
/// load, or a load of the saved slot that a later store overwrote
/// ([`Restore::Overwritten`]), is a change.
pub fn restores_save(function: &Function, var: VarId, value: ValueId) -> bool {
    const MAX_VALUES: usize = 64;
    let sp = function.vars.iter().position(
        |candidate| matches!(&candidate.variable, Variable::Register { root } if root == "rsp"),
    );
    let mut pending = vec![value];
    let mut seen: Vec<ValueId> = Vec::new();
    while let Some(id) = pending.pop() {
        if seen.contains(&id) {
            continue;
        }
        if seen.len() == MAX_VALUES {
            return true;
        }
        seen.push(id);
        match &function.value(id).op {
            Op::LiveIn(same) if *same == var => {}
            Op::Phi { inputs, .. } => pending.extend(inputs.iter().map(|&(_, input)| input)),
            // A load that may read the save back counts as a restore; only
            // a store over the slot proves it does not.
            Op::Load { .. } => {
                if let Some(sp) = sp
                    && reads_save(function, sp as VarId, var, id, None) == Restore::Overwritten
                {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}

/// Whether some path back through the memory states before `mem` reaches
/// the store `target`: a load whose memory no path leads back to a save
/// from is no restore of it (a part reading what the code before it left
/// in the slot, before saving there). Past [`MAX_STATES`] steps it is
/// taken to.
fn memory_reaches(function: &Function, mem: ValueId, target: ValueId) -> bool {
    let mut pending = vec![mem];
    let mut seen = vec![false; function.values.len()];
    let mut visited = 0_usize;
    while let Some(id) = pending.pop() {
        if id == target {
            return true;
        }
        if std::mem::replace(&mut seen[id as usize], true) {
            continue;
        }
        visited += 1;
        if visited > MAX_STATES {
            return true;
        }
        match &function.value(id).op {
            Op::Store { mem_in, .. } => pending.push(*mem_in),
            Op::Phi { inputs, .. } => pending.extend(inputs.iter().map(|&(_, input)| input)),
            Op::LiveIn(_) | Op::Unknown { .. } | Op::OpaqueEffect { .. } => {}
            op => op.for_each_operand(|operand| {
                if function.value(operand).class == Class::Mem
                    || matches!(op, Op::CallResult { .. } | Op::Result { .. })
                {
                    pending.push(operand);
                }
            }),
        }
    }
    false
}

/// The most memory states [`reads_save`] and [`memory_reaches`] follow.
const MAX_STATES: usize = 1 << 14;

/// What a load of a saved register's slot reads ([`reads_save`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Restore {
    /// The save, on every path.
    Kept,
    /// On some path, a store over the slot after the save.
    Overwritten,
    /// Not known: no save on some path, a slot the stack pointer does not
    /// place, an effect on memory the function does not model, or past
    /// the bound.
    Unknown,
}

/// Whether the load `load`, of a slot at a known entry stack offset, reads
/// the save of register `var`'s entry value on every path: going back
/// through the memory states before it, each path reaches a store of the
/// entry value (`save`, or any store of `var`'s entry value at the same
/// offset and width) before the entry, and no store on the way writes any
/// of the slot's bytes but with the slot's own value (`lock or [rsp], 0`).
/// An effect on memory the function does not model fails it; a store
/// through an address the stack pointer does not reach is taken not to
/// write the slot, as the frame's other rules take it.
fn reads_save(
    function: &Function,
    sp: VarId,
    var: VarId,
    load: ValueId,
    save: Option<ValueId>,
) -> Restore {
    let loaded = function.value(load);
    let Op::Load { mem, addr } = loaded.op else {
        return Restore::Unknown;
    };
    let Some(slot) = entry_stack_offset_through(function, addr, sp) else {
        return Restore::Unknown;
    };
    let bits = loaded.bits;
    let end = slot.saturating_add(i64::from(bits.div_ceil(8)).max(1));
    let offset = |value: ValueId| entry_stack_offset_through(function, value, sp);
    // A value read from `start` (own: the slot's bytes as they were),
    // as `moved_returns` takes a write-back.
    let own = |start: i64, stored: ValueId| {
        let width = function.value(stored).bits;
        let reloaded = |value: ValueId| {
            let value = function.value(value);
            matches!(value.op, Op::Load { addr: from, .. } if offset(from) == Some(start) && value.bits == width)
        };
        let zero = |value: ValueId| matches!(function.value(value).op, Op::Const(constant) if constant.get() == 0);
        match function.value(stored).op {
            Op::Bin(BinaryOp::Or | BinaryOp::Add | BinaryOp::Xor, a, b) => {
                (reloaded(a) && zero(b)) || (zero(a) && reloaded(b))
            }
            Op::Bin(BinaryOp::Subtract, a, b) => reloaded(a) && zero(b),
            _ => reloaded(stored),
        }
    };
    // The register's entry value: as it was entered with, or, through the
    // joins of a jump back to the function's own entry, the slot's value
    // restored on the way there (a self tail jump pops its saves and pushes
    // them again). Those restores must read the save themselves: the
    // memory states they read are returned, to be walked as the load's
    // are. A loop back to a state already walked is taken to keep the
    // save; any store over the slot the walk reaches fails it, on the loop
    // as before it.
    let entry_value = |stored: ValueId| -> Option<Vec<ValueId>> {
        let mut work = vec![stored];
        let mut seen: Vec<ValueId> = Vec::new();
        let mut entered = false;
        let mut states = Vec::new();
        while let Some(id) = work.pop() {
            if seen.contains(&id) {
                continue;
            }
            if seen.len() >= 64 {
                return None;
            }
            seen.push(id);
            match function.value(id).op {
                Op::LiveIn(same) if same == var => entered = true,
                Op::Phi { ref inputs, .. } => work.extend(inputs.iter().map(|&(_, input)| input)),
                Op::Load {
                    mem: state,
                    addr: from,
                } if offset(from) == Some(slot) && function.value(id).bits == bits => {
                    states.push(state);
                }
                _ => return None,
            }
        }
        entered.then_some(states)
    };
    let mut pending = vec![mem];
    let mut seen = vec![false; function.values.len()];
    let mut visited = 0_usize;
    while let Some(id) = pending.pop() {
        if std::mem::replace(&mut seen[id as usize], true) {
            continue;
        }
        visited += 1;
        if visited > MAX_STATES {
            return Restore::Unknown;
        }
        let value = function.value(id);
        match &value.op {
            Op::Store { mem_in, addr, v } => {
                let Some(start) = offset(*addr) else {
                    pending.push(*mem_in);
                    continue;
                };
                let stored = function.value(*v);
                let stop = start.saturating_add(i64::from(stored.bits.div_ceil(8)).max(1));
                if save == Some(id) {
                    continue;
                }
                if start == slot
                    && stored.bits == bits
                    && let Some(states) = entry_value(*v)
                {
                    pending.extend(states);
                    continue;
                }
                if stop > slot && start < end && !own(start, *v) {
                    return Restore::Overwritten;
                }
                pending.push(*mem_in);
            }
            Op::Phi { inputs, .. } => pending.extend(inputs.iter().map(|&(_, input)| input)),
            // The entry's memory, with no save on the way.
            Op::LiveIn(_) | Op::Unknown { .. } => return Restore::Unknown,
            Op::OpaqueEffect { memory, .. } => {
                if *memory {
                    return Restore::Unknown;
                }
            }
            op => {
                // Calls and intrinsics: the memory states they read. A
                // result goes back to what made it.
                let mut found = false;
                op.for_each_operand(|operand| {
                    let class = function.value(operand).class;
                    if class == Class::Mem
                        || matches!(op, Op::CallResult { .. } | Op::Result { .. })
                    {
                        pending.push(operand);
                        found = true;
                    }
                });
                if !found {
                    return Restore::Unknown;
                }
            }
        }
    }
    Restore::Kept
}

/// Whether `value` of the register `var` is only what calls left in it
/// (an unknown that call instructions alone make) or the value it was
/// entered with, on every path that joins into it: nothing the routine
/// computed. An unknown another instruction makes is a value the code
/// there may use.
fn left_by_calls(function: &Function, var: VarId, value: ValueId) -> bool {
    const MAX_VALUES: usize = 64;
    let mut pending = vec![value];
    let mut seen: Vec<ValueId> = Vec::new();
    let mut unknown = false;
    let mut calls: Option<Vec<u32>> = None;
    while let Some(id) = pending.pop() {
        if seen.contains(&id) {
            continue;
        }
        if seen.len() == MAX_VALUES {
            return false;
        }
        seen.push(id);
        let value = function.value(id);
        match &value.op {
            Op::Unknown { .. } => {
                let calls = calls.get_or_insert_with(|| {
                    function
                        .values
                        .iter()
                        .filter(|value| matches!(value.op, Op::Call(_)))
                        .flat_map(|value| function.origins.members(value.origin).iter().copied())
                        .collect()
                });
                let causes = function.origins.members(value.origin);
                if causes.is_empty() || !causes.iter().all(|cause| calls.contains(cause)) {
                    return false;
                }
                unknown = true;
            }
            Op::LiveIn(same) if *same == var => {}
            Op::Phi { inputs, .. } => pending.extend(inputs.iter().map(|&(_, input)| input)),
            _ => return false,
        }
    }
    unknown
}

pub fn returned(function: &Function, values: &[(RetLoc, ValueId)]) -> Option<ValueId> {
    returned_at(function, values).map(|(_, value)| value)
}

/// [`returned`] with the register that holds the value.
///
/// A return observes XMM0 only where a value reaches it that the function
/// computed and nothing else shows (semantic row 74, `xmm_results`): a
/// compiler leaves such a value there to return it. The Microsoft x64
/// convention returns in RAX or in XMM0, so that value is what the return
/// shows unless the function also made a value in RAX for this return
/// alone. What RAX holds is no such value when it is a leftover
/// (`calls::leftover`): the result an earlier call left there, the entry
/// stack pointer, a value an instruction of the function reads. Where both
/// registers hold a value made for the return, the two contend, the
/// integer one is shown as before and the function keeps its
/// floating-point issue.
///
/// A return that some path reaches with XMM0 as the function received it,
/// or unknown, shows no floating-point value (`returned_value`): whether
/// that path returns the function's first floating-point parameter or
/// nothing is not known, and the function keeps its issue.
///
/// Under System V (`Function::sysv_float_returns`) every return observes
/// XMM0, and a return shows its value wherever it may be a result
/// ([`sysv_float_result`]); where it is not certainly one the value is
/// marked uncertain ([`float_return_uncertain`]) and gives way to a value
/// the function made in RAX.
///
/// `mov eax, ebx` before the return copies a value the function also reads,
/// and yet sets RAX for the return alone: where every path to a return has
/// such an instruction and XMM0 holds only what the code read already
/// (`return_type::rax_result`), RAX is the result.
pub fn returned_at(function: &Function, values: &[(RetLoc, ValueId)]) -> Option<(RetLoc, ValueId)> {
    let integer = values.iter().find_map(|&(loc, value)| match loc {
        RetLoc::Integer(var) if returned_value(function, var, value) => Some((loc, value)),
        _ => None,
    });
    // System V: whether XMM0 only may hold the result.
    let mut uncertain = false;
    let float = values.iter().find_map(|&(loc, value)| match loc {
        RetLoc::Vector(var) if function.var_name(var) == "xmm0" => {
            if function.float_result.is_some() {
                if !float_at_return(function, var, value) {
                    return None;
                }
            } else if function.sysv_float_returns {
                match sysv_float_result(function, var, value) {
                    FloatResult::None => return None,
                    FloatResult::Certain => {}
                    FloatResult::Uncertain => uncertain = true,
                }
            } else if !returned_value(function, var, value) {
                return None;
            } else if sysv_float_result(function, var, value) == FloatResult::Uncertain {
                // Microsoft x64, classified as under System V: a value the
                // function also uses, or one paths disagree on, may be
                // what is left of other work as RAX may.
                uncertain = true;
            }
            // The lane itself where the register holds it zero-extended;
            // nothing where it holds a vector (System V: the register).
            shown_float_lane(function, value).map(|(shown, _)| (loc, shown))
        }
        _ => None,
    });
    match (integer, float) {
        // A value in RAX keeps the return unless XMM0 surely holds the
        // result and RAX only what is left of other work.
        (Some(_), Some(float)) if function.float_result.is_some() => Some(float),
        (Some((_, value)), Some(float)) => {
            if !uncertain
                && function.rax_result != Some(super::return_type::RaxResult::Alone)
                && super::calls::leftover(function, value, true)
            {
                Some(float)
            } else {
                integer
            }
        }
        (None, float) => float,
        (integer, None) => integer,
    }
}

/// What proves that a function returns a `float`, a `double` or a vector in
/// XMM0 ([`float_result`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SettledFloat {
    /// A value the function computed is one, not only values it loaded: a
    /// volatile read nothing uses is made as well.
    pub computed: bool,
    /// What XMM0 holds at the entry is the function's first parameter: it
    /// does not take RCX, or it is a System V function.
    pub parameter: bool,
    /// The value may also be left of a loop whose result nothing uses
    /// ([`super::xmm_results::Written::sure`]): shown, and marked.
    pub unsure: bool,
    /// Under System V, the registers whose value at the returns may be the
    /// second part of a structure the text does not show; the note on the
    /// return type names them.
    pub second: SecondPart,
    /// The width in bits of the result the function's prototype states
    /// ([`stated_result`]).
    #[serde(default)]
    pub stated: Option<u8>,
}

/// The settled result of a function whose prototype states a `float` or
/// `double` (`library_types::stated_float`): what XMM0 holds at each return is
/// the result whatever else reads it.
pub(crate) fn stated_result(stated: crate::types::stated::FloatResult) -> SettledFloat {
    SettledFloat {
        computed: true,
        parameter: stated.of_float,
        unsure: false,
        second: SecondPart {
            rax: false,
            xmm1: false,
        },
        stated: Some(stated.bits),
    }
}

/// Where the second part of a returned structure may be
/// ([`SettledFloat::second`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SecondPart {
    /// RAX: no return is seen to leave it unset ([`rax_unset`]).
    pub rax: bool,
    /// XMM1 ([`super::xmm_results::second_held`]).
    pub xmm1: bool,
}

/// Whether every return shows XMM0 and one of them holds a number made for
/// it alone ([`sysv_float_result`]): the text shows the result without
/// [`float_result`], whose mark would only take from what it claims.
fn certain_alone(function: &Function) -> bool {
    let mut certain = false;
    function.blocks.iter().all(|block| match &block.term {
        Terminator::Return {
            values,
            target: None,
            ..
        } => {
            certain |= values.iter().any(|&(loc, value)| {
                matches!(loc, RetLoc::Vector(var)
                    if function.var_name(var) == "xmm0"
                        && sysv_float_result(function, var, value) == FloatResult::Certain)
            });
            matches!(returned_at(function, values), Some((RetLoc::Vector(_), _)))
        }
        _ => true,
    }) && certain
}

/// Whether the code settles that a function returns its result in XMM0:
/// some path leaves there, at a return, a value made for it alone (`written`,
/// [`super::xmm_results::written_for_return`]). A C function returns one type,
/// so every other path returns what XMM0 holds as well: the function's first parameter unchanged, what a call returned,
/// a value also used otherwise. Nothing is settled where a return holds a
/// value in RAX that may be the result: the two contend. Where every such
/// value was made for something else (`rax_spent`,
/// [`super::xmm_results::rax_spent`]), a computed number wins; a loaded one
/// may be a volatile read, which settles nothing under System V, where every
/// return observes XMM0 anyway. A System V function that leaves a value made
/// for the return in XMM1 too (`second`) returns both, and one that sets RAX on
/// every path, not each time for something else, may return that as well
/// ([`rax_unset`]): nothing is settled. An argument, a loop's counter or a
/// temporary left in RAX or XMM1 may be the second part all the same: a System
/// V result is shown and marked, and the note names the register
/// ([`SettledFloat::second`]), unless it is certain without this
/// ([`certain_alone`]). A value that may be left of a loop (not `sure`) settles
/// nothing beside one a call left in RAX.
pub(crate) fn float_result(
    function: &Function,
    calls: &CallTable,
    written: Option<super::xmm_results::Written>,
    second: bool,
    second_held: bool,
    rax_spent: bool,
) -> Option<SettledFloat> {
    let super::xmm_results::Written { computed, sure } = written?;
    let rax_spent = rax_spent && computed;
    let sysv = function.sysv_float_returns;
    let rax_set = sysv && !rax_unset(function, calls);
    if function.rax_result.is_some()
        || sysv && (!computed || second || rax_set && !rax_spent || certain_alone(function))
    {
        return None;
    }
    for block in &function.blocks {
        if let Terminator::Return {
            values,
            target: None,
            ..
        } = &block.term
            && values.iter().any(|&(loc, value)| {
                matches!(loc, RetLoc::Integer(var)
                    if !sure && !computed_on_every_path(function, value)
                        || returned_value(function, var, value)
                        && !super::calls::leftover(function, value, true)
                        && !rax_spent)
            })
        {
            return None;
        }
    }
    let integer = |id: ValueId| matches!(function.value(id).op, Op::LiveIn(of) if function.var_name(of) == "rcx");
    Some(SettledFloat {
        computed,
        unsure: !sure || sysv,
        stated: None,
        second: SecondPart {
            rax: rax_set,
            xmm1: second_held,
        },
        parameter: sysv
            || !(0..function.values.len() as ValueId).any(|id| match &function.value(id).op {
                Op::Phi { inputs, .. } => inputs.iter().any(|&(_, input)| integer(input)),
                Op::LiveIn(_) => integer(id) && super::calls::read_by_an_instruction(function, id),
                _ => false,
            }) && !calls
                .calls
                .iter()
                .any(|call| call.args.iter().any(|arg| integer(arg.value))),
    })
}

/// Where the second part of a returned structure may be in a System V function
/// whose text claims the number in XMM0 without a mark ([`certain_alone`]).
pub(crate) fn second_beside(
    function: &Function,
    calls: &CallTable,
    second_held: impl FnOnce() -> bool,
) -> Option<SecondPart> {
    let open = function.sysv_float_returns
        && function.float_result.is_none()
        && function.rax_result.is_none()
        && function.result_pair.is_none();
    if !open || !certain_alone(function) {
        return None;
    }
    let second = SecondPart {
        rax: !rax_unset(function, calls),
        xmm1: second_held(),
    };
    (second.rax || second.xmm1).then_some(second)
}

/// Whether RAX holds, at some return, on some path, nothing the function
/// put there: what it held at the entry, what a call left that is declared to
/// return a number, or the difference of the stack protector's check. System
/// V returns `struct { double a; long b; }` in XMM0 and RAX, and a function
/// that does sets RAX on every path: that another instruction reads the value
/// too (a loop's counter, a copied parameter) does not tell the two apart.
fn rax_unset(function: &Function, calls: &CallTable) -> bool {
    let number = |call: Option<&super::calls::RecoveredCall>| {
        call.is_some_and(|call| call.float_result || call.scalar_result.is_some())
    };
    let unset = |id: ValueId| match function.value(id).op {
        Op::LiveIn(var) => function.var_name(var) == "rax",
        Op::Unknown { cause, .. } => {
            number(calls.calls.iter().find(|call| call.instruction == cause))
        }
        Op::CallResult { call, .. } => number(calls.of_value(call)),
        Op::Const(number) => {
            number == 0u128 && function.value(id).basis == super::origin::Basis::Assumed
        }
        Op::Bin(BinaryOp::Subtract | BinaryOp::Xor, a, b) => {
            super::condense_canary::is_guard_load(function, a)
                || super::condense_canary::is_guard_load(function, b)
        }
        _ => false,
    };
    function.blocks.iter().any(|block| match &block.term {
        Terminator::Return {
            values,
            target: None,
            ..
        } => (values.iter())
            .find(|(loc, _)| matches!(loc, RetLoc::Integer(_)))
            .is_none_or(|&(_, value)| {
                float_sources(function, value).is_some_and(|sources| sources.into_iter().any(unset))
            }),
        _ => false,
    })
}

/// The values `value` joins; `None` where they are too many to follow
/// whole.
fn float_sources(function: &Function, value: ValueId) -> Option<Vec<ValueId>> {
    const MAX_JOINED: usize = 256;
    let mut seen = HashSet::new();
    let mut sources = Vec::new();
    let mut work = vec![value];
    while let Some(id) = work.pop() {
        if !seen.insert(id) {
            continue;
        }
        if seen.len() > MAX_JOINED {
            return None;
        }
        match &function.value(id).op {
            Op::Phi { inputs, .. } => work.extend(inputs.iter().map(|&(_, input)| input)),
            _ => sources.push(id),
        }
    }
    Some(sources)
}

/// Whether `value` is on every path one this function wrote: neither what a
/// register held at the entry, nor what a call left, nor unknown.
pub(super) fn computed_on_every_path(function: &Function, value: ValueId) -> bool {
    float_sources(function, value).is_some_and(|sources| {
        !sources.iter().any(|&id| {
            matches!(
                function.value(id).op,
                Op::LiveIn(_) | Op::Unknown { .. } | Op::CallResult { .. }
            )
        })
    })
}

/// Whether XMM0 holds, on every path to a return of a function whose result
/// is settled to be there ([`float_result`]), a value the text can name:
/// not one an unmodeled instruction left. The value the function was
/// entered with is its first parameter only where RCX is not.
fn float_at_return(function: &Function, var: VarId, value: ValueId) -> bool {
    float_sources(function, value).is_some_and(|sources| {
        sources.iter().all(|&id| match function.value(id).op {
            Op::Unknown { .. } => false,
            Op::LiveIn(same) if same == var => function
                .float_result
                .is_some_and(|settled| settled.parameter),
            _ => true,
        })
    })
}

/// What XMM0 holds at a System V return.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FloatResult {
    /// No result: on every path what the function received and never read,
    /// what a call left, or unknown.
    None,
    /// A value the function computed on every path and nothing but the
    /// return reads: a compiler leaves such a value there to return it.
    Certain,
    /// Possibly a result: the function also uses the value otherwise (a
    /// stored float may be returned too), a path brings the floating-point
    /// parameter the function read (`float f(float x) { g = x; return x; }`
    /// and `void f(float x) { g = x; }` compile to the same code), or paths
    /// differ.
    Uncertain,
}

/// [`FloatResult`] of `value`, what the System V register `var` (XMM0)
/// holds at a return.
///
/// A read by an operation the value itself is made of is no other use: a
/// running minimum reads the value it started from (`m = 1.0f; if (c) m =
/// fminf(x, m); return m;`). Under Microsoft x64, what a call left in XMM0
/// that the function reads as a number (a [`Op::CallResult`] there) is a
/// result handed on, as a value computed on another path is: the callee
/// returned a floating-point value, so RAX after it is no result. A join of
/// joins the value is itself made of is a loop's, and cl.exe keeps a loop's
/// numbers also where nothing uses them after it
/// ([`super::xmm_results::Written::sure`]): possibly a result.
pub(crate) fn sysv_float_result(function: &Function, var: VarId, value: ValueId) -> FloatResult {
    let (mut computed, mut parameter, mut other, mut used) = (false, false, false, false);
    let mut handed = false;
    let mut seen: Vec<ValueId> = Vec::new();
    let mut work = vec![(value, 0u8)];
    let read = |id: ValueId| super::calls::read_by_an_instruction(function, id);
    let inside = made_of(function, value);
    let outside = |id: ValueId| read_outside(function, id, &inside, false);
    while let Some((id, depth)) = work.pop() {
        if seen.contains(&id) {
            continue;
        }
        seen.push(id);
        match &function.value(id).op {
            Op::Phi { inputs, .. } if depth < 8 && seen.len() < 64 => {
                used |= outside(id);
                work.extend(inputs.iter().map(|&(_, input)| (input, depth + 1)));
            }
            // A join too deep to follow may hold anything.
            Op::Phi { .. } => return FloatResult::Uncertain,
            Op::LiveIn(same) if *same == var => {
                if read(id) {
                    parameter = true;
                } else {
                    other = true;
                }
            }
            Op::CallResult {
                loc: RetLoc::Live(result),
                ..
            } if *result == var && !function.sysv_float_returns => {}
            // What a call left in XMM0, handed on: a result where the
            // function's own code shows it returns a floating-point value
            // (another path computes one); otherwise only what the call
            // left. Reading it is no such evidence: a function converts a
            // call's double to the integer it returns, or stores it and
            // returns nothing.
            Op::CallResult {
                loc: RetLoc::Live(result),
                ..
            } if *result == var && function.sysv_float_returns => handed = true,
            Op::CallResult { .. } | Op::Unknown { .. } => other = true,
            op => {
                computed = true;
                used |= outside(id);
                // The lane a scalar operation wrote, which a store or a
                // compare reads; not counting the register value made of it.
                if let Op::Ext { signed: false, v } | Op::Insert { lo: 0, v, .. } = op {
                    used |= read_outside(function, *v, &inside, true);
                }
            }
        }
    }
    other |= handed && !computed;
    if computed && !used && !function.sysv_float_returns {
        let joins: Vec<ValueId> = (seen.iter().copied())
            .filter(|&id| matches!(function.value(id).op, Op::Phi { .. }))
            .collect();
        used = joins.len() > 1
            && seen.iter().any(|&id| {
                !joins.contains(&id) && {
                    let from = made_of(function, id);
                    joins.iter().any(|join| from.contains(join))
                }
            });
    }
    match (computed, parameter, other, used) {
        (false, false, _, _) => FloatResult::None,
        (true, false, false, false) if !function.sysv_float_shared => FloatResult::Certain,
        _ => FloatResult::Uncertain,
    }
}

/// The values `value` is computed from, itself included: its operands and
/// theirs, not through memory (a load's address, a call), 256 at most.
fn made_of(function: &Function, value: ValueId) -> HashSet<ValueId> {
    const MAX_MADE_OF: usize = 256;
    let mut inside = HashSet::new();
    let mut work = vec![value];
    while let Some(id) = work.pop() {
        if inside.len() >= MAX_MADE_OF || !inside.insert(id) {
            continue;
        }
        match &function.value(id).op {
            Op::Load { .. } | Op::Store { .. } | Op::Call(_) | Op::CallResult { .. } => {}
            op => op.for_each_operand(|operand| {
                if function.value(operand).class != Class::Mem {
                    work.push(operand);
                }
            }),
        }
    }
    inside
}

/// Whether an instruction reads `value` that is not one of `inside`
/// ([`made_of`]): an operation, a branch on it, a call or jump through it,
/// and with `arguments` a call or exit that lists it among its candidate
/// arguments or observed registers (`calls::read_by_an_instruction`
/// counts only the target).
fn read_outside(
    function: &Function,
    value: ValueId,
    inside: &HashSet<ValueId>,
    arguments: bool,
) -> bool {
    let target = |site: &super::hir::CallSite| matches!(site.target, Target::Indirect { value: target } if target == value);
    function.split_reads.contains(&value)
        || function.blocks.iter().any(|block| {
            block.body.iter().any(|&id| match &function.value(id).op {
                _ if inside.contains(&id) => false,
                Op::Phi { .. } => false,
                Op::Call(site) if !arguments => target(site),
                op => {
                    let mut found = false;
                    op.for_each_operand(|operand| found |= operand == value);
                    found
                }
            }) || match &block.term {
                Terminator::Return { .. } => false,
                Terminator::TailCall { site, .. } if !arguments => target(site),
                // What a jump out of the function observes is no read.
                Terminator::IndirectJump { target, .. } if !arguments => *target == value,
                Terminator::Unrecovered { .. } if !arguments => false,
                term => {
                    let mut found = false;
                    term.for_each_operand(|operand| found |= operand == value);
                    found
                }
            }
        })
}

/// The lane a return shows of XMM0, where it shows the low `float` or
/// `double` of a register whose other lanes scalar code left
/// ([`UpperLanes::Scalar`]): a `float` or `double` result leaves them
/// undefined, so `double f(double)` and `__m128d f(__m128d)` (the
/// vector's upper lane handed on, or what a call or a conversion left)
/// compile alike, and the text shows the scalar alone. Lanes packed code
/// made are shown whole instead (`shown_float_lane`). `None` where no
/// return shows such a lane.
pub(crate) fn low_lane_result(function: &Function) -> Option<super::calls::FloatLane> {
    use super::calls::FloatLane;
    function.blocks.iter().find_map(|block| {
        let Terminator::Return { values, .. } = &block.term else {
            return None;
        };
        let Some((RetLoc::Vector(var), _)) = returned_at(function, values) else {
            return None;
        };
        let &(_, register) = values.iter().find(|(loc, _)| *loc == RetLoc::Vector(var))?;
        let (_, lane) = shown_float_lane(function, register)?;
        let width = lane_width(lane)?;
        (lane != FloatLane::Register
            && upper_lanes(function, register, width) == UpperLanes::Scalar)
            .then_some(lane)
    })
}

/// Whether a return that shows XMM0 whole hands on data above the low
/// `lane` ([`UpperLanes::Packed`]): a loaded vector, a constant, a
/// complement of lanes known to be zero. A header that shows the low lane
/// alone would hide it; the register handed on as a caller or a callee
/// left it says nothing against such a header.
pub(crate) fn data_above(
    function: &Function,
    values: &[(RetLoc, ValueId)],
    lane: super::calls::FloatLane,
) -> bool {
    let Some(width) = lane_width(lane) else {
        return false;
    };
    values.iter().any(|&(loc, value)| {
        matches!(loc, RetLoc::Vector(_))
            && function.value(value).bits > width
            && upper_lanes(function, value, width) == UpperLanes::Packed
    })
}

/// Whether some source of `value`, through joins, is a load
/// ([`loaded`]).
pub(crate) fn from_a_load(function: &Function, value: ValueId) -> bool {
    let mut seen: Vec<ValueId> = Vec::new();
    let mut work = vec![value];
    while let Some(id) = work.pop() {
        if seen.contains(&id) || seen.len() >= 64 {
            continue;
        }
        seen.push(id);
        match &function.value(id).op {
            Op::Phi { inputs, .. } => work.extend(inputs.iter().map(|&(_, input)| input)),
            op if loaded(function, op) => return true,
            _ => {}
        }
    }
    false
}

/// Whether some source of `value`, through joins, is two 32-bit values put
/// side by side in 64 bits: `struct { float x, y; }` in XMM0 is made so, and
/// a `double` is not computed so.
pub(crate) fn two_halves(function: &Function, value: ValueId) -> bool {
    let half = |id: ValueId| match function.value(id).op {
        Op::Ext { signed: false, v } => function.value(v).bits == 32,
        _ => function.value(id).bits == 32,
    };
    let upper = |id: ValueId| match function.value(id).op {
        Op::Bin(BinaryOp::ShiftLeft, a, count) => {
            half(a) && matches!(function.value(count).op, Op::Const(by) if by.get() == 32)
        }
        _ => false,
    };
    let mut seen: Vec<ValueId> = Vec::new();
    let mut work = vec![value];
    while let Some(id) = work.pop() {
        if seen.contains(&id) || seen.len() >= 64 {
            continue;
        }
        seen.push(id);
        match function.value(id).op {
            Op::Phi { ref inputs, .. } => work.extend(inputs.iter().map(|&(_, input)| input)),
            Op::Ext { v, .. } | Op::Insert { lo: 0, v, .. } if function.value(v).bits == 64 => {
                work.push(v);
            }
            Op::Bin(BinaryOp::Or, a, b) if half(a) && upper(b) || half(b) && upper(a) => {
                return true;
            }
            Op::Insert { lo: 32, into, v } if half(into) && function.value(v).bits == 32 => {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// Whether `value` is a constant or a load, whole or as a register's lane.
pub(super) fn loaded_or_constant(function: &Function, value: ValueId) -> bool {
    let op = &function.value(value).op;
    let lane = match op {
        Op::Ext { v, .. } | Op::Insert { lo: 0, v, .. } => &function.value(*v).op,
        _ => op,
    };
    matches!(lane, Op::Const(_)) || loaded(function, op)
}

/// Whether `op` is a load, or the register value a load's lane makes.
fn loaded(function: &Function, op: &Op) -> bool {
    match op {
        Op::Load { .. } => true,
        Op::Ext { v, .. } | Op::Insert { lo: 0, v, .. } => {
            matches!(function.value(*v).op, Op::Load { .. })
        }
        _ => false,
    }
}

/// The value and lane a System V return shows for what XMM0 holds: the
/// lane, or the whole register where it holds a vector or a lane of an
/// unknown width (the raw form: `float f(float)` and a 16-byte vector
/// result are returned alike). Under Microsoft x64, which returns a
/// `__m128` in XMM0 as well, the whole register where it holds the result
/// of a packed operation on every path that nothing but the return reads.
///
/// Where the prototype states a `float` or `double`
/// ([`SettledFloat::stated`]), the lane of that width of a register the code
/// alone does not say more of.
pub(crate) fn shown_float_lane(
    function: &Function,
    value: ValueId,
) -> Option<(ValueId, super::calls::FloatLane)> {
    use super::calls::FloatLane;
    let shown = float_lane_of_code(function, value);
    match (stated_bits(function), shown) {
        (Some(_), Some((_, FloatLane::Float | FloatLane::Double))) | (None, _) => shown,
        (Some(bits), _) => FloatLane::of_bits(bits).map(|lane| (value, lane)),
    }
}

/// The width of the `float` or `double` the function's prototype states.
pub(crate) fn stated_bits(function: &Function) -> Option<u16> {
    function.float_result?.stated.map(u16::from)
}

/// [`shown_float_lane`] by the code alone.
fn float_lane_of_code(
    function: &Function,
    value: ValueId,
) -> Option<(ValueId, super::calls::FloatLane)> {
    // A shuffle's result: the vector where a caller reads more than its
    // low lane, else that lane, uncertain (`float_return_uncertain`).
    if shuffle_result(function, value) {
        use super::calls::FloatLane;
        if function.vector_result_read {
            return Some((value, FloatLane::Register));
        }
        // A lane the operations do not tell is a `float`'s, marked
        // uncertain like every shuffle's.
        let (shown, lane) = super::calls::float_lane(function, value)
            .filter(|(_, lane)| *lane != FloatLane::Register)
            .unwrap_or((value, FloatLane::Float));
        // Lanes packed code moved above it: the vector
        // (`_mm_shuffle_pd(a, b, ...)`).
        if lane_width(lane)
            .is_some_and(|width| upper_lanes(function, value, width) == UpperLanes::Packed)
        {
            return Some((value, FloatLane::Register));
        }
        return Some((shown, lane));
    }
    if let Some((shown, lane)) = super::calls::returned_lane(function, value) {
        // A scalar written over lanes packed code made: the register
        // whole, the vector that code leaves (`_mm_move_ss(a, b)`).
        if lane_width(lane)
            .is_some_and(|width| upper_lanes(function, value, width) == UpperLanes::Packed)
        {
            return Some((value, super::calls::FloatLane::Register));
        }
        return Some((shown, lane));
    }
    {
        let whole = function.value(value).bits == 128 && function.value(value).class == Class::Int;
        let vector = || {
            super::calls::packed_vector(function, value)
                && !super::calls::read_by_an_instruction(function, value)
        };
        if whole && (function.sysv_float_returns || vector()) {
            return Some((value, super::calls::FloatLane::Register));
        }
        let lane = conversion_return(function, value)?;
        Some((value, lane))
    }
}

/// Where the bits of an XMM register value above its low lane come from.
/// A `float` or `double` result leaves them undefined under both x86-64
/// conventions, so what scalar code leaves there is what such a result
/// looks like; what packed code leaves there is a vector's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum UpperLanes {
    /// Zero.
    Zero,
    /// What scalar code is proven to leave: an entry value, what a call
    /// left, a scalar-wide load, the wider scalar a narrower one was
    /// converted from or written over, a sign mask applied to such lanes,
    /// or a packed conversion of them (MSVC converts a scalar with the
    /// packed instruction: `cvtdq2ps xmm0, xmm0`).
    Scalar,
    /// What packed code leaves, and whatever is not proven scalar: a
    /// packed operation, also where lane moves (a shuffle, an unpack) or a
    /// stack slot it was stored to carry its lanes, a vector constant, and
    /// what a wide load reads anywhere but a read-only constant or a slot
    /// of the function's own. Lanes moved from an entry value, a pool or a
    /// scalar are what scalar code left. The whole register is exact.
    Packed,
}

/// [`UpperLanes`] of the bits of `value` above the low `width`, the worst
/// a path gives.
pub(crate) fn upper_lanes(function: &Function, value: ValueId, width: u16) -> UpperLanes {
    fn walk(
        function: &Function,
        id: ValueId,
        width: u16,
        depth: u8,
        seen: &mut Vec<(ValueId, u16)>,
    ) -> UpperLanes {
        if seen.contains(&(id, width)) {
            return UpperLanes::Zero;
        }
        if depth > 12 || seen.len() >= 64 {
            return UpperLanes::Packed;
        }
        seen.push((id, width));
        let value = function.value(id);
        if width >= value.bits {
            return side_by_side(function, id);
        }
        match &value.op {
            // A constant, as a load of one: lanes above a scalar's that are
            // not zero are a vector's (`_mm_setr_ps(1.5f, 2.5f, 3.5f, x)`).
            Op::Const(_) => {
                let constant = super::address_constants::number(function, id);
                if width >= 128 || constant.is_some_and(|constant| constant >> width == 0) {
                    UpperLanes::Zero
                } else {
                    UpperLanes::Packed
                }
            }
            // What a caller or a callee left above a scalar argument or
            // result: unspecified under both conventions, passed through.
            Op::LiveIn(_) | Op::CallResult { .. } => UpperLanes::Scalar,
            // What an instruction that is not lifted wrote (`insertps`):
            // nothing proves its lanes a scalar's.
            Op::Unknown { .. } => UpperLanes::Packed,
            Op::Ext { signed: false, v } => {
                if function.value(*v).bits <= width {
                    side_by_side(function, *v)
                } else {
                    walk(function, *v, width, depth + 1, seen)
                }
            }
            Op::Load { .. } => loaded(function, id, width, depth, seen),
            // Lanes put together from values: one put above the scalar
            // that is not a lane left where it was is a vector's, whatever
            // it is, a copy of the low lane included (`_mm_unpacklo_ps(a,
            // b)`, `_mm_set1_ps(x)`, `_mm_set_ps(1.0f, 2.0f, 3.0f, x)`,
            // `_mm_set_ps(g(), g(), g(), g())`).
            Op::Bin(BinaryOp::Or, ..) | Op::Insert { .. }
                if width > 0 && other_lane_above(function, id, width, 128) =>
            {
                UpperLanes::Packed
            }
            Op::Extract { lo: 0, v } => walk(function, *v, width, depth + 1, seen),
            // A lane taken from higher up: what that lane holds.
            Op::Extract { v, .. } => walk(function, *v, 0, depth + 1, seen),
            // Lanes moved up or down (a shuffle, an unpack, a broadcast):
            // what the lanes moved hold.
            Op::Bin(BinaryOp::ShiftLeft | BinaryOp::ShiftRight, a, count)
                if value.bits > 64 && matches!(function.value(*count).op, Op::Const(_)) =>
            {
                walk(function, *a, 0, depth + 1, seen)
            }
            Op::Insert { lo, into, v } if *lo > 0 => walk(function, *into, width, depth + 1, seen)
                .max(walk(function, *v, 0, depth + 1, seen)),
            Op::Insert { lo: 0, into, v } => {
                let bits = function.value(*v).bits;
                if bits > width {
                    // A scalar written wider than the lane (the double a
                    // `cvtsd2ss` narrowed): its own bits, or a lane's of
                    // the register it was taken from. A load written
                    // there (`movlps`) holds what memory holds above the
                    // lane, as any load wider than it.
                    let written = match function.value(*v).op {
                        Op::Extract { .. } | Op::Load { .. } => {
                            walk(function, *v, width, depth + 1, seen)
                        }
                        _ if bits > 64 => UpperLanes::Packed,
                        _ => UpperLanes::Scalar,
                    };
                    written.max(walk(function, *into, bits, depth + 1, seen))
                } else {
                    walk(function, *into, width, depth + 1, seen)
                }
            }
            Op::Phi { inputs, .. } => {
                let mut worst = UpperLanes::Zero;
                for &(_, input) in inputs.iter() {
                    worst = worst.max(walk(function, input, width, depth + 1, seen));
                }
                worst
            }
            // A mask: one operand a constant, the other what scalar code
            // left (`xorps xmm0, [sign]` for `-x`, `andps` for `fabs`).
            // Each lane above the scalar's is what that lane of the other
            // operand becomes under that lane of the constant (`lane`).
            Op::Bin(op @ (BinaryOp::And | BinaryOp::Or | BinaryOp::Xor), a, b) => {
                match (constant_bits(function, *a), constant_bits(function, *b)) {
                    (Some(bits), None) | (None, Some(bits)) => {
                        let other = if constant_bits(function, *a).is_some() {
                            *b
                        } else {
                            *a
                        };
                        let lanes = walk(function, other, width, depth + 1, seen);
                        if width == 0 || width >= 128 {
                            return match op {
                                BinaryOp::And if bits == 0 => UpperLanes::Zero,
                                _ => lanes,
                            };
                        }
                        let ones = (1_u128 << width) - 1;
                        // MSVC negates a scalar with the sign bit of every
                        // lane (`xorps xmm0, __xmm@80000000...`), also one it
                        // loaded, with zeros above it: the lanes above the
                        // scalar are then what scalar code leaves, unless a
                        // caller may read them.
                        let sign = 1_u128 << (width - 1);
                        if *op == BinaryOp::Xor
                            && lanes == UpperLanes::Zero
                            && !function.vector_result_read
                            && value.bits > width
                            && (0..value.bits / width).all(|k| (bits >> (k * width)) & ones == sign)
                        {
                            return UpperLanes::Scalar;
                        }
                        (1..value.bits / width)
                            .map(|k| lane(*op, (bits >> (k * width)) & ones, width, lanes))
                            .max()
                            .unwrap_or(UpperLanes::Zero)
                    }
                    _ => {
                        let first = walk(function, *a, width, depth + 1, seen);
                        let second = walk(function, *b, width, depth + 1, seen);
                        match op {
                            // Bits cleared where either is zero.
                            BinaryOp::And
                                if first == UpperLanes::Zero || second == UpperLanes::Zero =>
                            {
                                UpperLanes::Zero
                            }
                            // `andnps`, lifted as `~m & x`: what `x` holds
                            // there, or less.
                            BinaryOp::And if complement(function, *a, value.bits) => second,
                            BinaryOp::And if complement(function, *b, value.bits) => first,
                            _ => first.max(second),
                        }
                    }
                }
            }
            Op::Result { of, index } => {
                let Op::Intrinsic { name, args } = &function.value(*of).op else {
                    return UpperLanes::Packed;
                };
                let Some(super::hir::IntrinsicDef::Effect {
                    effect,
                    reads,
                    writes,
                    ..
                }) = function.intrinsics.get(*name as usize)
                else {
                    return UpperLanes::Packed;
                };
                let Effect::X86Float { op, bits, .. } = effect.as_ref() else {
                    return UpperLanes::Packed;
                };
                let Some(&written) = writes.get(usize::from(*index)) else {
                    return UpperLanes::Packed;
                };
                if op.is_packed_conversion() {
                    // Lane by lane from its source's lanes.
                    let source = reads
                        .iter()
                        .zip(args.iter())
                        .find(|&(&var, _)| function.var_name(var).starts_with("xmm"))
                        .map(|(_, &arg)| arg);
                    return match source {
                        Some(source) => walk(function, source, width.min(32), depth + 1, seen),
                        None => UpperLanes::Packed,
                    };
                }
                if op.is_packed() {
                    return UpperLanes::Packed;
                }
                let kept = match reads.iter().position(|&var| var == written) {
                    Some(at) => match args.get(at) {
                        Some(&source) => walk(function, source, width.max(*bits), depth + 1, seen),
                        None => UpperLanes::Packed,
                    },
                    None => UpperLanes::Zero,
                };
                if *bits > width {
                    kept.max(UpperLanes::Scalar)
                } else {
                    kept
                }
            }
            // A scalar or integer computation.
            _ if value.bits <= 64 => UpperLanes::Scalar,
            _ => UpperLanes::Packed,
        }
    }
    /// The bits of a constant operand of a bitwise operation (an
    /// [`Op::Const`], or a load of read-only data the image holds:
    /// `function.read_only`), cut to its width. `None` for anything else.
    fn constant_bits(function: &Function, id: ValueId) -> Option<u128> {
        let value = function.value(id);
        let bits = match value.op {
            Op::Const(_) => super::address_constants::number(function, id)?,
            Op::Load { .. } => *function.read_only.get(&id)?,
            _ => return None,
        };
        Some(if value.bits < 128 {
            bits & ((1_u128 << value.bits) - 1)
        } else {
            bits
        })
    }
    /// What one lane above the scalar holds after `op` with `constant`
    /// there, the other operand's lane being `lanes`. A constant put in
    /// lanes known to be zero is data (`_mm_xor_ps(_mm_set_ss(x), ones)`
    /// sets them to all ones); over what scalar code left, clearing bits,
    /// or setting or flipping the sign bit (negate, copysign, `fabs`) or
    /// every bit (a complement), is what scalar code left still. Any other
    /// constant set or flipped there is data (`_mm_or_ps(x,
    /// _mm_set1_ps(1.0f))`).
    fn lane(op: BinaryOp, constant: u128, width: u16, lanes: UpperLanes) -> UpperLanes {
        let ones = (1_u128 << width) - 1;
        let sign = 1_u128 << (width - 1);
        match op {
            _ if constant == 0 && op != BinaryOp::And => lanes,
            BinaryOp::And if constant == 0 => UpperLanes::Zero,
            BinaryOp::And => lanes,
            _ if lanes == UpperLanes::Zero => UpperLanes::Packed,
            BinaryOp::Or if constant == sign => lanes,
            BinaryOp::Xor if constant == sign || constant == ones => lanes,
            _ => UpperLanes::Packed,
        }
    }
    /// Whether `id` flips every bit of a value `bits` wide (`x ^ ones`).
    fn complement(function: &Function, id: ValueId, bits: u16) -> bool {
        let Op::Bin(BinaryOp::Xor, a, b) = function.value(id).op else {
            return false;
        };
        let ones = if bits >= 128 {
            u128::MAX
        } else {
            (1_u128 << bits) - 1
        };
        constant_bits(function, a) == Some(ones) || constant_bits(function, b) == Some(ones)
    }
    /// The lanes of a load wider than a scalar, where they stay in place:
    /// what scalar code left only where that is proven, else a vector's.
    /// That holds for a 64-bit load under a `float` too: its upper half is
    /// a second float read from memory (`_mm_loadl_pi`, `movq`).
    /// A load of read-only data at a constant address (a 16-byte constant
    /// pool) holds the bytes the image holds there: zero above the scalar
    /// (`movaps` of a scalar constant), or a vector's lanes. A reload of
    /// the function's own stack slot holds what was stored there, where
    /// every store that reaches it wrote it whole and no address of the
    /// frame at or below it escapes (a vector spilled across a call, a
    /// scalar `movaps` spilled). Any other load reads a vector: through a
    /// pointer (`_mm_loadu_ps(p)`, `*(__m128 *)p`, a field at any offset),
    /// writable data, a table indexed at run time. Lanes moved out of a
    /// load (`width` 0: a shuffle or broadcast of one of its lanes) are a
    /// scalar taken from memory, as compilers take
    /// `_mm_cvtss_f32(_mm_shuffle_ps(v, v, 0x55))`.
    fn loaded(
        function: &Function,
        id: ValueId,
        width: u16,
        depth: u8,
        seen: &mut Vec<(ValueId, u16)>,
    ) -> UpperLanes {
        let value = function.value(id);
        let Op::Load { addr, .. } = value.op else {
            return UpperLanes::Packed;
        };
        // A lane moved out of a load. A load no wider than the scalar
        // is the scalar, which the check of `walk` answers before.
        if width == 0 {
            return UpperLanes::Scalar;
        }
        let bytes = i128::from(value.bits.div_ceil(8));
        match frame_place(function, addr) {
            Place::Constant => match function.read_only.get(&id) {
                Some(&constant) if width < 128 && constant >> width == 0 => UpperLanes::Zero,
                _ => UpperLanes::Packed,
            },
            Place::Frame(base, offset) => {
                if frame_escape(function, base) < offset + bytes {
                    return UpperLanes::Packed;
                }
                let mut worst = None;
                for store in &function.values {
                    let Op::Store { addr: at, v, .. } = store.op else {
                        continue;
                    };
                    let Place::Frame(other, at) = frame_place(function, at) else {
                        continue;
                    };
                    let size = i128::from(function.value(v).bits.div_ceil(8));
                    if other != base || at >= offset + bytes || offset >= at + size {
                        continue;
                    }
                    // Part of the slot written alone, or more than it.
                    if at != offset || size != bytes {
                        return UpperLanes::Packed;
                    }
                    let lanes = walk(function, v, width, depth + 1, seen);
                    worst = Some(worst.map_or(lanes, |worst: UpperLanes| worst.max(lanes)));
                }
                // A slot this function never wrote: what the caller left
                // there.
                worst.unwrap_or(UpperLanes::Packed)
            }
            Place::Other => UpperLanes::Packed,
        }
    }
    walk(function, value, width, 0, &mut Vec::new())
}

/// What the low bits of lanes put together hold, `id` being those bits
/// cut out of them: lanes put side by side within them are a vector's,
/// whatever they are (`_mm_set_ps(0, 0, b, a)` read as one `double`).
/// Bits computed whole, as integer code makes a `double`'s, are a value.
fn side_by_side(function: &Function, mut id: ValueId) -> UpperLanes {
    let mut bits = function.value(id).bits;
    for _ in 0..16 {
        let value = function.value(id);
        bits = bits.min(value.bits);
        match value.op {
            Op::Ext { signed: false, v } | Op::Extract { lo: 0, v } => id = v,
            Op::Bin(BinaryOp::Or, ..) | Op::Insert { .. }
                if value.bits > 64 && other_lane_above(function, id, 0, i128::from(bits)) =>
            {
                return UpperLanes::Packed;
            }
            _ => break,
        }
    }
    UpperLanes::Zero
}

/// What a lane of a register is taken from and at which bit of it: `id`
/// without the shifts, masks, extensions and extractions that move or cut
/// it out.
fn lane_source(function: &Function, mut id: ValueId) -> (ValueId, i128) {
    let constant = |id: ValueId| super::address_constants::number(function, id);
    let mut from: i128 = 0;
    for _ in 0..16 {
        id = match function.value(id).op {
            Op::Ext { signed: false, v } => v,
            Op::Extract { lo, v } => {
                from += i128::from(lo);
                v
            }
            Op::Bin(BinaryOp::ShiftRight, a, count) => match constant(count) {
                Some(count) if count < 128 => {
                    from += count as i128;
                    a
                }
                _ => return (id, from),
            },
            Op::Bin(BinaryOp::And, a, b) if constant(b).is_some() => a,
            Op::Bin(BinaryOp::And, a, b) if constant(a).is_some() => b,
            _ => return (id, from),
        };
    }
    (id, from)
}

/// Whether `id`, an `or` or an insert of lanes, puts above its lowest
/// lane anything but a lane left where it was: a lane moved there from
/// elsewhere in a register, the low lane copied up (a broadcast,
/// `movddup`), or a constant that is not zero at or above bit `width`.
/// What the lanes held before and are left holding (an entry value's, a
/// call's) is no such value; one the code moved there is, whatever it is.
/// Only bits below `below` count.
fn other_lane_above(function: &Function, id: ValueId, width: u16, below: i128) -> bool {
    // (bit the value starts at, the value)
    let mut terms: Vec<(i128, ValueId)> = Vec::new();
    let mut work = vec![(0_i128, id)];
    while let Some((at, id)) = work.pop() {
        if terms.len() + work.len() > 32 {
            return true;
        }
        if at >= below {
            continue;
        }
        match function.value(id).op {
            Op::Bin(BinaryOp::Or, a, b) => work.extend([(at, a), (at, b)]),
            Op::Bin(BinaryOp::ShiftLeft, a, count) => match function.value(count).op {
                Op::Const(count) if count.get() < 128 => work.push((at + count.get() as i128, a)),
                _ => terms.push((at, id)),
            },
            Op::Insert { lo, into, v } => work.extend([(at, into), (at + i128::from(lo), v)]),
            Op::Ext { signed: false, v } => work.push((at, v)),
            // A constant at the bottom is a mask (`orps` of a sign bit);
            // one put higher up places its bits there.
            Op::Const(constant) => {
                if at > 0
                    && at < 128
                    && (super::address_constants::moves(function, id)
                        || (constant.get() << (at as u32)) >> width.min(127) != 0)
                {
                    return true;
                }
            }
            _ => terms.push((at, id)),
        }
    }
    // Above bit 0, not only above the scalar: two floats put side by side
    // are no `double` (`_mm_set_ps(0, 0, b, a)`).
    terms
        .iter()
        .any(|&(at, id)| at > 0 && lane_source(function, id).1 != at)
}

/// Where an address points, for [`upper_lanes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// A constant address, neither indexed nor relative to a register.
    Constant,
    /// The stack pointer's entry value or a frame slot, plus an offset.
    Frame(FrameBase, i128),
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FrameBase {
    StackPointer,
    Slot(super::hir::SlotId),
}

/// `addr` as a constant, or as a frame base plus a constant offset. A
/// register plus a constant, however large, and an address indexed by a
/// register are neither.
fn frame_place(function: &Function, mut addr: ValueId) -> Place {
    let constant = |id: ValueId| match function.value(id).op {
        Op::Const(c) => Some(i128::from(c.get() as u64 as i64)),
        _ => None,
    };
    let mut offset: i128 = 0;
    for _ in 0..16 {
        match function.value(addr).op {
            Op::Const(_) if offset == 0 => return Place::Constant,
            Op::LiveIn(var) if function.var_name(var) == "rsp" => {
                return Place::Frame(FrameBase::StackPointer, offset);
            }
            Op::SlotAddr(slot) => return Place::Frame(FrameBase::Slot(slot), offset),
            Op::Bin(BinaryOp::Add, a, b) => match (constant(a), constant(b)) {
                (_, Some(c)) => {
                    offset = offset.wrapping_add(c);
                    addr = a;
                }
                (Some(c), None) => {
                    offset = offset.wrapping_add(c);
                    addr = b;
                }
                (None, None) => return Place::Other,
            },
            Op::Bin(BinaryOp::Subtract, a, b) => match constant(b) {
                Some(c) => {
                    offset = offset.wrapping_sub(c);
                    addr = a;
                }
                None => return Place::Other,
            },
            _ => return Place::Other,
        }
    }
    Place::Other
}

/// The lowest offset from `base` whose address the function uses as a
/// value: stores, passes to a call (the stack pointer a call is handed
/// aside), or computes with anything but a constant. What it is handed
/// may reach any byte from there up. `i128::MAX` where there is none.
fn frame_escape(function: &Function, base: FrameBase) -> i128 {
    let mut lowest = i128::MAX;
    let mut escape = |id: ValueId| {
        if let Place::Frame(other, offset) = frame_place(function, id)
            && other == base
        {
            lowest = lowest.min(offset);
        }
    };
    for value in &function.values {
        match &value.op {
            Op::Load { .. } => {}
            Op::Store { v, .. } => escape(*v),
            Op::Call(site) => {
                for arg in &site.args {
                    let super::hir::ArgLoc::Register(var) = arg.loc;
                    if function.var_name(var) != "rsp" {
                        escape(arg.value);
                    }
                }
            }
            // The parts of a frame address are not uses of it.
            Op::Bin(BinaryOp::Add | BinaryOp::Subtract, a, b)
                if matches!(function.value(*b).op, Op::Const(_))
                    || matches!(function.value(*a).op, Op::Const(_)) => {}
            op => op.for_each_operand(&mut escape),
        }
    }
    lowest
}

/// The width of a scalar lane.
fn lane_width(lane: super::calls::FloatLane) -> Option<u16> {
    match lane {
        super::calls::FloatLane::Float => Some(32),
        super::calls::FloatLane::Double => Some(64),
        super::calls::FloatLane::Register => None,
    }
}

/// Whether `value` is a vector whose lanes above the first were moved there
/// from other values: the result of a shuffle, unpack or broadcast
/// (SHUFPS, PSHUFD, UNPCKLPS, MOVLHPS, ...), as lane shifts and inserts.
/// Compilers emit the same instruction for a `__m128` result and for the
/// lane a scalar takes from a vector (`_mm_cvtss_f32(_mm_shuffle_ps(v, v,
/// 0x55))`), so a returned one is the vector only where a caller reads more
/// than its low lane (`Function::vector_result_read`) or where packed code
/// made the lanes above it ([`UpperLanes::Packed`]), and otherwise the low
/// lane, uncertain.
pub(crate) fn shuffle_result(function: &Function, value: ValueId) -> bool {
    fn moves_lanes(function: &Function, id: ValueId, depth: u8) -> bool {
        let value = function.value(id);
        if value.bits != 128 || value.class != Class::Int || depth > 8 {
            return false;
        }
        match value.op {
            Op::Bin(BinaryOp::ShiftLeft | BinaryOp::ShiftRight, _, count) => {
                matches!(function.value(count).op, Op::Const(count)
                    if (1..128).contains(&count.get()) && count.get() % 32 == 0)
            }
            Op::Bin(BinaryOp::Or, a, b) => {
                moves_lanes(function, a, depth + 1) || moves_lanes(function, b, depth + 1)
            }
            Op::Insert { lo, .. } => lo >= 32 && lo % 32 == 0,
            _ => false,
        }
    }
    moves_lanes(function, value, 0)
}

/// The lane width a caller check asks about for the shuffle result a
/// return of `values` shows in XMM0 ([`shuffle_result`]).
pub(crate) fn shuffle_return_bits(
    function: &Function,
    values: &[(RetLoc, ValueId)],
) -> Option<u16> {
    values.iter().find_map(|&(loc, value)| match loc {
        RetLoc::Vector(var)
            if function.var_name(var) == "xmm0" && shuffle_result(function, value) =>
        {
            match super::calls::float_lane(function, value).map(|(_, lane)| lane) {
                Some(super::calls::FloatLane::Double) => Some(64),
                _ => Some(32),
            }
        }
        _ => None,
    })
}

/// The lane width a caller check asks about for a scalar a return of
/// `values` shows in XMM0 whose sign was changed in every lane, over lanes
/// known to be zero (`-*p`, or `_mm_xor_ps(_mm_load_ss(p),
/// _mm_set1_ps(-0.0f))`): the lanes above it are a vector's where a caller
/// reads them ([`upper_lanes`]).
pub(crate) fn negated_return_bits(
    function: &mut Function,
    values: &[(RetLoc, ValueId)],
) -> Option<u16> {
    let (value, width) = values.iter().find_map(|&(loc, value)| match loc {
        RetLoc::Vector(var) if function.var_name(var) == "xmm0" => {
            let (_, lane) = super::calls::float_lane(function, value)?;
            Some((value, lane_width(lane)?))
        }
        _ => None,
    })?;
    if upper_lanes(function, value, width) != UpperLanes::Scalar {
        return None;
    }
    let read = std::mem::replace(&mut function.vector_result_read, true);
    let vector = upper_lanes(function, value, width) == UpperLanes::Packed;
    function.vector_result_read = read;
    vector.then_some(width)
}

/// The values a sign-bit mask ([`super::hir::ValueOp::MoveMask`]) reads
/// that no vector operation computes. Each gets a variable of its own:
/// where the text has no vector type for it, the mask prints as the bits
/// of each lane, reading it once per lane.
pub(crate) fn move_mask_sources(function: &Function) -> Vec<bool> {
    let mut sources = vec![false; function.values.len()];
    for value in &function.values {
        if let Op::Intrinsic { name, args } = &value.op
            && let Some(IntrinsicDef::Value {
                op: super::hir::ValueOp::MoveMask { .. },
            }) = function.intrinsics.get(*name as usize)
            && let [source] = **args
            && !matches!(
                function.value(source).op,
                Op::Intrinsic { .. } | Op::Result { .. }
            )
        {
            sources[source as usize] = true;
        }
    }
    sources
}

/// The lane a Microsoft x64 function returns where XMM0 holds the result
/// of a packed conversion on every path that nothing but the return reads.
/// MSVC converts a scalar with the packed instruction too (`cvtdq2ps xmm0,
/// xmm0` for `(float)i`), so the result is the low lane, marked uncertain
/// (`float_return_uncertain`), unless a caller reads more of the register
/// (`Function::vector_result_read`): then it is the vector. A conversion to
/// integers has no scalar form in XMM0: the vector.
pub(crate) fn conversion_return(
    function: &Function,
    value: ValueId,
) -> Option<super::calls::FloatLane> {
    use super::calls::FloatLane;
    if function.sysv_float_returns
        || function.value(value).bits != 128
        || function.value(value).class != Class::Int
    {
        return None;
    }
    let lane = conversion_lane(function, value)?;
    if super::calls::read_by_an_instruction(function, value) {
        return None;
    }
    Some(if function.vector_result_read {
        FloatLane::Register
    } else {
        lane
    })
}

/// The lane of the packed conversion whose register result `value` is:
/// the scalar lane of a conversion to floating point, the whole register
/// of one to integers.
fn conversion_lane(function: &Function, value: ValueId) -> Option<super::calls::FloatLane> {
    use super::calls::FloatLane;
    use crate::ir::X86FloatOp;
    let Op::Result { of, index } = function.value(value).op else {
        return None;
    };
    let Op::Intrinsic { name, .. } = &function.value(of).op else {
        return None;
    };
    let Some(IntrinsicDef::Effect { effect, writes, .. }) = function.intrinsics.get(*name as usize)
    else {
        return None;
    };
    let Effect::X86Float {
        op, bits, register, ..
    } = effect.as_ref()
    else {
        return None;
    };
    let written = writes.get(usize::from(index))?;
    if function.var_name(*written) != register.root {
        return None;
    }
    match op {
        X86FloatOp::PackedFromSigned => FloatLane::of_bits(*bits),
        X86FloatOp::PackedWiden => Some(FloatLane::Double),
        X86FloatOp::PackedNarrow => Some(FloatLane::Float),
        X86FloatOp::PackedToSigned | X86FloatOp::PackedToSignedTruncate => {
            Some(FloatLane::Register)
        }
        _ => None,
    }
}

/// The lane width a Microsoft x64 caller check asks about for the packed
/// conversion a return of `values` shows (`CalleeSource::xmm0_vector_read`).
pub(crate) fn conversion_return_bits(
    function: &Function,
    values: &[(RetLoc, ValueId)],
) -> Option<u16> {
    if function.sysv_float_returns {
        return None;
    }
    values.iter().find_map(|&(loc, value)| match loc {
        RetLoc::Vector(var) if function.var_name(var) == "xmm0" => {
            match conversion_lane(function, value)? {
                super::calls::FloatLane::Float => Some(32),
                super::calls::FloatLane::Double => Some(64),
                super::calls::FloatLane::Register => None,
            }
        }
        _ => None,
    })
}

/// Whether the XMM0 value a System V return shows may be no result
/// ([`FloatResult::Uncertain`]).
pub fn float_return_uncertain(function: &Function, values: &[(RetLoc, ValueId)]) -> bool {
    if stated_bits(function).is_some() {
        return false;
    }
    // A shuffle's low lane (`shuffle_result`).
    if !function.vector_result_read
        && matches!(returned_at(function, values), Some((RetLoc::Vector(_), _)))
        && values.iter().any(|&(loc, value)| {
            matches!(loc, RetLoc::Vector(var) if function.var_name(var) == "xmm0")
                && shuffle_result(function, value)
        })
    {
        return true;
    }
    // Microsoft x64: a packed conversion's low lane (`conversion_return`).
    if !function.sysv_float_returns
        && let Some((RetLoc::Vector(_), shown)) = returned_at(function, values)
    {
        return function.value(shown).bits == 128
            && super::calls::float_lane(function, shown).is_none()
            && !super::calls::packed_vector(function, shown)
            && conversion_return(function, shown)
                .is_some_and(|lane| lane != super::calls::FloatLane::Register);
    }
    function.sysv_float_returns
        && function.float_result.is_none()
        && matches!(returned_at(function, values), Some((RetLoc::Vector(_), _)))
        && values.iter().any(|&(loc, value)| {
            matches!(loc, RetLoc::Vector(var)
                if function.var_name(var) == "xmm0"
                    && (sysv_float_result(function, var, value) == FloatResult::Uncertain
                        || two_halves(function, value)))
        })
}

/// The value a return statement shows when it is XMM0's.
pub fn float_returned(function: &Function, values: &[(RetLoc, ValueId)]) -> Option<ValueId> {
    match returned_at(function, values) {
        Some((RetLoc::Vector(_), value)) => Some(value),
        _ => None,
    }
}

/// What a return of a proven two-register result
/// (`Function::result_pair`) hands back in each register: the value, and
/// for an XMM register the lane the text shows it as
/// (`shown_float_lane`; the whole register where nothing narrower is
/// shown or where lanes were moved together). `None` where a register is not observed.
pub fn pair_returned(
    function: &Function,
    values: &[(RetLoc, ValueId)],
) -> Option<[(ValueId, Option<super::calls::FloatLane>); 2]> {
    let proof = function.result_pair?;
    let find = |name: &str| {
        let (_, value) = values
            .iter()
            .find(|(loc, _)| function.var_name(loc.var()) == name)?;
        Some(if name.starts_with("xmm") {
            // Lanes moved together (`struct { float a, b, c; }` packs `a`
            // and `b` in XMM0) are the whole register: the eightbyte may
            // hold more than the low lane.
            let (shown, lane) = if shuffle_result(function, *value) {
                (*value, super::calls::FloatLane::Register)
            } else {
                shown_float_lane(function, *value)
                    .unwrap_or((*value, super::calls::FloatLane::Register))
            };
            (shown, Some(lane))
        } else {
            (*value, None)
        })
    };
    let [first, second] = proof.pair.registers();
    Some([find(first)?, find(second)?])
}

/// Whether every return of a proven two-register result
/// (`Function::result_pair`) shows what the code leaves in both registers.
pub fn pair_shown(function: &Function) -> bool {
    function.blocks.iter().all(|block| {
        let Terminator::Return { target, values, .. } = &block.term else {
            return true;
        };
        target.is_some() || pair_returned(function, values).is_some()
    })
}

/// The lane of the XMM0 value a return statement shows.
pub fn float_returned_lane(
    function: &Function,
    values: &[(RetLoc, ValueId)],
) -> Option<super::calls::FloatLane> {
    float_returned(function, values)?;
    values.iter().find_map(|&(loc, value)| match loc {
        RetLoc::Vector(_) => shown_float_lane(function, value).map(|(_, lane)| lane),
        _ => None,
    })
}

fn is_trivial(function: &Function, id: ValueId) -> bool {
    let constant = |id: ValueId| matches!(function.value(id).op, Op::Const(_));
    let leaf = |id: ValueId| constant(id) || matches!(function.value(id).op, Op::LiveIn(_));
    match &function.value(id).op {
        Op::Bin(BinaryOp::Add | BinaryOp::Subtract, a, b) => leaf(*a) && leaf(*b),
        // What an address of the image becomes with a part written
        // (`address_constants::folds_insert`) is as constant as it is.
        Op::Insert { into, v, .. } => constant(*into) && constant(*v),
        _ => false,
    }
}

/// Whether running the value changes memory or prevents moving a load past it.
pub(crate) fn writes_memory(function: &Function, id: ValueId) -> bool {
    match &function.value(id).op {
        Op::Store { .. } | Op::Call(_) | Op::Aarch64DitWrite { .. } => true,
        Op::OpaqueEffect { memory, .. } => *memory,
        Op::Intrinsic { name, .. } => match function.intrinsics.get(*name as usize) {
            Some(IntrinsicDef::Effect {
                writes,
                side_effect,
                ..
            }) => {
                *side_effect
                    || writes.iter().any(|&var| {
                        function
                            .vars
                            .get(usize::from(var))
                            .is_some_and(|var| var.class == Class::Mem)
                    })
            }
            _ => false,
        },
        _ => false,
    }
}

#[derive(Clone)]
struct LoopInfo {
    latches: Vec<u32>,
    /// Sorted blocks of the natural loop, header included.
    members: Vec<u32>,
}

impl LoopInfo {
    fn contains(&self, block: u32) -> bool {
        self.members.binary_search(&block).is_ok()
    }
}

#[derive(Clone)]
struct Graph {
    dom: DomTree,
    /// Immediate post-dominator, or `NONE` when paths from the block reach
    /// no common block before leaving the function.
    ipdom: Vec<u32>,
    /// Blocks each block dominates, itself included.
    subtree: Vec<u32>,
    loops: Vec<Option<LoopInfo>>,
}

/// Immediate post-dominators: dominators of the reversed graph from one
/// virtual exit that every block without a successor leads to.
///
/// With `dom`, the edges back to a loop's header are left out, so that
/// inside a loop the arms of a branch meet where one iteration's paths
/// meet. Without it, loops are kept whole, and a loop's header is
/// post-dominated by the block where the paths leaving the loop meet.
///
/// Edges into a block of `exits` are left out, and a block all of whose
/// successors are left out leads to the virtual exit instead, as does the
/// header of a loop all of whose exits are left out (`sealed`). Such a block
/// only leaves the function: it is nested where it is dominated or copied
/// to each place that reaches it, so a path through it never has to meet
/// the others. A branch whose other paths meet again is then laid out as
/// an `if` up to that meeting point, with the leaving path inside it.
fn post_dominators(
    function: &Function,
    dom: Option<&DomTree>,
    exits: &[bool],
    sealed: &[bool],
    open_cycles: Option<&[u32]>,
    budget: &mut Budget,
) -> Result<Vec<u32>, LimitHit> {
    let count = function.blocks.len();
    let exit = count as u32;
    let mut reversed_succs: Vec<Vec<u32>> = vec![Vec::new(); count + 1];
    let mut reversed_preds: Vec<Vec<u32>> = vec![Vec::new(); count + 1];
    for (index, block) in function.blocks.iter().enumerate() {
        let mut kept = 0;
        for &target in &block.succs {
            budget.spend(1)?;
            if exits.get(target as usize).copied().unwrap_or(false) {
                continue;
            } else if !dom.is_some_and(|dom| {
                dom.rpo_index[target as usize] <= dom.rpo_index[index]
                    && dom.dominates(target, index as u32)
            }) {
                kept += 1;
                reversed_succs[target as usize].push(index as u32);
                reversed_preds[index].push(target);
            }
        }
        if kept == 0 || sealed.get(index).copied().unwrap_or(false) {
            reversed_succs[count].push(index as u32);
            reversed_preds[index].push(exit);
        }
    }
    // A cycle none of whose kept edges leads on to the exit (one with more
    // than one entry, which no natural loop header seals, or one whose
    // every exit only leaves) leaves every block in front of it without a
    // post-dominator. The first such block in reverse postorder, the
    // cycle's first entry on the way from the function's entry, leads to
    // the exit too, as a sealed loop's header does; repeated until every
    // block reaches the exit.
    if let Some(order) = open_cycles {
        let mut reached = vec![false; count + 1];
        let mut work = vec![exit];
        reached[count] = true;
        fn spread(
            work: &mut Vec<u32>,
            reached: &mut [bool],
            reversed_succs: &[Vec<u32>],
            budget: &mut Budget,
        ) -> Result<(), LimitHit> {
            while let Some(node) = work.pop() {
                for &next in &reversed_succs[node as usize] {
                    budget.spend(1)?;
                    if !std::mem::replace(&mut reached[next as usize], true) {
                        work.push(next);
                    }
                }
            }
            Ok(())
        }
        spread(&mut work, &mut reached, &reversed_succs, budget)?;
        let mut position = vec![u32::MAX; count];
        for (index, &block) in order.iter().enumerate() {
            if let Some(slot) = position.get_mut(block as usize) {
                *slot = index as u32;
            }
        }
        // The head of a cycle that does not reach the exit: the target of a
        // kept edge that goes back in reverse postorder, latest first, so
        // that a cycle every other one leads into is joined first.
        let mut heads: Vec<u32> = Vec::new();
        for (index, preds) in reversed_preds.iter().enumerate().take(count) {
            for &target in preds {
                budget.spend(1)?;
                if target != exit
                    && !reached[index]
                    && position[target as usize] <= position[index]
                    && position[target as usize] != u32::MAX
                {
                    heads.push(target);
                }
            }
        }
        heads.sort_unstable_by_key(|&head| std::cmp::Reverse(position[head as usize]));
        heads.dedup();
        let rest: Vec<u32> = order.to_vec();
        for block in heads.into_iter().chain(rest) {
            if (block as usize) < count && !reached[block as usize] {
                reversed_succs[count].push(block);
                reversed_preds[block as usize].push(exit);
                reached[block as usize] = true;
                work.push(block);
                spread(&mut work, &mut reached, &reversed_succs, budget)?;
            }
        }
    }
    let post = dom::dominators(&reversed_succs, &reversed_preds, exit, budget)?;
    Ok((0..count)
        .map(|index| match post.idom[index] {
            parent if parent == exit => NONE,
            parent => parent,
        })
        .collect())
}

/// Cycles with more than one entry, laid out as loops (readability layer).
///
/// For each edge that goes back in reverse postorder to a block that does
/// not dominate its source, the cycle is every block that both is reached
/// from that block and reaches it (its strongly connected component), and
/// the block is its header when it is the cycle's first block in reverse
/// postorder and heads no natural loop. The layout then reaches every
/// other entry from outside the cycle only by copying the short region
/// from that entry up to the header, which it does where the header is
/// what follows the enclosing construct, or by a `goto` as before. Running
/// the tree runs the same blocks in the same order either way.
fn irreducible_loops(
    succs: &[Vec<u32>],
    preds: &[Vec<u32>],
    dom: &DomTree,
    loops: &mut [Option<LoopInfo>],
    mut total: usize,
    budget: &mut Budget,
) -> Result<(), LimitHit> {
    let count = succs.len();
    let mut forward = vec![NONE; count];
    let mut backward = vec![NONE; count];
    let mut tried = vec![false; count];
    for (index, block) in succs.iter().enumerate() {
        if dom.idom[index] == NONE {
            continue;
        }
        for &target in block {
            budget.spend(1)?;
            let head = target as usize;
            if dom.idom[head] == NONE
                || dom.rpo_index[head] > dom.rpo_index[index]
                || dom.dominates(target, index as u32)
                || loops[head].is_some()
                || std::mem::replace(&mut tried[head], true)
            {
                continue;
            }
            // The component of `target`.
            let stamp = target;
            let mut work = vec![target];
            forward[head] = stamp;
            while let Some(node) = work.pop() {
                for &next in &succs[node as usize] {
                    budget.spend(1)?;
                    if forward[next as usize] != stamp && dom.idom[next as usize] != NONE {
                        forward[next as usize] = stamp;
                        work.push(next);
                    }
                }
            }
            let mut members = vec![target];
            backward[head] = stamp;
            work.push(target);
            while let Some(node) = work.pop() {
                for &prev in &preds[node as usize] {
                    budget.spend(1)?;
                    if backward[prev as usize] != stamp
                        && forward[prev as usize] == stamp
                        && dom.idom[prev as usize] != NONE
                    {
                        backward[prev as usize] = stamp;
                        members.push(prev);
                        work.push(prev);
                    }
                }
            }
            // The header comes first among the members, and no member is
            // already a header: the cycle is laid out from its first block.
            if members.len() < 2
                || backward[index] != stamp
                || members.iter().any(|&member| {
                    dom.rpo_index[member as usize] < dom.rpo_index[head]
                        || (member != target
                            && loops[member as usize].as_ref().is_some_and(|inner| {
                                inner
                                    .members
                                    .iter()
                                    .any(|&block| backward[block as usize] != stamp)
                            }))
                })
            {
                continue;
            }
            total += members.len();
            if total > MAX_LOOP_MEMBERS {
                return Ok(());
            }
            members.sort_unstable();
            let latches = preds[head]
                .iter()
                .copied()
                .filter(|pred| members.binary_search(pred).is_ok())
                .collect();
            loops[head] = Some(LoopInfo { latches, members });
        }
    }
    Ok(())
}

impl Graph {
    fn new(function: &Function, budget: &mut Budget, readable: bool) -> Result<Self, LimitHit> {
        let count = function.blocks.len();
        let succs: Vec<Vec<u32>> = function
            .blocks
            .iter()
            .map(|block| block.succs.clone())
            .collect();
        let preds: Vec<Vec<u32>> = function
            .blocks
            .iter()
            .map(|block| block.preds.clone())
            .collect();
        let dom = dom::dominators(&succs, &preds, 0, budget)?;
        // Filled in once the blocks that only leave are known.
        let ipdom = Vec::new();
        let mut subtree = vec![1u32; count];
        for &node in dom.rpo.iter().rev() {
            let parent = dom.idom[node as usize];
            if parent != NONE && parent != node {
                subtree[parent as usize] += subtree[node as usize];
            }
        }
        // Natural loops: every edge to a block that dominates its source.
        let mut latches: Vec<Vec<u32>> = vec![Vec::new(); count];
        for (index, block) in succs.iter().enumerate() {
            for &target in block {
                budget.spend(1)?;
                if dom.dominates(target, index as u32) {
                    latches[target as usize].push(index as u32);
                }
            }
        }
        let mut loops: Vec<Option<LoopInfo>> = (0..count).map(|_| None).collect();
        let mut stamp = vec![NONE; count];
        let mut total = 0usize;
        for header in 0..count {
            if latches[header].is_empty() {
                continue;
            }
            let mut members = vec![header as u32];
            stamp[header] = header as u32;
            let mut work = Vec::new();
            for &latch in &latches[header] {
                if stamp[latch as usize] != header as u32 {
                    stamp[latch as usize] = header as u32;
                    members.push(latch);
                    work.push(latch);
                }
            }
            while let Some(block) = work.pop() {
                for &pred in &preds[block as usize] {
                    budget.spend(1)?;
                    // A predecessor the header does not dominate is not
                    // reachable from the entry.
                    if stamp[pred as usize] != header as u32 && dom.idom[pred as usize] != NONE {
                        stamp[pred as usize] = header as u32;
                        members.push(pred);
                        work.push(pred);
                    }
                }
            }
            total += members.len();
            if total > MAX_LOOP_MEMBERS {
                // The remaining loops stay unstructured.
                break;
            }
            members.sort_unstable();
            loops[header] = Some(LoopInfo {
                latches: std::mem::take(&mut latches[header]),
                members,
            });
        }
        if readable && total <= MAX_LOOP_MEMBERS {
            irreducible_loops(&succs, &preds, &dom, &mut loops, total, budget)?;
        }
        Ok(Self {
            dom,
            ipdom,
            subtree,
            loops,
        })
    }
}

/// Where each value is defined: block and position, a phi before every
/// body value.
struct Positions {
    block: Vec<u32>,
    index: Vec<i64>,
}

impl Positions {
    fn new(function: &Function) -> Self {
        let mut block = vec![NONE; function.values.len()];
        let mut index = vec![0i64; function.values.len()];
        for (number, source) in function.blocks.iter().enumerate() {
            for &phi in &source.phis {
                block[phi as usize] = number as u32;
                index[phi as usize] = -1;
            }
            for (position, &id) in source.body.iter().enumerate() {
                block[id as usize] = number as u32;
                index[id as usize] = position as i64;
            }
        }
        Self { block, index }
    }
}

#[derive(Clone)]
struct Plan {
    kind: Vec<Kind>,
    var_of: Vec<u32>,
    vars: Vec<VarInfo>,
    /// Results of each effect statement, in definition order.
    binds: HashMap<ValueId, Vec<ValueId>>,
    hidden_saves: Vec<String>,
    private_stores: Vec<PrivateStore>,
    return_slot_stores: u32,
    bounded_stores: u32,
    bounded_through_calls: bool,
    /// Other printed stores that could reach the return address only by
    /// leaving the object of the frame their address starts in.
    stores_within_objects: u32,
    /// See [`Tree::stores_not_found`] and [`Tree::lone_frame_stores`].
    stores_not_found: u32,
    lone_frame_stores: u32,
    indexed: super::indexed_frame::IndexedFrame,
    homes: super::home_space::Homes,
    variadic: super::home_space::VariadicSpills,
    /// Loads of read-only image data printed at each reader as the literal
    /// they read (`condense_loads::read_only_floats`), sorted.
    constant_loads: Vec<ValueId>,
}

/// The operand of a byte swap of a whole value (`Value::ByteSwap` with one
/// lane), as the big-endian PowerPC lifter wraps every memory access.
pub(crate) fn whole_byte_swap(function: &Function, id: ValueId) -> Option<ValueId> {
    let value = function.value(id);
    let Op::Intrinsic { name, args } = &value.op else {
        return None;
    };
    let Some(IntrinsicDef::Value {
        op: ValueOp::ByteSwap { lane_bits },
    }) = function.intrinsics.get(*name as usize)
    else {
        return None;
    };
    match args.as_ref() {
        [arg] if *lane_bits == value.bits => Some(*arg),
        _ => None,
    }
}

/// Code whose memory is big-endian (32-bit and big-endian 64-bit PowerPC,
/// big-endian MIPS): its loads and stores print in the target's byte order.
pub(crate) fn big_endian_memory(convention: Option<CallConvention>) -> bool {
    matches!(
        convention,
        Some(
            CallConvention::Ppc64ElfV1
                | CallConvention::Ppc32Sysv
                | CallConvention::Sparc32
                | CallConvention::Sparc64
                | CallConvention::Mips32O32Be
                | CallConvention::MipsN32Be
                | CallConvention::MipsN64Be
        )
    )
}

/// Mark the stores that only save a preserved register, or AArch64's link
/// register (x30, the return address).
///
/// Such a store writes the entry value of a register the convention
/// preserves (or of x30) to a slot of the function's own frame, and nothing printed
/// loads from that slot or takes its address: the only reader is the
/// restore before a return, which is not printed either. Leaving the pair
/// out rests on two assumptions that the caller counts: no access through
/// another pointer reaches the slot, and a caller does not read below its
/// own frame after the return.
fn hide_saves(
    function: &Function,
    calls: &CallTable,
    convention: Option<CallConvention>,
    marked: &[bool],
    kind: &mut [Kind],
) -> Saves {
    let Some(convention) = convention else {
        return Saves::default();
    };
    let Some(sp) = stack_pointer(convention).and_then(|root| {
        function.vars.iter().position(
            |var| matches!(&var.variable, Variable::Register { root: name } if name == root),
        )
    }) else {
        return Saves::default();
    };
    let sp = sp as VarId;
    let frame = Frame::new(function, sp);
    // Loads only written back where they came from, unchanged (`lock or
    // [rsp], 0`, a fence): no read of what the slot holds.
    let mut uses = vec![0u32; function.values.len()];
    for value in &function.values {
        value.op.for_each_operand(|operand| {
            if let Some(count) = uses.get_mut(operand as usize) {
                *count += 1;
            }
        });
    }
    for block in &function.blocks {
        block.term.for_each_operand(|operand| {
            if let Some(count) = uses.get_mut(operand as usize) {
                *count += 1;
            }
        });
    }
    let written_back: Vec<ValueId> = function
        .values
        .iter()
        .filter_map(|value| match value.op {
            Op::Store { mem_in, addr, v } => match function.value(v).op {
                Op::Load { mem, addr: from }
                    if mem == mem_in && from == addr && uses[v as usize] == 1 =>
                {
                    Some(v)
                }
                _ => None,
            },
            _ => None,
        })
        .collect();
    // Slots something printed loads from.
    let mut read: Vec<(i64, i64)> = Vec::new();
    for (slot, value) in function.values.iter().enumerate() {
        if marked[slot]
            && !written_back.contains(&(slot as ValueId))
            && let Op::Load { addr, .. } = value.op
            && let Some(offset) = entry_stack_offset(function, addr, sp)
        {
            read.push((offset, i64::from(value.bits.div_ceil(8))));
        }
    }
    // Printed loads and stores through a stack address that is not one
    // constant offset (`fp[i]`, `p = fp - 2; p[i]`, a pointer stepped in a
    // loop): the entry offsets they may reach, or `None` where that is not
    // bounded and they may reach any slot.
    // Where frame addresses are stored: what a load may read one back
    // from, and whether one may be a call's stack argument.
    let memory = FrameMemory::of(function, calls, sp, &frame);
    let accesses: Vec<Access> = function
        .values
        .iter()
        .enumerate()
        .filter(|&(slot, _)| marked[slot])
        .filter_map(|(_, value)| {
            let (addr, bits, store) = match value.op {
                Op::Load { addr, .. } => (addr, value.bits, false),
                Op::Store { addr, v, .. } => (addr, function.value(v).bits, true),
                _ => return None,
            };
            variable_stack_reach(
                function,
                calls,
                addr,
                sp,
                &memory,
                i128::from(bits.div_ceil(8)),
            )
            .map(|reach| Access { store, addr, reach })
        })
        .collect();
    // On x86-64 the return address is the 8 bytes at the entry stack
    // pointer. A printed store through a frame address that may reach
    // them (`v = __builtin_frame_address(0); v[1] = x;`, `fp[i] = x`)
    // may change where the function returns to, which the text does not
    // show: the function is partial, as for a store proved to write
    // there (`xmm_results::moved_returns`). A store into a stack object
    // below the saves (`buf[i] = x`, a pointer stepped through it or kept
    // in memory) is taken to stay within the object, as it does in any
    // valid C or C++ source, and the text says so; one through the frame
    // pointer or another address at or above the saves is not. So is one
    // whose address is followed less far, where no other frame address can
    // be in it (`local_origins`). Loads are left as they are: a save one may
    // read stays shown.
    let (mut return_slot_stores, mut bounded_stores) = (0_u32, 0_u32);
    let mut bounded_through_calls = false;
    let mut stores_within_objects = 0_u32;
    let (mut stores_not_found, mut lone_frame_stores) = (0_u32, 0_u32);
    let mut indexed = super::indexed_frame::IndexedFrame::default();
    // Whether every access whose reach is not known starts from an object
    // that is no save (`local_origins`).
    let mut within_locals = false;
    if matches!(
        convention,
        CallConvention::SysvAmd64 | CallConvention::MicrosoftX64
    ) {
        // The lowest save of a preserved register's entry value, or the
        // return address where there is none below it.
        let saved: Vec<(i64, i64)> = function
            .values
            .iter()
            .filter_map(|value| match value.op {
                Op::Store { addr, v, .. } => match function.value(v).op {
                    Op::LiveIn(var) => match &function.vars.get(usize::from(var))?.variable {
                        Variable::Register { root } if convention.preserves_register(root) => {
                            let bytes = i64::from(function.value(v).bits.div_ceil(8));
                            Some((entry_stack_offset(function, addr, sp)?, bytes))
                        }
                        _ => None,
                    },
                    _ => None,
                },
                _ => None,
            })
            .collect();
        let saves = saved.iter().fold(0_i64, |low, &(at, _)| low.min(at));
        // The frame addresses stored to memory, which a load may read back.
        let stored: Vec<ValueId> = function
            .values
            .iter()
            .filter_map(|value| match value.op {
                Op::Store { v, .. } if stack_derived(function, calls, v, sp, &memory) => Some(v),
                _ => None,
            })
            .collect();
        let in_objects = local_origins(
            function, calls, convention, &frame, &memory, &stored, &saved, &accesses,
        );
        within_locals = in_objects.iter().all(|&(local, _)| local);
        let handed: Vec<ValueId> = (calls.calls.iter())
            .flat_map(|call| call.args.iter().map(|arg| arg.value))
            .collect();
        let checks: Vec<ValueId> = (0..function.values.len() as ValueId)
            .filter(|&id| left_out_call(function, calls, id))
            .collect();
        indexed = super::indexed_frame::indexed_frame(
            function,
            &super::indexed_frame::Facts {
                sp,
                microsoft: convention == CallConvention::MicrosoftX64,
                saves: &saved,
                printed: marked,
                handed: &handed,
                checks: &checks,
            },
            |addr, bytes| variable_stack_reach(function, calls, addr, sp, &memory, bytes).flatten(),
        );
        for (&Access { store, addr, reach }, &(_, within)) in accesses.iter().zip(&in_objects) {
            if !store || !reach.is_none_or(|(low, high)| low < 8 && 0 < high) {
                continue;
            }
            if let Some((_, through_calls)) =
                frame_origins(function, calls, addr, sp, &memory, &stored)
                    .filter(|(origins, _)| origins.iter().all(|&origin| origin < saves))
            {
                bounded_stores += 1;
                bounded_through_calls |= through_calls;
            } else {
                match within {
                    Some(Within::Found) => stores_within_objects += 1,
                    Some(Within::Unfound) if function.own_frame => stores_not_found += 1,
                    _ => {
                        return_slot_stores += 1;
                        lone_frame_stores += u32::from(within.is_some());
                    }
                }
            }
        }
    }
    let mut hidden = Vec::new();
    let mut private = Vec::new();
    // The addresses of hidden saves into a realigned frame, which name a
    // value of their own.
    let mut aligned_addresses = Vec::new();
    for block in &function.blocks {
        for &id in &block.body {
            let Op::Store { addr, v, .. } = function.value(id).op else {
                continue;
            };
            // A landing pad saves nothing: what it stores is for its
            // function, or for a callee that has the slot's address.
            if function.landing_pad {
                continue;
            }
            // An exchange with a slot is no save, whatever it stores.
            if super::x86_atomic::made(function, id) {
                continue;
            }
            // A big-endian store writes the swapped register value; the
            // swap is then part of the save.
            let stored = v;
            let (v, swap) = match big_endian_memory(Some(convention))
                .then(|| whole_byte_swap(function, v))
                .flatten()
            {
                Some(inner) => (inner, Some(stored)),
                None => (v, None),
            };
            let Op::LiveIn(var) = function.value(v).op else {
                continue;
            };
            let Some(Variable::Register { root }) =
                function.vars.get(usize::from(var)).map(|var| &var.variable)
            else {
                continue;
            };
            // A slot of a frame realigned by `and rsp, -K` is placed by its
            // displacement from the realigned address.
            let (offset, aligned) = match entry_stack_offset(function, addr, sp) {
                Some(offset) => (offset, None),
                None if matches!(
                    convention,
                    CallConvention::SysvAmd64 | CallConvention::MicrosoftX64
                ) =>
                {
                    match aligned_slot(function, addr, sp) {
                        Some((base, offset)) => (offset, Some(base)),
                        None => continue,
                    }
                }
                None => continue,
            };
            let power = matches!(
                convention,
                CallConvention::Ppc64ElfV2 | CallConvention::Ppc64ElfV1 | CallConvention::Ppc32Sysv
            );
            let mips = crate::mips64_ir::convention_variant(convention);
            // Microsoft x64 keeps the low 128 bits of XMM6-XMM15 across a
            // call; a save stores all of them (`movaps`/`movdqa`).
            let vector = convention == CallConvention::MicrosoftX64 && root.starts_with("xmm");
            let width: u16 = if vector {
                128
            } else if convention == CallConvention::Ppc32Sysv
                || matches!(convention, CallConvention::I386(_))
            {
                32
            } else if let Some(variant) = mips {
                u16::from(variant.gpr_bits())
            } else {
                64
            };
            let end = offset.saturating_add(i64::from(width / 8));
            // The link register holds the return address at entry: its save
            // is the return address's, which only the return reads back,
            // as the stack slot a `call` pushes is on x86-64.
            // AArch64 X30, RISC-V `ra` and the PowerPC LR are link registers.
            let link = ((root == "x30"
                || (root == "ra" && convention == CallConvention::RiscvLp64))
                && stack_pointer(convention) == Some("sp"))
                || (power && matches!(root.as_str(), "ppc_lr" | "ppc32_lr"))
                || (mips.is_some() && matches!(root.as_str(), "mips32_r31" | "mips64_r31"));
            // PowerPC's back chain: the entry stack pointer stored at the
            // new stack pointer by `stdu`/`stwu`, read only by unwinders.
            let back_chain = power && var == sp;
            // A save the function overwrites before a restore reads it
            // (`fp = __builtin_frame_address(0); fp[0] = x;`) is no save:
            // the restore reads what the overwrite left. A restore the
            // memory states do not settle (an effect on memory the function
            // does not model) is taken to read the save, as before. A part
            // or a routine runs in its function's frame, whose registers
            // its IR does not hold as entry values: its saves stay hidden.
            let overwritten = !back_chain
                && !link
                && !function.entry_registers_declared
                && function.values.iter().enumerate().any(|(load, value)| {
                    let Op::Load { addr: from, .. } = value.op else {
                        return false;
                    };
                    entry_stack_offset_through(function, from, sp).is_some_and(|start| {
                        start < end
                            && offset < start.saturating_add(i64::from(value.bits.div_ceil(8)))
                    }) && matches!(value.op, Op::Load { mem, .. } if memory_reaches(function, mem, id))
                        && reads_save(function, sp, var, load as ValueId, Some(id))
                            == Restore::Overwritten
                });
            let preserved = convention.preserves_register(root) || link;
            let bytes = end.saturating_sub(offset);
            // A slot whose address only derives other stack addresses (a
            // frame pointer at the slot pushed last, RSP realigned or
            // lowered right after a push) holds a save when every exit
            // restores the register from it and nothing else stores there.
            let escapes = frame.escapes(offset) || (vector && frame.escapes(offset + 8));
            let written = || {
                function.values.iter().enumerate().any(|(other, value)| {
                    other != id as usize
                        && matches!(value.op, Op::Store { addr, v: stored, .. }
                        if entry_stack_offset(function, addr, sp).is_some_and(|start| {
                            start < end
                                && offset
                                    < start.saturating_add(i64::from(
                                        function.value(stored).bits.div_ceil(8),
                                    ))
                        }))
                })
            };
            let kept = match aligned {
                None => {
                    !escapes
                        || (preserved
                            && !frame.taken(offset, bytes)
                            && restored(
                                function,
                                var,
                                |addr| entry_stack_offset(function, addr, sp) == Some(offset),
                                width,
                            )
                            && !written())
                }
                Some(base) => {
                    aligned_save_kept(function, sp, &frame, marked, id, base, (offset, bytes))
                        && (!preserved
                            || restored(
                                function,
                                var,
                                |addr| aligned_slot(function, addr, sp) == Some((base, offset)),
                                width,
                            ))
                }
            };
            // A scratch register's entry value stored where nothing reads
            // it back and no address of it goes anywhere passes nothing on:
            // System V RAX pushed only to keep the stack aligned, R10 or
            // R11 kept over a realignment.
            let scratch = match aligned {
                None => {
                    convention == CallConvention::SysvAmd64
                        && root == "rax"
                        && frame.is_outgoing(offset, bytes)
                }
                Some(_) => matches!(root.as_str(), "r10" | "r11"),
            };
            if (var == sp && !back_chain)
                || overwritten
                || function.value(v).bits != width
                || !(preserved || scratch)
                || !kept
                || aligned.is_none()
                    && read
                        .iter()
                        .any(|&(start, bytes)| start < end && offset < start.saturating_add(bytes))
            {
                continue;
            }
            // An access through a computed stack address may reach the slot
            // as far as the code shows: the save stays printed. The readable
            // view may leave it out, and says so, where every such access
            // starts from another object, within which valid C or C++ source
            // stays. That holds for the compiler's own save, not for a
            // register's value the program keeps in an object it indexes (a
            // global register variable), which can look the same: the view
            // asks the image's unwind data which of the two the store is
            // (`private_stores`). Here it is a candidate: a slot some exit
            // restores the register from. The exits hold no Microsoft x64
            // XMM register, so for those only the unwind data speaks.
            if aligned.is_none()
                && accesses.iter().any(|access| {
                    access.reach.is_none_or(|(low, high)| {
                        low < i128::from(end) && i128::from(offset) < high
                    })
                })
            {
                if preserved
                    && !link
                    && !back_chain
                    && within_locals
                    && !escapes
                    && !written()
                    && (vector || read_back(function, sp, var, offset, width))
                {
                    private.push(PrivateStore {
                        store: id,
                        offset,
                        kind: PrivateKind::Register(root.clone()),
                    });
                }
                continue;
            }
            kind[id as usize] = Kind::HiddenSave;
            if aligned.is_some() {
                aligned_addresses.push(addr);
            }
            // The swap a big-endian save stores is printed nowhere else
            // when the save is its only reader.
            if let Some(swap) = swap {
                let mut readers = 0_usize;
                for value in &function.values {
                    value.op.for_each_operand(|operand| {
                        if operand == swap {
                            readers += 1;
                        }
                    });
                }
                if readers == 1 {
                    kind[swap as usize] = Kind::Skip;
                }
            }
            if !hidden.contains(root) {
                hidden.push(root.clone());
            }
        }
    }
    // Such an address that only hidden saves and unprinted restores use
    // is printed nowhere.
    for address in aligned_addresses {
        let unused = function.values.iter().enumerate().all(|(user, value)| {
            let mut uses = false;
            value
                .op
                .for_each_operand(|operand| uses |= operand == address);
            !uses || kind[user] == Kind::HiddenSave || !marked[user]
        }) && function.blocks.iter().all(|block| {
            let mut uses = false;
            block
                .term
                .for_each_operand(|operand| uses |= operand == address);
            !uses
        });
        if unused {
            kind[address as usize] = Kind::Skip;
        }
    }
    private.extend(exception_state(function, sp, &frame, &read, kind));
    private.extend(function.parked_stores.iter().filter_map(|&store| {
        let Op::Store { addr, v, .. } = function.value(store).op else {
            return None;
        };
        let offset = entry_stack_offset_through(function, addr, sp)?;
        let end = offset + i64::from(function.value(v).bits.div_ceil(8));
        read.iter()
            .all(|&(start, bytes)| start >= end || offset >= start.saturating_add(bytes))
            .then_some(PrivateStore {
                store,
                offset,
                kind: PrivateKind::Parked,
            })
    }));
    Saves {
        hidden,
        private,
        return_slot_stores,
        bounded_stores,
        bounded_through_calls,
        stores_within_objects,
        stores_not_found,
        lone_frame_stores,
        indexed,
    }
}

/// A printed load or store through a stack address that is not one constant
/// offset from the entry stack pointer.
struct Access {
    store: bool,
    addr: ValueId,
    reach: Reach,
}

/// How an access of unknown reach is known to stay within an object, as in
/// any valid C or C++ source ([`local_origins`]).
#[derive(Clone, Copy)]
enum Within {
    /// One of the frame, below the saves.
    Found,
    /// The one its address points into. No frame address is found in that
    /// address, though parts of one may be in it.
    Unfound,
}

/// A printed store that only the compiler's own code reads back: the text
/// prints it, as the code alone does not prove that no computed address
/// reaches the slot, and the readable view leaves it out and says so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivateStore {
    pub store: ValueId,
    /// The slot's offset from the entry stack pointer.
    pub offset: i64,
    pub kind: PrivateKind,
}

/// What a private store keeps in its slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrivateKind {
    /// The entry value of this preserved register.
    Register(String),
    /// The exception state of `__CxxFrameHandler3`.
    ExceptionState,
    /// A value the text names wherever the function loads the slot
    /// (`parked_values`).
    Parked,
}

/// Whether each access of `accesses` starts from objects of the frame, none
/// a save of `saves` or the return address, and whether no other frame address
/// can be in what it is made from: those objects are found and lie below the
/// saves, and so is each frame address the function computes with
/// ([`computed_with`]). Where all of those do, an address no frame address is
/// found in has the second too ([`Within::Unfound`]). That holds only in a frame
/// the function has to itself (`Function::own_frame`): what a landing pad leaves
/// there, or the function a landing pad belongs to, is not looked at. The frame
/// addresses an access is made from ([`object_origins`]) each are an address the
/// function hands to a call (in a register or a slot it never reads), one in
/// what it loads or stores at a constant offset or right after it (`*++p`), or
/// one in the first element from such an address. Any other stack address
/// (`fp - 2` of `__builtin_frame_address(0)`, one only stored or only indexed) is
/// not known to be one of an object, and code may well use it to reach the
/// saves; under Microsoft x64 it is, as that compiler has no such builtin.
/// So are the stack arguments of a call, at the stack pointer it is made with.
#[allow(clippy::too_many_arguments)]
fn local_origins(
    function: &Function,
    calls: &CallTable,
    convention: CallConvention,
    frame: &Frame,
    memory: &FrameMemory,
    stored: &[ValueId],
    saves: &[(i64, i64)],
    accesses: &[Access],
) -> Vec<(bool, Option<Within>)> {
    if accesses.is_empty() {
        return Vec::new();
    }
    let sp = frame.sp;
    // Where each known object address is, with the bytes accessed there.
    let mut objects: BTreeMap<i64, i64> = BTreeMap::new();
    // Stack pointers at calls: the arguments of the call lie there, up to
    // the next object.
    let mut open: HashSet<i64> = HashSet::new();
    let mut object = |addr: ValueId, bytes: i64| {
        if let Some(offset) = entry_stack_offset(function, addr, sp) {
            let known = objects.entry(offset).or_default();
            *known = bytes.max(*known);
        }
    };
    for value in &function.values {
        match &value.op {
            Op::Load { addr, .. } => object(*addr, i64::from(value.bits.div_ceil(8))),
            Op::Store { addr, v, .. } => {
                object(*addr, i64::from(function.value(*v).bits.div_ceil(8)));
                // Handed on the stack: stored where the function never reads.
                if entry_stack_offset(function, *addr, sp)
                    .is_some_and(|at| frame.is_outgoing(at, 8))
                {
                    object(*v, 1);
                }
            }
            Op::Call(site) => {
                for arg in &site.args {
                    object(arg.value, 1);
                }
                open.extend(site.args.iter().filter_map(|arg| {
                    let ArgLoc::Register(var) = arg.loc;
                    (var == sp).then(|| entry_stack_offset(function, arg.value, sp))?
                }));
            }
            _ => {}
        }
    }
    let kept = |at: i64| {
        (0..8).contains(&at)
            || saves
                .iter()
                .any(|&(start, bytes)| start <= at && at - start < bytes)
    };
    // A frame address mixed with data by XOR (the stack cookie) is no
    // address until it is mixed back, which `object_origins` does not
    // follow.
    let stored: Vec<ValueId> = stored
        .iter()
        .copied()
        .filter(|&id| match function.value(id).op {
            Op::Bin(BinaryOp::Xor, a, b) => ![(a, b), (b, a)].iter().any(|&(address, data)| {
                entry_stack_offset(function, address, sp).is_some()
                    && matches!(function.value(data).op, Op::Load { .. })
            }),
            _ => true,
        })
        .collect();
    let in_object = |&(origin, element): &(i64, i64)| {
        // The compiler of the Microsoft x64 convention has no way to
        // name a place of the frame but by an object there.
        !kept(origin)
            && (convention == CallConvention::MicrosoftX64
                || objects
                    .range(..=origin)
                    .next_back()
                    .is_some_and(|(&object, &bytes)| {
                        open.contains(&object) || origin - object <= bytes.max(element)
                    }))
    };
    let lowest = saves.iter().fold(0, |low, &(at, _)| low.min(at));
    // Whether every frame address the function computes with, stores or hands
    // to a call is one of an object: no part of another is in any value then.
    let of_object = |id: ValueId| {
        object_origins(function, calls, id, sp, memory, &stored).is_some_and(|found| {
            (found.origins.iter()).all(|origin| origin.0 < lowest && in_object(origin))
        })
    };
    let only_objects = computed_with(function, calls, sp)
        .into_iter()
        .filter(|&id| holds_address(function, id, sp))
        .all(of_object);
    let local = |access: &Access| {
        let Some(Origins { origins, cut }) =
            object_origins(function, calls, access.addr, sp, memory, &stored)
        else {
            return (false, None);
        };
        let local = origins.iter().all(in_object);
        let all =
            only_objects && local && !cut && origins.iter().all(|&(origin, _)| origin < lowest);
        // Without an origin the address holds no frame address, or parts of
        // some (an index cut from the result of a call that was handed one):
        // with `only_objects` these are of an object's address.
        let within = all.then_some(match origins.is_empty() {
            true => Within::Unfound,
            false => Within::Found,
        });
        (local, within)
    };
    accesses.iter().map(local).collect()
}

/// The values `function` does more with than to add to them, choose between
/// them or read and write at them: those it stores, hands to a call, narrows,
/// shifts, takes off another. What one of them holds may be in parts anywhere.
fn computed_with(function: &Function, calls: &CallTable, sp: VarId) -> HashSet<ValueId> {
    let mut found = HashSet::new();
    for (id, value) in function.values.iter().enumerate() {
        match &value.op {
            Op::Phi { .. }
            | Op::Select { .. }
            | Op::Load { .. }
            | Op::Bin(BinaryOp::Add, ..)
            | Op::Flags { .. }
            | Op::CallResult { .. } => {}
            // A loop that counts up to a frame address has the distance.
            Op::Cond { flags, .. } | Op::FlagBit { flags, .. } => {
                if let Op::Flags { a, b, .. } = function.value(*flags).op {
                    found.extend([a, b]);
                }
            }
            Op::Store { v, .. } => {
                found.insert(*v);
            }
            // What is taken off a frame address lowers it.
            Op::Bin(BinaryOp::Subtract, a, b) => {
                if holds_address(function, *b, sp) {
                    found.extend([*a, *b]);
                }
            }
            Op::Call(site) => {
                match (calls.of_value(id as ValueId)).filter(|call| fixed_arguments(call)) {
                    Some(call) => found.extend(call.args.iter().map(|arg| arg.value)),
                    None => found.extend(
                        (site.args.iter())
                            .filter(|arg| arg.loc != ArgLoc::Register(sp))
                            .map(|arg| arg.value),
                    ),
                }
                found.extend(site.stack.iter().copied());
            }
            op => op.for_each_operand(|operand| {
                found.insert(operand);
            }),
        }
    }
    found
}

/// The entry stack offsets the address `addr` is computed from, each with
/// the size of the elements indexed from it (1 where no index is scaled).
/// Reads a sum as C does, one pointer and indices: next to a stack address
/// every other term is an index, and a scaled value or one narrower than a
/// pointer always is. That a frame address is not scaled, narrowed or added
/// to another one is what the readable view's assumption says of the
/// address; [`frame_origins`] is the walk that takes nothing for granted.
/// Empty for an address no stack address is found in. `None` for one made of two
/// or of the negative of one (but the distance `q - p` added to a pointer that
/// starts at `p`), or one past [`MAX_ORIGIN_VALUES`] values.
fn object_origins(
    function: &Function,
    calls: &CallTable,
    addr: ValueId,
    sp: VarId,
    memory: &FrameMemory,
    stored: &[ValueId],
) -> Option<Origins> {
    origins_in(function, calls, addr, sp, memory, stored, false)
}

/// See [`object_origins`].
struct Origins {
    origins: Vec<(i64, i64)>,
    /// Whether the address may be made from a frame address that is taken for
    /// an index: one cut to fewer bits, masked or taken off (`sp - __chkstk()`).
    cut: bool,
}

/// [`object_origins`]; `inside` when it is asked of a term of a sum with a
/// distance, where no other distance is followed.
fn origins_in(
    function: &Function,
    calls: &CallTable,
    addr: ValueId,
    sp: VarId,
    memory: &FrameMemory,
    stored: &[ValueId],
    inside: bool,
) -> Option<Origins> {
    let constant = |id: ValueId| match function.value(id) {
        value if value.bits != 64 => None,
        value => match value.op {
            Op::Const(constant) => Some(constant.get() as u64 as i64),
            _ => None,
        },
    };
    let mut origins = Vec::new();
    let mut cut = false;
    let mut seen = HashSet::new();
    let mut steps = 0_usize;
    let mut pointers = vec![addr];
    while let Some(pointer) = pointers.pop() {
        if !seen.insert(pointer) {
            continue;
        }
        let mut base: Option<i64> = None;
        // A frame address taken off, `q - p` of two pointers.
        let mut minus: Option<i64> = None;
        let mut total: i64 = 0;
        let mut element: i64 = 1;
        let mut inner = Vec::new();
        let mut terms = vec![(pointer, false)];
        while let Some((id, negated)) = terms.pop() {
            steps += 1;
            if steps > MAX_ORIGIN_VALUES {
                return None;
            }
            if let Some(offset) = entry_stack_offset(function, id, sp) {
                let place = if negated { &mut minus } else { &mut base };
                if place.replace(offset).is_some() {
                    return None;
                }
                continue;
            }
            if let Some(constant) = constant(id) {
                total = if negated {
                    total.checked_sub(constant)?
                } else {
                    total.checked_add(constant)?
                };
                continue;
            }
            match function.value(id).op {
                Op::Bin(BinaryOp::Add, a, b) => {
                    terms.push((a, negated));
                    terms.push((b, negated));
                }
                Op::Bin(BinaryOp::Subtract, a, b) => {
                    terms.push((a, negated));
                    terms.push((b, !negated));
                }
                Op::Bin(BinaryOp::Multiply | BinaryOp::ShiftLeft, ..) => {
                    element = element.max(scale(function, id));
                }
                // Rounded down: no higher than the value rounded.
                Op::Bin(BinaryOp::And, a, b)
                    if !negated && constant(b).is_some_and(|mask| mask < 0) =>
                {
                    terms.push((a, false));
                }
                _ => inner.push((id, negated)),
            }
        }
        // `p + (q - p)`, two arrays walked by one pointer and the distance
        // between them: the pointer that starts where `q - p` counts from
        // goes with it, and the address is made from `q`.
        if let Some(minus) = minus {
            if inside {
                return None;
            }
            let mut from_there = |id: ValueId| {
                origins_in(function, calls, id, sp, memory, stored, true).is_some_and(|found| {
                    cut |= found.cut;
                    let origins = found.origins;
                    !origins.is_empty() && origins.iter().all(|&(origin, _)| origin == minus)
                })
            };
            let walked: Vec<usize> = (0..inner.len())
                .filter(|&at| {
                    let (id, negated) = inner[at];
                    !negated && !points_nowhere(function, calls, id, sp, memory) && from_there(id)
                })
                .collect();
            let &[walked] = walked.as_slice() else {
                return None;
            };
            if base.is_some() {
                return None;
            }
            inner.remove(walked);
        }
        if let Some(base) = base {
            for (id, negated) in inner {
                element = element.max(scale(function, id));
                cut |= holds_address(function, id, sp)
                    || negated
                        && matches!(function.value(id).op, Op::Call(_) | Op::CallResult { .. });
            }
            origins.push((base.checked_add(total)?, element));
            continue;
        }
        for (id, negated) in inner {
            if points_nowhere(function, calls, id, sp, memory) {
                continue;
            }
            // What is taken off a pointer is an index.
            if negated {
                cut |= holds_address(function, id, sp);
                continue;
            }
            match &function.value(id).op {
                // An index: a frame address does not fit.
                Op::Ext { .. } => cut |= holds_address(function, id, sp),
                // Any frame address stored may be read back.
                Op::Load { .. } => pointers.extend(stored.iter().copied()),
                Op::CallResult { call, .. } => pointers.push(*call),
                // A call may hand back what it is handed.
                Op::Call(site) => {
                    match calls.of_value(id).filter(|call| fixed_arguments(call)) {
                        Some(call) => pointers.extend(call.args.iter().map(|arg| arg.value)),
                        None => pointers.extend(
                            site.args
                                .iter()
                                .filter(|arg| arg.loc != ArgLoc::Register(sp))
                                .map(|arg| arg.value),
                        ),
                    }
                    pointers.extend(site.stack.iter().copied());
                    if memory.stack_arguments {
                        pointers.extend(stored.iter().copied());
                    }
                }
                // Joins, vector lanes, masks: from any operand.
                op => {
                    cut |= matches!(op, Op::Bin(binary, ..) if *binary != BinaryOp::Or)
                        && holds_address(function, id, sp);
                    op.for_each_operand(|operand| pointers.push(operand));
                }
            }
        }
    }
    Some(Origins { origins, cut })
}

/// Whether `id` is computed from a frame address, not counting what it reads
/// from memory, gets from a call or compares. True past [`MAX_ORIGIN_VALUES`].
fn holds_address(function: &Function, id: ValueId, sp: VarId) -> bool {
    let mut work = vec![id];
    let mut seen = HashSet::new();
    while let Some(id) = work.pop() {
        if !seen.insert(id) {
            continue;
        }
        if seen.len() > MAX_ORIGIN_VALUES || entry_stack_offset(function, id, sp).is_some() {
            return true;
        }
        match &function.value(id).op {
            Op::Load { .. } | Op::Call(_) | Op::CallResult { .. } | Op::Cmp { .. } => {}
            op => op.for_each_operand(|operand| work.push(operand)),
        }
    }
    false
}

/// What the index `id` counts by: the constants it is multiplied by, or the
/// step of a value a loop counts up. 1 when not known.
fn scale(function: &Function, id: ValueId) -> i64 {
    const MAX_DEPTH: usize = 8;
    let constant = |id: ValueId| match function.value(id).op {
        Op::Const(constant) => i64::try_from(constant.get()).ok(),
        _ => None,
    };
    let (mut id, mut scale) = (id, 1_i64);
    for _ in 0..MAX_DEPTH {
        match &function.value(id).op {
            Op::Bin(BinaryOp::Multiply, a, b) => match (constant(*a), constant(*b)) {
                (_, Some(factor)) => (id, scale) = (*a, scale.saturating_mul(factor)),
                (Some(factor), _) => (id, scale) = (*b, scale.saturating_mul(factor)),
                _ => break,
            },
            Op::Bin(BinaryOp::ShiftLeft, a, by) => match constant(*by) {
                Some(by @ 0..32) => (id, scale) = (*a, scale.saturating_mul(1 << by)),
                _ => break,
            },
            // `i * 3` as `i + i * 2`: at least the larger part.
            Op::Bin(BinaryOp::Add, a, b) if constant(*b).is_none() => {
                return scale.saturating_mul(
                    [*a, *b]
                        .into_iter()
                        .map(|part| match function.value(part).op {
                            Op::Bin(BinaryOp::Multiply | BinaryOp::ShiftLeft, _, by) => {
                                constant(by).filter(|by| *by < 32).unwrap_or(1)
                            }
                            _ => 1,
                        })
                        .max()
                        .unwrap_or(1),
                );
            }
            Op::Ext { v, .. } => id = *v,
            Op::Phi { inputs, .. } => {
                let step = inputs
                    .iter()
                    .filter_map(|&(_, input)| match function.value(input).op {
                        Op::Bin(BinaryOp::Add, a, by) if a == id => constant(by),
                        _ => None,
                    })
                    .max();
                return scale.saturating_mul(step.unwrap_or(1).max(1));
            }
            _ => break,
        }
    }
    scale.max(1)
}

/// Whether the function reads the slot at `offset` back as a restore of the
/// preserved register `var`: some exit gives the register back as a load of
/// the slot (through joins, where only some paths saved it).
fn read_back(function: &Function, sp: VarId, var: VarId, offset: i64, width: u16) -> bool {
    let from_slot = |id: ValueId| {
        let value = function.value(id);
        value.bits == width
            && matches!(value.op, Op::Load { addr, .. }
                if entry_stack_offset(function, addr, sp) == Some(offset))
    };
    const MAX_JOINED: usize = 64;
    function.blocks.iter().any(|block| {
        let (Terminator::Return { values, .. } | Terminator::TailCall { values, .. }) = &block.term
        else {
            return false;
        };
        let mut work: Vec<ValueId> = values
            .iter()
            .filter(|(loc, _)| *loc == RetLoc::Preserved(var))
            .map(|&(_, value)| value)
            .collect();
        let mut seen: Vec<ValueId> = Vec::new();
        while let Some(id) = work.pop() {
            if seen.contains(&id) || seen.len() >= MAX_JOINED {
                continue;
            }
            seen.push(id);
            if from_slot(id) {
                return true;
            }
            if let Op::Phi { inputs, .. } = &function.value(id).op {
                work.extend(inputs.iter().map(|&(_, input)| input));
            }
        }
        false
    })
}

/// The store of -2 to the slot the function's FH3 `FuncInfo` names as the
/// runtime's exception state (`AssumptionKind::ExceptionState`), which
/// `__CxxFrameHandler3` alone reads: the only store there, with no printed
/// load of the slot and no address of it used.
fn exception_state(
    function: &Function,
    sp: VarId,
    frame: &Frame,
    read: &[(i64, i64)],
    kind: &[Kind],
) -> Option<PrivateStore> {
    let offset = function
        .assumptions
        .iter()
        .find_map(|known| match known.kind {
            super::hir::AssumptionKind::ExceptionState { offset } => Some(offset),
            _ => None,
        })?;
    let over = |start: i64, bytes: i64| start < offset + 8 && offset < start.saturating_add(bytes);
    let mut stores = function
        .values
        .iter()
        .enumerate()
        .filter(|(_, value)| match value.op {
            Op::Store { addr, v, .. } => entry_stack_offset(function, addr, sp)
                .is_some_and(|at| over(at, i64::from(function.value(v).bits.div_ceil(8)))),
            _ => false,
        });
    let (id, store) = stores.next()?;
    let Op::Store { addr, v, .. } = store.op else {
        return None;
    };
    let state = function.value(v);
    (stores.next().is_none()
        && kind[id] == Kind::Effect
        && entry_stack_offset(function, addr, sp) == Some(offset)
        && state.bits == 64
        && matches!(state.op, Op::Const(value) if value.get() as u64 as i64 == -2)
        && !read.iter().any(|&(start, bytes)| over(start, bytes))
        && !frame.escapes(offset))
    .then_some(PrivateStore {
        store: id as ValueId,
        offset,
        kind: PrivateKind::ExceptionState,
    })
}

/// What [`hide_saves`] finds.
#[derive(Default)]
struct Saves {
    /// The registers whose saves are hidden.
    hidden: Vec<String>,
    /// The stores that stay printed and that the readable view leaves out.
    private: Vec<PrivateStore>,
    /// Printed stores through a frame address that may write the return
    /// address.
    return_slot_stores: u32,
    /// Printed indexed stores from an address below the saves that could
    /// reach the return address only by rising above them.
    bounded_stores: u32,
    /// Whether one of those addresses was taken from a call's result as
    /// made from what the call is handed.
    bounded_through_calls: bool,
    /// Other printed stores that could reach the return address only by
    /// leaving the object of the frame their address starts in.
    stores_within_objects: u32,
    /// See [`Tree::stores_not_found`] and [`Tree::lone_frame_stores`].
    stores_not_found: u32,
    lone_frame_stores: u32,
    /// Frame addresses with an index (`indexed_frame`).
    indexed: super::indexed_frame::IndexedFrame,
}

/// The stack objects the frame address `addr` may point into, as the
/// highest entry offset each may start at. A sum of one constant stack
/// offset, constants and parts not made from the stack pointer
/// (`rsp - 0x58 + (int64_t)i * 8`) starts at its constant part. A pointer
/// stepped in a loop, read back from memory a frame address is stored to,
/// or returned by a call handed one starts where the frame addresses it
/// comes from do, an index or step staying within the object. A frame
/// address rounded down (`(rsp - 0x30) & -16`) starts no higher than the
/// one rounded. A truth value or a difference of frame addresses points
/// nowhere. `None` where a frame address is made otherwise (two
/// combined, one negated or scaled, one narrowed and extended back) or
/// past [`MAX_ORIGIN_VALUES`] values. With the origins, whether a call's
/// result was taken to be made from what the call is handed.
fn frame_origins(
    function: &Function,
    calls: &CallTable,
    addr: ValueId,
    sp: VarId,
    memory: &FrameMemory,
    stored: &[ValueId],
) -> Option<(Vec<i64>, bool)> {
    let constant = |operand: ValueId| {
        let value = function.values.get(operand as usize)?;
        match value.op {
            Op::Const(constant) => match value.bits {
                64 => Some(constant.get() as u64 as i64),
                32 => Some(i64::from(constant.get() as u32 as i32)),
                _ => None,
            },
            _ => None,
        }
    };
    let mut origins = Vec::new();
    let mut through_calls = false;
    let mut seen = HashSet::new();
    let mut steps = 0_usize;
    let mut pointers = vec![addr];
    while let Some(pointer) = pointers.pop() {
        if !seen.insert(pointer) {
            continue;
        }
        // A call may hand back what it is handed: an assumption the text
        // states (`each call reaches only the objects it is handed`).
        if let Op::Call(site) = &function.value(pointer).op {
            through_calls = true;
            match calls.of_value(pointer).filter(|call| fixed_arguments(call)) {
                Some(call) => pointers.extend(call.args.iter().map(|arg| arg.value)),
                None => pointers.extend(
                    site.args
                        .iter()
                        .filter(|arg| arg.loc != ArgLoc::Register(sp))
                        .map(|arg| arg.value),
                ),
            }
            pointers.extend(site.stack.iter().copied());
            if memory.stack_arguments {
                pointers.extend(stored.iter().copied());
            }
            continue;
        }
        // Narrower than a pointer: a truncated frame address may be
        // extended back to the address (`(uint64_t)(uint32_t)p` below 2
        // GB), which is not followed.
        if function.value(pointer).bits != 64 {
            if points_nowhere(function, calls, pointer, sp, memory) {
                continue;
            }
            return None;
        }
        // The pointer as a sum: its stack offset, its constants, and the
        // frame addresses among its other parts.
        let mut base: Option<i64> = None;
        let mut total: i64 = 0;
        let mut inner = Vec::new();
        let mut terms = vec![(pointer, false)];
        while let Some((id, negated)) = terms.pop() {
            steps += 1;
            if steps > MAX_ORIGIN_VALUES {
                return None;
            }
            if let Some(offset) = entry_stack_offset(function, id, sp) {
                if negated || base.is_some() {
                    return None;
                }
                base = Some(offset);
                continue;
            }
            match function.values.get(id as usize)?.op {
                Op::Const(_) => {
                    let constant = constant(id)?;
                    total = if negated {
                        total.checked_sub(constant)?
                    } else {
                        total.checked_add(constant)?
                    };
                }
                Op::Bin(BinaryOp::Add, a, b) => {
                    terms.push((a, negated));
                    terms.push((b, negated));
                }
                Op::Bin(BinaryOp::Subtract, a, b) => {
                    terms.push((a, negated));
                    terms.push((b, !negated));
                }
                // Rounded down: no higher than the value rounded.
                Op::Bin(BinaryOp::And, a, b)
                    if !negated && constant(b).is_some_and(|mask| mask < 0) =>
                {
                    terms.push((a, false));
                }
                Op::Bin(BinaryOp::And, a, b)
                    if !negated && constant(a).is_some_and(|mask| mask < 0) =>
                {
                    terms.push((b, false));
                }
                _ if points_nowhere(function, calls, id, sp, memory) => {}
                _ if negated => return None,
                _ => inner.push(id),
            }
        }
        match base {
            Some(base) if inner.is_empty() => origins.push(base.checked_add(total)?),
            Some(_) => return None,
            None => {
                for id in inner {
                    match &function.value(id).op {
                        Op::Phi { inputs, .. } => {
                            pointers.extend(inputs.iter().map(|&(_, input)| input));
                        }
                        Op::Select { t, f, .. } => pointers.extend([*t, *f]),
                        Op::Ext { v, .. } | Op::Extract { lo: 0, v } => pointers.push(*v),
                        // Any frame address stored may be read back.
                        Op::Load { .. } => pointers.extend(stored.iter().copied()),
                        Op::CallResult { call, .. } => pointers.push(*call),
                        _ => return None,
                    }
                }
            }
        }
    }
    (!origins.is_empty()).then_some((origins, through_calls))
}

/// Whether `id` holds no frame address: it is not made from the stack
/// pointer, it is a truth value (a comparison, extended or not), or it is
/// a difference of frame addresses (`p - a`, a count of elements).
fn points_nowhere(
    function: &Function,
    calls: &CallTable,
    id: ValueId,
    sp: VarId,
    memory: &FrameMemory,
) -> bool {
    let value = function.value(id);
    let truth = |id: ValueId| function.value(id).bits == 1;
    let mut budget = MAX_COEFFICIENT_VALUES;
    truth(id)
        || matches!(value.op, Op::Ext { v, .. } if truth(v))
        || !stack_derived(function, calls, id, sp, memory)
        || stack_coefficient(function, calls, id, sp, memory, &mut budget) == Some(0)
}

/// How many times the entry stack pointer `id` holds, where it is made
/// from entry stack offsets and values not made from the stack pointer by
/// sums, differences, negation, scaling by a constant and selects alone:
/// 0 for a difference of frame addresses. `None` for anything else made
/// from the stack pointer (a narrowed or extended frame address, one read
/// from memory or returned by a call), or past `budget` values.
fn stack_coefficient(
    function: &Function,
    calls: &CallTable,
    id: ValueId,
    sp: VarId,
    memory: &FrameMemory,
    budget: &mut usize,
) -> Option<i64> {
    *budget = budget.checked_sub(1)?;
    if entry_stack_offset(function, id, sp).is_some() {
        return Some(1);
    }
    if !stack_derived(function, calls, id, sp, memory) {
        return Some(0);
    }
    let value = function.value(id);
    let constant = |operand: ValueId| match function.value(operand).op {
        Op::Const(constant) if function.value(operand).bits == 64 => {
            i64::try_from(constant.get() as u64).ok()
        }
        _ => None,
    };
    let mut of = |operand: ValueId| stack_coefficient(function, calls, operand, sp, memory, budget);
    match value.op {
        _ if value.bits != 64 => None,
        Op::Bin(BinaryOp::Add, a, b) => of(a)?.checked_add(of(b)?),
        Op::Bin(BinaryOp::Subtract, a, b) => of(a)?.checked_sub(of(b)?),
        Op::Neg(a) => of(a)?.checked_neg(),
        Op::Bin(BinaryOp::Multiply, a, b) => match (constant(a), constant(b)) {
            (None, Some(k)) => of(a)?.checked_mul(k),
            (Some(k), None) => of(b)?.checked_mul(k),
            _ => None,
        },
        Op::Bin(BinaryOp::ShiftLeft | BinaryOp::X86ShiftLeft, a, b) => {
            let shift = u32::try_from(constant(b)?)
                .ok()
                .filter(|shift| *shift < 63)?;
            of(a)?.checked_mul(1_i64 << shift)
        }
        Op::Select { t, f, .. } => {
            let (t, f) = (of(t)?, of(f)?);
            (t == f).then_some(t)
        }
        _ => None,
    }
}

/// The most values [`stack_coefficient`] follows.
const MAX_COEFFICIENT_VALUES: usize = 64;

/// The most values [`frame_origins`] follows.
const MAX_ORIGIN_VALUES: usize = 512;

/// The entry offsets `[low, high)` an access may reach, `None` where that
/// is not bounded ([`variable_stack_reach`]).
type Reach = Option<(i128, i128)>;

/// The entry offsets `[low, high)` a load or store of `bytes` at `addr`
/// may reach when `addr` is computed from the entry stack pointer but is
/// not one constant offset from it: `Some(None)` when the reach is not
/// bounded (an index of unknown range, a pointer stepped in a loop, a
/// computation not followed), `None` when the address is a constant stack
/// offset or not made from the stack pointer. `memory` says where frame
/// addresses are stored (see [`stack_derived`]).
fn variable_stack_reach(
    function: &Function,
    calls: &CallTable,
    addr: ValueId,
    sp: VarId,
    memory: &FrameMemory,
    bytes: i128,
) -> Option<Option<(i128, i128)>> {
    if entry_stack_offset(function, addr, sp).is_some()
        || !stack_derived(function, calls, addr, sp, memory)
    {
        return None;
    }
    let mut walk = IntervalWalk {
        memory: std::rc::Rc::new(memory.clone()),
        ..IntervalWalk::default()
    };
    Some(
        stack_interval(function, calls, addr, sp, &mut walk)
            .filter(|interval| interval.stack == 1)
            .map(|interval| (interval.low, interval.high + bytes)),
    )
}

/// Where a function stores frame addresses (values computed from the
/// entry stack pointer), so that a load may read one back.
#[derive(Clone, Default)]
struct FrameMemory {
    /// Stack slots, as entry offsets and sizes, a frame address is stored to.
    slots: Vec<(i64, i64)>,
    /// A frame address is stored through an address that is not one stack
    /// slot (another object, a global, a variable index).
    elsewhere: bool,
    /// A frame address is stored into a slot the function never loads
    /// back, which may be a call's stack argument.
    stack_arguments: bool,
}

impl FrameMemory {
    fn of(function: &Function, calls: &CallTable, sp: VarId, frame: &Frame) -> Self {
        // A frame address loaded back and stored again is found by
        // repeating until nothing more is.
        let mut memory = Self::default();
        for _ in 0..4 {
            let mut next = Self::default();
            for value in &function.values {
                let Op::Store { addr, v, .. } = value.op else {
                    continue;
                };
                if !stack_derived(function, calls, v, sp, &memory) {
                    continue;
                }
                let bytes = i64::from(function.value(v).bits.div_ceil(8));
                match entry_stack_offset(function, addr, sp) {
                    Some(offset) => {
                        next.slots.push((offset, bytes));
                        next.stack_arguments |= frame.is_outgoing(offset, bytes);
                    }
                    None => next.elsewhere = true,
                }
            }
            let done = next.slots.len() == memory.slots.len()
                && next.elsewhere == memory.elsewhere
                && next.stack_arguments == memory.stack_arguments;
            memory = next;
            if done {
                break;
            }
        }
        memory
    }

    /// Whether a load of `bytes` from `addr` may read a stored frame
    /// address back.
    fn may_hold_frame(&self, function: &Function, addr: ValueId, bytes: i64, sp: VarId) -> bool {
        match entry_stack_offset(function, addr, sp) {
            Some(offset) => self.slots.iter().any(|&(start, size)| {
                start < offset.saturating_add(bytes) && offset < start.saturating_add(size)
            }),
            None => self.elsewhere || !self.slots.is_empty(),
        }
    }
}

/// Whether `value` is computed from the entry stack pointer: it or one of
/// the values it is computed from, through phis, is the entry stack
/// pointer. A call's result counts as computed from what the call is
/// explicitly handed, which may come back (an identity-like helper,
/// `memcpy` returning its destination): its argument registers other than
/// the stack pointer every call carries, its tail-call stack arguments,
/// and, when `memory` says a frame address may be among the stack
/// arguments of a call, any call. A loaded value counts when `memory` says
/// the load may read a stored frame address back. A computation too large
/// to follow counts as one.
fn stack_derived(
    function: &Function,
    calls: &CallTable,
    value: ValueId,
    sp: VarId,
    memory: &FrameMemory,
) -> bool {
    let mut seen = HashSet::new();
    let mut work = vec![value];
    while let Some(id) = work.pop() {
        if !seen.insert(id) {
            continue;
        }
        if seen.len() > 512 {
            return true;
        }
        match &function.value(id).op {
            Op::LiveIn(var) if *var == sp => return true,
            Op::Load { addr, .. } => {
                let bytes = i64::from(function.value(id).bits.div_ceil(8));
                if memory.may_hold_frame(function, *addr, bytes, sp) {
                    return true;
                }
            }
            Op::Call(_) if memory.stack_arguments => return true,
            Op::Call(site) => {
                // The arguments the text shows the call taking, where it
                // shows a fixed list; otherwise every candidate register.
                match calls.of_value(id).filter(|call| fixed_arguments(call)) {
                    Some(call) => work.extend(call.args.iter().map(|arg| arg.value)),
                    None => work.extend(
                        site.args
                            .iter()
                            .filter(|arg| arg.loc != ArgLoc::Register(sp))
                            .map(|arg| arg.value),
                    ),
                }
                work.extend(site.stack.iter().copied());
            }
            Op::CallResult { call, .. } => work.push(*call),
            op => op.for_each_operand(|operand| work.push(operand)),
        }
    }
    false
}

/// Whether the text shows `call` taking exactly its recovered arguments,
/// with no `?` or `...` for arguments it may also take.
fn fixed_arguments(call: &super::calls::RecoveredCall) -> bool {
    // As the printer counts them: System V floating-point arguments follow
    // the integer ones.
    let integer_arguments = if call.convention == Some(CallConvention::SysvAmd64) {
        call.args
            .iter()
            .position(|arg| arg.float.is_some())
            .unwrap_or(call.args.len())
    } else {
        call.args.len()
    };
    !(call.hide_arguments
        || call.incomplete_arguments
        || call.unshown_floats != 0
        || call.unshown_stack
        || call.stale_stack
        || matches!(
            call.arity,
            super::calls::Source::Unknown | super::calls::Source::AbiDefault
        )
        || (call.arity == super::calls::Source::Heuristic && integer_arguments == 0))
}

/// A value known to be `stack` times the entry stack pointer plus a
/// signed integer in `low ..= high`.
#[derive(Clone, Copy)]
struct StackInterval {
    stack: i8,
    low: i128,
    high: i128,
}

/// The state of one [`stack_interval`] walk: the values being computed,
/// those computed, and the steps taken.
#[derive(Default)]
struct IntervalWalk {
    /// As for [`stack_derived`].
    memory: std::rc::Rc<FrameMemory>,
    open: HashSet<ValueId>,
    done: HashMap<ValueId, Option<StackInterval>>,
    steps: usize,
}

/// The [`StackInterval`] of `value`, `None` when it is not known. A value
/// reached again while it is being computed (a loop through a phi) is not
/// bounded, nor is a computation too large to follow.
fn stack_interval(
    function: &Function,
    calls: &CallTable,
    value: ValueId,
    sp: VarId,
    walk: &mut IntervalWalk,
) -> Option<StackInterval> {
    if let Some(&known) = walk.done.get(&value) {
        return known;
    }
    walk.steps += 1;
    if walk.steps > 1024 || walk.open.len() > 64 || !walk.open.insert(value) {
        return None;
    }
    let result = stack_interval_of(function, calls, value, sp, walk);
    walk.open.remove(&value);
    walk.done.insert(value, result);
    result
}

fn stack_interval_of(
    function: &Function,
    calls: &CallTable,
    value: ValueId,
    sp: VarId,
    walk: &mut IntervalWalk,
) -> Option<StackInterval> {
    let node = function.value(value);
    let bits = node.bits;
    if bits == 0 || bits > 64 {
        return None;
    }
    let scalar = |low: i128, high: i128| StackInterval {
        stack: 0,
        low,
        high,
    };
    // Every value of the width, read as signed.
    let signed_range = |bits: u16| {
        let half = 1_i128 << (bits - 1);
        scalar(-half, half - 1)
    };
    let constant = |id: ValueId| {
        let value = function.value(id);
        match value.op {
            Op::Const(constant) if (1..=64).contains(&value.bits) => {
                let shift = 128 - u32::from(value.bits);
                Some(((constant.get() as i128) << shift) >> shift)
            }
            _ => None,
        }
    };
    // A scalar result that must fit the width without wrapping.
    let fits = |interval: StackInterval| {
        let half = 1_i128 << (bits - 1);
        (interval.stack != 0 || (interval.low >= -half && interval.high < half)).then_some(interval)
    };
    let memory = std::rc::Rc::clone(&walk.memory);
    let mut sub = |id: ValueId| stack_interval(function, calls, id, sp, walk);
    match &node.op {
        Op::LiveIn(var) if *var == sp && bits == 64 => Some(StackInterval {
            stack: 1,
            low: 0,
            high: 0,
        }),
        Op::Const(_) => constant(value).map(|c| scalar(c, c)),
        Op::Bin(BinaryOp::Add, a, b) => {
            let (a, b) = (sub(*a)?, sub(*b)?);
            fits(StackInterval {
                stack: a.stack.checked_add(b.stack)?,
                low: a.low + b.low,
                high: a.high + b.high,
            })
        }
        Op::Bin(BinaryOp::Subtract, a, b) => {
            let (a, b) = (sub(*a)?, sub(*b)?);
            fits(StackInterval {
                stack: a.stack.checked_sub(b.stack)?,
                low: a.low - b.high,
                high: a.high - b.low,
            })
        }
        Op::Bin(op @ (BinaryOp::Multiply | BinaryOp::ShiftLeft | BinaryOp::X86ShiftLeft), a, b) => {
            let (a, factor) = match (constant(*a), constant(*b)) {
                (None, Some(k)) => (*a, k),
                (Some(k), None) if *op == BinaryOp::Multiply => (*b, k),
                _ => return None,
            };
            let factor = match op {
                BinaryOp::Multiply => factor,
                _ if (0..32).contains(&factor) => 1_i128 << factor,
                _ => return None,
            };
            let a = sub(a)?;
            if a.stack != 0 {
                return None;
            }
            let (x, y) = (a.low * factor, a.high * factor);
            fits(scalar(x.min(y), x.max(y)))
        }
        Op::Bin(BinaryOp::And, a, b) => {
            let (operand, mask) = match (constant(*a), constant(*b)) {
                (None, Some(mask)) => (*a, mask),
                (Some(mask), None) => (*b, mask),
                _ => return None,
            };
            if mask < 0 {
                // A mask with the sign bit keeps an unknown sign.
                return sub(operand)
                    .filter(|a| a.stack == 0)
                    .map(|_| signed_range(bits));
            }
            Some(match sub(operand) {
                Some(a) if a.stack == 0 && a.low >= 0 => scalar(0, a.high.min(mask)),
                Some(a) if a.stack != 0 => return None,
                _ => scalar(0, mask),
            })
        }
        Op::Ext { signed, v } => {
            let inner = function.value(*v).bits;
            if inner == 0 || inner >= bits {
                return None;
            }
            match sub(*v) {
                Some(a) if a.stack != 0 => None,
                Some(a) if *signed || a.low >= 0 => Some(a),
                _ if *signed => Some(signed_range(inner)),
                _ => Some(scalar(0, (1_i128 << inner) - 1)),
            }
        }
        Op::Extract { lo: 0, v } => match sub(*v) {
            Some(a) if a.stack != 0 => None,
            Some(a) => fits(a).or(Some(signed_range(bits))),
            None => Some(signed_range(bits)),
        },
        Op::Phi { inputs, .. } => {
            let mut union: Option<StackInterval> = None;
            for &(_, input) in inputs.iter() {
                let a = sub(input)?;
                union = Some(match union {
                    None => a,
                    Some(u) if u.stack == a.stack => StackInterval {
                        stack: u.stack,
                        low: u.low.min(a.low),
                        high: u.high.max(a.high),
                    },
                    Some(_) => return None,
                });
            }
            union
        }
        Op::Select { t, f, .. } => {
            let (t, f) = (sub(*t)?, sub(*f)?);
            (t.stack == f.stack).then_some(StackInterval {
                stack: t.stack,
                low: t.low.min(f.low),
                high: t.high.max(f.high),
            })
        }
        // Any other value not computed from the stack pointer is some
        // integer of its width.
        _ if !stack_derived(function, calls, value, sp, &memory) => Some(signed_range(bits)),
        _ => None,
    }
}

/// Whether every exit of `function` that returns to its caller (a
/// return, a tail call) gives the preserved register `var` back as it
/// came in or as `width` bits loaded from the entry-relative stack slot
/// `offset`. An exit to code not known (a jump through a pointer) does
/// not count as restoring.
fn restored(function: &Function, var: VarId, slot: impl Fn(ValueId) -> bool, width: u16) -> bool {
    let from_slot = |value: ValueId| match function.value(value).op {
        Op::LiveIn(entry) => entry == var,
        Op::Load { addr, .. } => function.value(value).bits == width && slot(addr),
        _ => false,
    };
    function.blocks.iter().all(|block| match &block.term {
        Terminator::Return { values, .. } | Terminator::TailCall { values, .. } => values
            .iter()
            .find(|(loc, _)| matches!(loc, RetLoc::Preserved(preserved) if *preserved == var))
            .is_some_and(|&(_, value)| from_slot(value)),
        Terminator::IndirectJump { targets, .. } => !targets.is_empty(),
        _ => true,
    })
}

/// The slot `value` addresses in a frame realigned by `and rsp, -K`:
/// the `and` of an entry stack address with a mask of at most 4096 bytes'
/// alignment that is the frame's base, and the constant displacement from
/// it.
fn aligned_slot(function: &Function, value: ValueId, sp: VarId) -> Option<(ValueId, i64)> {
    let constant = |id: ValueId| {
        let value = function.value(id);
        match value.op {
            Op::Const(constant) if value.bits == 64 => Some(constant.get() as u64 as i64),
            _ => None,
        }
    };
    let mut id = value;
    let mut displacement = 0_i64;
    for _ in 0..64 {
        match function.values.get(id as usize)?.op {
            Op::Bin(BinaryOp::And, a, b) => {
                let (operand, mask) = match (constant(a), constant(b)) {
                    (None, Some(mask)) => (a, mask),
                    (Some(mask), None) => (b, mask),
                    _ => return None,
                };
                let align = mask.checked_neg()?;
                return (align > 1
                    && align <= 4096
                    && (align as u64).is_power_of_two()
                    && entry_stack_offset(function, operand, sp).is_some())
                .then_some((id, displacement));
            }
            Op::Bin(BinaryOp::Add, a, b) => {
                let (operand, part) = match (constant(a), constant(b)) {
                    (None, Some(part)) => (a, part),
                    (Some(part), None) => (b, part),
                    _ => return None,
                };
                displacement = displacement.checked_add(part)?;
                id = operand;
            }
            Op::Bin(BinaryOp::Subtract, a, b) => {
                displacement = displacement.checked_sub(constant(b)?)?;
                id = a;
            }
            _ => return None,
        }
    }
    None
}

/// Whether the `bytes` at displacement `offset` from the realigned frame
/// base `base` are written by `save` alone, read by nothing printed, and
/// reached through no address handed on: one of the slot's own addresses
/// used other than as the address of a load or store, a constant step to
/// another address, a realignment or a comparison, as with the slots of
/// an unaligned frame. A frame with another realigned base, or a store or
/// address use at an entry stack offset the slot may fall on (the base is
/// up to the alignment below the address it is made from), keeps the save
/// shown.
fn aligned_save_kept(
    function: &Function,
    sp: VarId,
    frame: &Frame,
    marked: &[bool],
    save: ValueId,
    base: ValueId,
    (offset, bytes): (i64, i64),
) -> bool {
    let Op::Bin(BinaryOp::And, a, b) = function.value(base).op else {
        return false;
    };
    let (Some(start), align) = (
        entry_stack_offset(function, a, sp).or_else(|| entry_stack_offset(function, b, sp)),
        [a, b]
            .iter()
            .find_map(|&id| match function.value(id).op {
                Op::Const(mask) => (mask.get() as u64 as i64).checked_neg(),
                _ => None,
            })
            .unwrap_or(4096),
    ) else {
        return false;
    };
    // The entry stack bytes the slot may fall on.
    let low = start.saturating_add(offset).saturating_sub(align - 1);
    let high = start.saturating_add(offset).saturating_add(bytes);
    let overlaps = |from: i64, width: i64| from < high && low < from.saturating_add(width);
    let ours = |from: i64, width: i64| from < offset + bytes && offset < from.saturating_add(width);
    let width = |id: ValueId| i64::from(function.value(id).bits.div_ceil(8));
    if (low..high).any(|at| frame.taken(at, 1)) {
        return false;
    }
    // A use of an address made from a realigned base that hands it on:
    // of the slot, or of a frame whose base is not `base`.
    let mut handed = false;
    let mut hand = |id: ValueId| {
        if let Some((other, from)) = aligned_slot(function, id, sp)
            && (other != base || ours(from, 1))
        {
            handed = true;
        }
    };
    for (id, value) in function.values.iter().enumerate() {
        let id = id as ValueId;
        match &value.op {
            Op::Load { addr, .. } => {
                if let Some((other, from)) = aligned_slot(function, *addr, sp) {
                    if other != base || (marked[id as usize] && ours(from, width(id))) {
                        return false;
                    }
                } else if marked[id as usize]
                    && entry_stack_offset(function, *addr, sp)
                        .is_some_and(|from| overlaps(from, width(id)))
                {
                    return false;
                }
            }
            Op::Store { addr, v, .. } => {
                hand(*v);
                if let Some((other, from)) = aligned_slot(function, *addr, sp) {
                    if other != base || (id != save && ours(from, width(*v))) {
                        return false;
                    }
                } else if entry_stack_offset(function, *addr, sp)
                    .is_some_and(|from| overlaps(from, width(*v)))
                {
                    return false;
                }
            }
            Op::Call(site) => {
                for arg in &site.args {
                    let ArgLoc::Register(var) = arg.loc;
                    if var != sp {
                        hand(arg.value);
                    }
                }
                site.stack.iter().for_each(|&value| hand(value));
                if let Target::Indirect { value } = site.target {
                    hand(value);
                }
            }
            Op::Bin(BinaryOp::Add | BinaryOp::Subtract | BinaryOp::And, _, _) | Op::Cmp { .. } => {}
            op => op.for_each_operand(&mut hand),
        }
    }
    for block in &function.blocks {
        match &block.term {
            Terminator::Return { values, .. } | Terminator::TailCall { values, .. } => {
                for &(loc, value) in values {
                    if !matches!(loc, RetLoc::Preserved(var) | RetLoc::Live(var) if var == sp) {
                        hand(value);
                    }
                }
                if let Terminator::TailCall { site, .. } = &block.term {
                    for arg in &site.args {
                        let ArgLoc::Register(var) = arg.loc;
                        if var != sp {
                            hand(arg.value);
                        }
                    }
                    site.stack.iter().for_each(|&value| hand(value));
                    if let Target::Indirect { value } = site.target {
                        hand(value);
                    }
                }
            }
            term => term.for_each_operand(&mut hand),
        }
    }
    !handed
}

const LAST: i64 = i64::MAX;

fn plan(
    function: &Function,
    calls: &CallTable,
    convention: Option<CallConvention>,
    graph: &Graph,
    switches: &Switches,
    aliasing: Option<&super::condense_alias::Aliasing>,
    budget: &mut Budget,
) -> Result<Plan, LimitHit> {
    let count = function.values.len();
    let positions = Positions::new(function);
    let mut marked = vec![false; count];
    let mut uses = vec![0u32; count];
    let mut use_block = vec![NONE; count];
    let mut work: Vec<ValueId> = Vec::new();
    let mut operands = Vec::new();

    // Everything printed is reached from the statements that must stay and
    // from what the terminators show.
    let read = |id: ValueId,
                block: u32,
                marked: &mut Vec<bool>,
                uses: &mut Vec<u32>,
                use_block: &mut Vec<u32>,
                work: &mut Vec<ValueId>| {
        let slot = id as usize;
        uses[slot] += 1;
        if uses[slot] == 1 {
            use_block[slot] = block;
        }
        if !std::mem::replace(&mut marked[slot], true) {
            work.push(id);
        }
    };
    for (number, block) in function.blocks.iter().enumerate() {
        for &id in &block.body {
            budget.spend(1)?;
            if function.is_root(id) && !std::mem::replace(&mut marked[id as usize], true) {
                work.push(id);
            }
        }
        shown_at_end(function, calls, switches, number as u32, &mut operands);
        for &operand in &operands {
            read(
                operand,
                number as u32,
                &mut marked,
                &mut uses,
                &mut use_block,
                &mut work,
            );
        }
    }
    while let Some(id) = work.pop() {
        budget.spend(1)?;
        let value = function.value(id);
        match &value.op {
            Op::Phi { inputs, .. } => {
                for &(pred, input) in inputs.iter() {
                    read(
                        input,
                        pred,
                        &mut marked,
                        &mut uses,
                        &mut use_block,
                        &mut work,
                    );
                }
            }
            Op::Result { of, .. } => {
                if !std::mem::replace(&mut marked[*of as usize], true) {
                    work.push(*of);
                }
            }
            _ => {
                printed_operands(function, calls, id, &mut operands);
                let block = positions.block[id as usize];
                for &operand in &operands {
                    read(
                        operand,
                        block,
                        &mut marked,
                        &mut uses,
                        &mut use_block,
                        &mut work,
                    );
                }
            }
        }
    }

    // A value live into an inferred ABI input may need a visible
    // assignment even when it is not printed as a call argument.
    for call in calls.calls.iter().filter(|call| call.hide_arguments) {
        budget.spend(call.args.len() as u64)?;
        for arg in &call.args {
            let uses = &mut uses[arg.value as usize];
            *uses = (*uses).max(2);
        }
    }

    let mask_sources = move_mask_sources(function);
    let atomic_olds = kept_atomic_olds(function, &uses);
    let atomic_loads = atomic_operand_loads(function, &atomic_olds, |id| {
        let slot = id as usize;
        uses[slot] == 1 && use_block[slot] == positions.block[slot]
    });
    let mut kind = vec![Kind::Skip; count];
    let mut var_of = vec![NONE; count];
    let mut vars: Vec<VarInfo> = Vec::new();
    let mut binds: HashMap<ValueId, Vec<ValueId>> = HashMap::new();
    for block in &function.blocks {
        for &id in block.phis.iter().chain(&block.body) {
            let value = function.value(id);
            let slot = id as usize;
            // A memory result is bookkeeping for the evaluator whether or
            // not anything printed reads it.
            if let Op::CallResult { call: of, .. } | Op::Result { of, .. } = value.op
                && (marked[slot] || value.class == Class::Mem)
                && marked[of as usize]
            {
                binds.entry(of).or_default().push(id);
            }
            // A store is a statement whose value is the memory it leaves.
            if value.class == Class::Mem && !matches!(value.op, Op::Store { .. }) {
                kind[slot] = Kind::Mem;
                continue;
            }
            if !marked[slot] {
                continue;
            }
            kind[slot] = match &value.op {
                Op::Phi { .. } => Kind::Phi,
                Op::Store { .. }
                | Op::Aarch64DitWrite { .. }
                | Op::Call(_)
                | Op::OpaqueEffect { .. } => Kind::Effect,
                Op::Intrinsic { .. } if value.class == Class::Tuple => Kind::Effect,
                Op::CallResult { .. } | Op::Result { .. } => Kind::Bound,
                _ if is_trivial(function, id) => Kind::Trivial,
                _ if mask_sources[slot] => Kind::Var,
                _ if atomic_olds.contains(&id) || atomic_loads.contains(&id) => Kind::Var,
                _ if uses[slot] == 1 && use_block[slot] == positions.block[slot] => Kind::Fold,
                _ => Kind::Var,
            };
            if matches!(kind[slot], Kind::Phi | Kind::Bound | Kind::Var) {
                var_of[slot] = vars.len() as u32;
                vars.push(VarInfo {
                    bits: value.bits,
                    class: value.class,
                    web: matches!(kind[slot], Kind::Phi),
                });
            }
        }
    }
    for (slot, value) in function.values.iter().enumerate() {
        if marked[slot] && value.op.is_leaf() {
            kind[slot] = Kind::Leaf;
        }
    }

    coalesce(
        function,
        calls,
        switches,
        graph,
        &positions,
        &mut kind,
        &mut var_of,
        &mut vars,
        budget,
    )?;
    inline_conversions(function, graph, &mut kind, &mut var_of, &vars, budget)?;
    super::condense_inline::inline_single_use(
        function,
        &graph.dom.rpo,
        &uses,
        &mut kind,
        &mut var_of,
        &vars,
        aliasing.is_some(),
        budget,
    )?;
    let Saves {
        hidden: hidden_saves,
        private: private_stores,
        return_slot_stores,
        bounded_stores,
        bounded_through_calls,
        stores_within_objects,
        stores_not_found,
        lone_frame_stores,
        indexed,
    } = hide_saves(function, calls, convention, &marked, &mut kind);
    // Under the readable-declarations layer: Microsoft x64 parameter
    // spills to their home slots are left out and the slots read as the
    // parameters (`home_space`).
    let homes = match convention {
        Some(CallConvention::MicrosoftX64) if aliasing.is_some() => function
            .vars
            .iter()
            .position(|var| matches!(&var.variable, Variable::Register { root } if root == "rsp"))
            .map(|sp| super::home_space::parameter_homes(function, sp as VarId))
            .unwrap_or_default(),
        _ => super::home_space::Homes::default(),
    };
    for &store in &homes.stores {
        kind[store as usize] = Kind::HiddenSave;
    }
    // Microsoft x64 variadic spills for `va_start`: the text reads the
    // variable arguments through the va_list, and the registers are no
    // parameters the header declares (`callee_reads` leaves them out of
    // what a caller passes).
    let variadic = match convention {
        Some(CallConvention::MicrosoftX64) => function
            .vars
            .iter()
            .position(|var| matches!(&var.variable, Variable::Register { root } if root == "rsp"))
            .map(|sp| {
                super::home_space::variadic_spills(function, sp as VarId, &mut |site, at, root| {
                    super::home_space::call_may_read(calls, site, at, root)
                })
            })
            .unwrap_or_default(),
        _ => super::home_space::VariadicSpills::default(),
    };
    for &store in &variadic.stores {
        kind[store as usize] = Kind::HiddenSave;
    }
    // What the operation computes from its old value prints behind it: read
    // again there, the memory would hold the new one.
    let atomic_values: HashSet<ValueId> = atomic_olds.union(&atomic_loads).copied().collect();
    super::condense_loads::rematerialize(
        function,
        calls,
        switches,
        &mut kind,
        &mut var_of,
        &vars,
        &atomic_values,
        aliasing,
        budget,
    )?;
    let constant_loads = super::condense_loads::read_only_floats(
        function,
        calls,
        switches,
        &mut kind,
        &mut var_of,
        &vars,
        budget,
    )?;
    Ok(Plan {
        kind,
        var_of,
        vars,
        binds,
        hidden_saves,
        private_stores,
        return_slot_stores,
        bounded_stores,
        bounded_through_calls,
        stores_within_objects,
        stores_not_found,
        lone_frame_stores,
        indexed,
        homes,
        variadic,
        constant_loads,
    })
}

/// Nodes of an expression printed again at each reader.
const MAX_INLINE_NODES: u8 = 4;

/// Print a width conversion, or an operation with a constant, of a value
/// that never changes again in place of a variable of its own:
/// `(uint32_t)v1` at each reader instead of `uint32_t v2 = (uint32_t)v1;`.
///
/// The operand is a constant, an entry value, or a variable assigned only
/// where its value is defined. The conversion's definition is dominated by
/// the operand's, and each reader by the conversion's, so on every path to
/// a reader the operand's last assignment came before the conversion's
/// last evaluation: rereading the operand there yields the same value.
fn inline_conversions(
    function: &Function,
    graph: &Graph,
    kind: &mut [Kind],
    var_of: &mut [u32],
    vars: &[VarInfo],
    budget: &mut Budget,
) -> Result<(), LimitHit> {
    let fixed = |id: ValueId, kind: &[Kind], var_of: &[u32]| match kind[id as usize] {
        Kind::Leaf | Kind::Trivial => true,
        Kind::Var | Kind::Bound => {
            let var = var_of[id as usize];
            var != NONE && !vars[var as usize].web
        }
        _ => false,
    };
    // Nodes each inlined expression prints, so that inlining stays small.
    let mut size = vec![1u8; function.values.len()];
    // Operands before their readers.
    for &block in &graph.dom.rpo {
        for &id in &function.blocks[block as usize].body {
            budget.spend(1)?;
            let slot = id as usize;
            let var = var_of[slot];
            if kind[slot] != Kind::Var || var == NONE || vars[var as usize].web {
                continue;
            }
            let (operand, constant) = match &function.value(id).op {
                Op::Ext { v, .. } | Op::Extract { v, .. } => (*v, false),
                Op::Bin(
                    BinaryOp::Add
                    | BinaryOp::Subtract
                    | BinaryOp::And
                    | BinaryOp::Or
                    | BinaryOp::ShiftLeft
                    | BinaryOp::ShiftRight,
                    a,
                    b,
                ) if matches!(function.value(*b).op, Op::Const(_)) => (*a, true),
                _ => continue,
            };
            let total = size[operand as usize]
                .saturating_add(u8::from(constant))
                .saturating_add(1);
            if function.value(operand).class != Class::Int
                || !fixed(operand, kind, var_of)
                || total > MAX_INLINE_NODES
            {
                continue;
            }
            size[slot] = total;
            kind[slot] = Kind::Trivial;
            var_of[slot] = NONE;
        }
    }
    Ok(())
}

/// Let a join value and the values flowing into it share one variable
/// where that is safe.
///
/// Two values can share a variable when neither is still needed at the
/// point the other is defined. Liveness is taken from every read, of the
/// operations as well as of the text (`statement_reads`,
/// `terminator_reads`): one the text does not show can only add conflicts,
/// one it shows elsewhere than the operation has it must count there.
#[allow(clippy::too_many_arguments)]
fn coalesce(
    function: &Function,
    calls: &CallTable,
    switches: &Switches,
    graph: &Graph,
    positions: &Positions,
    kind: &mut [Kind],
    var_of: &mut [u32],
    vars: &mut Vec<VarInfo>,
    budget: &mut Budget,
) -> Result<(), LimitHit> {
    let count = function.values.len();
    let eligible = |id: ValueId, kind: &[Kind]| {
        matches!(
            kind[id as usize],
            Kind::Phi | Kind::Var | Kind::Bound | Kind::Fold
        )
    };
    // Candidates: printed joins and their eligible inputs.
    let mut number = vec![NONE; count];
    let mut candidates: Vec<ValueId> = Vec::new();
    let add = |id: ValueId, number: &mut Vec<u32>, candidates: &mut Vec<ValueId>| {
        if number[id as usize] == NONE {
            number[id as usize] = candidates.len() as u32;
            candidates.push(id);
        }
    };
    for block in &function.blocks {
        for &phi in &block.phis {
            if kind[phi as usize] != Kind::Phi {
                continue;
            }
            add(phi, &mut number, &mut candidates);
            let Op::Phi { inputs, .. } = &function.value(phi).op else {
                continue;
            };
            let (bits, class) = (function.value(phi).bits, function.value(phi).class);
            for &(_, input) in inputs.iter() {
                let value = function.value(input);
                if eligible(input, kind) && value.bits == bits && value.class == class {
                    add(input, &mut number, &mut candidates);
                }
            }
        }
    }
    if candidates.is_empty() || candidates.len() > MAX_WEB_CANDIDATES {
        return Ok(());
    }
    let blocks = function.blocks.len();
    let total = candidates.len();
    let mut uses = BitMatrix::new(blocks, total);
    let mut defs = BitMatrix::new(blocks, total);
    let mut exit_uses = BitMatrix::new(blocks, total);
    // Last position in each block at which a candidate is read.
    let mut last_use: HashMap<(u32, u32), i64> = HashMap::new();
    let mut reads: Vec<ValueId> = Vec::new();
    for (index, block) in function.blocks.iter().enumerate() {
        let mut touch = |operand: ValueId, at: i64, uses: &mut BitMatrix| {
            let candidate = number[operand as usize];
            if candidate == NONE {
                return;
            }
            if positions.block[operand as usize] != index as u32 {
                uses.set(index, candidate as usize);
            }
            let slot = last_use.entry((candidate, index as u32)).or_insert(at);
            *slot = (*slot).max(at);
        };
        for &phi in &block.phis {
            budget.spend(1)?;
            if number[phi as usize] != NONE {
                defs.set(index, number[phi as usize] as usize);
            }
        }
        for (position, &id) in block.body.iter().enumerate() {
            budget.spend(1)?;
            statement_reads(function, calls, id, &mut reads);
            for &operand in &reads {
                touch(operand, position as i64, &mut uses);
            }
            if number[id as usize] != NONE {
                defs.set(index, number[id as usize] as usize);
            }
        }
        terminator_reads(function, calls, switches, index as BlockId, &mut reads);
        for &operand in &reads {
            touch(operand, LAST, &mut uses);
        }
        // A value flowing into a successor's join is read at the very end
        // of this block.
        for &successor in &block.succs {
            for &phi in &function.blocks[successor as usize].phis {
                let Op::Phi { inputs, .. } = &function.value(phi).op else {
                    continue;
                };
                for &(pred, input) in inputs.iter() {
                    budget.spend(1)?;
                    let candidate = number[input as usize];
                    if pred == index as u32 && candidate != NONE {
                        exit_uses.set(index, candidate as usize);
                        last_use.insert((candidate, index as u32), LAST);
                    }
                }
            }
        }
    }
    let succs: Vec<Vec<u32>> = function
        .blocks
        .iter()
        .map(|block| block.succs.clone())
        .collect();
    let preds: Vec<Vec<u32>> = function
        .blocks
        .iter()
        .map(|block| block.preds.clone())
        .collect();
    let live = liveness::solve(&succs, &preds, &uses, &defs, &exit_uses, budget)?;

    // Whether `a` is still needed just after `b` is defined.
    let live_after = |a: ValueId, b: ValueId| {
        let candidate = number[a as usize];
        let block = positions.block[b as usize];
        if candidate == NONE || block == NONE {
            return true;
        }
        live.live_out.get(block as usize, candidate as usize)
            || last_use
                .get(&(candidate, block))
                .is_some_and(|&at| at > positions.index[b as usize])
    };
    let defined_before = |a: ValueId, b: ValueId| {
        let (block_a, block_b) = (positions.block[a as usize], positions.block[b as usize]);
        if block_a == block_b {
            positions.index[a as usize] < positions.index[b as usize]
        } else {
            graph.dom.dominates(block_a, block_b)
        }
    };
    let interfere = |a: ValueId, b: ValueId| {
        let (block_a, block_b) = (positions.block[a as usize], positions.block[b as usize]);
        if block_a == block_b && positions.index[a as usize] == positions.index[b as usize] {
            // Two joins of one block are defined together.
            return true;
        }
        if defined_before(a, b) {
            live_after(a, b)
        } else if defined_before(b, a) {
            live_after(b, a)
        } else {
            // Neither definition dominates the other, so the two are never
            // needed at the same time.
            false
        }
    };

    // Union-find over candidates, each class with its member list.
    let mut parent: Vec<u32> = (0..total as u32).collect();
    let mut members: Vec<Vec<ValueId>> = candidates.iter().map(|&id| vec![id]).collect();
    fn find(parent: &mut [u32], mut node: u32) -> u32 {
        while parent[node as usize] != node {
            parent[node as usize] = parent[parent[node as usize] as usize];
            node = parent[node as usize];
        }
        node
    }
    for block in &function.blocks {
        for &phi in &block.phis {
            if kind[phi as usize] != Kind::Phi {
                continue;
            }
            let Op::Phi { inputs, .. } = &function.value(phi).op else {
                continue;
            };
            for &(_, input) in inputs.iter() {
                if input == phi || number[input as usize] == NONE {
                    continue;
                }
                let a = find(&mut parent, number[phi as usize]);
                let b = find(&mut parent, number[input as usize]);
                if a == b {
                    continue;
                }
                let (left, right) = (&members[a as usize], &members[b as usize]);
                if left.len() + right.len() > MAX_WEB_MEMBERS {
                    continue;
                }
                budget.spend((left.len() * right.len()) as u64)?;
                if left.iter().any(|&x| right.iter().any(|&y| interfere(x, y))) {
                    continue;
                }
                let moved = std::mem::take(&mut members[b as usize]);
                members[a as usize].extend(moved);
                parent[b as usize] = a;
            }
        }
    }
    for (index, class) in members.iter().enumerate() {
        if class.len() < 2 {
            continue;
        }
        // The class takes the variable of its first join.
        let Some(&root) = class.iter().find(|&&id| kind[id as usize] == Kind::Phi) else {
            continue;
        };
        debug_assert_eq!(find(&mut parent, index as u32), index as u32);
        let var = var_of[root as usize];
        vars[var as usize].web = true;
        for &id in class {
            var_of[id as usize] = var;
            if kind[id as usize] == Kind::Fold {
                kind[id as usize] = Kind::Var;
            }
        }
    }
    Ok(())
}

struct Pending {
    value: ValueId,
    size: u32,
    /// Loads the folded tree evaluates where it is read.
    loads: Vec<ValueId>,
    /// Join variables the folded tree reads.
    reads: Vec<VarIx>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flow {
    /// The sequence continues with this block.
    Inline(BlockId),
    Done,
}

#[derive(Debug, Clone, Copy)]
struct LoopCtx {
    header: BlockId,
    exit: Option<BlockId>,
    /// `continue` reaches the header: true for every form but `do`/`while`.
    continue_ok: bool,
    /// The loop leaves to several blocks that meet again at `exit`: one
    /// of them is laid out where the loop leaves for it, followed by a
    /// `break`.
    stubs: bool,
}

/// A two-test condition: the first test goes to `shared` or `second`, and
/// `second` goes to `shared` when its condition is `second_to_shared_when`,
/// otherwise to `other`.
#[derive(Debug, Clone, Copy)]
struct Compound {
    shared: BlockId,
    second: BlockId,
    other: BlockId,
    second_cond: ValueId,
    second_to_shared_when: bool,
}

#[cfg(test)]
thread_local! {
    /// Steps `order_copies` took on this thread.
    static ORDER_STEPS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// One waiting copy of an edge: the variable written, the value copied and
/// the variables that value reads.
type EdgeCopy = (VarIx, ValueId, Vec<VarIx>);

/// Put the copies of one edge in an order that acts as one parallel
/// assignment. A copy may run once no other waiting copy reads what it
/// overwrites; of the copies that may run, the earliest goes first. The
/// second list is what remains when none may run (a cycle), in its order.
///
/// Searching the waiting list for a ready copy after each step was cubic in
/// the copies of an edge (P2-M10). Instead each variable counts the waiting
/// copies that read it; a copy becomes ready when the count for its target
/// falls to zero, or to one when that one reader is the copy itself.
/// Readiness never ends, so taking the lowest ready index each time gives
/// the same order as the search did.
fn order_copies(copies: Vec<EdgeCopy>) -> (Vec<(VarIx, ValueId)>, Vec<(VarIx, ValueId)>) {
    use std::collections::{BTreeSet, HashMap};
    #[cfg(test)]
    let step = || ORDER_STEPS.with(|steps| steps.set(steps.get() + 1));
    #[cfg(not(test))]
    let step = || {};
    // The distinct variables each copy reads, and per variable the copies
    // that read it and the copies that write it.
    let mut reading: HashMap<VarIx, Vec<usize>> = HashMap::new();
    let mut writing: HashMap<VarIx, Vec<usize>> = HashMap::new();
    let mut distinct = Vec::with_capacity(copies.len());
    for (index, (target, _, reads)) in copies.iter().enumerate() {
        let mut vars = reads.clone();
        vars.sort_unstable();
        vars.dedup();
        for &var in &vars {
            step();
            reading.entry(var).or_default().push(index);
        }
        writing.entry(*target).or_default().push(index);
        distinct.push(vars);
    }
    let mut readers: HashMap<VarIx, usize> = reading
        .iter()
        .map(|(&var, list)| (var, list.len()))
        .collect();
    let reads_own_target = |index: usize| distinct[index].binary_search(&copies[index].0).is_ok();
    let mut ready: BTreeSet<usize> = (0..copies.len())
        .filter(|&index| {
            let count = readers.get(&copies[index].0).copied().unwrap_or(0);
            count == usize::from(reads_own_target(index))
        })
        .collect();
    let mut done = vec![false; copies.len()];
    let mut ordered = Vec::with_capacity(copies.len());
    while let Some(index) = ready.pop_first() {
        done[index] = true;
        ordered.push((copies[index].0, copies[index].1));
        for var in &distinct[index] {
            step();
            let count = readers.get_mut(var).expect("every read is counted");
            *count -= 1;
            match *count {
                0 => {
                    for &writer in writing.get(var).into_iter().flatten() {
                        step();
                        if !done[writer] {
                            ready.insert(writer);
                        }
                    }
                }
                1 => {
                    // The one waiting reader is ready if it writes `var`.
                    for &reader in &reading[var] {
                        step();
                        if !done[reader] && copies[reader].0 == *var {
                            ready.insert(reader);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let cyclic = copies
        .into_iter()
        .zip(done)
        .filter(|(_, done)| !done)
        .map(|((var, source, _), _)| (var, source))
        .collect();
    (ordered, cyclic)
}

#[cfg(test)]
mod order_tests {
    use super::*;

    /// The definition: repeatedly take the earliest copy whose target no
    /// other waiting copy reads.
    fn reference(mut copies: Vec<EdgeCopy>) -> (Vec<(VarIx, ValueId)>, Vec<(VarIx, ValueId)>) {
        let mut ordered = Vec::new();
        loop {
            let ready = (0..copies.len()).find(|&index| {
                let target = copies[index].0;
                copies
                    .iter()
                    .enumerate()
                    .all(|(other, (_, _, reads))| other == index || !reads.contains(&target))
            });
            let Some(index) = ready else {
                break;
            };
            let (var, source, _) = copies.remove(index);
            ordered.push((var, source));
        }
        let rest = copies
            .into_iter()
            .map(|(var, source, _)| (var, source))
            .collect();
        (ordered, rest)
    }

    /// P2-M10: ordering the copies of an edge takes a number of steps in
    /// proportion to their reads, also when only the last may run.
    #[test]
    fn ordering_a_chain_of_copies_is_not_cubic() {
        const COPIES: u32 = 256;
        // Copy `i` writes variable `i`, which copy `i + 1` reads.
        let chain: Vec<EdgeCopy> = (0..COPIES)
            .map(|index| (index, 1000 + index, vec![index.wrapping_sub(1)]))
            .collect();
        ORDER_STEPS.with(|steps| steps.set(0));
        let (ordered, cyclic) = order_copies(chain.clone());
        let steps = ORDER_STEPS.with(std::cell::Cell::get);
        assert!(cyclic.is_empty());
        assert_eq!(ordered.len(), COPIES as usize);
        assert_eq!(ordered[0], (COPIES - 1, 1000 + COPIES - 1));
        assert_eq!((ordered, cyclic), reference(chain));
        assert!(steps <= 64 * u64::from(COPIES), "{steps} steps");
    }

    /// The order is the one the definition gives, cycles, shared targets,
    /// repeated reads and self reads included.
    #[test]
    fn ordering_matches_the_definition() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = |bound: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % bound
        };
        for round in 0..4000 {
            let count = 1 + next(if round % 8 == 0 { 40 } else { 7 });
            let vars = 1 + next(count + 3);
            let copies: Vec<EdgeCopy> = (0..count)
                .map(|index| {
                    let reads = (0..next(4)).map(|_| next(vars) as VarIx).collect();
                    (next(vars) as VarIx, index as ValueId, reads)
                })
                .collect();
            assert_eq!(
                order_copies(copies.clone()),
                reference(copies.clone()),
                "{copies:?}"
            );
        }
    }
}

/// Whether `id` only moves lanes of an XMM register: the shifts and ors of a
/// shuffle, which prints as one intrinsic.
fn moves_lanes(function: &Function, id: ValueId) -> bool {
    let value = function.value(id);
    if value.bits != 128 || value.class != Class::Int {
        return false;
    }
    match value.op {
        Op::Bin(BinaryOp::Or, ..) => true,
        Op::Bin(BinaryOp::ShiftLeft | BinaryOp::ShiftRight, _, count) => {
            super::address_constants::number(function, count).is_some_and(|count| count % 32 == 0)
        }
        _ => false,
    }
}

/// What reading one operand adds to the tree being formed.
#[derive(Default)]
struct Reads {
    size: u32,
    loads: Vec<ValueId>,
    vars: Vec<VarIx>,
}

struct Builder<'a> {
    function: &'a Function,
    calls: &'a CallTable,
    graph: &'a Graph,
    switches: &'a Switches,
    plan: Plan,
    emitted: Vec<bool>,
    /// Folded values written out as statements of their own ([`Self::flush`]):
    /// each copy of their block does so at the same place.
    flushed: Vec<bool>,
    reserved: Vec<u32>,
    label_used: Vec<bool>,
    /// Blocks that print nothing but a return or a trap.
    bare_exit: Vec<bool>,
    /// Starts of short tails that are copied wherever they are reached
    /// from more than one place.
    tail: Vec<bool>,
    /// The successor of each short block that only jumps on, which is
    /// copied where a `goto` to it would be.
    passing: Vec<Option<BlockId>>,
    /// Blocks copied at least once.
    copied: Vec<bool>,
    /// Tails other than bare exits copied where a jump to them would be.
    tail_copies: Vec<bool>,
    /// Blocks from which every path leaves the function, as `tails` finds.
    leaving: Vec<bool>,
    /// Post-dominators within one iteration of each loop.
    iteration: Vec<u32>,
    /// The header of the innermost loop of each block, or `NONE`.
    innermost: Vec<u32>,
    loops: Vec<LoopCtx>,
    /// Two-test conditions may be laid out as one `if` (`compound`).
    compound_ok: bool,
    /// Tree nodes the two-test conditions laid out so far copied. A shared
    /// region that holds such a condition of its own is copied with it, so
    /// nested conditions double the tree at each level: past
    /// `MAX_COMPOUND_COPIED_NODES` the tree is built again without them.
    compound_copied: u32,
    /// The copies went past their bound: this tree is not used.
    compound_overflow: bool,
    depth: usize,
    pending: Vec<Pending>,
    /// Which plain stores a pending load may be read past.
    aliasing: &'a super::condense_alias::Aliasing,
    /// The addresses in the function's own frame, once asked for.
    frame: std::cell::OnceCell<Vec<bool>>,
    stats: TreeStats,
    budget: Budget,
    scratch: Vec<ValueId>,
    /// Each `goto` made: its block, its target and why.
    goto_causes: Vec<(BlockId, BlockId, GotoCause)>,
    /// The readability layer of the profile.
    readable: bool,
    /// Lines of the longer region copies the readability layer made, and
    /// the most it may make (`region_copyable`).
    extra_copied: u32,
    extra_copy_budget: u32,
    /// The blocks the region copies in progress have laid out, each with
    /// the end it was copied towards (`copy_region`): a copy that comes
    /// back to one of them would repeat itself without end.
    copy_path: Vec<(BlockId, BlockId)>,
    /// The readable-structure layer: copied tails rejoin where their arms
    /// meet (`joins`), and each copied block starts with its label so that
    /// `structure_merge` can find the copies.
    structured: bool,
    /// Plain post-dominators (`NONE` for the virtual exit), under the
    /// readable-structure layer only.
    joins: Vec<u32>,
    /// The readable-declarations layer: loop forms with copies moved
    /// before the latch's test (`back_copies_sink`).
    loop_forms: bool,
    /// While blocks moved into their loop are laid out (`strays`): the
    /// cost a region copied there may have at most when only the loop's
    /// `break` or `continue` ends it (`stray_copyable`).
    stray_copy_limit: Option<u32>,
    /// The lines those copies printed so far.
    stray_copied: u32,
}

/// Whether a pending tree must be written out before `store` runs: it
/// reads memory that the store may write. Any other memory write than a
/// plain store is passed as `None` and writes everything.
fn clobbered(
    aliasing: &super::condense_alias::Aliasing,
    function: &Function,
    entry: &Pending,
    store: Option<ValueId>,
) -> bool {
    match store {
        None => !entry.loads.is_empty(),
        Some(store) => entry
            .loads
            .iter()
            .any(|&load| !aliasing.store_misses_load(function, store, load)),
    }
}

impl Builder<'_> {
    fn temp(&mut self, value: ValueId) -> VarIx {
        let source = self.function.value(value);
        let var = self.plan.vars.len() as VarIx;
        self.plan.vars.push(VarInfo {
            bits: source.bits,
            class: source.class,
            web: false,
        });
        var
    }

    /// Whether printing `id` in place reads memory outside the function's
    /// frame or divides by what may be zero. What a statement before it did
    /// is in a variable.
    fn makes_access(&self, id: ValueId) -> bool {
        let function = self.function;
        let frame = self
            .frame
            .get_or_init(|| super::unread_loads::frame_addresses(function));
        let mut left = vec![id];
        for _ in 0..=MAX_TREE_NODES {
            let Some(id) = left.pop() else {
                return false;
            };
            if !matches!(self.plan.kind[id as usize], Kind::Fold | Kind::Trivial) {
                continue;
            }
            let op = &function.value(id).op;
            match op {
                Op::Load { addr, .. }
                    if !frame[*addr as usize] && !function.read_only.contains_key(&id) =>
                {
                    return true;
                }
                Op::Intrinsic { .. } if function.may_fault(id) => return true,
                _ => {}
            }
            op.for_each_operand(|operand| left.push(operand));
        }
        true
    }

    /// Write a folded value out to a temporary at this point.
    fn flush(&mut self, pending: Pending, out: &mut Vec<Node>) {
        let slot = pending.value as usize;
        if self.plan.kind[slot] == Kind::Fold {
            self.plan.var_of[slot] = self.temp(pending.value);
            self.plan.kind[slot] = Kind::Var;
            self.flushed[slot] = true;
        }
        let var = self.plan.var_of[slot];
        out.push(Node::Stmt(Stmt::Assign {
            var,
            value: pending.value,
        }));
    }

    fn flush_where(&mut self, test: impl Fn(&Pending) -> bool, out: &mut Vec<Node>) {
        if !self.pending.iter().any(&test) {
            return;
        }
        let pending = std::mem::take(&mut self.pending);
        for entry in pending {
            if test(&entry) {
                self.flush(entry, out);
            } else {
                self.pending.push(entry);
            }
        }
    }

    fn flush_all(&mut self, out: &mut Vec<Node>) {
        for entry in std::mem::take(&mut self.pending) {
            self.flush(entry, out);
        }
    }

    /// Account for one operand of the statement or tree being formed.
    fn consume(
        &mut self,
        operand: ValueId,
        reads: &mut Reads,
        out: &mut Vec<Node>,
    ) -> Result<(), EmitError> {
        let slot = operand as usize;
        match self.plan.kind[slot] {
            Kind::Leaf => reads.size += 1,
            Kind::Trivial => {
                reads.size += 3;
                // A load printed at each reader (`condense_loads`): a tree
                // that reads it is written out before memory changes. A
                // load of read-only image data reads the same after.
                if matches!(self.function.value(operand).op, Op::Load { .. })
                    && self.plan.constant_loads.binary_search(&operand).is_err()
                {
                    reads.loads.push(operand);
                }
            }
            Kind::Var | Kind::Bound | Kind::Phi => {
                if self.flushed[slot]
                    && let Some(position) =
                        self.pending.iter().position(|entry| entry.value == operand)
                {
                    let entry = self.pending.remove(position);
                    self.flush(entry, out);
                }
                reads.size += 1;
                let var = self.plan.var_of[slot];
                if var == NONE {
                    return Err(EmitError::Internal("a variable value has no variable"));
                }
                if self.plan.vars[var as usize].web && !reads.vars.contains(&var) {
                    reads.vars.push(var);
                }
            }
            Kind::Fold => {
                let Some(position) = self.pending.iter().position(|entry| entry.value == operand)
                else {
                    return Err(EmitError::Internal("a folded value is read out of place"));
                };
                let entry = self.pending.remove(position);
                if reads.size + entry.size <= MAX_TREE_NODES {
                    reads.size += entry.size;
                    reads.loads.extend(entry.loads);
                    for var in entry.reads {
                        if !reads.vars.contains(&var) {
                            reads.vars.push(var);
                        }
                    }
                    self.stats.folded += 1;
                } else {
                    self.flush(entry, out);
                    reads.size += 1;
                }
            }
            Kind::Skip | Kind::Effect | Kind::Mem | Kind::HiddenSave => {
                return Err(EmitError::Internal("a statement is read as an operand"));
            }
        }
        Ok(())
    }

    fn consume_all(
        &mut self,
        operands: &[ValueId],
        reads: &mut Reads,
        out: &mut Vec<Node>,
    ) -> Result<(), EmitError> {
        for &operand in operands {
            self.consume(operand, reads, out)?;
        }
        Ok(())
    }

    /// The statements of one block, in order.
    fn block_statements(&mut self, block: BlockId, out: &mut Vec<Node>) -> Result<(), EmitError> {
        debug_assert!(self.pending.is_empty());
        let function = self.function;
        let source = &function.blocks[block as usize];
        for &phi in &source.phis {
            if function.value(phi).class == Class::Mem {
                out.push(Node::Stmt(Stmt::MemJoin { phi }));
            }
        }
        for &id in &source.body {
            self.budget.spend(1)?;
            let kind = match self.plan.kind[id as usize] {
                // Written out where another copy of this block writes it.
                Kind::Var if self.flushed[id as usize] => Kind::Fold,
                kind => kind,
            };
            if kind == Kind::HiddenSave {
                // It runs here, so a folded load of the bytes it writes must
                // be read before it.
                let (aliasing, function) = (self.aliasing, self.function);
                self.flush_where(|entry| clobbered(aliasing, function, entry, Some(id)), out);
                out.push(Node::Stmt(Stmt::HiddenSave { value: id }));
                continue;
            }
            if !matches!(kind, Kind::Fold | Kind::Var | Kind::Effect) {
                continue;
            }
            let mut operands = std::mem::take(&mut self.scratch);
            printed_operands(function, self.calls, id, &mut operands);
            let mut reads = Reads {
                size: u32::from(!(self.readable && moves_lanes(function, id))),
                loads: Vec::new(),
                vars: Vec::new(),
            };
            if matches!(function.value(id).op, Op::Load { .. }) {
                reads.loads.push(id);
            }
            let consumed = self.consume_all(&operands, &mut reads, out);
            self.scratch = operands;
            consumed?;
            match kind {
                Kind::Fold => {
                    self.pending.push(Pending {
                        value: id,
                        size: reads.size,
                        loads: reads.loads,
                        reads: reads.vars,
                    });
                    if self.pending.len() > MAX_PENDING {
                        let oldest = self.pending.remove(0);
                        self.flush(oldest, out);
                    }
                }
                Kind::Var => {
                    let var = self.plan.var_of[id as usize];
                    if self.plan.vars[var as usize].web {
                        // The old content of the variable is gone after
                        // this assignment.
                        self.flush_where(|entry| entry.reads.contains(&var), out);
                    }
                    out.push(Node::Stmt(Stmt::Assign { var, value: id }));
                }
                Kind::Effect => {
                    let binds = self.plan.binds.get(&id).cloned().unwrap_or_default();
                    let assigned: Vec<VarIx> = binds
                        .iter()
                        .map(|&bind| self.plan.var_of[bind as usize])
                        .filter(|&var| var != NONE && self.plan.vars[var as usize].web)
                        .collect();
                    let writes = writes_memory(function, id);
                    // A plain store passes the folded loads of other bytes.
                    let store = matches!(function.value(id).op, Op::Store { .. }).then_some(id);
                    let aliasing = self.aliasing;
                    self.flush_where(
                        |entry| {
                            (writes && clobbered(aliasing, function, entry, store))
                                || entry.reads.iter().any(|var| assigned.contains(var))
                        },
                        out,
                    );
                    out.push(Node::Stmt(Stmt::Effect { value: id, binds }));
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// The copies that carry values into the joins of `to` along the edge
    /// from `from`, ordered so that they act as one parallel assignment.
    fn edge_copies(&mut self, from: BlockId, to: BlockId) -> Result<Vec<Node>, EmitError> {
        let function = self.function;
        let mut copies: Vec<(VarIx, ValueId, Vec<VarIx>)> = Vec::new();
        let mut out = Vec::new();
        for &phi in &function.blocks[to as usize].phis {
            if self.plan.kind[phi as usize] != Kind::Phi {
                continue;
            }
            let Op::Phi { inputs, .. } = &function.value(phi).op else {
                continue;
            };
            let Some(&(_, input)) = inputs.iter().find(|(pred, _)| *pred == from) else {
                return Err(EmitError::Internal("a join lacks an input for an edge"));
            };
            let var = self.plan.var_of[phi as usize];
            if self.plan.var_of[input as usize] == var {
                continue;
            }
            let mut reads = Reads {
                size: 1,
                ..Reads::default()
            };
            self.consume(input, &mut reads, &mut out)?;
            copies.push((var, input, reads.vars));
        }
        self.stats.edge_copies += copies.len() as u32;
        let (ordered, cyclic) = order_copies(copies);
        for (var, source) in ordered {
            out.push(Node::Stmt(Stmt::Copy { var, source }));
        }
        // A cycle: read every source first, then assign.
        let mut moves = Vec::with_capacity(cyclic.len());
        for (var, source) in cyclic {
            let temp = self.temp(source);
            out.push(Node::Stmt(Stmt::Copy { var: temp, source }));
            moves.push((var, temp));
        }
        for (dst, src) in moves {
            out.push(Node::Stmt(Stmt::Move { dst, src }));
        }
        Ok(out)
    }

    fn reserve(&mut self, block: BlockId) {
        self.reserved[block as usize] += 1;
    }

    fn release(&mut self, block: BlockId) {
        self.reserved[block as usize] -= 1;
    }

    fn goto(
        &mut self,
        from: BlockId,
        target: BlockId,
        out: &mut Vec<Node>,
    ) -> Result<(), EmitError> {
        // A short tail that only leads out of the function is cheaper to
        // repeat than to jump to: its statements and its return are
        // printed here again, which is what running it from here does.
        if self.tail[target as usize] {
            if self.bare_exit[target as usize] {
                self.stats.repeated_returns += 1;
            } else {
                self.stats.duplicated_tails += 1;
                self.tail_copies[target as usize] = true;
            }
            self.depth += 1;
            let result = self.duplicate(target, out);
            self.depth -= 1;
            return result;
        }
        self.label_used[target as usize] = true;
        self.stats.gotos += 1;
        let cause = self.goto_cause(from, target);
        self.goto_causes.push((from, target, cause));
        out.push(Node::Goto {
            block: from,
            target,
        });
        Ok(())
    }

    /// Whether `block` ends the function's text where it ends: a return,
    /// a tail call or a trap, and under the readability layer also an
    /// unrecovered continuation that names no successor block, which the
    /// text prints as one statement wherever it is copied.
    fn exits_at(&self, block: BlockId) -> bool {
        ends_function(&self.function.blocks[block as usize].term, self.readable)
    }

    /// Why the edge from `from` to `target` is a `goto`, from the graph's
    /// facts alone. Measurement only: the layout does not read it.
    fn goto_cause(&self, from: BlockId, target: BlockId) -> GotoCause {
        let rpo = &self.graph.dom.rpo_index;
        if self.depth >= MAX_NESTING {
            return GotoCause::NestingLimit;
        }
        if matches!(
            self.function.blocks[from as usize].term,
            Terminator::IndirectJump { .. }
        ) || !self.function.blocks[from as usize].succs.contains(&target)
        {
            return GotoCause::Landing;
        }
        let enclosing = self.loops.len().saturating_sub(1);
        if self.loops[..enclosing]
            .iter()
            .any(|ctx| ctx.header == target || ctx.exit == Some(target))
        {
            return GotoCause::OuterLoop;
        }
        if rpo[target as usize] <= rpo[from as usize] {
            return GotoCause::Retreating;
        }
        let header = self.innermost[from as usize];
        if header != NONE && !self.in_loop(header, target) {
            return GotoCause::LoopExit;
        }
        let target_loop = self.innermost[target as usize];
        if target_loop != NONE && target_loop != target && !self.in_loop(target_loop, from) {
            return GotoCause::IntoLoop;
        }
        if self.function.blocks[target as usize].preds.len() > 1 {
            let mut work = vec![target];
            let mut seen = vec![target];
            while let Some(block) = work.pop() {
                if self.graph.loops[block as usize].is_some() || seen.len() > 4096 {
                    return GotoCause::SharedLoop;
                }
                for &next in &self.function.blocks[block as usize].succs {
                    if !seen.contains(&next) && !self.leaving[next as usize] {
                        seen.push(next);
                        work.push(next);
                    }
                }
            }
            return GotoCause::SharedLarge;
        }
        GotoCause::Other
    }

    /// Lay out a copy of the tail that starts at `block`, whose edge
    /// copies are already out. A tail has no cycle and ends only in
    /// returns, tail calls and traps, so the copy is complete: it carries
    /// no label and nothing jumps into it.
    fn duplicate(&mut self, block: BlockId, out: &mut Vec<Node>) -> Result<(), EmitError> {
        self.duplicate_to(block, NONE, out)
    }

    /// As `duplicate`, up to `stop` (`NONE`: to the exits): a path that
    /// reaches `stop` ends after the copies of its edge into it. Under the
    /// readable-structure layer each copied block starts with its label,
    /// which nothing names yet, and a branch whose paths all meet again
    /// before leaving copies its two arms up to where they meet and goes on
    /// from there once: every path from the branch passes that block.
    fn duplicate_to(
        &mut self,
        block: BlockId,
        stop: BlockId,
        out: &mut Vec<Node>,
    ) -> Result<(), EmitError> {
        let function = self.function;
        let mut block = block;
        loop {
            self.budget.spend(1)?;
            if block == stop {
                return Ok(());
            }
            if self.structured {
                self.copied[block as usize] = true;
                out.push(Node::Label(block | super::structure_merge::COPY_MARK));
            }
            self.block_statements(block, out)?;
            match &function.blocks[block as usize].term {
                Terminator::Jump(target) => {
                    let target = *target;
                    let copies = self.edge_copies(block, target)?;
                    self.flush_all(out);
                    out.extend(copies);
                    block = target;
                }
                Terminator::Branch { then_, else_, .. } if then_ == else_ => {
                    let target = *then_;
                    let copies = self.edge_copies(block, target)?;
                    self.flush_all(out);
                    out.extend(copies);
                    block = target;
                }
                Terminator::Branch { cond, then_, else_ }
                    if self.structured
                        && self.depth < MAX_NESTING
                        && self.joins.get(block as usize).is_some_and(|&join| {
                            join != NONE && !self.bare_exit[join as usize]
                        }) =>
                {
                    let (cond, then_, else_) = (*cond, *then_, *else_);
                    let join = self.joins[block as usize];
                    let mut reads = Reads::default();
                    self.consume(cond, &mut reads, out)?;
                    let mut then_arm = self.edge_copies(block, then_)?;
                    let mut else_arm = self.edge_copies(block, else_)?;
                    self.flush_all(out);
                    self.depth += 1;
                    let copied = self
                        .duplicate_to(then_, join, &mut then_arm)
                        .and_then(|()| self.duplicate_to(else_, join, &mut else_arm));
                    self.depth -= 1;
                    copied?;
                    self.stats.ifs += 1;
                    let (negate, then_arm, else_arm) =
                        if !printable(&then_arm) && printable(&else_arm) {
                            (true, else_arm, then_arm)
                        } else {
                            (false, then_arm, else_arm)
                        };
                    out.push(Node::If {
                        block,
                        cond: Cond {
                            value: cond,
                            negate,
                        },
                        then_: then_arm,
                        else_: else_arm,
                    });
                    block = join;
                }
                Terminator::Branch { cond, then_, else_ } => {
                    let (cond, then_, else_) = (*cond, *then_, *else_);
                    let mut reads = Reads::default();
                    self.consume(cond, &mut reads, out)?;
                    let mut arm = self.edge_copies(block, then_)?;
                    let else_copies = self.edge_copies(block, else_)?;
                    self.flush_all(out);
                    self.duplicate_to(then_, stop, &mut arm)?;
                    self.stats.ifs += 1;
                    out.push(Node::If {
                        block,
                        cond: Cond {
                            value: cond,
                            negate: false,
                        },
                        then_: arm,
                        else_: Vec::new(),
                    });
                    out.extend(else_copies);
                    block = else_;
                }
                Terminator::Return { .. }
                | Terminator::TailCall { .. }
                | Terminator::NoReturn
                | Terminator::Unrecovered { .. }
                    if self.exits_at(block) =>
                {
                    let mut operands = std::mem::take(&mut self.scratch);
                    terminator_operands(function, self.calls, block, &mut operands);
                    let mut reads = Reads::default();
                    let consumed = self.consume_all(&operands, &mut reads, out);
                    self.scratch = operands;
                    consumed?;
                    self.flush_all(out);
                    out.push(Node::Exit { block });
                    return Ok(());
                }
                _ => return Err(EmitError::Internal("a copied tail leaves by another exit")),
            }
        }
    }

    /// Leave for `to` by `continue`, `break` or `goto`: never by falling
    /// through.
    fn explicit(
        &mut self,
        from: BlockId,
        to: BlockId,
        out: &mut Vec<Node>,
    ) -> Result<(), EmitError> {
        if let Some(ctx) = self.loops.last().copied() {
            if ctx.continue_ok && ctx.header == to {
                self.stats.continues += 1;
                out.push(Node::Continue { block: from });
                return Ok(());
            }
            if ctx.exit == Some(to) {
                self.stats.breaks += 1;
                out.push(Node::Break { block: from });
                return Ok(());
            }
        }
        self.goto(from, to, out)
    }

    /// Continue from `from` to `to`, whose edge copies are already out.
    /// `inline` says whether `to` may be laid out right here.
    fn transfer(
        &mut self,
        from: BlockId,
        to: BlockId,
        follow: Option<BlockId>,
        inline: bool,
        out: &mut Vec<Node>,
    ) -> Result<Flow, EmitError> {
        let (mut from, mut to, mut inline) = (from, to, inline);
        let mut copies = 0;
        loop {
            if follow == Some(to) {
                return Ok(Flow::Done);
            }
            if let Some(ctx) = self.loops.last().copied()
                && ((ctx.continue_ok && ctx.header == to) || ctx.exit == Some(to))
            {
                self.explicit(from, to, out)?;
                return Ok(Flow::Done);
            }
            // A block outside the loop from which control goes on to
            // where the loop's exits meet: laid out here, then `break`.
            if inline
                && let Some(ctx) = self.loops.last().copied()
                && ctx.stubs
                && ctx.exit.is_some()
                && !self.tail[to as usize]
                && !self.in_loop(ctx.header, to)
                && !self.emitted[to as usize]
                && self.reserved[to as usize] == 0
                && self.depth < MAX_NESTING
            {
                self.stub(to, ctx.exit, out)?;
                return Ok(Flow::Done);
            }
            if inline
                && !self.emitted[to as usize]
                && self.reserved[to as usize] == 0
                && self.depth < MAX_NESTING
            {
                return Ok(Flow::Inline(to));
            }
            // A short block that only passes control on is printed again
            // here instead of being jumped to, and control continues from
            // its successor. A copy runs exactly what the block runs on
            // this path; nothing jumps into it.
            if let Some(next) = self.passing[to as usize]
                && !self.tail[to as usize]
                && copies < MAX_PASSING_COPIES
                && self.depth < MAX_NESTING
            {
                copies += 1;
                self.copied[to as usize] = true;
                self.stats.duplicated_blocks += 1;
                if self.structured {
                    out.push(Node::Label(to | super::structure_merge::COPY_MARK));
                }
                self.block_statements(to, out)?;
                let edge = self.edge_copies(to, next)?;
                self.flush_all(out);
                out.extend(edge);
                (from, to, inline) = (to, next, false);
                continue;
            }
            // A short region from which every path reaches the end of
            // the enclosing construct, leaves the innermost loop or leaves
            // the function: printed again here. Where the jump is the
            // second test of a short-circuit condition, the copy is the
            // other arm of the first test, and the text prints the two as
            // one `&&` or `||` condition. Inside a loop the region may
            // also end where the loop is left or continued, which the copy
            // does by `break` or `continue`.
            let end = follow.unwrap_or(NONE);
            if (follow.is_some() || !self.loops.is_empty() || self.short_circuit(from, to))
                && !self.tail[to as usize]
                && self.depth < MAX_NESTING
                && self.stray_copyable(to, end)
            {
                self.stats.duplicated_blocks += 1;
                self.depth += 1;
                let result = self.copy_region(to, end, out);
                self.depth -= 1;
                result?;
                return Ok(Flow::Done);
            }
            self.goto(from, to, out)?;
            return Ok(Flow::Done);
        }
    }

    /// Whether `from` is the second test of a short-circuit condition
    /// whose first test also leads to `to`: its only predecessor branches
    /// to `from` and `to`, and `from` prints nothing but its own test.
    fn short_circuit(&self, from: BlockId, to: BlockId) -> bool {
        let source = &self.function.blocks[from as usize];
        let &[first] = source.preds.as_slice() else {
            return false;
        };
        matches!(
            self.function.blocks[first as usize].term,
            Terminator::Branch { then_, else_, .. }
                if (then_ == to && else_ == from) || (then_ == from && else_ == to)
        ) && matches!(source.term, Terminator::Branch { then_, else_, .. } if then_ != else_)
            && source
                .body
                .iter()
                .all(|&id| !matches!(self.plan.kind[id as usize], Kind::Var | Kind::Effect))
            && source
                .phis
                .iter()
                .all(|&phi| self.plan.kind[phi as usize] != Kind::Phi)
    }

    /// Where a path of a copied region stops: at the end of the enclosing
    /// construct, or by leaving the loop or the function.
    fn region_stops(&self, block: BlockId, end: BlockId) -> bool {
        block == end
            || self.tail[block as usize]
            || self.loops.last().is_some_and(|ctx| {
                (ctx.continue_ok && ctx.header == block) || ctx.exit == Some(block)
            })
    }

    /// Whether the region at `start`, up to `end`, can be copied: written
    /// out along every path, it holds no loop header and no other exit
    /// than returns, tail calls and traps, and prints at most
    /// `MAX_REGION_COST` lines.
    fn region_fits(&self, start: BlockId, end: BlockId, limit: u32) -> bool {
        self.region_cost(start, end, limit).is_some()
    }

    /// Whether the region can be copied here. Up to `MAX_REGION_COST`
    /// lines it always can; under the readability layer a longer region,
    /// up to `READABLE_REGION_COST`, is copied while the extra lines of all
    /// such copies stay within half the function's own statements (at
    /// least one such copy), so that copies do not grow a function's text
    /// much in place of its `goto`s.
    /// `region_copyable`, for a block moved into its loop (`strays`): a
    /// region some path of which the loop's `continue` ends is copied only
    /// when it is one short block (`MAX_STRAY_COPY_COST`), and such copies
    /// add at most `MAX_STRAY_COPIED_COST` lines to a function; outside the
    /// loop such a region reached the loop's header and was a jump. Other
    /// regions are copied as anywhere else: one that leaves the loop was
    /// copied there too, on to where it ends, and now ends at `break`.
    fn stray_copyable(&mut self, start: BlockId, end: BlockId) -> bool {
        match self.stray_copy_limit {
            Some(limit) if self.region_continues_loop(start, end) => {
                match self.region_cost(start, end, limit) {
                    Some(cost) if self.stray_copied + cost <= MAX_STRAY_COPIED_COST => {
                        self.stray_copied += cost;
                        true
                    }
                    _ => false,
                }
            }
            _ => self.region_copyable(start, end),
        }
    }

    /// Whether a path of the region at `start`, up to `end`, reaches the
    /// header of the innermost loop, which the copy would reach by
    /// `continue`. Gives up (true) past `MAX_REGION_COST` blocks.
    fn region_continues_loop(&self, start: BlockId, end: BlockId) -> bool {
        let Some(ctx) = self.loops.last().copied() else {
            return false;
        };
        let mut seen = vec![start];
        let mut work = vec![start];
        while let Some(block) = work.pop() {
            if seen.len() > MAX_REGION_COST as usize {
                return true;
            }
            for &next in &self.function.blocks[block as usize].succs {
                if ctx.continue_ok && next == ctx.header {
                    return true;
                }
                if !self.region_stops(next, end) && !seen.contains(&next) {
                    seen.push(next);
                    work.push(next);
                }
            }
        }
        false
    }

    fn region_copyable(&mut self, start: BlockId, end: BlockId) -> bool {
        if self.region_fits(start, end, MAX_REGION_COST) {
            return true;
        }
        if !self.readable {
            return false;
        }
        match self.region_cost(start, end, READABLE_REGION_COST) {
            Some(cost) if self.extra_copied.saturating_add(cost) <= self.extra_copy_budget => {
                self.extra_copied += cost;
                true
            }
            _ => false,
        }
    }

    /// The lines the region at `start`, up to `end`, prints along all of
    /// its paths, or `None` when it cannot be copied or prints more than
    /// `limit`.
    fn region_cost(&self, start: BlockId, end: BlockId, limit: u32) -> Option<u32> {
        let function = self.function;
        let mut cost = 0u32;
        let mut work = vec![start];
        while let Some(block) = work.pop() {
            let slot = block as usize;
            if self.graph.loops[slot].is_some() || block == 0 {
                return None;
            }
            let source = &function.blocks[slot];
            cost += 1 + source
                .body
                .iter()
                .filter(|&&id| matches!(self.plan.kind[id as usize], Kind::Var | Kind::Effect))
                .count() as u32;
            match &source.term {
                Terminator::Jump(_) => {}
                Terminator::Branch { then_, else_, .. } => {
                    if then_ != else_ {
                        cost += 2;
                    }
                }
                Terminator::Return { .. }
                | Terminator::TailCall { .. }
                | Terminator::NoReturn
                | Terminator::Unrecovered { .. }
                    if self.exits_at(block) => {}
                _ => return None,
            }
            for &next in &source.succs {
                cost += function.blocks[next as usize]
                    .phis
                    .iter()
                    .filter(|&&phi| self.plan.kind[phi as usize] == Kind::Phi)
                    .count() as u32;
                if !self.region_stops(next, end) {
                    work.push(next);
                }
            }
            if cost > limit {
                return None;
            }
        }
        Some(cost)
    }

    /// Lay out a copy of the region at `block` up to `end`, whose edge
    /// copies are already out. Paths that reach `end` fall out of the
    /// copy; the others leave explicitly.
    ///
    /// `region_copyable` bounds the paths of the region, but a copy also
    /// goes on from where the arms of a branch meet (`region_join`), and a
    /// branch's post-dominator can lie behind it on a cycle that no arm
    /// takes. The copy would then lay out the same blocks again, each time
    /// one call deeper, until the stack ran out. What a copy does next
    /// depends only on the block and the end it copies towards, so a copy
    /// that reaches a pair already on its path stops with an internal
    /// error, and `build_declared` makes the tree again without the
    /// readable-structure layer, as for any layout that layer rejects.
    fn copy_region(
        &mut self,
        block: BlockId,
        end: BlockId,
        out: &mut Vec<Node>,
    ) -> Result<(), EmitError> {
        let base = self.copy_path.len();
        let copied = self.copy_region_from(block, end, out);
        self.copy_path.truncate(base);
        copied
    }

    fn copy_region_from(
        &mut self,
        block: BlockId,
        end: BlockId,
        out: &mut Vec<Node>,
    ) -> Result<(), EmitError> {
        let function = self.function;
        let mut block = block;
        loop {
            self.budget.spend(1)?;
            if self.copy_path.contains(&(block, end)) {
                return Err(EmitError::Internal(
                    "a copied region returns to a block it is already copying",
                ));
            }
            if self.copy_path.len() >= MAX_COPY_PATH {
                return Err(EmitError::Internal("a copied region is too long"));
            }
            self.copy_path.push((block, end));
            self.copied[block as usize] = true;
            if self.structured {
                out.push(Node::Label(block | super::structure_merge::COPY_MARK));
            }
            self.block_statements(block, out)?;
            match &function.blocks[block as usize].term {
                Terminator::Jump(target) => {
                    let target = *target;
                    let copies = self.edge_copies(block, target)?;
                    self.flush_all(out);
                    out.extend(copies);
                    if self.region_stops(target, end) {
                        return self.region_leave(block, target, end, out);
                    }
                    block = target;
                }
                Terminator::Branch { then_, else_, .. } if then_ == else_ => {
                    let target = *then_;
                    let copies = self.edge_copies(block, target)?;
                    self.flush_all(out);
                    out.extend(copies);
                    if self.region_stops(target, end) {
                        return self.region_leave(block, target, end, out);
                    }
                    block = target;
                }
                Terminator::Branch { cond, then_, else_ } => {
                    let (cond, then_, else_) = (*cond, *then_, *else_);
                    let mut reads = Reads::default();
                    self.consume(cond, &mut reads, out)?;
                    let mut then_arm = self.edge_copies(block, then_)?;
                    let mut else_arm = self.edge_copies(block, else_)?;
                    self.flush_all(out);
                    // Under the readable-structure layer the arms stop where
                    // all their paths meet again before the region ends,
                    // and the copy goes on from there once.
                    let join = self.region_join(block, then_, else_, end);
                    let arm_end = join.unwrap_or(end);
                    for (arm, target) in [(&mut then_arm, then_), (&mut else_arm, else_)] {
                        if self.region_stops(target, arm_end) {
                            self.region_leave(block, target, arm_end, arm)?;
                        } else {
                            self.copy_region(target, arm_end, arm)?;
                        }
                    }
                    self.stats.ifs += 1;
                    if let Some(join) = join {
                        let (negate, then_arm, else_arm) =
                            if !printable(&then_arm) && printable(&else_arm) {
                                (true, else_arm, then_arm)
                            } else {
                                (false, then_arm, else_arm)
                            };
                        out.push(Node::If {
                            block,
                            cond: Cond {
                                value: cond,
                                negate,
                            },
                            then_: then_arm,
                            else_: else_arm,
                        });
                        block = join;
                        continue;
                    }
                    let (negate, then_arm, else_arm) =
                        if !printable(&then_arm) && printable(&else_arm) {
                            (true, else_arm, then_arm)
                        } else {
                            (false, then_arm, else_arm)
                        };
                    out.push(Node::If {
                        block,
                        cond: Cond {
                            value: cond,
                            negate,
                        },
                        then_: then_arm,
                        else_: else_arm,
                    });
                    return Ok(());
                }
                Terminator::Return { .. }
                | Terminator::TailCall { .. }
                | Terminator::NoReturn
                | Terminator::Unrecovered { .. }
                    if self.exits_at(block) =>
                {
                    let mut operands = std::mem::take(&mut self.scratch);
                    terminator_operands(function, self.calls, block, &mut operands);
                    let mut reads = Reads::default();
                    let consumed = self.consume_all(&operands, &mut reads, out);
                    self.scratch = operands;
                    consumed?;
                    self.flush_all(out);
                    out.push(Node::Exit { block });
                    return Ok(());
                }
                _ => {
                    return Err(EmitError::Internal(
                        "a copied region leaves by another exit",
                    ));
                }
            }
        }
    }

    /// Under the readable-structure layer, where the two arms of the branch
    /// ending `block` in a copied region meet again: the branch's plain
    /// post-dominator, when no path from either arm reaches `end` without
    /// passing it (a path may still leave the region explicitly first).
    fn region_join(
        &self,
        block: BlockId,
        then_: BlockId,
        else_: BlockId,
        end: BlockId,
    ) -> Option<BlockId> {
        if !self.structured || self.depth >= MAX_NESTING {
            return None;
        }
        let join = *self.joins.get(block as usize)?;
        // A join that is only a return reads better repeated in each arm.
        if join == NONE
            || join == block
            || self.bare_exit[join as usize]
            || self.region_stops(join, end)
        {
            return None;
        }
        let mut work = vec![then_, else_];
        let mut seen = vec![then_, else_];
        while let Some(at) = work.pop() {
            if at == join {
                continue;
            }
            if at == end || seen.len() > MAX_JOIN_WALK {
                return None;
            }
            if self.region_stops(at, end) {
                continue;
            }
            for &next in &self.function.blocks[at as usize].succs {
                if !seen.contains(&next) {
                    seen.push(next);
                    work.push(next);
                }
            }
        }
        Some(join)
    }

    /// The end of one path of a copied region.
    fn region_leave(
        &mut self,
        from: BlockId,
        to: BlockId,
        end: BlockId,
        out: &mut Vec<Node>,
    ) -> Result<(), EmitError> {
        if to == end {
            return Ok(());
        }
        if self.tail[to as usize] {
            return self.goto(from, to, out);
        }
        self.explicit(from, to, out)
    }

    /// Whether `ancestor` post-dominates `block`, walking a bounded part of
    /// the post-dominator chain.
    fn post_dominates(&self, ancestor: BlockId, block: BlockId) -> bool {
        let mut node = block;
        for _ in 0..MAX_POST_DOMINATOR_WALK {
            node = self.graph.ipdom[node as usize];
            if node == NONE {
                return false;
            }
            if node == ancestor {
                return true;
            }
        }
        false
    }

    fn dominated_child(&self, parent: BlockId, child: BlockId) -> bool {
        self.graph.dom.idom[child as usize] == parent && child != parent
    }

    fn nested(
        &mut self,
        start: BlockId,
        follow: Option<BlockId>,
        out: &mut Vec<Node>,
    ) -> Result<(), EmitError> {
        self.depth += 1;
        let result = self.sequence(start, follow, out);
        self.depth -= 1;
        result
    }

    /// Lay out blocks from `start` until control leaves or reaches
    /// `follow`, which the caller lays out next.
    fn sequence(
        &mut self,
        start: BlockId,
        follow: Option<BlockId>,
        out: &mut Vec<Node>,
    ) -> Result<(), EmitError> {
        let mut block = start;
        loop {
            self.budget.spend(1)?;
            if self.emitted[block as usize] {
                return Err(EmitError::Internal("a block is laid out twice"));
            }
            let flow = if self.graph.loops[block as usize].is_some() && self.depth < MAX_NESTING {
                self.loop_(block, follow, out)?
            } else {
                self.emitted[block as usize] = true;
                out.push(Node::Label(block));
                self.block_statements(block, out)?;
                self.finish(block, follow, out)?
            };
            match flow {
                Flow::Inline(next) => block = next,
                Flow::Done => return Ok(()),
            }
        }
    }

    /// Lay out what follows the statements of `block`.
    fn finish(
        &mut self,
        block: BlockId,
        follow: Option<BlockId>,
        out: &mut Vec<Node>,
    ) -> Result<Flow, EmitError> {
        let function = self.function;
        if let Some((dispatch, default)) = self.folded_guard(block) {
            return self.switch_(dispatch, follow, out, Some((block, default)));
        }
        if self.switches.contains_key(&block) {
            return self.switch_(block, follow, out, None);
        }
        let (cond, then_, else_) = match &function.blocks[block as usize].term {
            Terminator::Jump(target) => {
                let target = *target;
                return self.jump(block, target, follow, out);
            }
            Terminator::Branch { then_, else_, .. } if then_ == else_ => {
                let target = *then_;
                return self.jump(block, target, follow, out);
            }
            Terminator::Branch { cond, then_, else_ } => (*cond, *then_, *else_),
            term => {
                let mut operands = std::mem::take(&mut self.scratch);
                terminator_operands(function, self.calls, block, &mut operands);
                let mut reads = Reads::default();
                let consumed = self.consume_all(&operands, &mut reads, out);
                self.scratch = operands;
                consumed?;
                // Destinations inferred for an indirect jump are named by
                // the statement and laid out later. Values a destination's
                // joins take from this block are copied on a landing of
                // their own, so that no other destination sees the copy.
                let mut targets = term.successors();
                targets.sort_unstable();
                targets.dedup();
                let mut landings = Vec::new();
                for &target in &targets {
                    let copies = self.edge_copies(block, target)?;
                    if !copies.is_empty() {
                        landings.push((target, copies));
                    }
                }
                self.flush_all(out);
                for target in targets {
                    self.label_used[target as usize] = true;
                }
                out.push(Node::Exit { block });
                for (target, copies) in landings {
                    out.push(Node::Landing { block, target });
                    out.extend(copies);
                    self.goto(block, target, out)?;
                }
                return Ok(Flow::Done);
            }
        };
        let mut reads = Reads::default();
        self.consume(cond, &mut reads, out)?;
        let then_copies = self.edge_copies(block, then_)?;
        let else_copies = self.edge_copies(block, else_)?;
        self.flush_all(out);
        let cond = Cond {
            value: cond,
            negate: false,
        };
        let inverted = Cond {
            value: cond.value,
            negate: true,
        };
        if self.depth >= MAX_NESTING {
            let mut arm = then_copies;
            self.explicit(block, then_, &mut arm)?;
            self.stats.ifs += 1;
            out.push(Node::If {
                block,
                cond,
                then_: arm,
                else_: Vec::new(),
            });
            out.extend(else_copies);
            return self.transfer(block, else_, follow, false, out);
        }
        // An arm that leaves the innermost loop is a `break` or `continue`
        // under the condition, and the other arm follows it.
        if let Some(ctx) = self.loops.last().copied() {
            // An arm that reaches what follows the construct anyway falls
            // through to it instead.
            let leaves = |to: BlockId| {
                ((ctx.continue_ok && ctx.header == to) || ctx.exit == Some(to))
                    && follow != Some(to)
            };
            let leave_then = leaves(then_) && !leaves(else_) && follow != Some(else_)
                || leaves(then_) && follow == Some(else_);
            let leave_else = leaves(else_) && !leaves(then_) && follow != Some(then_)
                || leaves(else_) && follow == Some(then_);
            if leave_then || leave_else {
                let (target, rest, mut arm, rest_copies, cond) = if leave_then {
                    (then_, else_, then_copies, else_copies, cond)
                } else {
                    (else_, then_, else_copies, then_copies, inverted)
                };
                self.explicit(block, target, &mut arm)?;
                self.stats.ifs += 1;
                out.push(Node::If {
                    block,
                    cond,
                    then_: arm,
                    else_: Vec::new(),
                });
                out.extend(rest_copies);
                let inline = self.dominated_child(block, rest);
                return self.transfer(block, rest, follow, inline, out);
            }
        }
        if let Some(shape) = self.compound_shape(block, then_, else_, follow) {
            return self.compound(block, cond, shape, then_copies, else_copies, follow, out);
        }
        let join = self.branch_join(block, then_, else_, follow);
        if join != NONE {
            // Both arms run until the block where they meet again.
            self.reserve(join);
            let mut arms = [then_copies, else_copies];
            for (arm, target) in arms.iter_mut().zip([then_, else_]) {
                let inline = self.dominated_child(block, target);
                if let Flow::Inline(next) = self.transfer(block, target, Some(join), inline, arm)? {
                    self.nested(next, Some(join), arm)?;
                }
            }
            self.release(join);
            let [then_arm, else_arm] = arms;
            // Neither arm reaches the join by falling through: each copied
            // what follows or left by a jump. Laid out after the `if`, the
            // join would never run there; it is laid out where a jump to
            // it is, if one ever is, as every block reached only by jumps.
            // A join that jumps already name and that can be laid out here
            // stays here, after the jumps to it.
            let laid_out_here = self.label_used[join as usize]
                && !self.emitted[join as usize]
                && self.reserved[join as usize] == 0
                && self.depth < MAX_NESTING
                && follow != Some(join)
                && self.dominated_child(block, join)
                && !self.loops.last().is_some_and(|ctx| {
                    (ctx.continue_ok && ctx.header == join) || ctx.exit == Some(join)
                });
            if never_falls_through(&then_arm) && never_falls_through(&else_arm) && !laid_out_here {
                self.stats.ifs += 1;
                out.push(Node::If {
                    block,
                    cond,
                    then_: then_arm,
                    else_: else_arm,
                });
                return Ok(Flow::Done);
            }
            // An arm that only passes through blocks without statements
            // holds nothing but their labels. Those belong where the arm
            // ends, after the `if`: a jump to one of them continues at
            // the join, not at the test.
            match (passes_through(&then_arm), passes_through(&else_arm)) {
                (true, true) => {
                    // The program makes the accesses of the test whichever
                    // way it turns out. With the `if` around it, `a && *p`
                    // makes the second one where the program does.
                    if self.makes_access(cond.value) {
                        self.stats.ifs += 1;
                        out.push(Node::If {
                            block,
                            cond,
                            then_: Vec::new(),
                            else_: Vec::new(),
                        });
                    }
                    out.extend(then_arm);
                    out.extend(else_arm);
                }
                (true, false) => {
                    self.stats.ifs += 1;
                    out.push(Node::If {
                        block,
                        cond: inverted,
                        then_: else_arm,
                        else_: Vec::new(),
                    });
                    out.extend(then_arm);
                }
                (false, true) => {
                    self.stats.ifs += 1;
                    out.push(Node::If {
                        block,
                        cond,
                        then_: then_arm,
                        else_: Vec::new(),
                    });
                    out.extend(else_arm);
                }
                (false, false) => {
                    self.stats.ifs += 1;
                    out.push(Node::If {
                        block,
                        cond,
                        then_: then_arm,
                        else_: else_arm,
                    });
                }
            }
            let inline = self.dominated_child(block, join);
            return self.transfer(block, join, follow, inline, out);
        }
        // The arms never meet again: nest one, continue with the other.
        let nestable = |builder: &Self, target: BlockId| {
            !builder.emitted[target as usize]
                && builder.reserved[target as usize] == 0
                && builder.dominated_child(block, target)
                && follow != Some(target)
        };
        let (nest_then, nest_else) = (nestable(self, then_), nestable(self, else_));
        let shared = |target: BlockId| {
            self.tail[target as usize] && self.function.blocks[target as usize].preds.len() > 1
        };
        let (tail_then, tail_else) = (shared(then_), shared(else_));
        // A short tail reached from elsewhere too is the arm: it is copied
        // under the condition, and the rest continues at this level.
        let then_is_arm = match (nest_then, nest_else) {
            _ if tail_then != tail_else && follow != Some(then_) && follow != Some(else_) => {
                tail_then
            }
            (true, false) => true,
            (false, true) => false,
            (true, true) => {
                self.graph.subtree[then_ as usize] <= self.graph.subtree[else_ as usize]
            }
            (false, false) => follow != Some(then_),
        };
        let (arm_target, rest, mut arm, rest_copies, cond) = if then_is_arm {
            (then_, else_, then_copies, else_copies, cond)
        } else {
            (else_, then_, else_copies, then_copies, inverted)
        };
        if nestable(self, arm_target) {
            self.nested(arm_target, None, &mut arm)?;
        } else if self.readable {
            // As any other jump: a short block or region is copied before a
            // `goto` is written.
            self.transfer(block, arm_target, None, false, &mut arm)?;
        } else {
            self.explicit(block, arm_target, &mut arm)?;
        }
        self.stats.ifs += 1;
        out.push(Node::If {
            block,
            cond,
            then_: arm,
            else_: Vec::new(),
        });
        out.extend(rest_copies);
        let inline = self.dominated_child(block, rest);
        self.transfer(block, rest, follow, inline, out)
    }

    fn jump(
        &mut self,
        block: BlockId,
        target: BlockId,
        follow: Option<BlockId>,
        out: &mut Vec<Node>,
    ) -> Result<Flow, EmitError> {
        let copies = self.edge_copies(block, target)?;
        self.flush_all(out);
        out.extend(copies);
        let inline = self.dominated_child(block, target);
        self.transfer(block, target, follow, inline, out)
    }

    /// Where the arms of the branch that ends `block` meet again: inside a
    /// loop, where they meet within the iteration, if they do; otherwise
    /// where they meet with the loop taken whole.
    fn branch_join(
        &self,
        block: BlockId,
        then_: BlockId,
        else_: BlockId,
        follow: Option<BlockId>,
    ) -> u32 {
        let mut join = self.graph.ipdom[block as usize];
        let header = self.innermost[block as usize];
        let local = self.iteration[block as usize];
        let in_iteration = header != NONE && local != NONE && self.in_loop(header, local);
        if in_iteration {
            join = local;
        }
        // Where the enclosing construct ends before the arms would meet,
        // the arms run until that end: a path that goes further leaves the
        // construct explicitly whichever way it is laid out. The header of
        // the loop is no such end for a join within one iteration: the
        // header comes before the branch in the iteration, and the paths
        // reach it again only by the loop's back edges, after the join.
        if let Some(end) = follow
            && join != NONE
            && join != end
            && (then_ == end
                || else_ == end
                || (!(in_iteration && end == header) && self.post_dominates(join, end)))
        {
            join = end;
        }
        join
    }

    /// Whether the branch that ends `block` is the first test of a
    /// two-test condition `a || b`: one arm goes to the block `shared`,
    /// the other to a block `second` that prints nothing but its own test
    /// and goes either to `shared` too or to `other`. The two edges into
    /// `shared` must carry the same copies, read from values that print
    /// the same at both places, and `shared` must be reached from these
    /// two edges only, so that it is laid out once under both tests.
    fn compound_shape(
        &self,
        block: BlockId,
        then_: BlockId,
        else_: BlockId,
        follow: Option<BlockId>,
    ) -> Option<Compound> {
        if !self.compound_ok || self.compound_overflow {
            return None;
        }
        let function = self.function;
        let leaves = |to: BlockId| {
            self.loops
                .last()
                .is_some_and(|ctx| (ctx.continue_ok && ctx.header == to) || ctx.exit == Some(to))
        };
        for (shared, second) in [(then_, else_), (else_, then_)] {
            let test = &function.blocks[second as usize];
            let Terminator::Branch {
                cond: second_cond,
                then_: second_then,
                else_: second_else,
            } = test.term
            else {
                continue;
            };
            let other = if second_then == shared {
                second_else
            } else if second_else == shared {
                second_then
            } else {
                continue;
            };
            let target = &function.blocks[shared as usize];
            let quiet = test.body.iter().all(|&id| {
                !matches!(
                    self.plan.kind[id as usize],
                    Kind::Var | Kind::Effect | Kind::HiddenSave
                )
            }) && test
                .phis
                .iter()
                .all(|&phi| self.plan.kind[phi as usize] != Kind::Phi);
            let mut preds = target.preds.clone();
            preds.sort_unstable();
            let mut expected = vec![block, second];
            expected.sort_unstable();
            if other == shared
                || other == second
                || second == block
                || shared == block
                || !quiet
                || test.preds.as_slice() != [block]
                || preds != expected
                || self.graph.loops[second as usize].is_some()
                || self.graph.loops[shared as usize].is_some()
                || self.emitted[second as usize]
                || self.emitted[shared as usize]
                || self.reserved[second as usize] != 0
                || self.reserved[shared as usize] != 0
                || self.tail[shared as usize]
                || follow == Some(shared)
                || follow == Some(second)
                || leaves(shared)
                || leaves(second)
                || !self.dominated_child(block, second)
                || !self.dominated_child(block, shared)
                || self.switches.contains_key(&second)
                || self.folded_guard(second).is_some()
                || self.depth + 2 >= MAX_NESTING
            {
                continue;
            }
            // The copies of both edges into `shared` must be the same.
            let same_copies = target.phis.iter().all(|&phi| {
                if self.plan.kind[phi as usize] != Kind::Phi {
                    return true;
                }
                let Op::Phi { inputs, .. } = &function.value(phi).op else {
                    return false;
                };
                let input = |from: BlockId| {
                    inputs
                        .iter()
                        .find(|(pred, _)| *pred == from)
                        .map(|&(_, value)| value)
                };
                match (input(block), input(second)) {
                    (Some(a), Some(b)) => self.same_input(a, b),
                    _ => false,
                }
            });
            if !same_copies {
                continue;
            }
            let join = self.branch_join(block, shared, second, follow);
            if join == shared || join == second {
                continue;
            }
            return Some(Compound {
                shared,
                second,
                other,
                second_cond,
                second_to_shared_when: second_then == shared,
            });
        }
        None
    }

    /// Whether two values copied on two edges print as the same operand
    /// and hold the same value at both places: one value that is not
    /// folded into its reader, or two equal constants.
    fn same_input(&self, a: ValueId, b: ValueId) -> bool {
        let kind = |value: ValueId| self.plan.kind[value as usize];
        if a == b {
            return matches!(
                kind(a),
                Kind::Leaf | Kind::Trivial | Kind::Var | Kind::Bound | Kind::Phi
            );
        }
        let (x, y) = (self.function.value(a), self.function.value(b));
        match (&x.op, &y.op) {
            (Op::Const(p), Op::Const(q)) => {
                x.bits == y.bits
                    && kind(a) == Kind::Leaf
                    && kind(b) == Kind::Leaf
                    && p == q
                    && super::address_constants::moves(self.function, a)
                        == super::address_constants::moves(self.function, b)
            }
            _ => false,
        }
    }

    /// Lay out the two-test condition `compound_shape` found: `if (a || b)
    /// shared else other`, as the tree `if (a) shared else { if (b) shared
    /// else other }` whose two `shared` arms are one laid-out region and
    /// its copy. The text prints them once, under the joined condition;
    /// running the tree runs the copy where the second test leads to it,
    /// which is what the function does there.
    #[allow(clippy::too_many_arguments)]
    fn compound(
        &mut self,
        block: BlockId,
        cond: Cond,
        shape: Compound,
        then_copies: Vec<Node>,
        else_copies: Vec<Node>,
        follow: Option<BlockId>,
        out: &mut Vec<Node>,
    ) -> Result<Flow, EmitError> {
        let Compound {
            shared,
            second,
            other,
            second_cond,
            second_to_shared_when,
        } = shape;
        let then_is_shared = match self.function.blocks[block as usize].term {
            Terminator::Branch { then_, .. } => then_ == shared,
            _ => return Err(EmitError::Internal("a compound test without its branch")),
        };
        let (shared_copies, mut rest) = if then_is_shared {
            (then_copies, else_copies)
        } else {
            (else_copies, then_copies)
        };
        // The paths meet where the first test's do.
        let join = self.branch_join(block, shared, second, follow);
        let end = (join != NONE).then_some(join);
        if let Some(join) = end {
            self.reserve(join);
        }
        self.reserve(shared);
        // The second test, laid out in the first one's other arm.
        self.emitted[second as usize] = true;
        rest.push(Node::Label(second));
        let mut result = self.block_statements(second, &mut rest);
        let mut inner_shared = Vec::new();
        let mut inner_other = Vec::new();
        if result.is_ok() {
            result = (|| {
                let mut reads = Reads::default();
                self.consume(second_cond, &mut reads, &mut rest)?;
                inner_shared = self.edge_copies(second, shared)?;
                inner_other = self.edge_copies(second, other)?;
                self.flush_all(&mut rest);
                Ok(())
            })();
        }
        self.release(shared);
        // The shared region, once.
        let mut region = Vec::new();
        if result.is_ok() {
            self.depth += 1;
            result = match self.transfer(block, shared, end, true, &mut region) {
                Ok(Flow::Inline(next)) => self.nested(next, end, &mut region),
                Ok(Flow::Done) => Ok(()),
                Err(error) => Err(error),
            };
            self.depth -= 1;
        }
        // The other arm of the second test.
        if result.is_ok() {
            self.depth += 1;
            let inline = self.dominated_child(second, other);
            result = match self.transfer(second, other, end, inline, &mut inner_other) {
                Ok(Flow::Inline(next)) => self.nested(next, end, &mut inner_other),
                Ok(Flow::Done) => Ok(()),
                Err(error) => Err(error),
            };
            self.depth -= 1;
        }
        if let Some(join) = end {
            self.release(join);
        }
        result?;
        // The copy of the shared region is bounded: past the bound the
        // tree is discarded and built again without two-test conditions.
        let remaining = MAX_COMPOUND_COPIED_NODES.saturating_sub(self.compound_copied);
        let size = count_nodes_up_to(&region, remaining.saturating_add(1));
        self.budget.spend(u64::from(size))?;
        if size > remaining {
            self.compound_overflow = true;
        } else {
            self.compound_copied += size;
            inner_shared.extend(region.iter().cloned());
        }
        let mut shared_arm = shared_copies;
        shared_arm.extend(region);
        self.stats.ifs += 2;
        let falls = !never_falls_through(&shared_arm) || !never_falls_through(&inner_other);
        rest.push(Node::If {
            block: second,
            cond: Cond {
                value: second_cond,
                negate: !second_to_shared_when,
            },
            then_: inner_shared,
            else_: inner_other,
        });
        out.push(Node::If {
            block,
            cond: Cond {
                value: cond.value,
                negate: !then_is_shared,
            },
            then_: shared_arm,
            else_: rest,
        });
        match end {
            Some(join) if falls => {
                let inline = self.dominated_child(block, join);
                self.transfer(block, join, follow, inline, out)
            }
            _ => Ok(Flow::Done),
        }
    }

    /// Where the paths from `block` meet again, as `finish` takes it for a
    /// branch: within one iteration of the innermost loop where they meet
    /// there, and no further than the end of the enclosing construct.
    fn join_of(&self, block: BlockId, follow: Option<BlockId>) -> u32 {
        let mut join = self.graph.ipdom[block as usize];
        let header = self.innermost[block as usize];
        let local = self.iteration[block as usize];
        let in_iteration = header != NONE && local != NONE && self.in_loop(header, local);
        if in_iteration {
            join = local;
        }
        if let Some(end) = follow
            && join != NONE
            && join != end
            && !(in_iteration && end == header)
            && self.post_dominates(join, end)
        {
            join = end;
        }
        join
    }

    /// The dispatch and the out-of-range destination of a guard that the
    /// switch at its in-range arm can take over as its `default`: the
    /// dispatch prints nothing of its own and the other arm is not where
    /// the innermost loop continues or ends, which only the loop's own
    /// `continue` or `break` reaches.
    fn folded_guard(&self, guard: BlockId) -> Option<(BlockId, BlockId)> {
        let Terminator::Branch { then_, else_, .. } = self.function.blocks[guard as usize].term
        else {
            return None;
        };
        let (dispatch, default) =
            [(then_, else_), (else_, then_)]
                .into_iter()
                .find(|&(dispatch, _)| {
                    self.switches
                        .get(&dispatch)
                        .is_some_and(|switch| switch.guard == guard)
                })?;
        if dispatch == default || self.emitted[dispatch as usize] {
            return None;
        }
        let source = &self.function.blocks[dispatch as usize];
        let quiet = source.phis.is_empty()
            && source.body.iter().all(|&id| {
                matches!(
                    self.plan.kind[id as usize],
                    Kind::Skip | Kind::Leaf | Kind::Trivial | Kind::Mem
                )
            });
        let loop_edge = self.loops.last().is_some_and(|ctx| {
            ctx.exit == Some(default) || (ctx.continue_ok && ctx.header == default)
        });
        (quiet && !loop_edge).then_some((dispatch, default))
    }

    /// Lay out the jump table dispatch that ends `block` as a `switch`.
    ///
    /// Each destination is one `case` listing every selector value that
    /// continues there, in the order of the destinations' addresses. A
    /// case runs until the block where the paths from the dispatch meet,
    /// which follows the switch, and leaves for it by `break`; where the
    /// next case's destination is laid out at the start of that case and
    /// nothing is copied on its edge, the case falls into it instead.
    /// With `guard`, the switch stands for the guard's test too: the guard's
    /// other arm is the `default`, which also takes the selector values
    /// whose entries lead there.
    fn switch_(
        &mut self,
        block: BlockId,
        follow: Option<BlockId>,
        out: &mut Vec<Node>,
        guard: Option<(BlockId, BlockId)>,
    ) -> Result<Flow, EmitError> {
        let Some(switch) = self.switches.get(&block) else {
            return Err(EmitError::Internal("a switch without its dispatch"));
        };
        let sel = switch.sel;
        // With the guard taken over, values that go where the guard sends
        // the others are the default's too.
        let fallback = guard.map(|(_, default)| default);
        let mut groups: Vec<(BlockId, Vec<u64>)> = Vec::new();
        for &(value, target) in &switch.cases {
            if fallback == Some(target) {
                continue;
            }
            match groups.iter_mut().find(|(known, _)| *known == target) {
                Some((_, values)) => values.push(value),
                None => groups.push((target, vec![value])),
            }
        }
        groups.sort_by_key(|&(target, _)| (self.function.blocks[target as usize].start, target));
        // The paths meet where the guard's do, when the switch stands for it.
        let from = guard.map_or(block, |(guard, _)| guard);
        if let Some((guard, _)) = guard {
            let Terminator::Branch { cond, .. } = self.function.blocks[guard as usize].term else {
                return Err(EmitError::Internal("a guard without its test"));
            };
            // The test is the switch's choice of the default: not printed.
            let mut unused = Reads::default();
            let mut dropped = Vec::new();
            self.consume(cond, &mut unused, &mut dropped)?;
            if printable(&dropped) {
                out.extend(dropped);
            }
            self.flush_all(out);
            self.emitted[block as usize] = true;
            out.push(Node::Label(block));
            self.block_statements(block, out)?;
        }
        let mut reads = Reads::default();
        self.consume(sel, &mut reads, out)?;
        let mut copies = Vec::with_capacity(groups.len());
        for &(target, _) in &groups {
            copies.push(self.edge_copies(block, target)?);
        }
        let default_copies = match guard {
            Some((guard, default)) => Some(self.edge_copies(guard, default)?),
            None => None,
        };
        self.flush_all(out);
        let mut join = self.join_of(from, follow);
        if join == block {
            // The guard's other arm only leaves: the paths of the guard meet
            // nowhere before the dispatch, whose own paths meet further on.
            join = self.join_of(block, follow);
        }
        let exit = (join != NONE).then_some(join);
        let enclosing = self.loops.last().copied();
        self.loops.push(LoopCtx {
            header: enclosing.map_or(NONE, |ctx| ctx.header),
            exit,
            continue_ok: enclosing.is_some_and(|ctx| ctx.continue_ok),
            stubs: false,
        });
        if let Some(join) = exit {
            self.reserve(join);
        }
        for &(target, _) in &groups {
            self.reserve(target);
        }
        if let Some(default) = fallback {
            self.reserve(default);
        }
        let mut cases = Vec::with_capacity(groups.len());
        let mut result = Ok(());
        for (index, ((target, values), arm)) in groups.iter().zip(copies).enumerate() {
            self.release(*target);
            if result.is_err() {
                continue;
            }
            // The next case's destination, when this case may fall into it.
            let next = groups
                .get(index + 1)
                .map(|&(next, _)| next)
                .filter(|&next| {
                    exit != Some(next)
                        && self.reserved[next as usize] == 1
                        && !self.emitted[next as usize]
                        && self.dominated_child(block, next)
                        && self.depth < MAX_NESTING
                        && self.function.blocks[next as usize]
                            .phis
                            .iter()
                            .all(|&phi| self.plan.kind[phi as usize] != Kind::Phi)
                });
            let end = next.or(exit);
            let mut body = arm;
            let inline = self.dominated_child(block, *target);
            result = match self.transfer(block, *target, end, inline, &mut body) {
                Ok(Flow::Inline(start)) => self.nested(start, end, &mut body),
                Ok(Flow::Done) => Ok(()),
                Err(error) => Err(error),
            };
            if next.is_none() && exit.is_some() && !never_falls_through(&body) {
                self.stats.breaks += 1;
                body.push(Node::Break { block });
            }
            cases.push(SwitchCase {
                values: values.clone(),
                target: *target,
                body,
            });
        }
        // The guard's other arm, last: falling off its end leaves the switch.
        let default = match (guard, default_copies) {
            (Some((guard, default)), Some(arm)) => {
                self.release(default);
                let mut body = arm;
                if result.is_ok() {
                    let inline = self.dominated_child(guard, default);
                    result = match self.transfer(guard, default, exit, inline, &mut body) {
                        Ok(Flow::Inline(start)) => self.nested(start, exit, &mut body),
                        Ok(Flow::Done) => Ok(()),
                        Err(error) => Err(error),
                    };
                }
                // A default that prints nothing ends with `break`, which
                // leaves the switch as falling off its end would: C labels
                // a statement, and `default:` right before `}` labels none
                // (C11 6.8.1).
                if !printable(&body) {
                    self.stats.breaks += 1;
                    body.push(Node::Break { block });
                }
                Some(body)
            }
            _ => None,
        };
        self.loops.pop();
        if let Some(join) = exit {
            self.release(join);
        }
        result?;
        self.stats.switches += 1;
        out.push(Node::Switch {
            block,
            sel,
            cases,
            default,
        });
        match exit {
            None => Ok(Flow::Done),
            Some(join) => {
                let inline = self.dominated_child(from, join);
                self.transfer(from, join, follow, inline, out)
            }
        }
    }

    /// Lay out, at the end of the body of the loop headed by `header`,
    /// the blocks of the loop that only jumps reach and that the body did
    /// not lay out, lowest first: as everywhere else such a block follows
    /// a `continue` and is reached by its `goto`s, but inside the loop its
    /// own way back to the header is a `continue`, not a jump into the
    /// loop from after it. Only blocks whose innermost loop this is and
    /// that no block outside the loop reaches are laid out here, and they
    /// are not copied. A path from them that leaves or continues the loop
    /// is copied in place of a jump only when it is one short block
    /// (`MAX_STRAY_COPY_COST`): outside the loop such a path was a jump.
    /// A loop whose `continue` would not reach the header (one tested at
    /// its latch) keeps them where they were.
    fn strays(&mut self, header: BlockId, body: &mut Vec<Node>) -> Result<(), EmitError> {
        let graph = self.graph;
        let Some(info) = graph.loops[header as usize].as_ref() else {
            return Ok(());
        };
        if self.depth >= MAX_NESTING
            || !self
                .loops
                .last()
                .is_some_and(|ctx| ctx.header == header && ctx.continue_ok)
        {
            return Ok(());
        }
        loop {
            let mut progressed = false;
            for &block in &info.members {
                let slot = block as usize;
                if self.emitted[slot]
                    || self.reserved[slot] != 0
                    || graph.dom.idom[slot] == NONE
                    || self.innermost[slot] != header
                    || ((self.tail[slot] || self.copied[slot]) && !self.label_used[slot])
                    || !self.function.blocks[slot]
                        .preds
                        .iter()
                        .all(|&pred| info.contains(pred))
                {
                    continue;
                }
                if !never_falls_through(body) {
                    self.stats.continues += 1;
                    body.push(Node::Continue { block: header });
                }
                self.label_used[slot] = true;
                let outer = self.stray_copy_limit.replace(MAX_STRAY_COPY_COST);
                let result = self.nested(block, None, body);
                self.stray_copy_limit = outer;
                result?;
                progressed = true;
            }
            if !progressed {
                return Ok(());
            }
        }
    }

    fn in_loop(&self, header: BlockId, block: BlockId) -> bool {
        self.graph.loops[header as usize]
            .as_ref()
            .is_some_and(|info| info.contains(block))
    }

    /// Lay out the region at `to`, which leaves the innermost loop, up to
    /// `exit`, where the loop's exits meet; then leave the loop.
    fn stub(
        &mut self,
        to: BlockId,
        exit: Option<BlockId>,
        out: &mut Vec<Node>,
    ) -> Result<(), EmitError> {
        let start = out.len();
        self.nested(to, exit, out)?;
        // An `if` whose arms both leave ends the region too: a `break`
        // after it would never run.
        if !never_falls_through(&out[start..]) {
            self.stats.breaks += 1;
            out.push(Node::Break { block: to });
        }
        Ok(())
    }

    /// Where the loop's exits meet, when it leaves for more than one block
    /// that does not only leave the function: the first block outside the
    /// loop on the header's post-dominator chain, if it post-dominates
    /// every exit. `None` when the loop has fewer such exits or they never
    /// meet.
    fn exits_meet(&self, header: BlockId, info: &LoopInfo) -> Option<BlockId> {
        let mut targets: Vec<BlockId> = info
            .members
            .iter()
            .flat_map(|&member| self.function.blocks[member as usize].succs.iter().copied())
            .filter(|&target| !info.contains(target) && !self.leaving[target as usize])
            .collect();
        targets.sort_unstable();
        targets.dedup();
        if targets.len() < 2 {
            return None;
        }
        let up = |block: BlockId| self.graph.ipdom[block as usize];
        let mut meet = up(header);
        let mut steps = 0;
        while meet != NONE && info.contains(meet) && steps < MAX_POST_DOMINATOR_WALK {
            meet = up(meet);
            steps += 1;
        }
        if meet == NONE || info.contains(meet) {
            return None;
        }
        let reaches = |target: BlockId| {
            let mut node = target;
            for _ in 0..MAX_POST_DOMINATOR_WALK {
                if node == meet {
                    return true;
                }
                node = up(node);
                if node == NONE {
                    return false;
                }
            }
            false
        };
        targets
            .iter()
            .all(|&target| reaches(target))
            .then_some(meet)
    }

    /// Leave the loop from `from` for `to`, whose edge copies are in
    /// `out`: `break` when `to` is where the loop's exits meet, otherwise
    /// the region at `to` and then `break`, or a jump.
    fn leave_loop(
        &mut self,
        from: BlockId,
        to: BlockId,
        exit: BlockId,
        out: &mut Vec<Node>,
    ) -> Result<(), EmitError> {
        if to == exit {
            self.stats.breaks += 1;
            out.push(Node::Break { block: from });
            return Ok(());
        }
        let inline = self.dominated_child(from, to);
        if let Flow::Inline(next) = self.transfer(from, to, None, inline, out)? {
            if self.leaving[next as usize] {
                // Every path from it leaves the function: it ends here.
                self.nested(next, None, out)?;
            } else {
                // Only reached when the region cannot be laid out as a stub.
                self.goto(from, next, out)?;
            }
        }
        Ok(())
    }

    /// Where a loop tested at its head or latch should `break` to instead
    /// of the block its test leaves for, `tested`: when that block only
    /// leaves the function and the loop also leaves for a block that goes
    /// on, the test's arm is laid out where the test leaves and the loop
    /// breaks to the other block, which a `goto` would otherwise reach.
    fn continuing_exit(&self, info: &LoopInfo, tested: BlockId) -> Option<BlockId> {
        if !self.leaving[tested as usize] {
            return None;
        }
        self.loop_exit(info)
            .filter(|&exit| exit != tested && !self.leaving[exit as usize])
    }

    /// The block most edges leaving the loop go to.
    fn loop_exit(&self, info: &LoopInfo) -> Option<BlockId> {
        let mut targets: Vec<BlockId> = info
            .members
            .iter()
            .flat_map(|&member| self.function.blocks[member as usize].succs.iter().copied())
            .filter(|&target| !info.contains(target) && !self.tail[target as usize])
            .collect();
        targets.sort_unstable();
        let mut best: Option<(usize, BlockId)> = None;
        let mut index = 0;
        while index < targets.len() {
            let target = targets[index];
            let run = targets[index..]
                .iter()
                .take_while(|&&other| other == target)
                .count();
            if best.is_none_or(|(count, _)| run > count) {
                best = Some((run, target));
            }
            index += run;
        }
        best.map(|(_, target)| target)
    }

    fn after_loop(
        &mut self,
        header: BlockId,
        exit: Option<BlockId>,
        follow: Option<BlockId>,
        out: &mut Vec<Node>,
    ) -> Result<Flow, EmitError> {
        match exit {
            None => Ok(Flow::Done),
            Some(exit) => {
                let inline = self.graph.dom.dominates(header, exit);
                self.transfer(header, exit, follow, inline, out)
            }
        }
    }

    /// Whether the copies of a loop's back edge may run before the test
    /// at its latch: the test reads no variable they write, and no value
    /// of such a variable is read outside the loop (other than by the
    /// header's joins on entering it), so the overwritten value is never
    /// needed once the test leaves the loop.
    fn back_copies_sink(
        &mut self,
        copies: &[Node],
        cond_vars: &[VarIx],
        header: BlockId,
        info: &LoopInfo,
    ) -> Result<bool, EmitError> {
        let mut written: Vec<VarIx> = Vec::new();
        for node in copies {
            match node {
                Node::Stmt(Stmt::Copy { var, .. }) => written.push(*var),
                Node::Stmt(Stmt::Move { dst, .. }) => written.push(*dst),
                _ => return Ok(false),
            }
        }
        if written.iter().any(|var| cond_vars.contains(var)) {
            return Ok(false);
        }
        let function = self.function;
        let (calls, switches) = (self.calls, self.switches);
        let var_of = &self.plan.var_of;
        let mut shown = Vec::new();
        let reads_written = |id: ValueId| {
            let var = var_of[id as usize];
            var != NONE && written.contains(&var)
        };
        for (index, block) in function.blocks.iter().enumerate() {
            let index = index as BlockId;
            if info.contains(index) {
                continue;
            }
            self.budget.spend(1 + block.body.len() as u64)?;
            let mut read = false;
            for &id in &block.body {
                function.value(id).op.for_each_operand(|operand| {
                    read |= reads_written(operand);
                });
                if matches!(function.value(id).op, Op::Call(_)) {
                    printed_operands(function, calls, id, &mut shown);
                    read |= shown.iter().any(|&operand| reads_written(operand));
                }
            }
            block
                .term
                .for_each_operand(|operand| read |= reads_written(operand));
            shown_at_end(function, calls, switches, index, &mut shown);
            read |= shown.iter().any(|&operand| reads_written(operand));
            // A join reads its input at the end of the edge's source.
            for &next in &block.succs {
                if next == header {
                    continue;
                }
                for &phi in &function.blocks[next as usize].phis {
                    if let Op::Phi { inputs, .. } = &function.value(phi).op {
                        read |= inputs
                            .iter()
                            .any(|&(pred, input)| pred == index && reads_written(input));
                    }
                }
            }
            if read {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Lay out the natural loop headed by `header`.
    fn loop_(
        &mut self,
        header: BlockId,
        follow: Option<BlockId>,
        out: &mut Vec<Node>,
    ) -> Result<Flow, EmitError> {
        let function = self.function;
        let graph = self.graph;
        let Some(info) = graph.loops[header as usize].as_ref() else {
            return Err(EmitError::Internal("a loop header without a loop"));
        };
        self.emitted[header as usize] = true;
        self.stats.loops += 1;
        let mut head = vec![Node::Label(header)];
        self.block_statements(header, &mut head)?;

        // A single latch that ends in the loop's own test makes a
        // `do`/`while`.
        let tested_at_latch = match info.latches.as_slice() {
            &[latch] => matches!(
                &function.blocks[latch as usize].term,
                Terminator::Branch { then_, else_, .. }
                    if then_ != else_
                        && ((*then_ == header && !info.contains(*else_))
                            || (*else_ == header && !info.contains(*then_)))
            ),
            _ => false,
        };

        // A header that tests the loop condition before anything else. A
        // header with statements of its own is laid out this way only when
        // the loop is not tested at its latch.
        if let Terminator::Branch { cond, then_, else_ } = &function.blocks[header as usize].term
            && then_ != else_
            && info.contains(*then_) != info.contains(*else_)
            && (!tested_at_latch || !printable(&head))
        {
            let (inside, outside, exit_when_true) = if info.contains(*then_) {
                (*then_, *else_, false)
            } else {
                (*else_, *then_, true)
            };
            let mut reads = Reads::default();
            self.consume(*cond, &mut reads, &mut head)?;
            let inside_copies = self.edge_copies(header, inside)?;
            let outside_copies = self.edge_copies(header, outside)?;
            self.flush_all(&mut head);
            let meet = self.exits_meet(header, info);
            let exit = meet
                .or_else(|| self.continuing_exit(info, outside))
                .unwrap_or(outside);
            let pure = !printable(&head)
                && inside_copies.is_empty()
                && outside_copies.is_empty()
                && inside != header
                && exit == outside;
            self.loops.push(LoopCtx {
                header,
                exit: Some(exit),
                continue_ok: true,
                stubs: meet.is_some(),
            });
            self.reserve(exit);
            let inline = self.dominated_child(header, inside);
            if pure {
                let mut body = Vec::new();
                if let Flow::Inline(next) =
                    self.transfer(header, inside, Some(header), inline, &mut body)?
                {
                    self.nested(next, Some(header), &mut body)?;
                }
                self.strays(header, &mut body)?;
                out.push(Node::While {
                    header,
                    prelude: head,
                    cond: Cond {
                        value: *cond,
                        negate: exit_when_true,
                    },
                    body,
                });
            } else {
                let mut body = head;
                let mut leave = outside_copies;
                self.leave_loop(header, outside, exit, &mut leave)?;
                self.stats.ifs += 1;
                body.push(Node::If {
                    block: header,
                    cond: Cond {
                        value: *cond,
                        negate: !exit_when_true,
                    },
                    then_: leave,
                    else_: Vec::new(),
                });
                body.extend(inside_copies);
                if let Flow::Inline(next) =
                    self.transfer(header, inside, Some(header), inline, &mut body)?
                {
                    self.nested(next, Some(header), &mut body)?;
                }
                self.strays(header, &mut body)?;
                out.push(Node::Loop { header, body });
            }
            self.loops.pop();
            self.release(exit);
            return self.after_loop(header, Some(exit), follow, out);
        }

        // A single latch that tests the loop condition after everything
        // else.
        if let &[latch] = info.latches.as_slice()
            && let Terminator::Branch { cond, then_, else_ } = &function.blocks[latch as usize].term
            && then_ != else_
            && ((*then_ == header && !info.contains(*else_))
                || (*else_ == header && !info.contains(*then_)))
        {
            let (latch_exit, continue_when_true) = if *then_ == header {
                (*else_, true)
            } else {
                (*then_, false)
            };
            let meet = self.exits_meet(header, info);
            let exit = meet
                .or_else(|| self.continuing_exit(info, latch_exit))
                .unwrap_or(latch_exit);
            self.loops.push(LoopCtx {
                header,
                exit: Some(exit),
                continue_ok: false,
                stubs: meet.is_some(),
            });
            self.reserve(exit);
            let mut body = head;
            if latch != header {
                self.reserve(latch);
                if let Flow::Inline(next) = self.finish(header, Some(latch), &mut body)? {
                    self.nested(next, Some(latch), &mut body)?;
                }
                self.release(latch);
                if self.emitted[latch as usize] {
                    return Err(EmitError::Internal("a loop latch was laid out early"));
                }
                self.emitted[latch as usize] = true;
                body.push(Node::Label(latch));
                self.block_statements(latch, &mut body)?;
            }
            let mut reads = Reads::default();
            self.consume(*cond, &mut reads, &mut body)?;
            let back_copies = self.edge_copies(latch, header)?;
            let exit_copies = self.edge_copies(latch, latch_exit)?;
            self.flush_all(&mut body);
            // Copies on the back edge run before the test instead when
            // the test reads nothing they write and nothing after the loop
            // reads what they overwrite: `do { ...; p = q; } while (c)`.
            let sunk = self.loop_forms
                && !back_copies.is_empty()
                && exit_copies.is_empty()
                && latch_exit == exit
                && self.back_copies_sink(&back_copies, &reads.vars, header, info)?;
            if (back_copies.is_empty() || sunk) && exit_copies.is_empty() && latch_exit == exit {
                body.extend(back_copies);
                out.push(Node::DoWhile {
                    latch,
                    body,
                    cond: Cond {
                        value: *cond,
                        negate: !continue_when_true,
                    },
                });
            } else {
                let mut leave = exit_copies;
                self.leave_loop(latch, latch_exit, exit, &mut leave)?;
                self.stats.ifs += 1;
                body.push(Node::If {
                    block: latch,
                    cond: Cond {
                        value: *cond,
                        negate: continue_when_true,
                    },
                    then_: leave,
                    else_: Vec::new(),
                });
                body.extend(back_copies);
                out.push(Node::Loop { header, body });
            }
            self.loops.pop();
            self.release(exit);
            return self.after_loop(header, Some(exit), follow, out);
        }

        // Any other loop: the body runs until a `break`.
        let meet = self.exits_meet(header, info);
        let exit = meet.or_else(|| self.loop_exit(info));
        self.loops.push(LoopCtx {
            header,
            exit,
            continue_ok: true,
            stubs: meet.is_some(),
        });
        if let Some(exit) = exit {
            self.reserve(exit);
        }
        let mut body = head;
        if let Flow::Inline(next) = self.finish(header, Some(header), &mut body)? {
            self.nested(next, Some(header), &mut body)?;
        }
        self.strays(header, &mut body)?;
        out.push(Node::Loop { header, body });
        self.loops.pop();
        if let Some(exit) = exit {
            self.release(exit);
        }
        self.after_loop(header, exit, follow, out)
    }
}

/// Most lines a region copied from a block moved into its loop
/// (`Builder::strays`) may print: one block of at most two statements
/// before its `continue`, or of one statement and the test that chooses
/// between `continue` and leaving.
const MAX_STRAY_COPY_COST: u32 = 4;
/// Most lines all such copies may add to one function.
const MAX_STRAY_COPIED_COST: u32 = 10;
/// Most statements a copied tail may print, its control lines included.
const MAX_TAIL_COST: u32 = 8;
/// Most lines a copied tail may print when it is not where the arms of a
/// branch meet and every block after it is a tail too: such a tail is
/// reached from places that share no `if`, so one copy at each of them is
/// the only alternative to a `goto`.
const MAX_SHARED_TAIL_COST: u32 = 40;
/// Most tree nodes the shared regions of two-test conditions may copy in
/// one function, nested copies included.
const MAX_COMPOUND_COPIED_NODES: u32 = 2_048;
/// Most lines a copied region may print along all of its paths. A region
/// is only copied where a `goto` would otherwise stand.
const MAX_REGION_COST: u32 = 64;
/// The same bound under the readability layer.
/// Measured on the gate's samples: 100 keeps most of the gotos 160 removes
/// for a quarter of the extra lines.
const READABLE_REGION_COST: u32 = 100;

/// Blocks the copies of one region may lay out along a single path
/// (`copy_region`). A copyable region prints at most `READABLE_REGION_COST`
/// lines, so a path this long only comes from a copy that does not end;
/// the bound also keeps the copy's recursion far from the stack's end.
const MAX_COPY_PATH: usize = 1024;

/// Whether a terminator ends the function: see `Builder::exits_at`.
fn ends_function(term: &Terminator, readable: bool) -> bool {
    match term {
        Terminator::Return { .. } | Terminator::TailCall { .. } | Terminator::NoReturn => true,
        Terminator::Unrecovered { targets, .. } => readable && targets.is_empty(),
        _ => false,
    }
}
/// Steps up the post-dominator chain when deciding where arms meet.
const MAX_POST_DOMINATOR_WALK: usize = 256;
/// Most statements a copied block that jumps on may print.
const MAX_PASSING_COST: u32 = 3;
/// Copied blocks laid out one after another in place of one `goto`.
const MAX_PASSING_COPIES: u32 = 4;
/// Blocks walked to check that the arms of a branch in a copied region
/// meet again before the region ends (`region_join`).
const MAX_JOIN_WALK: usize = 256;

/// The successor of each block that ends in a jump, is not a loop header,
/// and prints at most `MAX_PASSING_COST` statements with the copies of
/// its edge.
fn passing_blocks(function: &Function, plan: &Plan, graph: &Graph) -> Vec<Option<BlockId>> {
    function
        .blocks
        .iter()
        .enumerate()
        .map(|(index, block)| {
            let next = match block.term {
                Terminator::Jump(next) => next,
                Terminator::Branch { then_, else_, .. } if then_ == else_ => then_,
                _ => return None,
            };
            if index == 0 || next as usize == index || graph.loops[index].is_some() {
                return None;
            }
            let statements = block
                .body
                .iter()
                .filter(|&&id| matches!(plan.kind[id as usize], Kind::Var | Kind::Effect))
                .count()
                + function.blocks[next as usize]
                    .phis
                    .iter()
                    .filter(|&&phi| plan.kind[phi as usize] == Kind::Phi)
                    .count();
            (statements as u32 <= MAX_PASSING_COST).then_some(next)
        })
        .collect()
}

/// The blocks that start a short tail, and the blocks that only leave.
///
/// From a block that only leaves, every path leaves the function by a
/// return, a tail call or a trap without passing a block twice. A tail
/// only leaves and all of its paths together print at most
/// `MAX_TAIL_COST` lines: it is copied wherever it is reached from more
/// than one place. A block that only leaves but is longer counts as
/// leaving when it has one predecessor and dominates every block after it
/// that does not count as leaving: it is then nested where it is reached.
/// A longer one reached from several places is where those places meet,
/// and stays a join, and so does a tail where the two arms of one branch
/// meet (`joins` are the plain post-dominators), unless it is only the
/// return of a value the arms set. The entry is neither. A tail that no
/// branch's arms meet at, and all of whose successors are tails, may be
/// as long as `MAX_SHARED_TAIL_COST`: a chain of joins that ends in
/// returns stays a nest of `if`s around them. With `extended`, the arms
/// of a branch also meet at its post-dominator when they branch again
/// before it; `fired` is set when that keeps a tail where it would
/// otherwise be copied. A block marked in `unshared` is no tail: it is
/// laid out once where its paths meet.
#[allow(clippy::too_many_arguments)]
fn tails(
    function: &Function,
    plan: &Plan,
    graph: &Graph,
    joins: &[u32],
    readable: bool,
    extended: bool,
    unshared: &[bool],
    fired: &mut bool,
    budget: &mut Budget,
) -> Result<(Vec<bool>, Vec<bool>), LimitHit> {
    const INFINITE: u32 = u32::MAX;
    let count = function.blocks.len();
    // A block where the arms of some branch meet: a longer tail there
    // stays where they meet, so that the branch is an `if` around it.
    let mut branch_join = vec![false; count];
    for (index, block) in function.blocks.iter().enumerate() {
        if let Terminator::Branch { then_, else_, .. } = block.term
            && then_ != else_
            && let Some(&join) = joins.get(index)
            && join != NONE
        {
            branch_join[join as usize] = true;
        }
    }
    // The most each block may cost and still be a tail: the longer bound
    // only for a block that is no such meeting point and whose successors
    // are tails themselves.
    let mut limit = vec![MAX_TAIL_COST; count];
    let max_tail = MAX_SHARED_TAIL_COST;
    let mut cost = vec![INFINITE; count];
    let mut done = vec![false; count];
    let mut leaving = vec![false; count];
    let mut lowest = vec![NONE; count];
    // Successors come before their predecessors in post order, except
    // across a back edge, whose target is not done yet.
    for &block in graph.dom.rpo.iter().rev() {
        let slot = block as usize;
        let source = &function.blocks[slot];
        done[slot] = true;
        let mut total: u32 = 1;
        for &id in &source.body {
            budget.spend(1)?;
            if matches!(plan.kind[id as usize], Kind::Var | Kind::Effect) {
                total += 1;
            }
        }
        let leaves = match &source.term {
            term if ends_function(term, readable) => true,
            Terminator::Jump(_) => false,
            Terminator::Branch { then_, else_, .. } => {
                if then_ != else_ {
                    total += 1;
                }
                false
            }
            _ => continue,
        };
        if leaves != source.succs.is_empty() {
            continue;
        }
        let mut finite = true;
        for &successor in &source.succs {
            let target = successor as usize;
            if !done[target] || cost[target] == INFINITE {
                finite = false;
            }
            if !finite {
                continue;
            }
            // The copies of the edge's joins.
            for &phi in &function.blocks[target].phis {
                if plan.kind[phi as usize] == Kind::Phi {
                    total = total.saturating_add(1);
                }
            }
            total = total.saturating_add(cost[target]);
        }
        // An "only leaves" cost: finite whether or not it is short.
        if finite {
            if !branch_join[slot]
                && source
                    .succs
                    .iter()
                    .all(|&next| cost[next as usize] <= limit[next as usize])
            {
                limit[slot] = max_tail;
            }
            cost[slot] = if total <= max_tail {
                total
            } else {
                max_tail + 1
            };
        }
        if unshared.get(slot).copied().unwrap_or(false) {
            limit[slot] = 0;
        }
        // The lowest block that dominates this one and every block after
        // it that does not count as leaving.
        let mut top = block;
        if finite {
            for &successor in &source.succs {
                if leaving[successor as usize] {
                    continue;
                }
                top = common_dominator(&graph.dom, top, lowest[successor as usize], budget)?;
            }
        }
        lowest[slot] = top;
        // A tail where the two arms of one branch meet is left where they
        // meet, unless it is no more than a return of a value the arms set.
        let head = graph.dom.idom[slot];
        let joined = source
            .phis
            .iter()
            .any(|&phi| plan.kind[phi as usize] == Kind::Phi);
        // The arms of the branch that dominates the block meet here: its
        // two predecessors are the arms, or (`extended`) every path from
        // the branch reaches it, whatever branches the arms hold
        // themselves.
        let meets = joins.get(head as usize) == Some(&block);
        let plain = meets
            && source.preds.len() == 2
            && source
                .preds
                .iter()
                .all(|&pred| pred == head || graph.dom.idom[pred as usize] == head);
        let diamond = if extended {
            meets && source.preds.len() >= 2
        } else {
            plain
        };
        let shares = |diamond: bool| total <= limit[slot] && ((total <= 1 && joined) || !diamond);
        if diamond != plain
            && block != 0
            && finite
            && source.preds.len() != 1
            && shares(diamond) != shares(plain)
        {
            *fired = true;
        }
        leaving[slot] = block != 0
            && finite
            && if source.preds.len() == 1 {
                top == block
            } else {
                shares(diamond)
            };
    }
    let tail: Vec<bool> = (0..count)
        .map(|block| block != 0 && cost[block] <= limit[block])
        .collect();
    Ok((tail, leaving))
}

/// The nearest common dominator of two reachable blocks.
fn common_dominator(
    dom: &DomTree,
    mut a: u32,
    mut b: u32,
    budget: &mut Budget,
) -> Result<u32, LimitHit> {
    while a != b {
        budget.spend(1)?;
        if dom.rpo_index[a as usize] > dom.rpo_index[b as usize] {
            a = dom.idom[a as usize];
        } else {
            b = dom.idom[b as usize];
        }
    }
    Ok(a)
}

/// Whether a node list does nothing: only block starts and memory joins,
/// with control falling through to whatever follows it.
fn passes_through(nodes: &[Node]) -> bool {
    nodes
        .iter()
        .all(|node| matches!(node, Node::Label(_) | Node::Stmt(Stmt::MemJoin { .. })))
}

/// Whether control never runs past the end of a node list: its last node
/// leaves by a jump or an exit, or is an `if` neither of whose arms falls
/// through, or is a `while (true)` loop without a `break` of its own. A
/// trailing label may still be jumped to, so it falls through.
pub(super) fn never_falls_through(nodes: &[Node]) -> bool {
    let last = nodes
        .iter()
        .rev()
        .find(|node| !matches!(node, Node::Stmt(Stmt::MemJoin { .. })));
    match last {
        Some(
            Node::Exit { .. } | Node::Break { .. } | Node::Continue { .. } | Node::Goto { .. },
        ) => true,
        Some(Node::If { then_, else_, .. }) => {
            never_falls_through(then_) && never_falls_through(else_)
        }
        Some(Node::Loop { body, .. }) => !breaks_out(body),
        Some(Node::Once { body }) => never_falls_through(body) && !breaks_out(body),
        _ => false,
    }
}

/// Whether a `while (true)` body holds a `break` of its own loop: one not
/// inside a loop nested in it.
fn breaks_out(nodes: &[Node]) -> bool {
    nodes.iter().any(|node| match node {
        Node::Break { .. } => true,
        Node::If { then_, else_, .. } => breaks_out(then_) || breaks_out(else_),
        _ => false,
    })
}

/// Whether a node list prints anything.
pub fn printable(nodes: &[Node]) -> bool {
    nodes.iter().any(|node| {
        !matches!(
            node,
            Node::Label(_) | Node::Stmt(Stmt::MemJoin { .. } | Stmt::HiddenSave { .. })
        )
    })
}

/// Post-dominators within one iteration of each natural loop, for the
/// blocks whose innermost loop it is.
///
/// The graph of a loop holds its members only. An edge back to the loop's
/// header, an edge out of the loop and an edge into a block that only
/// leaves the function are left out, and a block all of whose edges are
/// left out leads to the virtual exit. A loop nested inside keeps its own
/// back edges, so it is one more cycle of the iteration. Where the
/// remaining paths of a branch meet is then where the branch's arms meet
/// inside the loop body: an arm that leaves by `break`, `continue` or a
/// return need not reach the meeting point, which only orders the layout.
///
/// A block whose paths all end the iteration before meeting keeps the
/// post-dominator it had: `NONE` here would only lose information.
fn loop_post_dominators(
    function: &Function,
    graph: &Graph,
    leaving: &[bool],
    innermost: &[u32],
    iteration: &mut [u32],
    budget: &mut Budget,
) -> Result<(), LimitHit> {
    for (header, info) in graph.loops.iter().enumerate() {
        let Some(info) = info else {
            continue;
        };
        let header = header as u32;
        // Only the blocks whose innermost loop this is take the result.
        if !info
            .members
            .iter()
            .any(|&member| innermost[member as usize] == header && member != header)
        {
            continue;
        }
        let count = info.members.len();
        let exit = count as u32;
        let local = |block: u32| info.members.binary_search(&block).ok().map(|i| i as u32);
        let mut reversed_succs: Vec<Vec<u32>> = vec![Vec::new(); count + 1];
        let mut reversed_preds: Vec<Vec<u32>> = vec![Vec::new(); count + 1];
        for (index, &member) in info.members.iter().enumerate() {
            let mut kept = 0;
            for &target in &function.blocks[member as usize].succs {
                budget.spend(1)?;
                if target == header || leaving.get(target as usize).copied().unwrap_or(false) {
                    continue;
                }
                if let Some(slot) = local(target) {
                    kept += 1;
                    reversed_succs[slot as usize].push(index as u32);
                    reversed_preds[index].push(slot);
                }
            }
            if kept == 0 {
                reversed_succs[count].push(index as u32);
                reversed_preds[index].push(exit);
            }
        }
        let post = dom::dominators(&reversed_succs, &reversed_preds, exit, budget)?;
        for (index, &member) in info.members.iter().enumerate() {
            if innermost[member as usize] != header {
                continue;
            }
            match post.idom[index] {
                parent if parent == exit || parent == NONE => {}
                parent => iteration[member as usize] = info.members[parent as usize],
            }
        }
    }
    Ok(())
}

/// Build the statement tree of a simplified function. `convention` is the
/// convention of the image, under which saves of preserved registers are
/// recognised; without one every store is printed.
pub fn build(
    function: &Function,
    calls: &CallTable,
    convention: Option<CallConvention>,
    switches: &Switches,
    budget: Budget,
) -> Result<Tree, EmitError> {
    build_for(function, calls, convention, switches, budget, false)
}

/// As `build`; `readable` is the readability layer of the profile
/// (`PassSet::READABLE`): blocks from which no path reaches the end of the
/// function without passing a block twice, other than the natural loops
/// `sealed` covers, are joined to the virtual exit before post-dominators
/// are taken, so that the arms of a branch in front of such a cycle still
/// meet where they do.
pub fn build_for(
    function: &Function,
    calls: &CallTable,
    convention: Option<CallConvention>,
    switches: &Switches,
    budget: Budget,
    readable: bool,
) -> Result<Tree, EmitError> {
    build_structured(
        function, calls, convention, switches, budget, readable, false,
    )
}

/// As `build_for`; `structured` is the readable-structure layer
/// (`PassSet::READABLE_STRUCTURE`, `structure_merge`), which only a
/// readable profile has: the arms of a copied tail meet again where they
/// do, and a tail several places would print again is printed once and
/// jumped to.
pub fn build_structured(
    function: &Function,
    calls: &CallTable,
    convention: Option<CallConvention>,
    switches: &Switches,
    budget: Budget,
    readable: bool,
    structured: bool,
) -> Result<Tree, EmitError> {
    build_declared(
        function,
        calls,
        convention,
        switches,
        budget,
        readable,
        structured,
        false,
        Riders::None,
    )
}

/// As `build_structured`; `declared` is the readable-declarations layer
/// (`PassSet::READABLE_DECLARATIONS`): a load read again at its readers
/// (`condense_loads`) may be read past plain stores that provably miss it.
/// `riders` are the assignments the layout may count on in a test.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_declared(
    function: &Function,
    calls: &CallTable,
    convention: Option<CallConvention>,
    switches: &Switches,
    budget: Budget,
    readable: bool,
    structured: bool,
    declared: bool,
    riders: Riders,
) -> Result<Tree, EmitError> {
    let structured = structured && readable;
    let riders = std::rc::Rc::new(riders);
    if !readable {
        return build_inner(
            function, calls, convention, switches, budget, false, false, false, declared, &riders,
        );
    }
    if structured {
        // The layer's tree is checked like any other; should it meet a
        // layout the builder rejects, the tree is made as before it.
        match build_inner(
            function,
            calls,
            convention,
            switches,
            budget.clone(),
            true,
            true,
            true,
            declared,
            &riders,
        ) {
            Err(EmitError::Internal(_)) => {}
            result => return result,
        }
    }
    // A cycle with two entries laid out as a loop can meet a layout the
    // builder rejects (an internal error, never wrong text); the layout is
    // then made again without such loops, and failing that without the
    // readability layer, before the flat listing would be printed.
    match build_inner(
        function,
        calls,
        convention,
        switches,
        budget.clone(),
        true,
        true,
        false,
        declared,
        &riders,
    ) {
        Err(EmitError::Internal(_)) => {}
        result => return result,
    }
    match build_inner(
        function,
        calls,
        convention,
        switches,
        budget.clone(),
        true,
        false,
        false,
        declared,
        &riders,
    ) {
        Err(EmitError::Internal(_)) => {}
        result => return result,
    }
    build_inner(
        function, calls, convention, switches, budget, false, false, false, declared, &riders,
    )
}

/// Rounds of `shared_layout`: each lays the tree out again with the tails
/// the round before reached only by a `goto` copied again.
const MAX_SHARING_ROUNDS: usize = 3;

/// Whether text shortened by `saved` lines, with `added` more [`jump_cost`]
/// and `gotos` more jumps (less where negative), is kept over the plain
/// text: by lines and jumps, but no text that is longer and has as many
/// jumps, and always the shorter one with as few.
pub(crate) fn shortening_pays(saved: i64, added: i64, gotos: i64) -> bool {
    !wasteful(-saved, gotos) && (wasteful(saved, -gotos) || saved > added)
}

/// Whether a printed text would be kept over that of `plain` even if the
/// estimate were wrong by [`ESTIMATE_SLACK`] lines, so that `plain` need not
/// be printed to know.
pub(super) fn surely_pays(
    function: &Function,
    calls: &CallTable,
    printed: &Tree,
    plain: &Tree,
) -> bool {
    let lines = |tree: &Tree| {
        tree.lines.set(None);
        i64::from(text_cost(function, calls, tree))
    };
    let added = i64::from(jump_cost(printed)) - i64::from(jump_cost(plain));
    shortening_pays(
        lines(plain) - lines(printed) - ESTIMATE_SLACK,
        added,
        more_gotos(printed, plain),
    )
}

/// Lines [`text_cost`] may miss by when two layouts of one function are
/// compared.
const ESTIMATE_SLACK: i64 = 2;

/// Whether a layout with `lines` and `gotos` more than another only costs
/// more to read: it is longer and has as many jumps, wherever they lead.
fn wasteful(lines: i64, gotos: i64) -> bool {
    lines > 0 && gotos >= 0
}

/// The tree with a short tail left where every path from a branch meets
/// (`tails`, `extended`), when that layout needs no more `goto`s than the
/// one that copies the tail into the arms; otherwise the copying one. A
/// copied tail is exact C, and a join the structure can only reach by
/// jumping is no likelier to be the source than the copies. Under the
/// readable-structure layer, tails that are still copied are then laid
/// out once where that needs no `goto` (`shared_layout`).
#[allow(clippy::too_many_arguments)]
fn build_inner(
    function: &Function,
    calls: &CallTable,
    convention: Option<CallConvention>,
    switches: &Switches,
    budget: Budget,
    readable: bool,
    cycles: bool,
    structured: bool,
    declared: bool,
    riders: &std::rc::Rc<Riders>,
) -> Result<Tree, EmitError> {
    let mut prepared = prepare_layout(
        function, calls, convention, switches, budget, readable, cycles, declared,
    )?;
    prepared.riders = std::rc::Rc::clone(riders);
    let prepared = &prepared;
    let layout = |shorten: bool, late: bool| {
        move |extended: bool, unshared: &[bool], fired: &mut bool| {
            build_layout(
                function, calls, switches, prepared, readable, structured, declared, extended,
                unshared, fired, shorten, late,
            )
        }
    };
    // The layout is chosen as it is without the shortening passes; they
    // then run on the layout chosen, and on the one that copies its short
    // tails, whose copies they may be able to join.
    let (plain, (extended, unshared), shortens) =
        choose_layout(function, calls, structured, layout(false, false))?;
    if shortens == (false, false) {
        return Ok(plain);
    }
    let again = |unshared: &[bool]| {
        let made = |late: bool| {
            let (tree, _) = layout(true, late)(extended, unshared, &mut false).ok()?;
            Some(finish(function, calls, tree, structured))
        };
        let tree = made(false)?;
        // Tests decided by what was just assigned are left out of a copy and
        // not of the next, which then are not alike: merged first, one text
        // serves them all.
        let late = made(true);
        Some(match late {
            Some(late) if ranked(function, calls, &late).beats(&ranked(function, calls, &tree)) => {
                late
            }
            _ => tree,
        })
    };
    let mut shortened = shortens.0.then(|| again(&unshared)).flatten();
    if shortens.1
        && unshared.contains(&true)
        && let Some(copying) = again(&[])
        && ranked(function, calls, &copying).beats(&ranked(
            function,
            calls,
            shortened.as_ref().unwrap_or(&plain),
        ))
    {
        shortened = Some(copying);
    }
    let Some(tree) = shortened.filter(|tree| tree.nodes != plain.nodes) else {
        return Ok(plain);
    };
    // Cleanup-chain merges and inverted tails stay only where the finished
    // text is shorter, by more lines than they add jumps: either
    // can keep a later pass from joining arms (`or_chains`) or folding a
    // jump that the copies let it join or fold.
    let lines = |tree: &Tree| i64::from(text_cost(function, calls, tree));
    let added = i64::from(jump_cost(&tree)) - i64::from(jump_cost(&plain));
    let gotos = more_gotos(&tree, &plain);
    // The estimate may miss by a few lines in a hundred; the printer then
    // compares the texts themselves.
    let saved = lines(&plain) - lines(&tree) + lines(&plain) / 8;
    if shortening_pays(saved, added, gotos) {
        let mut tree = tree;
        tree.unshortened = Some(Box::new(plain));
        Ok(tree)
    } else {
        Ok(plain)
    }
}

/// Whether an effect is a stack-cookie check, which the text leaves out
/// (`condense`).
fn left_out_call(function: &Function, calls: &CallTable, value: ValueId) -> bool {
    matches!(function.value(value).op, Op::Call(_))
        && calls.of_value(value).is_some_and(|call| call.keeps_result)
}

/// Whether a statement is a call whose only result is read once: `condense`
/// may print it where it is read. (An operation of the machine whose result
/// is a flags value stands on its own line.)
fn may_fold(function: &Function, statement: &Stmt) -> bool {
    let Stmt::Effect { value, binds } = statement else {
        return false;
    };
    let mut results = binds
        .iter()
        .map(|&bind| function.value(bind))
        .filter(|bound| bound.class != Class::Mem);
    matches!(function.value(*value).op, Op::Call(_))
        && matches!(
            (results.next(), results.next()),
            (Some(result), None) if result.uses == 1 && result.class != Class::Flags
        )
}

/// The call results a branch tests and nothing else reads, through values
/// that print in the test: calls the text most likely has in an `if`.
fn tested_results(function: &Function, var_of: &[u32]) -> Vec<ValueId> {
    let mut found = Vec::new();
    for block in &function.blocks {
        let Terminator::Branch { cond, .. } = block.term else {
            continue;
        };
        let mut left = vec![cond];
        for _ in 0..MAX_RETURN_READS {
            let Some(id) = left.pop() else {
                break;
            };
            let value = function.value(id);
            if value.uses != 1 {
                continue;
            }
            match value.op {
                Op::CallResult { .. } => {
                    // (A float is read out of its register first.)
                    if value.class == Class::Int && value.bits <= 64 {
                        found.push(id);
                    }
                }
                Op::Load { addr, .. } if var_of.get(id as usize) == Some(&NONE) => left.push(addr),
                _ if var_of.get(id as usize) == Some(&NONE) => {
                    value.op.for_each_operand(|operand| left.push(operand));
                }
                _ => {}
            }
        }
    }
    found.sort_unstable();
    found
}

/// Whether a statement is a call one of `tested` is the result of
/// ([`tested_results`]).
fn folds_in_test(function: &Function, tested: &[ValueId], statement: &Stmt) -> bool {
    may_fold(function, statement)
        && matches!(statement, Stmt::Effect { binds, .. }
            if binds.iter().any(|bind| tested.binary_search(bind).is_ok()))
}

/// Whether the readable-structure layer prints an assignment in the test
/// behind it (`rides`).
fn may_ride(
    function: &Function,
    var_of: &[u32],
    riders: &Riders,
    statement: &Stmt,
    cond: &Cond,
) -> bool {
    riders.allow(statement) && super::rides::rides(function, var_of, statement, cond)
}

/// About the lines a tree prints, the arms printed once for several tests
/// (`joined_tests`) counted once.
fn text_cost(function: &Function, calls: &CallTable, tree: &Tree) -> u32 {
    text_costs(function, calls, tree).0
}

/// [`text_cost`], and the lines among them that print a second time.
fn text_costs(function: &Function, calls: &CallTable, tree: &Tree) -> (u32, u32) {
    if let Some(lines) = tree.lines.get() {
        return lines;
    }
    let silent = |value| left_out_call(function, calls, value);
    let tested = tested_results(function, &tree.var_of);
    let folds = |statement: &Stmt| folds_in_test(function, &tested, statement);
    let rides = |statement: &Stmt, cond: &Cond| {
        may_ride(function, &tree.var_of, &tree.riders, statement, cond)
    };
    let returned = |statement: &Stmt, block| {
        returned_in_place(
            function,
            calls,
            (&tree.var_of, &tree.kind, &tree.returned),
            statement,
            block,
        )
    };
    let lines = super::structure_merge::Lines {
        silent: &silent,
        folds: &folds,
        rides: &rides,
        returned: &returned,
    };
    let cost = super::structure_merge::text_costs(&tree.nodes, &tree.label_used, &lines);
    tree.lines.set(Some(cost));
    cost
}

/// By block, the variables [`returned_once`] found.
type ReturnedOnce = std::cell::RefCell<HashMap<BlockId, Vec<VarIx>>>;

/// Whether the return of `block`, right behind `statement`, prints what the
/// statement assigns in the place of its variable (`Printer::returned_copy`).
fn returned_in_place(
    function: &Function,
    calls: &CallTable,
    (var_of, kind, once): (&[u32], &[Kind], &ReturnedOnce),
    statement: &Stmt,
    block: BlockId,
) -> bool {
    let (Stmt::Copy { var, .. } | Stmt::Assign { var, .. }) = *statement else {
        return false;
    };
    once.borrow_mut()
        .entry(block)
        .or_insert_with(|| returned_once(function, calls, var_of, kind, block).unwrap_or_default())
        .contains(&var)
}

/// The variables the printed return of `block` reads once each, where it may
/// print what one of them was assigned instead.
fn returned_once(
    function: &Function,
    calls: &CallTable,
    var_of: &[u32],
    kind: &[Kind],
    block: BlockId,
) -> Option<Vec<VarIx>> {
    let Terminator::Return { target, values, .. } = &function.blocks[block as usize].term else {
        return None;
    };
    if pac_lr_return_target(function, *target).is_some()
        || target.is_none() && pair_returned(function, values).is_some()
        || float_returned(function, values).is_some()
    {
        return None;
    }
    let mut left = vec![returned(function, values)?];
    let mut read = Vec::new();
    for _ in 0..MAX_RETURN_READS {
        let Some(id) = left.pop() else {
            read.sort_unstable();
            let once = |var: &VarIx| read.iter().filter(|&other| other == var).count() == 1;
            return Some(read.iter().copied().filter(once).collect());
        };
        match var_of.get(id as usize) {
            Some(&var) if var != NONE => read.push(var),
            Some(_) if !matches!(kind.get(id as usize), Some(Kind::Leaf) | None) => {
                let mut operands = Vec::new();
                printed_operands(function, calls, id, &mut operands);
                left.append(&mut operands);
            }
            _ => {}
        }
    }
    None
}

/// Values of a returned expression [`returned_once`] looks at.
const MAX_RETURN_READS: usize = 64;

/// What [`choose_layout`] returns.
type Chosen = (Tree, (bool, Vec<bool>), (bool, bool));

/// The layout [`build_inner`] chooses among those `layout` makes,
/// finished, how to make it again (whether it is the extended layout, and
/// the tails it lays out once), and whether the shortening passes would
/// change it or the layout that copies those tails.
fn choose_layout(
    function: &Function,
    calls: &CallTable,
    structured: bool,
    layout: impl Fn(bool, &[bool], &mut bool) -> Result<(Tree, Vec<bool>), EmitError>,
) -> Result<Chosen, EmitError> {
    let mut fired = false;
    let finished = |tree: Tree| finish(function, calls, tree, structured);
    let joined = layout(true, &[], &mut fired);
    if !fired && joined.is_ok() {
        let (base, copies) = joined?;
        return Ok(shared_layout(
            function, calls, structured, true, base, copies, layout,
        ));
    }
    let copied = layout(false, &[], &mut fired);
    let ((base, copies), extended) = match (joined, copied) {
        // The layouts are compared as they print, once finished: the text
        // cheaper to read, or without the readable-structure layer the one
        // with fewer jumps.
        (Ok(joined), Ok(copied)) if structured => {
            let cost = |tree: &Tree| ranked(function, calls, &finished(tree.clone()));
            if cost(&copied.0).beats(&cost(&joined.0)) {
                (copied, false)
            } else {
                (joined, true)
            }
        }
        (Ok(joined), Ok(copied)) if copied.0.stats.gotos < joined.0.stats.gotos => (copied, false),
        (Ok(joined), _) => (joined, true),
        (Err(_), copied) => (copied?, false),
    };
    Ok(shared_layout(
        function, calls, structured, extended, base, copies, layout,
    ))
}

/// The lines a chain of tests that prints as a `switch` may cost more. Less
/// than any `switch` prints, so that no copy of one pays.
const SWITCH_WORTH: u32 = 8;

/// Lines a jump up the text counts as, besides its own.
const BACKWARD_COST: u32 = 2;
/// The same for a jump into an `if`, loop or `switch`.
const INWARD_COST: u32 = 3;

/// The chosen layout with the forward jumps the readable-structure layer
/// turns into `if`/`else` across the end of a list or into `break`s
/// (`structure_merge::fold_forward_jumps` past the end of lists,
/// `break_forward_jumps`), and the causes of the jumps it keeps. This runs
/// on the layout already chosen: the choice between layouts is made on
/// the jumps they need, as before. Jumps from an `else` chain into the
/// other arm then become `||` conditions (`or_chains`), jumps that a
/// `break` or `continue` makes become one (`exit_jumps`), and the tests of
/// `while (true)` loops are taken out (`loop_tests`), once nothing
/// looks for those loops' `break`s. Proven chains of equality tests on one
/// value then become `switch`es (`switch_chains`), after which a `break`
/// in their arms belongs to the `switch`.
///
/// Code is also put behind the jumps to it (`block_order`); of the two
/// trees the one with fewer lines and jumps, jumps up the text counted
/// more, is kept.
fn finish(function: &Function, calls: &CallTable, mut tree: Tree, structured: bool) -> Tree {
    if !structured {
        return finish_in_order(function, calls, tree, false);
    }
    let kept = indirect_targets(function);
    let fold = |tree: &mut Tree| {
        let folded = super::structure_merge::fold_forward_jumps(
            &mut tree.nodes,
            &mut tree.label_used,
            &kept,
            true,
        );
        tree.stats.gotos = tree.stats.gotos.saturating_sub(folded);
    };
    fold(&mut tree);
    let mut ordered = tree.clone();
    ordered.lines.set(None);
    if !super::block_order::ordered(&mut ordered.nodes, &mut ordered.label_used, &kept) {
        return finish_in_order(function, calls, tree, true);
    }
    ordered.stats.gotos = super::block_order::gotos(&ordered.nodes);
    fold(&mut ordered);
    super::block_order::unname(&mut ordered.nodes, &mut ordered.label_used, &kept);
    let tree = finish_in_order(function, calls, tree, true);
    let ordered = finish_in_order(function, calls, ordered, true);
    if super::block_order::jumps_hold(&ordered.nodes)
        && deep_rank(function, calls, &ordered).beats(&deep_rank(function, calls, &tree))
    {
        ordered
    } else {
        tree
    }
}

/// Write the loops of a finished tree as the source has them
/// (`loop_forms`): the tests at the end of a body out of it, and `while` and
/// `for` where the test holds on entry.
fn loops_as_written(function: &Function, tree: &mut Tree) {
    let shapes = std::rc::Rc::clone(&tree.shapes);
    if shapes.loops.is_empty() {
        return;
    }
    let mut facts = super::loop_forms::Facts {
        function,
        var_of: &tree.var_of,
        kind: &tree.kind,
        label_used: &tree.label_used,
        shapes: &shapes,
        early_loads: std::mem::take(&mut tree.early_loads),
        repeated: Vec::new(),
        budget: LOOP_FORM_STEPS,
    };
    facts.repeated = super::loop_forms::repeated(&facts, &tree.nodes);
    super::loop_forms::exits_below(&mut facts, &mut tree.nodes, 0);
    super::loop_forms::rotated(&mut facts, &mut tree.nodes, 0);
    super::loop_forms::counted(&mut facts, &mut tree.nodes, &mut tree.for_loops, 0);
    tree.early_loads = std::mem::take(&mut facts.early_loads);
    tree.early_loads.sort_unstable();
    tree.early_loads.dedup();
    tree.for_loops.sort_unstable();
}

/// What a text costs its reader, about: its lines and its jumps
/// ([`jump_cost`]), those into a construct counted more. Tests that print
/// as one `switch` are worth more lines than the same in nested `if`s.
fn reading_cost(function: &Function, calls: &CallTable, tree: &Tree) -> u32 {
    (text_cost(function, calls, tree)
        + jump_cost(tree)
        + INWARD_COST * super::block_order::inward(&tree.nodes))
    .saturating_sub(SWITCH_WORTH * tree.stats.chain_switches)
}

/// How good a layout is among those of its function.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rank {
    /// [`reading_cost`], then the lines printed a second time, then the
    /// tests printed the other way round than the branch stands.
    cost: (u32, u32, u32),
    lines: u32,
    gotos: u32,
}

impl Rank {
    /// What decides, in this order: of two that cost the same the one with
    /// fewer jumps, then the one with fewer lines printed again.
    fn key(&self) -> (u32, u32, u32, u32) {
        let (cost, again, negations) = self.cost;
        (cost, self.gotos, again, negations)
    }

    /// Whether this layout is chosen over `other`: never where it is longer
    /// and has as many jumps, wherever they lead, and always over such a
    /// one.
    fn beats(&self, other: &Self) -> bool {
        let lines = i64::from(self.lines) - i64::from(other.lines);
        let gotos = i64::from(self.gotos) - i64::from(other.gotos);
        !wasteful(lines, gotos) && (wasteful(-lines, -gotos) || self.key() < other.key())
    }
}

fn ranked(function: &Function, calls: &CallTable, tree: &Tree) -> Rank {
    let (lines, again) = text_costs(function, calls, tree);
    Rank {
        cost: (
            reading_cost(function, calls, tree),
            again,
            super::block_order::negations(&tree.nodes),
        ),
        lines: lines.saturating_sub(SWITCH_WORTH * tree.stats.chain_switches),
        gotos: super::block_order::gotos(&tree.nodes),
    }
}

/// [`ranked`] for two texts of one layout, where the lines nested deep
/// count too. (Code copied to stand less deep is no easier to read.)
fn deep_rank(function: &Function, calls: &CallTable, tree: &Tree) -> Rank {
    let mut rank = ranked(function, calls, tree);
    rank.cost.0 += super::early_outs::deep(&tree.nodes);
    rank.cost.2 = 0;
    rank
}

/// The jumps `tree` has more than `other`.
pub(super) fn more_gotos(tree: &Tree, other: &Tree) -> i64 {
    let gotos = |tree: &Tree| i64::from(super::block_order::gotos(&tree.nodes));
    gotos(tree) - gotos(other)
}

/// The jumps of a text, those up the text counted more.
pub(super) fn jump_cost(tree: &Tree) -> u32 {
    super::block_order::gotos(&tree.nodes)
        + BACKWARD_COST * super::block_order::backward(&tree.nodes)
}

fn finish_in_order(
    function: &Function,
    calls: &CallTable,
    mut tree: Tree,
    structured: bool,
) -> Tree {
    tree.lines.set(None);
    if structured {
        let kept = indirect_targets(function);
        let broken = super::structure_merge::break_forward_jumps(
            &mut tree.nodes,
            &mut tree.label_used,
            &kept,
        );
        tree.stats.gotos = tree.stats.gotos.saturating_sub(broken);
    }
    if structured {
        let kept = indirect_targets(function);
        // (Where the text cannot join the copies this makes, the jumps stay.)
        let mut chained = tree.clone();
        chained.lines.set(None);
        let rides = |statement: &Stmt, cond: &Cond| {
            may_ride(function, &tree.var_of, &tree.riders, statement, cond)
        };
        let mut joined =
            super::or_chains::joined(&mut chained.nodes, &mut chained.label_used, &kept, &rides);
        if joined > 0 {
            if reading_cost(function, calls, &chained) <= reading_cost(function, calls, &tree) {
                tree = chained;
            } else {
                joined = 0;
            }
        }
        tree.lines.set(None);
        let exits = super::exit_jumps::exits(&mut tree.nodes, &mut tree.label_used, &kept);
        tree.stats.gotos = tree.stats.gotos.saturating_sub(joined + exits);
        let silent = |value| left_out_call(function, calls, value);
        let tested = tested_results(function, &tree.var_of);
        let folds = |statement: &Stmt| folds_in_test(function, &tested, statement);
        let rides = |statement: &Stmt, cond: &Cond| {
            may_ride(function, &tree.var_of, &tree.riders, statement, cond)
        };
        let returned = |statement: &Stmt, block| {
            returned_in_place(
                function,
                calls,
                (&tree.var_of, &tree.kind, &tree.returned),
                statement,
                block,
            )
        };
        let lines = super::structure_merge::Lines {
            silent: &silent,
            folds: &folds,
            rides: &rides,
            returned: &returned,
        };
        // An arm in its place can take tests out of one `||` that prints
        // their arms once.
        let mut swapped = tree.nodes.clone();
        let cost =
            |nodes: &[Node]| super::structure_merge::text_cost(nodes, &tree.label_used, &lines);
        if super::block_order::arms_swapped(&mut swapped, &tree.label_used, &lines, 0)
            && cost(&swapped) <= cost(&tree.nodes)
        {
            tree.nodes = swapped;
        }
    }
    super::loop_tests::tested(&mut tree.nodes, &tree.label_used);
    loops_as_written(function, &mut tree);
    if structured {
        let silent = |value| left_out_call(function, calls, value);
        let tested = tested_results(function, &tree.var_of);
        let folds = |statement: &Stmt| folds_in_test(function, &tested, statement);
        let rides = |statement: &Stmt, cond: &Cond| {
            may_ride(function, &tree.var_of, &tree.riders, statement, cond)
        };
        let returned = |statement: &Stmt, block| {
            returned_in_place(
                function,
                calls,
                (&tree.var_of, &tree.kind, &tree.returned),
                statement,
                block,
            )
        };
        let lines = super::structure_merge::Lines {
            silent: &silent,
            folds: &folds,
            rides: &rides,
            returned: &returned,
        };
        tree.stats.chain_switches =
            super::switch_chains::switches(function, &mut tree.nodes, &tree.label_used, &lines);
        let mut flat = tree.clone();
        flat.lines.set(None);
        if super::early_outs::flatten(
            &mut flat.nodes,
            &mut flat.label_used,
            &lines,
            &flat.for_loops,
        ) {
            super::loop_tests::tested(&mut flat.nodes, &flat.label_used);
            loops_as_written(function, &mut flat);
            flat.stats.gotos = super::block_order::gotos(&flat.nodes);
            if super::block_order::jumps_hold(&flat.nodes)
                && deep_rank(function, calls, &flat).beats(&deep_rank(function, calls, &tree))
            {
                tree = flat;
            }
        }
    }
    let made = std::mem::take(&mut tree.goto_records);
    tree.goto_causes = kept_causes(&tree.nodes, made);
    tree
}

/// The tree with the tails several arms end in written once after them
/// (`shared_ends`); `None` where there are
/// none or the text would be harder to read. For the layout already chosen:
/// which one that is does not depend on this.
pub(super) fn ends_shared(function: &Function, calls: &CallTable, tree: &Tree) -> Option<Tree> {
    if !super::shared_ends::repeated(&tree.nodes) {
        return None;
    }
    let silent = |value| left_out_call(function, calls, value);
    let tested = tested_results(function, &tree.var_of);
    let folds = |statement: &Stmt| folds_in_test(function, &tested, statement);
    let rides = |statement: &Stmt, cond: &Cond| {
        may_ride(function, &tree.var_of, &tree.riders, statement, cond)
    };
    let returned = |statement: &Stmt, block| {
        returned_in_place(
            function,
            calls,
            (&tree.var_of, &tree.kind, &tree.returned),
            statement,
            block,
        )
    };
    let ends = super::shared_ends::Ends {
        function,
        used: &tree.label_used,
        lines: &super::structure_merge::Lines {
            silent: &silent,
            folds: &folds,
            rides: &rides,
            returned: &returned,
        },
        tests: std::cell::Cell::new(0),
        gone: std::cell::Cell::new(0),
    };
    let mut nodes = tree.nodes.clone();
    let gone = ends.shared(&mut nodes);
    if gone == 0 {
        return None;
    }
    let mut shared = tree.clone();
    shared.nodes = nodes;
    shared.lines.set(None);
    shared.unshortened = None;
    (deep_rank(function, calls, &shared).cost.0 < deep_rank(function, calls, tree).cost.0 + gone)
        .then_some(shared)
}

/// The blocks an indirect jump or another non-branch terminator may
/// reach: their labels stay named.
fn indirect_targets(function: &Function) -> Vec<bool> {
    let mut kept = vec![false; function.blocks.len()];
    for block in &function.blocks {
        if !matches!(block.term, Terminator::Jump(_) | Terminator::Branch { .. }) {
            for &next in &block.succs {
                kept[next as usize] = true;
            }
        }
    }
    kept
}

/// `base` finished, or the tree with the tails it copies (other than bare
/// exits) laid out once each, where their paths meet, when that is cheaper
/// to read ([`reading_cost`]); with how to make the tree again. The tails
/// the shared layout reaches only by a `goto` are copied again and the
/// tree is made once more; the cheapest tree is kept.
fn shared_layout(
    function: &Function,
    calls: &CallTable,
    structured: bool,
    extended: bool,
    base: Tree,
    mut unshared: Vec<bool>,
    layout: impl Fn(bool, &[bool], &mut bool) -> Result<(Tree, Vec<bool>), EmitError>,
) -> Chosen {
    let shortens = base.would_shorten;
    let mut best = finish(function, calls, base, structured);
    let mut made = Vec::new();
    if !structured || !unshared.contains(&true) {
        return (best, (extended, made), (shortens, false));
    }
    let mut lowest = ranked(function, calls, &best);
    for _ in 0..MAX_SHARING_ROUNDS {
        let Ok((tree, _)) = layout(extended, &unshared, &mut false) else {
            break;
        };
        let mut jumped = unshared.clone();
        for (block, flag) in jumped.iter_mut().enumerate() {
            *flag &= tree.label_used.get(block).copied().unwrap_or(false);
        }
        let tree = finish(function, calls, tree, true);
        let cost = ranked(function, calls, &tree);
        if cost.beats(&lowest) {
            (best, lowest, made) = (tree, cost, unshared.clone());
        }
        if !jumped.contains(&true) {
            break;
        }
        for (flag, jumped) in unshared.iter_mut().zip(jumped) {
            *flag &= !jumped;
        }
        if !unshared.contains(&true) {
            break;
        }
    }
    let shortens = (best.would_shorten, shortens);
    (best, (extended, made), shortens)
}

/// What every layout of one function shares: the graph, the plan of each
/// value and where the arms of each branch meet, with the budget left
/// after making them.
struct Prepared {
    graph: Graph,
    aliasing: super::condense_alias::Aliasing,
    plan: Plan,
    joins: Vec<u32>,
    shapes: std::rc::Rc<super::loop_forms::Shapes>,
    budget: Budget,
    riders: std::rc::Rc<Riders>,
}

#[allow(clippy::too_many_arguments)]
fn prepare_layout(
    function: &Function,
    calls: &CallTable,
    convention: Option<CallConvention>,
    switches: &Switches,
    budget: Budget,
    readable: bool,
    cycles: bool,
    declared: bool,
) -> Result<Prepared, EmitError> {
    let mut budget = budget;
    budget.enter(Stage::Emit);
    if function.blocks.is_empty() {
        return Err(EmitError::Internal("function has no blocks"));
    }
    let graph = Graph::new(function, &mut budget, cycles)?;
    let aliasing = super::condense_alias::Aliasing::new(function, convention);
    let plan = plan(
        function,
        calls,
        convention,
        &graph,
        switches,
        declared.then_some(&aliasing),
        &mut budget,
    )?;
    let order = readable.then_some(graph.dom.rpo.as_slice());
    let joins = post_dominators(function, None, &[], &[], order, &mut budget)?;
    let mut shapes = super::loop_forms::Shapes::default();
    if readable && declared && graph.loops.iter().any(Option::is_some) {
        shapes.block_of = vec![NONE; function.values.len()];
        for (index, block) in function.blocks.iter().enumerate() {
            for &id in block.phis.iter().chain(&block.body) {
                shapes.block_of[id as usize] = index as u32;
            }
        }
        shapes.loops = graph
            .loops
            .iter()
            .enumerate()
            .filter_map(|(header, info)| {
                Some(super::loop_forms::LoopShape {
                    header: header as BlockId,
                    members: info.as_ref()?.members.clone(),
                })
            })
            .collect();
        shapes.idom = graph.dom.idom.clone();
    }
    Ok(Prepared {
        shapes: std::rc::Rc::new(shapes),
        graph,
        aliasing,
        plan,
        joins,
        budget,
        riders: std::rc::Rc::default(),
    })
}

/// One layout of a prepared function, and the tails it copied
/// (`Builder::tail_copies`).
#[allow(clippy::too_many_arguments)]
fn build_layout(
    function: &Function,
    calls: &CallTable,
    switches: &Switches,
    prepared: &Prepared,
    readable: bool,
    structured: bool,
    declared: bool,
    extended: bool,
    unshared: &[bool],
    fired: &mut bool,
    shorten: bool,
    late: bool,
) -> Result<(Tree, Vec<bool>), EmitError> {
    let mut budget = prepared.budget.clone();
    let mut graph = prepared.graph.clone();
    let plan = &prepared.plan;
    let aliasing = &prepared.aliasing;
    let joins = &prepared.joins;
    let blocks = function.blocks.len();
    let (tail, leaving) = tails(
        function,
        plan,
        &graph,
        joins,
        readable,
        extended,
        unshared,
        fired,
        &mut budget,
    )?;
    let passing = passing_blocks(function, plan, &graph);
    // The innermost loop of each block.
    let mut innermost = vec![NONE; blocks];
    let mut by_size: Vec<(usize, u32)> = graph
        .loops
        .iter()
        .enumerate()
        .filter_map(|(header, info)| {
            info.as_ref()
                .map(|info| (info.members.len(), header as u32))
        })
        .collect();
    by_size.sort_unstable_by(|a, b| b.cmp(a));
    for &(_, header) in &by_size {
        if let Some(info) = &graph.loops[header as usize] {
            for &member in &info.members {
                budget.spend(1)?;
                innermost[member as usize] = header;
            }
        }
    }
    // A loop whose every exit only leaves the function never reaches a
    // block after it: its header counts as leaving the function too.
    let mut sealed = vec![false; blocks];
    for &(_, header) in &by_size {
        if let Some(info) = &graph.loops[header as usize] {
            sealed[header as usize] = !info.members.iter().any(|&member| {
                function.blocks[member as usize]
                    .succs
                    .iter()
                    .any(|&next| !info.contains(next) && !leaving[next as usize])
            });
        }
    }
    let rpo = readable.then(|| graph.dom.rpo.clone());
    let order = rpo.as_deref();
    graph.ipdom = post_dominators(function, None, &leaving, &sealed, order, &mut budget)?;
    let mut iteration = if by_size.is_empty() {
        graph.ipdom.clone()
    } else {
        post_dominators(
            function,
            Some(&graph.dom),
            &leaving,
            &[],
            order,
            &mut budget,
        )?
    };
    loop_post_dominators(
        function,
        &graph,
        &leaving,
        &innermost,
        &mut iteration,
        &mut budget,
    )?;
    // A block whose text is one return or trap statement: no statement of
    // its own, and at most a small expression without a load folded into
    // the returned value. Such an expression means the same wherever the
    // statement is printed after the block's own copies.
    let bare_exit: Vec<bool> = function
        .blocks
        .iter()
        .map(|block| {
            let mut folded = 0;
            matches!(block.term, Terminator::Return { .. } | Terminator::NoReturn)
                && block.body.iter().all(|&id| match plan.kind[id as usize] {
                    Kind::Skip | Kind::Mem | Kind::Trivial => true,
                    Kind::Fold => {
                        folded += 1;
                        folded <= MAX_REPEATED_RETURN_NODES
                            && !matches!(function.value(id).op, Op::Load { .. })
                    }
                    _ => false,
                })
        })
        .collect();
    // A two-test condition lays its shared region out twice in the tree
    // and once in the text. Should a jump from elsewhere name a block of
    // that region, the text would hold its label twice: the tree is then
    // built again without such conditions.
    let mut compound_ok = true;
    // Half the statements the function prints once, and at least one
    // longer copy.
    let extra_copy_budget = if readable {
        let statements = function
            .blocks
            .iter()
            .map(|block| {
                1 + block
                    .body
                    .iter()
                    .filter(|&&id| matches!(plan.kind[id as usize], Kind::Var | Kind::Effect))
                    .count()
            })
            .sum::<usize>();
        u32::try_from(statements / 2)
            .unwrap_or(u32::MAX)
            .max(READABLE_REGION_COST)
    } else {
        0
    };
    let (builder, nodes) = loop {
        let mut builder = Builder {
            function,
            calls,
            graph: &graph,
            switches,
            plan: plan.clone(),
            emitted: vec![false; blocks],
            flushed: vec![false; function.values.len()],
            reserved: vec![0; blocks],
            label_used: vec![false; blocks],
            bare_exit: bare_exit.clone(),
            tail: tail.clone(),
            passing: passing.clone(),
            copied: vec![false; blocks],
            tail_copies: vec![false; blocks],
            leaving: leaving.clone(),
            iteration: iteration.clone(),
            innermost: innermost.clone(),
            loops: Vec::new(),
            compound_ok,
            compound_copied: 0,
            compound_overflow: false,
            depth: 0,
            pending: Vec::new(),
            aliasing,
            frame: std::cell::OnceCell::new(),
            stats: TreeStats::default(),
            budget: budget.clone(),
            scratch: Vec::new(),
            goto_causes: Vec::new(),
            readable,
            extra_copied: 0,
            extra_copy_budget,
            copy_path: Vec::new(),
            structured,
            joins: if structured {
                joins.clone()
            } else {
                Vec::new()
            },
            loop_forms: readable && declared,
            stray_copy_limit: None,
            stray_copied: 0,
        };
        let nodes = builder.layout(&graph)?;
        if compound_ok && (builder.compound_overflow || labels_repeat(&nodes, &builder.label_used))
        {
            compound_ok = false;
            budget = builder.budget;
            continue;
        }
        break (builder, nodes);
    };
    let mut nodes = nodes;
    let tail_copies = builder.tail_copies;
    let mut label_used = builder.label_used;
    let mut stats = builder.stats;
    let mut goto_causes = builder.goto_causes;
    if structured {
        let settled = super::block_order::settled(function, &graph.dom);
        let dropped = super::block_order::undecided(&mut nodes, &settled, &label_used);
        if dropped > 0 {
            super::block_order::unname(&mut nodes, &mut label_used, &indirect_targets(function));
            stats.gotos = stats.gotos.saturating_sub(dropped);
        }
    }
    let undecided = (structured && !shorten).then(|| nodes.clone());
    if structured && !late {
        let kept = indirect_targets(function);
        let var_of = &builder.plan.var_of;
        if super::assigned_tests::folded(function, var_of, &mut nodes, &label_used, &kept) > 0 {
            super::block_order::unname(&mut nodes, &mut label_used, &kept);
            stats.gotos = super::block_order::gotos(&nodes);
        }
    }
    let silent = |value: ValueId| left_out_call(function, calls, value);
    let folds = |statement: &Stmt| may_fold(function, statement);
    let var_of = &builder.plan.var_of;
    let riders = &prepared.riders;
    let rides = |statement: &Stmt, cond: &Cond| may_ride(function, var_of, riders, statement, cond);
    let mut chains = super::structure_merge::Chains::new(&silent, &folds, &rides);
    chains.enabled = shorten;
    // Without the shortening passes, whether they would change anything:
    // run on a copy.
    let would_shorten = !shorten && {
        let undecided = undecided.is_some_and(|mut nodes| {
            let mut label_used = label_used.clone();
            let mut chains = super::structure_merge::Chains::new(&silent, &folds, &rides);
            super::structure_merge::merge_tails(
                &mut nodes,
                &mut label_used,
                &builder.copied,
                &mut goto_causes.clone(),
                &mut chains,
            );
            chains.changed
        });
        let mut nodes = nodes.clone();
        let mut label_used = label_used.clone();
        let mut chains = super::structure_merge::Chains::new(&silent, &folds, &rides);
        if structured {
            super::structure_merge::merge_tails(
                &mut nodes,
                &mut label_used,
                &builder.copied,
                &mut goto_causes.clone(),
                &mut chains,
            );
        }
        let before = super::structure_merge::cost(&nodes);
        super::tail_inversion::invert_shared_tails(
            function,
            &builder.plan.kind,
            &mut nodes,
            &label_used,
            &silent,
        );
        undecided || chains.changed || super::structure_merge::cost(&nodes) < before
    };
    if structured {
        let merged = super::structure_merge::merge_tails(
            &mut nodes,
            &mut label_used,
            &builder.copied,
            &mut goto_causes,
            &mut chains,
        );
        // A label an indirect jump may reach stays named.
        let kept = indirect_targets(function);
        let folded =
            super::structure_merge::fold_forward_jumps(&mut nodes, &mut label_used, &kept, false);
        stats.gotos = (stats.gotos + merged).saturating_sub(folded);
        stats.merged_tails += merged;
    }
    if structured && late {
        let kept = indirect_targets(function);
        let var_of = &builder.plan.var_of;
        if super::assigned_tests::folded(function, var_of, &mut nodes, &label_used, &kept) > 0 {
            super::block_order::unname(&mut nodes, &mut label_used, &kept);
            stats.gotos = super::block_order::gotos(&nodes);
        }
    }
    if shorten {
        super::tail_inversion::invert_shared_tails(
            function,
            &builder.plan.kind,
            &mut nodes,
            &label_used,
            &silent,
        );
    }
    super::condense_layout::guard_clauses(function, &mut nodes, &label_used);
    let mut early_loads = Vec::new();
    if !prepared.shapes.loops.is_empty() {
        let mut facts = super::loop_forms::Facts {
            function,
            var_of: &builder.plan.var_of,
            kind: &builder.plan.kind,
            label_used: &label_used,
            shapes: &prepared.shapes,
            early_loads: Vec::new(),
            repeated: Vec::new(),
            budget: LOOP_FORM_STEPS,
        };
        super::loop_forms::rotated(&mut facts, &mut nodes, 0);
        early_loads = facts.early_loads;
        early_loads.sort_unstable();
    }
    stats.variables = builder.plan.vars.len() as u32;
    stats.join_variables = builder.plan.vars.iter().filter(|var| var.web).count() as u32;
    let mut image: Vec<(u64, u8)> = switches
        .values()
        .flat_map(|switch| switch.image.iter().copied())
        .collect();
    // The bytes the loads printed as literals read, which no run may see
    // otherwise.
    for &load in &builder.plan.constant_loads {
        let value = function.value(load);
        if let Op::Load { addr, .. } = value.op
            && let Op::Const(address) = function.value(addr).op
            && let Some(&constant) = function.read_only.get(&load)
        {
            let address = address.get() as u64;
            image.extend(
                constant.to_le_bytes()[..usize::from(value.bits / 8)]
                    .iter()
                    .enumerate()
                    .map(|(index, &byte)| (address.wrapping_add(index as u64), byte)),
            );
        }
    }
    image.sort_unstable();
    image.dedup();
    let tree = Tree {
        image,
        nodes,
        goto_causes: Vec::new(),
        goto_records: goto_causes,
        var_of: builder.plan.var_of,
        kind: builder.plan.kind,
        vars: builder.plan.vars,
        label_used,
        hidden_saves: builder.plan.hidden_saves,
        private_stores: builder.plan.private_stores,
        return_slot_stores: builder.plan.return_slot_stores,
        bounded_stores: builder.plan.bounded_stores,
        bounded_through_calls: builder.plan.bounded_through_calls,
        stores_within_objects: builder.plan.stores_within_objects,
        stores_not_found: builder.plan.stores_not_found,
        lone_frame_stores: builder.plan.lone_frame_stores,
        indexed: builder.plan.indexed.clone(),
        for_loops: Vec::new(),
        early_loads,
        shapes: std::rc::Rc::clone(&prepared.shapes),
        homes: builder.plan.homes,
        variadic: builder.plan.variadic,
        constant_loads: builder.plan.constant_loads,
        stats,
        would_shorten,
        lines: std::cell::Cell::new(None),
        riders: std::rc::Rc::clone(&prepared.riders),
        returned: std::rc::Rc::default(),
        unshortened: None,
    };
    Ok((tree, tail_copies))
}

/// The causes of the `goto`s `nodes` still holds, in the order they were
/// made: each recorded jump counts once for one `goto` of the tree from
/// the same block to the same target. A jump with no record counts as
/// `Other`.
fn kept_causes(nodes: &[Node], made: Vec<(BlockId, BlockId, GotoCause)>) -> Vec<GotoCause> {
    fn walk(nodes: &[Node], held: &mut HashMap<(BlockId, BlockId), u32>) {
        for node in nodes {
            match node {
                Node::Goto { block, target } => *held.entry((*block, *target)).or_default() += 1,
                Node::If { then_, else_, .. } => {
                    walk(then_, held);
                    walk(else_, held);
                }
                Node::While { prelude, body, .. } => {
                    walk(prelude, held);
                    walk(body, held);
                }
                Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => {
                    walk(body, held)
                }
                Node::Switch { cases, default, .. } => {
                    for case in cases {
                        walk(&case.body, held);
                    }
                    if let Some(body) = default {
                        walk(body, held);
                    }
                }
                _ => {}
            }
        }
    }
    let mut held = HashMap::new();
    walk(nodes, &mut held);
    let mut kept = Vec::new();
    for (block, target, cause) in made {
        if let Some(count) = held.get_mut(&(block, target))
            && *count > 0
        {
            *count -= 1;
            kept.push(cause);
        }
    }
    let unrecorded: u32 = held.values().sum();
    kept.extend(std::iter::repeat_n(GotoCause::Other, unrecorded as usize));
    kept
}

/// How many nodes `nodes` holds, nested ones included, counting no
/// further than `limit`.
fn count_nodes_up_to(nodes: &[Node], limit: u32) -> u32 {
    fn walk(nodes: &[Node], limit: u32, count: &mut u32) {
        for node in nodes {
            if *count >= limit {
                return;
            }
            *count += 1;
            match node {
                Node::If { then_, else_, .. } => {
                    walk(then_, limit, count);
                    walk(else_, limit, count);
                }
                Node::While { prelude, body, .. } => {
                    walk(prelude, limit, count);
                    walk(body, limit, count);
                }
                Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => {
                    walk(body, limit, count)
                }
                Node::Switch { cases, default, .. } => {
                    for case in cases {
                        walk(&case.body, limit, count);
                    }
                    if let Some(body) = default {
                        walk(body, limit, count);
                    }
                }
                _ => {}
            }
        }
    }
    let mut count = 0;
    walk(nodes, limit, &mut count);
    count.min(limit)
}

/// Whether a label some jump names stands in the tree more than once.
fn labels_repeat(nodes: &[Node], label_used: &[bool]) -> bool {
    fn walk(nodes: &[Node], label_used: &[bool], seen: &mut [bool]) -> bool {
        nodes.iter().any(|node| match node {
            Node::Label(block) => {
                let slot = *block as usize;
                if !label_used.get(slot).copied().unwrap_or(false) {
                    return false;
                }
                std::mem::replace(&mut seen[slot], true)
            }
            Node::If { then_, else_, .. } => {
                walk(then_, label_used, seen) || walk(else_, label_used, seen)
            }
            Node::While { prelude, body, .. } => {
                walk(prelude, label_used, seen) || walk(body, label_used, seen)
            }
            Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => {
                walk(body, label_used, seen)
            }
            Node::Switch { cases, default, .. } => {
                cases.iter().any(|case| walk(&case.body, label_used, seen))
                    || default
                        .as_ref()
                        .is_some_and(|body| walk(body, label_used, seen))
            }
            _ => false,
        })
    }
    let mut seen = vec![false; label_used.len()];
    walk(nodes, label_used, &mut seen)
}

impl Builder<'_> {
    /// Lay out the whole function: from the entry, then every block
    /// reached only by jumps.
    fn layout(&mut self, graph: &Graph) -> Result<Vec<Node>, EmitError> {
        let blocks = self.function.blocks.len();
        let builder = self;
        let mut nodes = Vec::new();
        builder.sequence(0, None, &mut nodes)?;
        // Blocks reached only by a `goto` or an indirect jump follow, lowest
        // first. A block not reachable from the entry is not in the HIR. A
        // bare return that every jump to it repeats needs no text of its own,
        // unless an indirect jump names it.
        loop {
            let mut progressed = false;
            for block in 0..blocks as u32 {
                let slot = block as usize;
                if !builder.emitted[slot]
                    && graph.dom.idom[slot] != NONE
                    && (!(builder.tail[slot] || builder.copied[slot]) || builder.label_used[slot])
                {
                    builder.label_used[slot] = true;
                    builder.sequence(block, None, &mut nodes)?;
                    progressed = true;
                }
            }
            if !progressed {
                break;
            }
        }
        Ok(nodes)
    }
}

#[cfg(test)]
#[path = "emit_tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[path = "structure_layout_tests.rs"]
mod layout_tests;
