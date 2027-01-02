//! High-level IR of the native decompiler pipeline.
//!
//! A function is a control-flow graph of blocks over one value arena in
//! pruned SSA form. Constants, live-in values and unknown values are leaves
//! without a position; every other value is listed once, in execution order,
//! in the phi list or body of its block. Each value records the instructions
//! it came from and whether it is derived, assumed or unknown.

use serde::{Deserialize, Serialize};

use crate::analysis::BoundaryConfidence;
use crate::ir::{
    Aarch64AesOp, Aarch64IntrinsicOp, BinaryOp, CallConvention, Effect, FlagRule, LiftStatus,
    PackedBinaryOp,
};
use crate::pe_import_calls::PeImportTransfer;
use crate::ssa::Variable;

use super::origin::{AssumptionId, Basis, Evidence, InsnIx, OriginId, OriginTable, RuleId};

pub type ValueId = u32;
pub type BlockId = u32;
pub type VarId = u16;
/// A memory state. Until memory is partitioned it is an ordinary value of
/// the single memory variable.
pub type MemId = ValueId;
pub type SlotId = u32;
pub type IntrinsicId = u32;
/// Index into `Function::symbols`.
pub type Symbol = u32;

pub const MAX_ISSUES: usize = 1_024;

/// The 128 bits of an integer constant, held as two 64-bit halves.
///
/// A `u128` is aligned to 16 bytes. As the payload of `Op::Const` it made
/// every operation 32 bytes and every value 64, where the halves leave them
/// at 24 and 48: the value arena of a large function is a quarter smaller.
/// It converts from and to `u128` and is stored as that number.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "u128", into = "u128")]
pub struct Const128 {
    low: u64,
    high: u64,
}

impl Const128 {
    pub const ZERO: Self = Self::new(0);

    pub const fn new(value: u128) -> Self {
        Self {
            low: value as u64,
            high: (value >> 64) as u64,
        }
    }

    pub const fn get(self) -> u128 {
        (self.high as u128) << 64 | self.low as u128
    }
}

impl From<u128> for Const128 {
    fn from(value: u128) -> Self {
        Self::new(value)
    }
}

impl From<Const128> for u128 {
    fn from(value: Const128) -> Self {
        value.get()
    }
}

impl PartialEq<u128> for Const128 {
    fn eq(&self, other: &u128) -> bool {
        self.get() == *other
    }
}

impl std::ops::BitAnd<u128> for Const128 {
    type Output = u128;

    fn bitand(self, mask: u128) -> u128 {
        self.get() & mask
    }
}

impl std::fmt::Debug for Const128 {
    /// As the number prints.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&self.get(), formatter)
    }
}

impl std::fmt::LowerHex for Const128 {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::LowerHex::fmt(&self.get(), formatter)
    }
}

/// What a value holds.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    /// An unsigned bit vector of `bits` bits.
    Int,
    /// A flag tuple: the x86 arithmetic flags or NZCV.
    Flags,
    /// A memory state token.
    Mem,
    /// The results of a call or intrinsic, read through `Op::Result`.
    Tuple,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Complete,
    Partial,
    Unsupported,
    Failed,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum IssueKind {
    /// The source IR covers the recorded graph only partially.
    SourcePartial,
    /// A recorded or decoded edge leaves the recovered blocks.
    MissingSuccessor,
    UnreachableBlock,
    /// An instruction without modeled semantics; its writes are unknown.
    UnmodeledInstruction,
    /// Two effects of one instruction write the same state.
    ConflictingWrites,
    /// An effect that violates the IR schema's own invariants.
    MalformedEffect,
    InferredCallAbi,
    UnresolvedCallAbi,
    /// The block's continuation could not be derived from its last instruction.
    UnresolvedContinuation,
    /// A condition code this pipeline does not know.
    UnsupportedCondition,
    /// Simplification stopped at a resource cap. The function is valid and
    /// partially simplified.
    SimplifyLimit,
    /// A value the instruction at the address leaves in XMM0 reaches a
    /// return and the pseudocode does not show it (`xmm_results`).
    FloatReturnNotRendered,
    /// A value the instruction at the address leaves in XMM0 to XMM3
    /// reaches a call or a jump out of the function and the pseudocode does
    /// not show it (`xmm_results`).
    FloatCallArgumentNotRendered,
    /// A value the function computes reaches a System V return in ST0,
    /// where a `long double` result is, and the pseudocode does not show
    /// it (`x87_results`).
    X87ReturnNotRendered,
    /// A tail call at the address does not show a stack argument its
    /// callee loads (`calls::tail_stack_arguments`).
    StackArgumentNotRendered,
    /// A call at the address does not show a stack argument its callee
    /// loads (`pipeline::dropped_stack_arguments`).
    CallStackArgumentNotRendered,
    /// A call at the address shows the low bits the caller wrote of a stack
    /// argument, and code that is not known, which the callee hands the
    /// slot on to, may read more (`RecoveredCall::low_in_doubt`).
    CallStackArgumentWidth,
    /// The callee of a call at the address takes the address of its stack
    /// parameters, and the text may lack an argument it reads that way
    /// (`RecoveredCall::stack_count_in_doubt`).
    CallStackArgumentCount,
    /// A call at the address of a function whose prototype is not known
    /// may take a floating-point argument the function received and hands
    /// on (`pipeline::unknown_float_passthroughs`).
    UnknownFloatArgument,
    /// The image's PE exception directory is not indexed (malformed, or
    /// past the reader's limits): whether a language handler covers the
    /// function is not known, so its graph is partial.
    ExceptionDirectoryNotRead,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Issue {
    pub kind: IssueKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<u64>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AssumptionKind {
    /// The callee follows this convention and returns to the next instruction.
    CallAbi { convention: CallConvention },
    /// The observed Darwin import uses its documented register contract
    /// on returning paths. Authentication remains a checked operation.
    DarwinStackCheck { slot: u64 },
    /// A caller observes only the listed state at a return.
    ReturnObservation,
    /// Authentication of the return address the function signed on entry
    /// (PACIASP/PACIBSP paired with AUTIASP/AUTIBSP, RETAA or RETAB)
    /// succeeds, so it yields the entry value of the link register; see
    /// `pac`.
    AuthenticatedReturn,
    /// A store-exclusive retried until it succeeds (LDXR/STXR loop) is the
    /// store of its successful iteration, with status 0; see `atomic`.
    ExclusiveStoreSucceeds,
    /// The PE x64 language handler at `handler`, which no name identifies
    /// and whose code is not checked, reads its handler data as `runtime`
    /// does: the data of every function that names it decodes as that
    /// runtime's (`image::pe_eh::kinds`, identification by owners' data).
    LanguageHandlerByData {
        handler: u64,
        runtime: RuntimeHandler,
    },
    /// The 8 bytes at `offset` from the entry stack pointer are the
    /// exception state (`dispUnwindHelp`) the function's FH3 `FuncInfo`
    /// names: the compiler reserves them, and `__CxxFrameHandler3` alone
    /// reads them.
    ExceptionState { offset: i64 },
}

/// A runtime language handler of the Microsoft x64 exception model.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeHandler {
    CxxFrameHandler3,
    CxxFrameHandler4,
    CSpecificHandler,
}

impl RuntimeHandler {
    pub fn name(self) -> &'static str {
        match self {
            Self::CxxFrameHandler3 => "__CxxFrameHandler3",
            Self::CxxFrameHandler4 => "__CxxFrameHandler4",
            Self::CSpecificHandler => "__C_specific_handler",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Assumption {
    pub id: AssumptionId,
    pub kind: AssumptionKind,
}

/// What became of a recorded instruction.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Fate {
    /// Its effects are represented by values or a terminator.
    Lowered,
    /// It has no register, memory or control effect (NOP, CET and BTI markers).
    NoEffect,
    /// It is represented only by an opaque effect and unknown results.
    Opaque,
    /// Its block is not reachable from the entry and was not lowered.
    Unreachable,
    /// It was lowered, and simplification left no value that cites it.
    Eliminated { reason: Elimination },
}

/// Why simplification left no value citing an instruction.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Elimination {
    /// Nothing reads any value it computed.
    Dead,
    /// A value it computed equals a value another instruction computed,
    /// and was replaced by that value.
    Forwarded,
    /// Its block cannot run: a branch that leads to it tests a constant.
    NeverExecuted,
    /// Its values are read only by state the output does not print: what
    /// an exit observes (a restored preserved register, the stack pointer,
    /// the memory state), or what a call found in a register its
    /// convention does not pass when that is a leftover of other work.
    Unobserved,
    /// A control transfer the layout of the output makes implicit: a jump
    /// to the statement that follows, or the back edge of a loop.
    Structured,
    /// The output reached its size limit before the instruction's
    /// statement was printed.
    OutputLimit,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Insn {
    pub address: u64,
    pub size: u32,
    pub status: LiftStatus,
    pub fate: Fate,
    /// Position in the source IR: block index and instruction index.
    pub ir_block: u32,
    pub ir_index: u32,
    /// Index into `Function::imports` for an observed import slot use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import: Option<u32>,
    /// An x86 atomic read-modify-write: a LOCK-prefixed instruction or an
    /// XCHG with memory (`x86_atomic`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub atomic: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Var {
    pub variable: Variable,
    pub bits: u16,
    pub class: Class,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum X86Cc {
    O,
    No,
    B,
    Ae,
    E,
    Ne,
    Be,
    A,
    S,
    Ns,
    P,
    Np,
    L,
    Ge,
    Le,
    G,
}

impl X86Cc {
    /// The decoded condition-code names used by the IR.
    pub fn parse(code: &str) -> Option<Self> {
        Some(match code {
            "o" => Self::O,
            "no" => Self::No,
            "b" => Self::B,
            "ae" => Self::Ae,
            "e" => Self::E,
            "ne" => Self::Ne,
            "be" => Self::Be,
            "a" => Self::A,
            "s" => Self::S,
            "ns" => Self::Ns,
            "p" => Self::P,
            "np" => Self::Np,
            "l" => Self::L,
            "ge" => Self::Ge,
            "le" => Self::Le,
            "g" => Self::G,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::O => "o",
            Self::No => "no",
            Self::B => "b",
            Self::Ae => "ae",
            Self::E => "e",
            Self::Ne => "ne",
            Self::Be => "be",
            Self::A => "a",
            Self::S => "s",
            Self::Ns => "ns",
            Self::P => "p",
            Self::Np => "np",
            Self::L => "l",
            Self::Ge => "ge",
            Self::Le => "le",
            Self::G => "g",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum CondCode {
    X86(X86Cc),
    /// A64 ConditionHolds encoding, 0 through 13.
    Aarch64(u8),
    /// Arm ConditionPassed encoding, 0 through 13.
    Arm32(u8),
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Flag {
    Carry,
    Parity,
    Adjust,
    Zero,
    Sign,
    Overflow,
    Negative,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Pred {
    Eq,
    Ne,
    Ult,
    Ule,
    Ugt,
    Uge,
    Slt,
    Sle,
    Sgt,
    Sge,
}

/// A floating-point relation between the two operands of a compare. The
/// ordered forms are false and the unordered forms are true when either
/// operand is a NaN.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum FloatPred {
    /// Equal.
    Oeq,
    /// Less than.
    Olt,
    /// Less than or equal.
    Ole,
    /// Greater than.
    Ogt,
    /// Greater than or equal.
    Oge,
    /// Neither operand is a NaN.
    Ord,
    /// Unordered, less than or greater than: not equal.
    Une,
    /// Unordered or less than: not greater than or equal.
    Ult,
    /// Unordered, less than or equal: not greater than.
    Ule,
    /// Unordered or greater than: not less than or equal.
    Ugt,
    /// Unordered, greater than or equal: not less than.
    Uge,
    /// Either operand is a NaN.
    Uno,
    /// Unordered or equal: neither less than nor greater than.
    Ueq,
    /// Less than or greater than: ordered and not equal.
    One,
}

impl FloatPred {
    /// The relations the predicate holds for, as a mask of
    /// [`FloatPred::LESS`], [`FloatPred::EQUAL`], [`FloatPred::GREATER`]
    /// and [`FloatPred::UNORDERED`].
    pub const LESS: u8 = 1;
    pub const EQUAL: u8 = 2;
    pub const GREATER: u8 = 4;
    pub const UNORDERED: u8 = 8;

    pub fn relations(self) -> u8 {
        let (l, e, g, u) = (Self::LESS, Self::EQUAL, Self::GREATER, Self::UNORDERED);
        match self {
            Self::Oeq => e,
            Self::Olt => l,
            Self::Ole => l | e,
            Self::Ogt => g,
            Self::Oge => g | e,
            Self::Ord => l | e | g,
            Self::Une => l | g | u,
            Self::Ult => l | u,
            Self::Ule => l | e | u,
            Self::Ugt => g | u,
            Self::Uge => g | e | u,
            Self::Uno => u,
            Self::Ueq => e | u,
            Self::One => l | g,
        }
    }

    /// The predicate that holds for exactly `relations`; `None` for no
    /// relation or all four, which are constants.
    pub fn from_relations(relations: u8) -> Option<Self> {
        [
            Self::Oeq,
            Self::Olt,
            Self::Ole,
            Self::Ogt,
            Self::Oge,
            Self::Ord,
            Self::Une,
            Self::Ult,
            Self::Ule,
            Self::Ugt,
            Self::Uge,
            Self::Uno,
            Self::Ueq,
            Self::One,
        ]
        .into_iter()
        .find(|pred| pred.relations() == relations & 0xf)
    }

    /// The predicate that holds exactly where this one does not.
    pub fn inverse(self) -> Self {
        Self::from_relations(!self.relations() & 0xf).expect("a predicate has an inverse")
    }
}

/// Pure IR value operators retained as intrinsics.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ValueOp {
    /// `Value::ByteSwap`: argument is the operand.
    ByteSwap { lane_bits: u16 },
    /// `Value::CountLeadingZeros`.
    CountLeadingZeros,
    /// `Value::MultiplyHigh` of two 64-bit operands.
    MultiplyHigh { signed: bool },
    /// A MIPS-I 32-bit quotient or remainder. A zero divisor and signed
    /// overflow leave the result undetermined.
    MipsDivide { signed: bool, remainder: bool },
    /// C's `/` or `%` of the two operands at the result's width (32 or 64
    /// bits), truncating toward zero: an x86 DIV or IDIV whose dividend's
    /// high half is the zero or sign extension of its low half, or a
    /// multiply-and-shift sequence proved to divide by its constant.
    /// Arguments: the dividend and the divisor. A zero divisor or a
    /// quotient that does not fit raises #DE in the instruction, so the
    /// value is that of every execution that goes on.
    Divide { signed: bool, remainder: bool },
    /// `Value::RepeatLane`.
    RepeatLane { lane_bits: u16 },
    /// `Value::PackedShiftLeft`.
    PackedShiftLeft { lane_bits: u16, amount: u8 },
    /// `Value::Arm32Add8Ge`: arguments are left and right.
    Arm32Add8Ge,
    /// `Value::Arm32Select8`: arguments are left, right and GE.
    Arm32Select8,
    /// `Value::PackedBinary`.
    PackedBinary { op: PackedBinaryOp, lane_bits: u16 },
    /// The sign bits of the lanes of `lane_bits` of a 128-bit value, lane
    /// N's in bit N of the result and zeros above (x86 PMOVMSKB, MOVMSKPS,
    /// MOVMSKPD). Argument: the 128-bit value.
    MoveMask { lane_bits: u16 },
    /// Exactly 128 bits. Arguments are the old state and any round key.
    Aarch64Aes { op: Aarch64AesOp },
    /// `Value::Aarch64Intrinsic`: arguments are the operands in order.
    Aarch64Intrinsic { op: Aarch64IntrinsicOp },
    /// `Value::ReadMemoryLanes`: arguments are the memory state and address.
    LoadLanes { lane_bits: u16 },
    /// An x86 SSE scalar floating-point operation (`Effect::X86Float`) on
    /// lanes of `bits`, as the instruction computes it under the default
    /// MXCSR (round to nearest, exceptions masked, no DAZ or FTZ), with
    /// the operands as values. Arguments: the left and right lanes of
    /// ADD to MAX and of the comparisons, the source lane of SQRT, CVTSS2SD,
    /// CVTSD2SS and the conversions to an integer, the signed integer of
    /// CVTSI2SS/SD. The result is the lane of `bits`, the integer of
    /// `integer_bits` of a conversion to an integer, or the x86 flag tuple
    /// of a comparison (a value of class `Flags`). Packed operations are
    /// not represented.
    X86Float {
        op: crate::ir::X86FloatOp,
        bits: u16,
        integer_bits: Option<u16>,
    },
}

/// An exact operation without a first-class `Op`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IntrinsicDef {
    /// One IR effect applied to the listed variables. The arguments are the
    /// values of `reads` before the instruction, in that order. Result `n`
    /// is the value of `writes[n]` afterwards. Every other variable is
    /// unchanged by this effect.
    Effect {
        effect: Box<Effect>,
        reads: Vec<VarId>,
        writes: Vec<VarId>,
        /// It does something besides computing its results, so it is kept
        /// even when no result is used.
        side_effect: bool,
    },
    Value {
        op: ValueOp,
    },
    /// What the register `var` holds at the instruction `at` of the body, where
    /// a landing pad's routine goes on: the argument on the body's own ways
    /// there, or what the routine left in the register
    /// (`handler_entries`).
    Handed {
        at: u64,
        var: VarId,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Target {
    Direct { address: u64 },
    Indirect { value: ValueId },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ArgLoc {
    Register(VarId),
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct Arg {
    pub loc: ArgLoc,
    pub value: ValueId,
    /// A definition inside the function reaches the call: the register does
    /// not still hold what it held at function entry untouched.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub written: bool,
    /// An XMM argument register that an instruction of the function read
    /// after writing it (`xmm_results::Sites::spare`): it holds an argument
    /// or a temporary of the computation that read it. An integer argument
    /// register (System V and Microsoft x64) that no path reaches the call
    /// with a value written and not read since
    /// (`xmm_results::Sites::read_integers`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub spare: bool,
    /// An integer argument register that no path reaches the call with a
    /// value written for it alone (`xmm_results::Sites::read_elsewhere`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub elsewhere: bool,
    /// Such a register whose value something on another path has a use of
    /// its own for (`xmm_results::Sites::read_for_more`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub for_more: bool,
    /// An integer argument register that is [`Self::spare`] only because
    /// calls stand between the instruction that wrote it and this one, all
    /// shown to neither read nor write it (`xmm_results::Sites::carried`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub carried: bool,
    /// An XMM argument register that shares a number loaded for this call
    /// with another one, which nothing else reads
    /// (`xmm_results::Sites::copied`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub copied: bool,
}

/// The registers recorded before a protected call
/// ([`CallSite::preserved`]). A value that was removed since leaves an entry
/// that names none; the list is private so that no reader can take that
/// entry's `ValueId::MAX` for a value.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(transparent)]
pub struct Preserved(Vec<Arg>);

impl Preserved {
    /// The registers whose value is still in the function.
    pub fn iter(&self) -> impl Iterator<Item = &Arg> {
        self.0.iter().filter(|arg| arg.value != ValueId::MAX)
    }

    /// Whether the call recorded no register. One that recorded some whose
    /// values were all removed is not empty.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Registers recorded, with those whose value was removed.
    pub fn recorded(&self) -> usize {
        self.0.len()
    }

    fn map_values(&mut self, mut apply: impl FnMut(&mut ValueId)) {
        self.0
            .iter_mut()
            .filter(|arg| arg.value != ValueId::MAX)
            .for_each(|arg| apply(&mut arg.value));
    }
}

impl From<Vec<Arg>> for Preserved {
    fn from(registers: Vec<Arg>) -> Self {
        Self(registers)
    }
}

/// A call as recorded: the target and the state the callee may read. Argument
/// and result recovery belong to a later stage and extend this record.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CallSite {
    pub target: Target,
    /// Convention inferred from the image, absent when none was inferred.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub convention: Option<CallConvention>,
    /// Candidate argument registers with their values before the call.
    pub args: Vec<Arg>,
    /// Memory state before the call.
    pub mem: MemId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_address: Option<u64>,
    /// The convention is an assumption about the callee.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assumption: Option<AssumptionId>,
    /// What the registers the convention preserves and the stack pointer
    /// hold before a call an exception table protects (x86-64 ELF): the
    /// state its landing pad starts in. Observations only: they are no
    /// operands, so nothing counts them as uses and dead-code elimination
    /// may remove what only they name. Passes that renumber or forward
    /// values update them.
    #[serde(default, skip_serializing_if = "Preserved::is_empty")]
    pub preserved: Preserved,
    /// A tail call's stack arguments, slot by slot from the first: what
    /// memory holds at the jump in the slots its callee reads them from.
    /// A call's stack arguments are found from the stores before it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stack: Vec<ValueId>,
}

impl CallSite {
    pub(super) fn darwin_stack_check(&self, function: &Function) -> Option<u64> {
        match function.assumptions.get(self.assumption? as usize)?.kind {
            AssumptionKind::DarwinStackCheck { slot } => Some(slot),
            _ => None,
        }
    }

    fn map_operands(&mut self, mut apply: impl FnMut(&mut ValueId)) {
        if let Target::Indirect { value } = &mut self.target {
            apply(value);
        }
        self.args.iter_mut().for_each(|arg| apply(&mut arg.value));
        self.stack.iter_mut().for_each(&mut apply);
        apply(&mut self.mem);
        self.preserved.map_values(apply);
    }
}

/// Why an exit observes a value.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RetLoc {
    /// The scalar integer return register.
    Integer(VarId),
    /// The vector return register.
    Vector(VarId),
    /// The memory state.
    Memory(VarId),
    /// A register a caller may rely on being preserved, including the
    /// stack pointer.
    Preserved(VarId),
    /// Any other tracked state, observed because the continuation is
    /// outside the recovered function.
    Live(VarId),
}

impl RetLoc {
    pub fn var(self) -> VarId {
        match self {
            Self::Integer(var)
            | Self::Vector(var)
            | Self::Memory(var)
            | Self::Preserved(var)
            | Self::Live(var) => var,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum Op {
    /// An integer constant of the value's width.
    Const(Const128),
    /// The variable's value at function entry.
    LiveIn(VarId),
    /// One input per predecessor of the block, in predecessor order.
    Phi {
        var: VarId,
        inputs: Box<[(BlockId, ValueId)]>,
    },
    /// The variable after `cause` changed it in a way the IR does not model.
    /// Where paths that each left the variable unknown meet, one unknown
    /// stands for all of them: `cause` is then the earliest of those
    /// instructions and the value's origin lists every one.
    ///
    /// A one-bit integer unknown of a flag variable is one flag that the
    /// rule of `cause` leaves undefined.
    Unknown {
        var: VarId,
        cause: InsnIx,
    },
    /// Both operands have the value's width, except that the right operand
    /// of a shift, rotate or bit-field operator may be wider.
    Bin(BinaryOp, ValueId, ValueId),
    Not(ValueId),
    Neg(ValueId),
    /// Extend a narrower operand to the value's width.
    Ext {
        signed: bool,
        v: ValueId,
    },
    /// Bits `lo .. lo + bits` of a wider operand.
    Extract {
        lo: u8,
        v: ValueId,
    },
    /// `into` with bits `lo .. lo + width(v)` replaced by `v`.
    Insert {
        lo: u8,
        into: ValueId,
        v: ValueId,
    },
    /// The flag tuple a flag rule produces for two operands of the value's
    /// width. `prev` is the incoming tuple of a rule that reads it.
    Flags {
        rule: FlagRule,
        op: BinaryOp,
        a: ValueId,
        b: ValueId,
        prev: Option<ValueId>,
    },
    /// One flag of a tuple, as a 1-bit integer.
    FlagBit {
        which: Flag,
        flags: ValueId,
    },
    /// A condition code evaluated on a flag tuple, as a 1-bit integer.
    Cond {
        cc: CondCode,
        flags: ValueId,
    },
    /// A relational comparison of two operands of equal width, 1 bit.
    Cmp {
        pred: Pred,
        a: ValueId,
        b: ValueId,
    },
    /// A relation between the operands of a floating-point compare, 1 bit.
    /// `compare` is the compare instruction's intrinsic, which holds the
    /// operands.
    FloatCmp {
        pred: FloatPred,
        compare: ValueId,
    },
    /// `t` when the 1-bit `c` is one, otherwise `f`. Both are evaluated.
    Select {
        c: ValueId,
        t: ValueId,
        f: ValueId,
    },
    /// A little-endian load of the value's width.
    Load {
        mem: MemId,
        addr: ValueId,
    },
    /// A little-endian store of `v`. The value is the new memory state.
    Store {
        mem_in: MemId,
        addr: ValueId,
        v: ValueId,
    },
    /// A write to PSTATE.DIT, with its new value encoded in bit 24.
    Aarch64DitWrite {
        value: ValueId,
    },
    SlotAddr(SlotId),
    Call(Box<CallSite>),
    /// A result of a call, named by a later stage.
    CallResult {
        call: ValueId,
        loc: RetLoc,
    },
    Intrinsic {
        name: IntrinsicId,
        args: Box<[ValueId]>,
    },
    /// Result `index` of an intrinsic.
    Result {
        of: ValueId,
        index: u8,
    },
    /// An instruction whose effect is not modeled. The state it may change
    /// is unknown afterwards; `memory` says whether that includes memory.
    OpaqueEffect {
        reason: Symbol,
        memory: bool,
    },
}

impl Op {
    /// The integer constant `value`.
    pub const fn constant(value: u128) -> Self {
        Self::Const(Const128::new(value))
    }

    /// Visit every value this operation reads.
    pub fn for_each_operand(&self, mut visit: impl FnMut(ValueId)) {
        match self {
            Self::Const(_)
            | Self::LiveIn(_)
            | Self::Unknown { .. }
            | Self::SlotAddr(_)
            | Self::OpaqueEffect { .. } => {}
            Self::Phi { inputs, .. } => inputs.iter().for_each(|&(_, value)| visit(value)),
            Self::Bin(_, a, b) | Self::Cmp { a, b, .. } => {
                visit(*a);
                visit(*b);
            }
            Self::Not(v)
            | Self::Neg(v)
            | Self::Ext { v, .. }
            | Self::Extract { v, .. }
            | Self::Aarch64DitWrite { value: v }
            | Self::FlagBit { flags: v, .. }
            | Self::Cond { flags: v, .. }
            | Self::CallResult { call: v, .. }
            | Self::FloatCmp { compare: v, .. }
            | Self::Result { of: v, .. } => visit(*v),
            Self::Insert { into, v, .. } => {
                visit(*into);
                visit(*v);
            }
            Self::Flags { a, b, prev, .. } => {
                visit(*a);
                visit(*b);
                if let Some(prev) = prev {
                    visit(*prev);
                }
            }
            Self::Select { c, t, f } => {
                visit(*c);
                visit(*t);
                visit(*f);
            }
            Self::Load { mem, addr } => {
                visit(*mem);
                visit(*addr);
            }
            Self::Store { mem_in, addr, v } => {
                visit(*mem_in);
                visit(*addr);
                visit(*v);
            }
            Self::Call(site) => {
                if let Target::Indirect { value } = site.target {
                    visit(value);
                }
                site.args.iter().for_each(|arg| visit(arg.value));
                site.stack.iter().for_each(|&value| visit(value));
                visit(site.mem);
            }
            Self::Intrinsic { args, .. } => args.iter().for_each(|&value| visit(value)),
        }
    }

    /// Replace every value this operation reads.
    pub fn map_operands(&mut self, mut map: impl FnMut(ValueId) -> ValueId) {
        let mut apply = |value: &mut ValueId| *value = map(*value);
        match self {
            Self::Const(_)
            | Self::LiveIn(_)
            | Self::Unknown { .. }
            | Self::SlotAddr(_)
            | Self::OpaqueEffect { .. } => {}
            Self::Phi { inputs, .. } => inputs.iter_mut().for_each(|(_, value)| apply(value)),
            Self::Bin(_, a, b) | Self::Cmp { a, b, .. } => {
                apply(a);
                apply(b);
            }
            Self::Not(v)
            | Self::Neg(v)
            | Self::Ext { v, .. }
            | Self::Extract { v, .. }
            | Self::Aarch64DitWrite { value: v }
            | Self::FlagBit { flags: v, .. }
            | Self::Cond { flags: v, .. }
            | Self::CallResult { call: v, .. }
            | Self::FloatCmp { compare: v, .. }
            | Self::Result { of: v, .. } => apply(v),
            Self::Insert { into, v, .. } => {
                apply(into);
                apply(v);
            }
            Self::Flags { a, b, prev, .. } => {
                apply(a);
                apply(b);
                if let Some(prev) = prev {
                    apply(prev);
                }
            }
            Self::Select { c, t, f } => {
                apply(c);
                apply(t);
                apply(f);
            }
            Self::Load { mem, addr } => {
                apply(mem);
                apply(addr);
            }
            Self::Store { mem_in, addr, v } => {
                apply(mem_in);
                apply(addr);
                apply(v);
            }
            Self::Call(site) => site.map_operands(apply),
            Self::Intrinsic { args, .. } => args.iter_mut().for_each(apply),
        }
    }

    /// Leaves have no position in a block.
    pub fn is_leaf(&self) -> bool {
        matches!(
            self,
            Self::Const(_) | Self::LiveIn(_) | Self::Unknown { .. } | Self::SlotAddr(_)
        )
    }
}

fn no_address(lanes: &u8) -> bool {
    *lanes == 0
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Value {
    pub op: Op,
    /// Width of an integer; operand width of a flag tuple; zero otherwise.
    pub bits: u16,
    pub class: Class,
    pub origin: OriginId,
    pub basis: Basis,
    /// Number of operand and terminator references to this value.
    pub uses: u32,
    /// It is, or is computed from, an unknown value.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tainted: bool,
    /// The 64-bit lanes of a constant, bit 0 the lowest, that are proven to
    /// be addresses of the image (`address_constants`): the target of a
    /// RIP-relative operand, a field a relocation patches, or one of these
    /// plus a number. A narrower constant has lane 0 only.
    #[serde(default, skip_serializing_if = "no_address")]
    pub address: u8,
    /// A load no instruction reads: a compiler keeps one only for its
    /// effect, as of a `volatile` object (`unread_loads`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub for_effect: bool,
    /// The simplification rule that gave the value its present form. The
    /// value's origin then also lists the instructions of every value the
    /// rule consumed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<RuleId>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum Terminator {
    Jump(BlockId),
    Branch {
        cond: ValueId,
        then_: BlockId,
        else_: BlockId,
    },
    Switch {
        sel: ValueId,
        cases: Vec<(u64, BlockId)>,
        default: Option<BlockId>,
        evidence: Evidence,
    },
    Return {
        /// State a caller may observe, with the value reaching the return.
        values: Vec<(RetLoc, ValueId)>,
        /// The return address operand of a register return.
        target: Option<ValueId>,
        stack_pop_bytes: u16,
    },
    /// A jump to another function, which returns to this function's caller.
    /// `values` lists the state that caller may observe, as at a return.
    TailCall {
        site: Box<CallSite>,
        values: Vec<(RetLoc, ValueId)>,
    },
    /// An indirect branch. `targets` are destinations inferred from
    /// file-backed evidence; with none the continuation is outside the
    /// recovered function and `values` lists the state it may observe.
    IndirectJump {
        target: ValueId,
        targets: Vec<BlockId>,
        values: Vec<(RetLoc, ValueId)>,
    },
    /// Control leaves the recovered blocks, or continues in a way the
    /// instruction does not determine. `target` is a known destination
    /// address; `targets` are recorded successor blocks whose selection is
    /// not modeled.
    Unrecovered {
        target: Option<u64>,
        targets: Vec<BlockId>,
        values: Vec<(RetLoc, ValueId)>,
    },
    /// An instruction without architectural fallthrough, such as UD2.
    NoReturn,
}

impl Terminator {
    pub fn for_each_operand(&self, mut visit: impl FnMut(ValueId)) {
        match self {
            Self::Jump(_) | Self::NoReturn => {}
            Self::Branch { cond, .. } => visit(*cond),
            Self::Switch { sel, .. } => visit(*sel),
            Self::Return { values, target, .. } => {
                values.iter().for_each(|&(_, value)| visit(value));
                if let Some(target) = target {
                    visit(*target);
                }
            }
            Self::TailCall { site, values } => {
                if let Target::Indirect { value } = site.target {
                    visit(value);
                }
                site.args.iter().for_each(|arg| visit(arg.value));
                site.stack.iter().for_each(|&value| visit(value));
                visit(site.mem);
                values.iter().for_each(|&(_, value)| visit(value));
            }
            Self::IndirectJump { target, values, .. } => {
                visit(*target);
                values.iter().for_each(|&(_, value)| visit(value));
            }
            Self::Unrecovered { values, .. } => values.iter().for_each(|&(_, value)| visit(value)),
        }
    }
}

impl Terminator {
    /// The blocks control may continue in, in the terminator's own order.
    pub fn successors(&self) -> Vec<BlockId> {
        match self {
            Self::Jump(target) => vec![*target],
            Self::Branch { then_, else_, .. } => vec![*then_, *else_],
            Self::Switch { cases, default, .. } => cases
                .iter()
                .map(|&(_, target)| target)
                .chain(*default)
                .collect(),
            Self::IndirectJump { targets, .. } | Self::Unrecovered { targets, .. } => {
                targets.clone()
            }
            Self::Return { .. } | Self::TailCall { .. } | Self::NoReturn => Vec::new(),
        }
    }

    /// Rename every block this terminator names.
    pub fn map_blocks(&mut self, mut map: impl FnMut(BlockId) -> BlockId) {
        match self {
            Self::Jump(target) => *target = map(*target),
            Self::Branch { then_, else_, .. } => {
                *then_ = map(*then_);
                *else_ = map(*else_);
            }
            Self::Switch { cases, default, .. } => {
                cases
                    .iter_mut()
                    .for_each(|(_, target)| *target = map(*target));
                if let Some(default) = default {
                    *default = map(*default);
                }
            }
            Self::IndirectJump { targets, .. } | Self::Unrecovered { targets, .. } => {
                targets.iter_mut().for_each(|target| *target = map(*target));
            }
            Self::Return { .. } | Self::TailCall { .. } | Self::NoReturn => {}
        }
    }

    /// Replace every value this terminator reads.
    pub fn map_operands(&mut self, mut map: impl FnMut(ValueId) -> ValueId) {
        let mut apply = |value: &mut ValueId| *value = map(*value);
        match self {
            Self::Jump(_) | Self::NoReturn => {}
            Self::Branch { cond, .. } => apply(cond),
            Self::Switch { sel, .. } => apply(sel),
            Self::Return { values, target, .. } => {
                values.iter_mut().for_each(|(_, value)| apply(value));
                if let Some(target) = target {
                    apply(target);
                }
            }
            Self::TailCall { site, values } => {
                site.map_operands(&mut apply);
                values.iter_mut().for_each(|(_, value)| apply(value));
            }
            Self::IndirectJump { target, values, .. } => {
                apply(target);
                values.iter_mut().for_each(|(_, value)| apply(value));
            }
            Self::Unrecovered { values, .. } => {
                values.iter_mut().for_each(|(_, value)| apply(value));
            }
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BlockKind {
    /// Instructions of the source function.
    Code,
    /// An empty block before an entry block that is also a branch target,
    /// so that the entry of the graph has no predecessor.
    EntryStub,
    /// An empty block standing for a destination outside the recovered
    /// blocks, reached by one arm of a conditional branch.
    Leave,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Block {
    pub start: u64,
    pub kind: BlockKind,
    /// The block's instructions: a range of `Function::insns`.
    pub first_insn: InsnIx,
    pub insn_count: u32,
    pub phis: Vec<ValueId>,
    pub body: Vec<ValueId>,
    pub term: Terminator,
    pub preds: Vec<BlockId>,
    pub succs: Vec<BlockId>,
    /// Immediate dominator. The entry block is its own.
    pub idom: BlockId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loop_header: Option<BlockId>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Function {
    pub entry: u64,
    pub source_schema_version: u32,
    pub status: Status,
    pub boundary_confidence: BoundaryConfidence,
    /// Instructions in the order of the blocks as built. Blocks are in
    /// reverse postorder and the entry is block zero.
    pub insns: Vec<Insn>,
    pub blocks: Vec<Block>,
    pub values: Vec<Value>,
    pub vars: Vec<Var>,
    pub intrinsics: Vec<IntrinsicDef>,
    pub symbols: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub imports: Vec<PeImportTransfer>,
    pub origins: OriginTable,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assumptions: Vec<Assumption>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<Issue>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub omitted_issues: usize,
    /// Jumps (by instruction address) by which this function, a part a
    /// compiler split off another function, continues in that function and
    /// its frame (graph evidence `analysis::FRAGMENT_EXIT_WARNING_PREFIX`).
    /// Each ends a block as an `Unrecovered` exit to its known target.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fragment_exits: Vec<u64>,
    /// The other routines of the same function this routine continues in
    /// (`GraphSideInfo::routine_exits`), by start, with their names. Each
    /// edge there ends a block as an `Unrecovered` exit to that start.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routine_exits: Vec<(u64, String)>,
    /// What [`IssueKind::SourcePartial`] stands for here: what the graph does
    /// not have and the instructions that are not lifted. Not stored.
    #[serde(skip)]
    pub source_gap: Option<String>,
    /// Calls (by instruction address) that end their path only because a
    /// function the image declares starts right after them
    /// (`GraphSideInfo::assumed_noreturn`). Not stored.
    #[serde(skip)]
    pub assumed_noreturn: Vec<u64>,
    /// Where landing pads' routines go on in this function
    /// (`super::handler_entries`): `Block::idom` knows nothing of these ways.
    /// Not stored.
    #[serde(skip)]
    pub handler_entries: Vec<super::handler_entries::HandlerEntry>,
    /// What the body of a landing pad routine's function reads of what its
    /// routines leave (`super::handler_entries::reads`). Not stored.
    #[serde(skip)]
    pub(crate) handed_reads: super::handler_entries::Reads,
    /// System V AMD64: every return observes XMM0, and one shows what XMM0
    /// holds wherever it may be a floating-point result (`emit::returned_at`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sysv_float_returns: bool,
    /// System V: a value XMM0 holds at a return may also be an argument of
    /// a call or jump (`xmm_results::Sites::shared`): no result is certain.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sysv_float_shared: bool,
    /// What the code says of the result where RAX is set for a return alone
    /// on every path to it (`return_type::rax_result`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rax_result: Option<super::return_type::RaxResult>,
    /// Microsoft x64: the code settles that the result is a floating-point
    /// one in XMM0 (`emit::float_result`), so every return shows XMM0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub float_result: Option<super::emit::SettledFloat>,
    /// System V: the result proven to span two registers
    /// (`xmm_results::Sites::pair`); its second register is observed at
    /// every return.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_pair: Option<super::return_uses::PairProof>,
    /// The proven return type rests on a result 0 RAX is cleared to after
    /// a call that may leave a double (`return_uses::lone_rax_zeroes`), in
    /// code that shows no clearing of call-used registers: the text assumes
    /// the function was not built to clear RAX alone for hardening. Not
    /// stored.
    #[serde(skip)]
    pub zero_return_assumed: bool,
    /// System V: every return shows a number made for it in XMM0, and RAX or
    /// XMM1 may hold the second part of a structure returned
    /// (`emit::second_beside`): the text says so. Not stored.
    #[serde(skip)]
    pub second_beside: Option<super::emit::SecondPart>,
    /// What a constant of the function that is not proven to be an address
    /// (`Value::address`) may be. Not stored.
    #[serde(skip)]
    pub address_model: super::address_constants::AddressModel,
    /// A line before the text says what the registers this routine reads
    /// before writing hold (a part of another function, an ELF landing
    /// pad's routine), so the text names them without an `// assumes:`
    /// clause. Not stored.
    #[serde(skip)]
    pub entry_registers_declared: bool,
    /// The image shows that the function is entered by a call and never goes on
    /// after other code has run in its frame
    /// (`crate::entered_by_call::never_resumed`); it is no landing pad, funclet
    /// or part of a function. Set only where the text needs it (`emit::Tree::lone_frame_stores`). Not stored.
    #[serde(skip)]
    pub own_frame: bool,
    /// The text reads the direction flag the function is entered with as
    /// clear, as every x86 convention requires (`entry_direction::run`).
    /// Not stored.
    #[serde(skip)]
    pub direction_assumed: bool,
    /// The registers the convention passes nothing in whose entry value
    /// the text reads as 0 where a partial write keeps bits of it
    /// (`entry_merge::run`). Not stored.
    #[serde(skip)]
    pub entry_merges: Vec<String>,
    /// A two-register result proven by the code or the callers whose text
    /// cannot show both registers (`emit::pair_shown`): the result may
    /// still be the pair, so no one-register type is proven.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pair_declined: Option<super::return_uses::ResultPair>,
    /// The 128-bit values `wide_stores::split` stored as two halves: the
    /// store read each whole, though the two stores that replace it read
    /// only the halves (`calls::read_by_an_instruction` counts it). Also
    /// the values a rule read through (`rules::reads_through`): the inner
    /// product of `(x * 2) * 8`, which an instruction read and `x * 16`
    /// does not.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub split_reads: Vec<ValueId>,
    /// Stores of a constant into a slot of the Microsoft x64 home space whose
    /// every load was replaced by it, not proven overwritten
    /// (`parked_values`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parked_stores: Vec<ValueId>,
    /// The frame bytes whose stores were left out with every load of them
    /// (`parked_values`): offset from the entry stack pointer and size. The
    /// trace comparisons (`eval`) leave them out too. Not stored.
    #[serde(skip)]
    pub forwarded_slots: Vec<(i64, i64)>,
    /// The values `parked_values` put in the place of a slot's loads, with
    /// the slot: offset from the entry stack pointer and size. A line that
    /// gives such a value its variable says so (`FrameStore::Held`), as
    /// debug information may name the slot. Not stored.
    #[serde(skip)]
    pub parked_in: Vec<(ValueId, i64, i64)>,
    /// The lowest value the stack pointer takes, from the entry one, where
    /// the graph gives it everywhere (`stack_floor::lowest_stack_pointer`).
    /// A landing pad's routine has none. Not stored.
    #[serde(skip)]
    pub lowest_stack_pointer: Option<i64>,
    /// What loads of 4, 8 or 16 bytes at a constant address in a section
    /// that is neither writable nor executable read, by load: the bytes
    /// cannot change at run time (`literals::read_only_loads`). Filled
    /// before the text is made; not stored.
    #[serde(skip)]
    pub read_only: std::collections::BTreeMap<ValueId, u128>,
    /// A mask read from such a section was applied to the lanes it covers
    /// and is not shown (`vector_lanes::run`). Not stored.
    #[serde(skip)]
    pub image_masks: bool,
    /// The functions of the image whose result a call takes from XMM0 as one
    /// scalar, with its width: the callee's own code leaves its value there
    /// (`CalleeSource::float_results`) and no direct caller reads more of
    /// the register (`CalleeSource::xmm0_vector_read`). A call of one
    /// prints as `float v = f(..)`.
    #[serde(skip)]
    pub scalar_results: Vec<(u64, u16)>,
    /// The entry values of the XMM argument registers that are one number,
    /// with its width (`CalleeSource::number_arguments` of this function).
    #[serde(skip)]
    pub received_numbers: Vec<(ValueId, u16)>,
    /// The entry values of the XMM argument registers in which each direct call
    /// leaves a `float` (`CalleeSource::number_arguments`, bits 24 up).
    #[serde(skip)]
    pub floats_left: Vec<ValueId>,
    /// The addresses of the calls whose result in RAX was left out, as they
    /// return a scalar in XMM0 (`call_results::forget_integer_results`).
    #[serde(skip)]
    pub forgotten_results: Vec<u64>,
    /// An instruction reads what different calls left in XMM0 where paths
    /// join: each input of the join is one call's result.
    #[serde(skip)]
    pub joined_scalars: bool,
    /// RAX is kept over calls that never write it
    /// (`crate::callee_effects::keep_result`), as the text without that took
    /// what they leave there for their result.
    #[serde(skip)]
    pub rax_kept: bool,
    /// The stores of x86 atomic read-modify-writes the text prints as
    /// atomic operations (`x86_atomic::mark`). Filled before the text is
    /// made; not stored.
    #[serde(skip)]
    pub atomics: Vec<super::x86_atomic::Form>,
    /// Some direct caller reads more of the vector a Microsoft x64 packed
    /// conversion leaves in XMM0 than its low lane
    /// (`CalleeSource::xmm0_vector_read`): the result is a `__m128`, not a
    /// scalar. Not stored.
    #[serde(skip)]
    pub vector_result_read: bool,
    /// The registers of whose entry value nothing the text shows needs more
    /// than the low 32 bits (`narrow_params::find`). Not stored.
    #[serde(skip)]
    pub low_params: Vec<VarId>,
    /// Names the text gives the entry values of some variables instead of
    /// their own (`pad_entry`): an x86-64 ELF landing pad's routine shows
    /// what its function's text calls the values those registers hold
    /// there, converted to `uint64_t` where the flag is set, or read as a
    /// pointer to elements of the width given, as that text declares it.
    /// Such a variable is no parameter. Not stored.
    #[serde(skip)]
    pub entry_names: Vec<(VarId, String, bool, Option<u16>)>,
    /// The number after which the text numbers its variables (`v<n>`):
    /// a landing pad's routine that names variables of its function's
    /// text numbers its own after them. Not stored.
    #[serde(skip)]
    pub var_number_base: u32,
    /// What a landing pad's routine starts with in its registers, as its
    /// function's text shows it (`pad_entry::apply`), and whether its stack
    /// pointer is placed in that frame: a register it leaves holding the
    /// same is not handed over. Not stored.
    #[serde(skip)]
    pub(crate) entry_held: Option<super::pad_entry::Started>,
    /// The bytes of the frame, by their offsets from the entry stack pointer,
    /// that carry a value between this code and other code of its function
    /// printed on its own (`pad_slots`): no `local_<offset>` or
    /// `buf_<offset>` of this text stands for them. Not stored.
    #[serde(skip)]
    pub(crate) shared_slots: Vec<super::pad_slots::Bytes>,
    /// This is the routine of an x86-64 ELF landing pad, entered in its
    /// function's frame: that function saved the preserved registers before,
    /// so a store of one here is no save. Not stored.
    #[serde(skip)]
    pub(crate) landing_pad: bool,
    /// The width of the integer result when it is narrower than the return
    /// register: every return shows a `setcc` byte written over the x87
    /// status word FNSTSW AX left there (`x87_results::narrow_status_returns`),
    /// which no caller could use, so the function returns the byte alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub integer_result_bits: Option<u16>,
    /// System V: the exits that hand on what a call leaves in the result
    /// registers, unchanged, where that call may return a double (a direct
    /// callee not shown to keep XMM0, a call or jump through a pointer),
    /// when every exit with a value hands on a call's result so. The
    /// function returns what those calls return, whatever its type: the
    /// text declares the result `auto` (`pipeline::unknown_float_returns`).
    /// Not stored.
    #[serde(skip)]
    pub forwarded_returns: Vec<BlockId>,
    /// System V: the returns whose RAX holds a leftover of the function's
    /// other work while XMM0 holds what a call that may return a double
    /// left: either register may be the result. Each with the evidence the text states
    /// (`pipeline::unknown_float_returns`). Not stored.
    #[serde(skip)]
    pub ambiguous_returns: Vec<(BlockId, String)>,
    /// The tail calls whose callee leaves XMM0 as it was: a floating-point
    /// result of the function is what it held there before, not the callee's
    /// (`return_type::kept_over_tail_calls`). Not stored.
    #[serde(skip)]
    pub kept_tail_results: Vec<BlockId>,
    /// The entry stack pointer a return finds in RAX is what a Microsoft
    /// x64 prologue left there (`callee_effects::prologue_copy_returned`),
    /// not a result. Not stored.
    #[serde(skip)]
    pub prologue_copy_returned: bool,
    /// What the function's return type rests on, and what the text says
    /// of it (`return_type::classify`). Not stored.
    #[serde(skip)]
    pub return_claim: Option<super::return_type::Claim>,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

impl Function {
    pub fn value(&self, id: ValueId) -> &Value {
        &self.values[id as usize]
    }

    /// The atomic operation the store `id` prints as, if any.
    pub fn atomic(&self, id: ValueId) -> Option<&super::x86_atomic::Form> {
        self.atomics.iter().find(|form| form.store == id)
    }

    /// Drop the instructions, blocks, values and tables. The entry, the
    /// schema, the status and the boundary confidence stay; what is left
    /// describes no code and is good only for those.
    pub(crate) fn release_body(&mut self) {
        self.insns = Vec::new();
        self.blocks = Vec::new();
        self.values = Vec::new();
        self.vars = Vec::new();
        self.intrinsics = Vec::new();
        self.symbols = Vec::new();
        self.imports = Vec::new();
        self.origins = OriginTable::default();
        self.assumptions = Vec::new();
        self.issues = Vec::new();
        self.fragment_exits = Vec::new();
        self.routine_exits = Vec::new();
    }

    pub fn var_name(&self, var: VarId) -> String {
        match self.vars.get(usize::from(var)).map(|var| &var.variable) {
            Some(Variable::Register { root }) => root.clone(),
            Some(Variable::SegmentBase { segment }) => format!("{segment}_base"),
            Some(Variable::Flags) => "flags".to_owned(),
            Some(Variable::Nzcv) => "nzcv".to_owned(),
            Some(Variable::Memory) => "memory".to_owned(),
            Some(Variable::DirectionFlag) => "df".to_owned(),
            None => format!("var{var}"),
        }
    }

    pub fn has_issue(&self, kind: IssueKind) -> bool {
        self.issues.iter().any(|issue| issue.kind == kind)
    }

    pub fn phi_count(&self) -> usize {
        self.blocks.iter().map(|block| block.phis.len()).sum()
    }

    pub fn unknown_count(&self) -> usize {
        self.values
            .iter()
            .filter(|value| matches!(value.op, Op::Unknown { .. }))
            .count()
    }

    /// Whether computing `id` reads memory or may trap although it is a value
    /// like any other: lanes loaded, or a quotient whose divisor is not a
    /// constant other than zero.
    pub fn may_fault(&self, id: ValueId) -> bool {
        let Op::Intrinsic { name, args } = &self.value(id).op else {
            return false;
        };
        let Some(IntrinsicDef::Value { op }) = self.intrinsics.get(*name as usize) else {
            return false;
        };
        match op {
            ValueOp::LoadLanes { .. } => true,
            ValueOp::Divide { .. } => !args.get(1).is_some_and(
                |&by| matches!(self.value(by).op, Op::Const(number) if number.get() != 0),
            ),
            _ => false,
        }
    }

    /// Values a later pass must keep even when nothing reads them.
    pub fn is_root(&self, id: ValueId) -> bool {
        match &self.value(id).op {
            Op::Store { .. }
            | Op::Aarch64DitWrite { .. }
            | Op::Call(_)
            | Op::OpaqueEffect { .. } => true,
            Op::Load { .. } => self.value(id).for_effect,
            Op::Intrinsic { name, .. } => match self.intrinsics.get(*name as usize) {
                // An effect that writes memory is kept like a store: until
                // memory is partitioned nothing proves the write unread.
                Some(IntrinsicDef::Effect {
                    side_effect,
                    writes,
                    ..
                }) => {
                    *side_effect
                        || writes.iter().any(|&var| {
                            self.vars
                                .get(usize::from(var))
                                .is_some_and(|var| var.class == Class::Mem)
                        })
                }
                _ => false,
            },
            _ => false,
        }
    }

    /// Recompute every value's use count and taint from the operations and
    /// terminators as they are now.
    pub fn recount(&mut self) {
        let _ = self.recount_charging(|_| Ok(()));
    }

    /// The construction pass charges for the same operand count and each
    /// tainted value visited. Leave the function unchanged on exhaustion.
    pub(super) fn recount_charging(
        &mut self,
        mut charge: impl FnMut(u64) -> Result<(), super::limits::LimitHit>,
    ) -> Result<(), super::limits::LimitHit> {
        let count = self.values.len();
        let mut uses = vec![0u32; count];
        let mut edges = 0;
        let mut pending = Vec::new();
        for (index, value) in self.values.iter().enumerate() {
            value.op.for_each_operand(|operand| {
                uses[operand as usize] += 1;
                edges += 1;
            });
            if matches!(value.op, Op::Unknown { .. }) {
                pending.push(index as ValueId);
            }
        }
        // As in SSA construction, charge only for value operands here.
        charge(edges + count as u64)?;
        // Terminators are counted as uses but do not propagate taint. Keep
        // the value-only counts available long enough to build their offsets.
        let mut offsets = Vec::new();
        if !pending.is_empty() {
            offsets.reserve_exact(count + 1);
            offsets.push(0u32);
            let mut offset = 0;
            for &reads in &uses {
                offset += reads;
                offsets.push(offset);
            }
        }
        for block in &self.blocks {
            block
                .term
                .for_each_operand(|operand| uses[operand as usize] += 1);
        }
        if pending.is_empty() {
            for (value, uses) in self.values.iter_mut().zip(uses) {
                value.uses = uses;
                value.tainted = false;
            }
            return Ok(());
        }

        let edge_count = offsets[count];
        let mut users = vec![0u32; edge_count as usize];
        // Fill backwards from the end of each range. Lists retain the
        // forward value order, without a separate cursor array.
        for (index, value) in self.values.iter().enumerate().rev() {
            value.op.for_each_operand(|operand| {
                let end = &mut offsets[operand as usize + 1];
                *end -= 1;
                users[*end as usize] = index as ValueId;
            });
        }
        offsets.copy_within(1.., 0);
        offsets[count] = edge_count;
        let mut tainted = vec![false; count];
        for &id in &pending {
            tainted[id as usize] = true;
        }
        while let Some(value) = pending.pop() {
            let range = offsets[value as usize] as usize..offsets[value as usize + 1] as usize;
            charge(range.len() as u64 + 1)?;
            for &user in &users[range] {
                if !std::mem::replace(&mut tainted[user as usize], true) {
                    pending.push(user);
                }
            }
        }
        for (value, (uses, tainted)) in self.values.iter_mut().zip(uses.into_iter().zip(tainted)) {
            value.uses = uses;
            value.tainted = tainted;
        }
        Ok(())
    }

    /// Check the structural invariants every pass must preserve. Used by
    /// tests and debug assertions; a violation is a bug in a pass.
    pub fn validate(&self) -> Result<(), String> {
        let block_count = self.blocks.len() as u32;
        let value_count = self.values.len() as u32;
        let mut placed = vec![false; self.values.len()];
        if self.blocks.is_empty() {
            return Err("function has no blocks".to_owned());
        }
        for (index, block) in self.blocks.iter().enumerate() {
            let id = index as BlockId;
            if block.idom >= block_count {
                return Err(format!("block {id} has an invalid dominator"));
            }
            let mut successors = Vec::new();
            match &block.term {
                Terminator::Jump(target) => successors.push(*target),
                Terminator::Branch { then_, else_, .. } => successors.extend([*then_, *else_]),
                Terminator::Switch { cases, default, .. } => {
                    successors.extend(cases.iter().map(|&(_, target)| target));
                    successors.extend(default);
                }
                Terminator::IndirectJump { targets, .. }
                | Terminator::Unrecovered { targets, .. } => successors.extend(targets),
                Terminator::Return { .. } | Terminator::TailCall { .. } | Terminator::NoReturn => {}
            }
            successors.sort_unstable();
            successors.dedup();
            let mut recorded = block.succs.clone();
            recorded.sort_unstable();
            if recorded != successors {
                return Err(format!(
                    "block {id} successors disagree with its terminator"
                ));
            }
            for &successor in &block.succs {
                if successor >= block_count || !self.blocks[successor as usize].preds.contains(&id)
                {
                    return Err(format!(
                        "edge {id} -> {successor} lacks a predecessor entry"
                    ));
                }
            }
            for &predecessor in &block.preds {
                if predecessor >= block_count
                    || !self.blocks[predecessor as usize].succs.contains(&id)
                {
                    return Err(format!(
                        "edge {predecessor} -> {id} lacks a successor entry"
                    ));
                }
            }
            for &phi in &block.phis {
                let Some(Op::Phi { inputs, .. }) = self.values.get(phi as usize).map(|v| &v.op)
                else {
                    return Err(format!("block {id} lists a non-phi value {phi} as a phi"));
                };
                let sources: Vec<_> = inputs.iter().map(|&(block, _)| block).collect();
                if sources != block.preds {
                    return Err(format!(
                        "phi {phi} inputs do not match block {id} predecessors"
                    ));
                }
            }
            for &value in block.phis.iter().chain(&block.body) {
                if value >= value_count {
                    return Err(format!("block {id} lists an invalid value {value}"));
                }
                if std::mem::replace(&mut placed[value as usize], true) {
                    return Err(format!("value {value} is placed twice"));
                }
            }
            for &value in &block.body {
                let op = &self.values[value as usize].op;
                if op.is_leaf() || matches!(op, Op::Phi { .. }) {
                    return Err(format!("block {id} body lists leaf or phi value {value}"));
                }
            }
            let mut error = None;
            block.term.for_each_operand(|operand| {
                if operand >= value_count {
                    error = Some(format!(
                        "block {id} terminator reads invalid value {operand}"
                    ));
                }
            });
            if let Some(error) = error {
                return Err(error);
            }
        }
        for (index, value) in self.values.iter().enumerate() {
            let mut error = None;
            value.op.for_each_operand(|operand| {
                if operand >= value_count {
                    error = Some(format!("value {index} reads invalid value {operand}"));
                } else {
                    let read = &self.values[operand as usize].op;
                    if !read.is_leaf() && !placed[operand as usize] {
                        error = Some(format!("value {index} reads unplaced value {operand}"));
                    }
                }
            });
            if let Some(error) = error {
                return Err(error);
            }
            if !value.op.is_leaf() && !placed[index] {
                return Err(format!("value {index} has no position"));
            }
            if value.op.is_leaf() && placed[index] {
                return Err(format!("leaf value {index} has a position"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod layout_tests {
    use super::{Const128, Op, Value};

    /// The value arena is the largest table of a function. Its entries stay
    /// 48 bytes as long as no operation needs more than 24 bytes or an
    /// alignment above 8.
    #[test]
    #[cfg(target_pointer_width = "64")]
    fn a_value_keeps_its_size() {
        assert_eq!(std::mem::size_of::<Const128>(), 16);
        assert_eq!(std::mem::align_of::<Const128>(), 8);
        assert!(std::mem::size_of::<Op>() <= 24);
        assert!(std::mem::size_of::<Value>() <= 48);
    }

    #[test]
    fn a_constant_reads_prints_and_is_stored_as_its_number() {
        for number in [
            0u128,
            1,
            0x1234_5678_9abc_def0,
            u128::from(u64::MAX),
            u128::from(u64::MAX) + 1,
            1 << 127,
            u128::MAX,
        ] {
            let constant = Const128::new(number);
            assert_eq!(constant.get(), number);
            assert_eq!(u128::from(constant), number);
            assert_eq!(Const128::from(number), constant);
            assert!(constant == number);
            assert_eq!(constant & 0xff, number & 0xff);
            assert_eq!(format!("{constant:?}"), format!("{number:?}"));
            assert_eq!(format!("{constant:x}"), format!("{number:x}"));
            assert_eq!(format!("{constant:#x}"), format!("{number:#x}"));
            assert_eq!(
                format!("{:?}", Op::constant(number)),
                format!("Const({number})")
            );
            let stored = serde_json::to_string(&constant).unwrap();
            assert_eq!(stored, serde_json::to_string(&number).unwrap());
            assert_eq!(serde_json::from_str::<Const128>(&stored).unwrap(), constant);
        }
        assert_eq!(Const128::ZERO.get(), 0);
    }
}

#[cfg(test)]
mod recount_tests {
    use crate::decompile::limits::{Budget, Stage};
    use crate::decompile::rules::tests::Sketch;

    use super::*;

    #[test]
    fn counts_duplicate_reads_and_charges_taint_without_partial_updates() {
        for unknown in [false, true] {
            let mut program = Sketch::new();
            let input = if unknown {
                program.unknown(64)
            } else {
                program.int(64)
            };
            let sum = program.bin(BinaryOp::Add, input, input, 64);
            let negated = program.op(Op::Neg(sum), 64);
            program.returns(0, &[sum, negated, input, input]);
            let mut input = program.finish();
            assert_eq!(input.values.len(), 3);
            for value in &mut input.values {
                value.uses = u32::MAX;
                value.tainted = !unknown;
            }

            // Six steps for three values and three value operands. The
            // three tainted lists have lengths two, one, and zero.
            let cost = if unknown { 12 } else { 6 };
            for steps in 0..=cost + 1 {
                let mut actual = input.clone();
                let mut budget = Budget::new(steps);
                budget.enter(Stage::Taint);
                let result = actual.recount_charging(|steps| budget.spend(steps));
                if steps < cost {
                    assert_eq!(result.unwrap_err().stage, Stage::Taint);
                    assert_eq!(actual.values, input.values);
                    assert_eq!(budget.remaining(), 0);
                } else {
                    result.unwrap();
                    assert_eq!(budget.remaining(), steps - cost);
                    assert_eq!(
                        actual
                            .values
                            .iter()
                            .map(|value| (value.uses, value.tainted))
                            .collect::<Vec<_>>(),
                        [(4, unknown), (2, unknown), (1, unknown)]
                    );
                    let persisted = serde_json::to_vec(&actual).unwrap();
                    let mut uncharged = input.clone();
                    uncharged.recount();
                    assert_eq!(serde_json::to_vec(&uncharged).unwrap(), persisted);
                }
            }
        }
    }
}
