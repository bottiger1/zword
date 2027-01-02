//! Call-site recovery over HIR.
//!
//! Two steps bracket simplification. `prepare` runs on the HIR as built: a
//! jump through an observed import slot becomes a tail call, so the state
//! only that jump's unknown continuation could observe is free to be
//! removed. `recover` runs on the simplified HIR and decides, for every
//! call, the name it is printed under and the arguments it shows.
//!
//! Nothing here is observed in the callee. The convention is the one the
//! lifter inferred from the image, and the argument count is a heuristic
//! over the caller's own instructions unless a prototype source supplies
//! one. Each call therefore records where its convention and arity came
//! from, and each argument carries a confidence.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::ir::{BinaryOp, CallConvention, ControlTarget, Effect, FunctionIr, InstructionIr};
use crate::pe_metadata::PeImportTarget;
use crate::ssa::Variable;

use super::abi::{AbiId, MIPS_O32};
use super::confidence::Confidence;
use super::hir::{
    Arg, ArgLoc, Assumption, AssumptionKind, BlockId, BlockKind, CallSite, Class, Function, Issue,
    IssueKind, Op, RetLoc, Target, Terminator, Value, ValueId, Var, VarId,
};
use super::origin::{AssumptionId, Basis, EMPTY_ORIGIN, InsnIx};
use super::pipeline::GraphSideInfo;
pub use super::return_uses::unset_arguments::{Called, UnsetArguments};
use super::ssa_build::integer_return_register;

#[path = "calls_i386.rs"]
pub(super) mod i386;

/// Most stack arguments one call shows, and most stack parameters a header
/// lists: a jump hands on the parameters its function was given, and names
/// them as the header does. A call that passes more shows `?` behind them and
/// makes the function partial. The masks of
/// `callee_reads` hold no more than 16 slots each.
pub const MAX_STACK_ARGUMENTS: usize = 16;
/// In a mask of stack parameter slots a function reads: it reads one past
/// the most a call shows.
pub(super) const PAST_STACK_ARGUMENTS: u32 = 1 << MAX_STACK_ARGUMENTS;
/// In the same mask: it takes the address of one of the slots (a structure
/// passed by value that it indexes or hands on), so that which it reads is not
/// known.
pub(super) const STACK_ARGUMENTS_BY_ADDRESS: u32 = PAST_STACK_ARGUMENTS << 1;
/// In the same mask: it hands on or keeps the address of a slot it also loads
/// (`g + look(&g)`, or `s.a + look(&s)`), so that it may take those behind it.
pub(super) const STACK_ARGUMENT_HANDED: u32 = PAST_STACK_ARGUMENTS << 2;
/// The bits of that mask that name slots.
pub(crate) const STACK_ARGUMENT_SLOTS: u32 = (PAST_STACK_ARGUMENTS << 1) - 1;
/// Stores walked back from a call while looking for its stack arguments.
const MAX_STORE_WALK: usize = 256;
/// Longest callee name printed.
const MAX_NAME_BYTES: usize = 160;
/// The MSVC runtime's frame cookie check, which a call of the shape
/// [`is_stack_check`] tests for goes to.
pub const SECURITY_CHECK_COOKIE: &str = "__security_check_cookie";

/// Where a fact about a call came from.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// A declared prototype of the callee.
    Prototype,
    /// A summary of the callee's own body.
    Summary,
    /// The convention's rules alone.
    AbiDefault,
    /// A guess from the caller's instructions.
    Heuristic,
    Unknown,
}

/// A specific declaration backing a recovered argument count. This says
/// nothing about the call's inferred ABI effects or dynamic target address.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SignatureEvidence {
    /// Exact libobjc import binding plus Clang/LLVM ARC runtime declaration.
    ObjcArcRuntimeContract,
    /// Exact libSystem import binding plus an Apple C declaration.
    DarwinRuntimeDeclaration,
}

/// What a callee is known by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Callee<'a> {
    Import {
        library: &'a str,
        name: Option<&'a str>,
        ordinal: Option<u16>,
    },
    Address(u64),
    /// A pointer slot the call loads its target from, named by a table
    /// other than the PE import table the lifter annotates (a PE
    /// delay-load or IAT slot read by a separate load, an ELF GOT entry, a
    /// Mach-O symbol pointer).
    Slot(u64),
}

/// A declared signature, as far as call recovery uses it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prototype {
    /// Fixed parameters, in convention order.
    pub parameters: u8,
    pub variadic: bool,
    /// Row of the prototype database, or a reserved value for a separately
    /// documented runtime contract (see `callees::objc_arc_runtime_prototype`)
    /// or for a count read from a C++ symbol ([`ITANIUM_EXACT_ROW`]).
    pub row: u32,
}

/// Reserved prototype rows for an argument count read from the callee's
/// Itanium C++ symbol (`callees::itanium_prototype`), which no database
/// row types. `ITANIUM_EXACT_ROW`: exactly `parameters` arguments, as a
/// database row says. `ITANIUM_ONE_MORE_ROW` and `ITANIUM_TWO_MORE_ROW`:
/// at least `parameters`, at most one or two more (a `this` or a hidden
/// result pointer the symbol does not rule out); every one of them is
/// passed in an integer register.
pub const ITANIUM_EXACT_ROW: u32 = u32::MAX - 8;
pub const ITANIUM_ONE_MORE_ROW: u32 = u32::MAX - 9;
pub const ITANIUM_TWO_MORE_ROW: u32 = u32::MAX - 10;

/// The arguments a function of the image takes, from outside its
/// uses of them (`CalleeSource::declared_arguments`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DeclaredArguments {
    /// At least this many integer ones, by its symbols.
    pub least: u8,
    /// At most this many, by its symbols; `None` when they do not say, or
    /// the function is variadic.
    pub most: Option<u8>,
    /// One of those at most is a pointer to a result returned in memory:
    /// a function that returns anything else takes one argument less.
    pub hidden: bool,
    /// A parameter is passed by value in a way the symbols do not say: it
    /// may take none of the registers and any number of stack slots.
    pub by_value: bool,
    /// The same bounds for the XMM argument registers.
    pub floats: u8,
    pub floats_most: Option<u8>,
    /// The argument registers its variadic prologue saves for `va_arg`, as
    /// a mask over [`argument_registers`]; 0 for any other function.
    pub saved: u8,
    /// The ABI itself fixes the parameters, whatever else the code keeps of
    /// its caller's registers (`_Unwind_Resume` saves them all for the
    /// landing pad).
    pub fixed: bool,
}

impl DeclaredArguments {
    /// Whether code that reads the registers `reads`
    /// ([`CalleeSource::argument_reads`]) reads one past the most the
    /// symbols allow: they then do not describe it.
    pub(super) fn passed_by(self, reads: u32, convention: CallConvention) -> bool {
        let past = |reads: u32, most: Option<u8>| {
            most.and_then(|most| reads.checked_shr(most.into()))
                .is_some_and(|past| past != 0)
        };
        let registers = (1 << argument_registers(convention).len()) - 1;
        !self.fixed
            && (past(reads & registers, self.most)
                || past(
                    reads >> super::callee_reads::FLOAT_READS_SHIFT & 0xff,
                    self.floats_most,
                ))
    }
}

/// The width of the `float` or `double` the function a database row declares
/// returns.
fn scalar_width(row: super::protos::Prototype) -> Option<u16> {
    use super::protos::{FloatKind, TypeKind};
    match row.return_type().resolved().kind() {
        TypeKind::Float(FloatKind::Float) => Some(32),
        TypeKind::Float(FloatKind::Double) => Some(64),
        _ => None,
    }
}

/// The width of the `float` or `double` the C library declares its function
/// `name` to return.
pub(super) fn library_scalar(name: &str) -> Option<u16> {
    use super::protos::{Family, lookup_exact};
    Family::ALL
        .into_iter()
        .find_map(|family| scalar_width(lookup_exact(family, name)?))
}

impl Prototype {
    /// Whether the database row declares a floating-point result, which
    /// the callee leaves in the first vector register.
    pub fn returns_float(self) -> bool {
        super::protos::by_row_id(super::protos::RowId(self.row)).is_some_and(|row| {
            matches!(
                row.return_type().resolved().kind(),
                super::protos::TypeKind::Float(_)
            )
        })
    }

    /// The width of the `float` or `double` the callee is declared to
    /// return; `None` where it is not shown to be the declared function.
    fn scalar_result(self) -> Option<u16> {
        if self.only_named() {
            return None;
        }
        scalar_width(super::protos::by_row_id(super::protos::RowId(self.row))?)
    }

    /// The registers of the parameters where the row declares one of them a
    /// floating-point number ([`declared_numbers`]): the parameters are then
    /// no sequence of integer registers.
    pub(super) fn numbers(
        self,
        convention: CallConvention,
    ) -> Option<Vec<(&'static str, Option<FloatLane>)>> {
        declared_numbers(
            convention,
            super::protos::by_row_id(super::protos::RowId(self.row))?,
        )
    }

    /// Whether the count comes from a database row whose function has no
    /// `...`: the callee is not shown to be the function the row declares,
    /// and its parameters are only the least the call takes
    /// (`callees::database_prototype_for`).
    pub(super) fn only_named(self) -> bool {
        self.variadic
            && super::protos::by_row_id(super::protos::RowId(self.row))
                .is_some_and(|row| !row.is_variadic())
    }

    /// The prototype, unless it declares a floating-point parameter: what
    /// takes the parameters for the integer registers in order.
    pub fn of_integers(self) -> Option<Self> {
        let floats = super::protos::by_row_id(super::protos::RowId(self.row)).is_some_and(|row| {
            row.params().any(|param| {
                matches!(
                    param.ty.resolved().kind(),
                    super::protos::TypeKind::Float(_)
                )
            })
        });
        (!floats).then_some(self)
    }

    /// A count read from a C++ symbol (see [`ITANIUM_EXACT_ROW`]): it says
    /// nothing about types or the result.
    pub fn from_itanium_symbol(self) -> bool {
        (ITANIUM_TWO_MORE_ROW..=ITANIUM_EXACT_ROW).contains(&self.row)
    }

    /// The least and the most arguments of a count a C++ symbol leaves
    /// open; `None` for an exact one.
    fn open_bounds(self) -> Option<(usize, usize)> {
        let more = match self.row {
            ITANIUM_ONE_MORE_ROW => 1,
            ITANIUM_TWO_MORE_ROW => 2,
            _ => return None,
        };
        let least = usize::from(self.parameters);
        Some((least, least + more))
    }
}

/// A register-specific Objective-C ARC helper imported through a verified
/// Mach-O stub. The written integer result is only modeled for retain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObjcArcRegister {
    pub index: u8,
    pub retain: bool,
}

impl ObjcArcRegister {
    pub(crate) fn register(self) -> Option<&'static str> {
        match self.index {
            0..=15 | 19..=28 => Some(AARCH64_REGISTER_NAMES[usize::from(self.index)]),
            _ => None,
        }
    }

    pub(crate) fn from_symbol(raw: &str) -> Option<Self> {
        let (suffix, retain) = match raw.strip_prefix("_objc_retain_x") {
            Some(suffix) => (suffix, true),
            None => (raw.strip_prefix("_objc_release_x")?, false),
        };
        let index = suffix.parse::<u8>().ok()?;
        let contract = Self { index, retain };
        let register = contract.register()?;
        (register.strip_prefix('x') == Some(suffix)).then_some(contract)
    }
}

const AARCH64_REGISTER_NAMES: [&str; 29] = [
    "x0", "x1", "x2", "x3", "x4", "x5", "x6", "x7", "x8", "x9", "x10", "x11", "x12", "x13", "x14",
    "x15", "x16", "x17", "x18", "x19", "x20", "x21", "x22", "x23", "x24", "x25", "x26", "x27",
    "x28",
];

pub(super) fn objc_arc_direct_target(instruction: &InstructionIr) -> Option<u64> {
    match instruction.effects.as_slice() {
        [
            Effect::AbiCall {
                target: ControlTarget::Direct { address },
                convention: CallConvention::Aapcs64,
                ..
            },
        ] => Some(*address),
        _ => None,
    }
}

pub(super) fn objc_arc_calls(
    ir: &FunctionIr,
    callees: &dyn CalleeSource,
) -> BTreeMap<u64, ObjcArcRegister> {
    let mut targets = BTreeMap::new();
    for insn in ir.blocks.iter().flat_map(|block| &block.instructions) {
        if let Some(address) = objc_arc_direct_target(insn)
            && let Some(contract) = callees.objc_arc_register(address)
            && contract.register().is_some()
        {
            targets.insert(insn.address, contract);
        }
    }
    targets
}

/// The seam through which facts from outside the function reach call
/// recovery: symbol names and declared prototypes. The default knows
/// nothing, so a function decompiled without any index gets the same
/// output wherever it is decompiled.
/// Where the arguments a symbol says are pointers start in
/// [`CalleeSource::low_arguments`].
pub const POINTER_ARGUMENTS_SHIFT: u32 = 8;
/// Where the arguments used past their low 16 bits start in the same answer.
pub const WORD_ARGUMENTS_SHIFT: u32 = 16;

pub trait CalleeSource {
    /// Whether `address` is an import with no body in the image: an import
    /// slot, a PLT entry or an import stub that no relocation binds to a
    /// function the image defines, or code that only jumps through a
    /// pointer slot no relocation binds to one (an IPLT entry, a
    /// trampoline through a function pointer variable). What it takes is
    /// not known.
    fn unbound_import(&self, _address: u64) -> bool {
        false
    }

    /// The name of the function that starts at `address`.
    fn name(&self, _address: u64) -> Option<String> {
        None
    }

    /// Whether `address` follows an `int3` byte: compilers and linkers pad
    /// between functions so (MSVC aligns a leaf to 8 bytes as well), and
    /// code there may start a function whether or not a table names it.
    /// A compiler also puts one after a call that does not return, so the
    /// answer says "may": what such code sets for a return settles
    /// nothing.
    fn after_padding(&self, _address: u64) -> bool {
        false
    }

    /// The exclusive end the image's tables declare for the function that
    /// starts at `entry` (an unwind row, a symbol size, a frame
    /// description): code below it is the function's own.
    fn declared_end(&self, _entry: u64) -> Option<u64> {
        None
    }

    /// A name inferred for the function at `address` rather than read from
    /// a name table (a PE vtable slot, `callees::vtable_slots`). It labels
    /// the call only: the callee stays an address, and nothing else that
    /// [`name`](Self::name) decides (tail calls, conventions) follows it.
    fn inferred_name(&self, _address: u64) -> Option<String> {
        None
    }

    /// The name of the import bound to the pointer slot at `slot`.
    fn slot_name(&self, _slot: u64) -> Option<String> {
        None
    }

    /// A Control Flow Guard dispatch the load configuration does not name
    /// starts at `address`: a routine that is `jmp rax`, or a `jmp [slot]`
    /// thunk through a [`guard_dispatch_slot`](Self::guard_dispatch_slot).
    /// Only semantic row 81 and later ask.
    fn guard_dispatch_start(&self, _address: u64) -> bool {
        false
    }

    /// A read-only pointer slot whose file value is the address of a
    /// routine that is `jmp rax`: `__guard_dispatch_icall_fptr` in an image
    /// without a load configuration (bootmgfw.efi). Only row 81 and later.
    fn guard_dispatch_slot(&self, _slot: u64) -> bool {
        false
    }

    /// A loader-authenticated Mach-O slot names the exact Darwin ARM64
    /// stack-check import and supports its documented return contract.
    fn darwin_stack_check_slot(&self, _slot: u64) -> bool {
        false
    }

    /// What an inferred name of the function at `address`
    /// ([`inferred_name`](Self::inferred_name)) rests on: `vtable_slot`,
    /// `entry_argument`, or `libid:<rule>` for a routine identified from
    /// its code.
    fn name_evidence(&self, _address: u64) -> Option<String> {
        None
    }

    /// What library code the start at `address` resembles without an exact
    /// match naming it (`memcpy (set <name>)`, `one of a, b (set <name>)`):
    /// evidence the text lists, never a name.
    fn library_resemblance(&self, _address: u64) -> Option<String> {
        None
    }

    /// The function's own name, when a table that names functions (a
    /// symbol table, the export directory, Go's function table,
    /// Objective-C metadata) gives it one; not the name a stub or thunk
    /// forwards to, and not an inferred one. The definition is printed
    /// under it.
    fn defined_name(&self, _address: u64) -> Option<String> {
        None
    }

    /// The delay-load import reached by a jump to `merge` with the
    /// address of the import's address table row `row` in rax, when
    /// `merge` is a module's tail-merge routine (see
    /// `callees::Builder::pe_delay_thunks`).
    fn delay_target(&self, _merge: u64, _row: u64) -> Option<String> {
        None
    }

    /// The tail merge and the address table row of the delay-load thunk
    /// that starts at `entry` (decoded by the name source).
    fn delay_thunk(&self, _entry: u64) -> Option<(u64, u64)> {
        None
    }

    /// The imported data object bound to the pointer slot at `slot` (an
    /// ELF `STT_OBJECT` import): the slot holds the variable's address.
    fn data_slot_name(&self, _slot: u64) -> Option<String> {
        None
    }

    fn prototype(&self, _callee: &Callee<'_>) -> Option<Prototype> {
        None
    }

    /// A documented void result of an exactly bound runtime import. The
    /// caller's return register is still clobbered, but it is not a value
    /// returned by the callee.
    fn returns_void(&self, _callee: &Callee<'_>) -> bool {
        false
    }

    /// The name of an import (`Callee::Import`, the import a slot binds,
    /// `Callee::Slot`, or an import stub at `Callee::Address`) when every
    /// symbol naming it is an Itanium C++ symbol that says it returns
    /// nothing under the image's ABI: a `void` result the symbol encodes,
    /// an `operator delete`, or a constructor or destructor where the ABI
    /// leaves no result (`classes::demangle::itanium_no_result`). Only an
    /// import's name is proof of what a call runs (the loader binds it by
    /// name); a function the image defines may share its code with
    /// functions that return a value (identical-code folding), so its
    /// symbols answer nothing.
    fn symbol_no_result(&self, _callee: &Callee<'_>) -> Option<String> {
        None
    }

    /// An original Mach-O stub's verified binding to a libobjc ARC helper.
    fn objc_arc_register(&self, _address: u64) -> Option<ObjcArcRegister> {
        None
    }

    /// What the tables say starts at `address`, for deciding whether a jump
    /// there leaves the function (see `tailcall::trim`). By default every
    /// named start is a function under the image's convention.
    fn start(&self, address: u64) -> Option<Start> {
        self.name(address).map(|_| Start::Function)
    }

    /// The Objective-C selector held by the selector-reference slot at
    /// `slot` (objc-swift track: see `crate::objc`), for printing a message
    /// send with its selector.
    fn objc_selector(&self, _slot: u64) -> Option<String> {
        None
    }

    /// The Objective-C class a class-reference slot names (objc-swift
    /// track), shown beside a runtime call's argument loaded from it.
    fn objc_class_ref(&self, _slot: u64) -> Option<String> {
        None
    }

    /// The argument registers of `convention` that the function of the
    /// image at `address` reads before writing them, as a mask over
    /// [`argument_registers`] (bit `i` for the `i`th register), read from
    /// the callee's own instructions (see `callee_reads`). Asked only for a
    /// direct call under a C convention for which neither a prototype nor
    /// the caller's own writes give an argument.
    fn argument_reads(&self, _address: u64, _convention: CallConvention) -> Option<u32> {
        None
    }

    /// What a direct call to `address` under `convention` (System V or
    /// Microsoft x64) leaves in XMM0 and XMM1 (`callee_reads::FloatResults`):
    /// the callee's own value, or the value the register held before the
    /// call. A compiler that knows the callee's code may keep a value in a
    /// result register across a call that does not write it (GCC's
    /// `-fipa-ra`, MSVC's and clang's `__chkstk`), so only the callee's
    /// code says which. An import, which no compiler sees into, leaves the
    /// convention's: written. `None` when nothing is known.
    fn float_results(
        &self,
        _address: u64,
        _convention: CallConvention,
    ) -> Option<super::callee_reads::FloatResults> {
        None
    }

    /// The stack parameters of `convention` that the function of the image
    /// at `address` loads and never stores, as a mask over the slots above
    /// the convention's incoming stack base (bit `k` for the slot `k` words
    /// up: entry RSP + 0x28 + 8k under Microsoft x64), read from the
    /// callee's own instructions (see `callee_reads`). A lower bound. Asked
    /// only for a direct call without a prototype: under Microsoft x64
    /// when the caller stored the first stack argument slot, under System
    /// V when the caller set all six integer argument registers.
    fn stack_argument_reads(&self, _address: u64, _convention: CallConvention) -> Option<u32> {
        None
    }

    /// Whether the function of the image at `address` is proven not to read
    /// what RAX holds when it is called: neither its code nor that of the
    /// functions it calls or jumps to before it writes the register
    /// (`callee_reads::StoredReads::ignores_rax`).
    fn ignores_rax(&self, _address: u64, _convention: CallConvention) -> bool {
        false
    }

    /// Whether the function of the image at `address`, or one it jumps to
    /// in tail position, jumps through a pointer to a destination it does
    /// not know with its caller's stack arguments still in place
    /// (`callee_reads::BodyReads::unknown_exit`): that destination may
    /// load any of them, so `stack_argument_reads` is no bound on what the
    /// call takes there.
    fn hands_on_stack(&self, _address: u64, _convention: CallConvention) -> bool {
        false
    }

    /// The argument registers of `convention`, as a mask over
    /// [`argument_registers`], that the function of the image at
    /// `address`, or one it jumps to in tail position, hands on still
    /// holding what it received to a destination whose reads are not
    /// known (a jump through a pointer, a retpoline, an import's entry;
    /// `callee_reads::resolve_handed_unknown`): that destination may take
    /// them as arguments. 0 when none is known.
    fn handed_unknown(&self, _address: u64, _convention: CallConvention) -> u32 {
        0
    }

    /// How many integer arguments the function of the image at `address`
    /// takes by its own C++ symbols, and the registers its variadic
    /// prologue saves (System V and Microsoft x64); `None` when neither
    /// says anything.
    fn declared_arguments(
        &self,
        _address: u64,
        _convention: CallConvention,
    ) -> Option<DeclaredArguments> {
        None
    }

    /// The argument registers some direct call of the function of this image
    /// at `address` leaves unset, so that they pass it nothing
    /// (`return_uses::unset_arguments`). A register not given is not known to
    /// pass something.
    fn unset_arguments(&self, _address: u64, _convention: CallConvention) -> UnsetArguments {
        UnsetArguments::default()
    }

    /// The volatile registers that a call of the function of the image at
    /// `address` under `convention` (System V or Microsoft x64) is proven to
    /// leave as they were, as `register_flow` numbers them: neither the
    /// function nor anything it calls writes them. A compiler that knows the
    /// callee keeps values in them across the call. Bit
    /// `register_flow::UNTOUCHED_SHIFT + N` stands for XMM register N that
    /// none of them reads either (see `register_flow::left_alone` for XMM0).
    fn left_alone(&self, _address: u64, _convention: CallConvention) -> u32 {
        0
    }

    /// The integer argument registers of `convention` that no code a call
    /// of the function of the image at `address` reaches reads as an
    /// argument, and those that some does
    /// (`callee_reads::resolve_argument_uses`), and the registers a call
    /// destroys: each bit is proven, none
    /// where nothing is known.
    fn argument_uses(
        &self,
        _address: u64,
        _convention: CallConvention,
    ) -> super::callee_reads::ArgumentUses {
        super::callee_reads::ArgumentUses::default()
    }

    /// The widths the function of the image at `address` loads its stack
    /// parameters of `convention` at, packed as
    /// `callee_reads::resolve_stack_widths` gives them: which slots it may
    /// load past their low 32 bits, an upper bound (a slot the function
    /// may hand on to code that is not known is one), and which it loads
    /// only within their low 16 or 8 bits. `None` when nothing is known.
    fn stack_argument_widths(&self, _address: u64, _convention: CallConvention) -> Option<u64> {
        None
    }

    /// The integer argument registers of `convention` (by position) of
    /// which the function of the image at `address`, and every one it hands
    /// them on to, is proven to use no more than the low 32 bits
    /// (`callee_reads::resolve_wide_arguments`): none where nothing is known.
    /// From bit [`POINTER_ARGUMENTS_SHIFT`] on, those its symbol says are
    /// pointers or references, which are none of the others; from bit
    /// [`WORD_ARGUMENTS_SHIFT`] on, those of the first it is shown to use
    /// one of the bits 16 to 31 of.
    fn low_arguments(&self, _address: u64, _convention: CallConvention) -> u32 {
        0
    }

    /// The signature the text of the function of the image at `address`
    /// gives itself when it is decompiled on its own under `profile`: the
    /// library types of its parameters and result, and whether it is
    /// declared `void` (the callee-types layer, see
    /// `library_types::BodySignature`). Asked only for a direct call that
    /// no prototype types. The answer must be a function of the image,
    /// the address and the profile alone.
    fn body_signature(
        &self,
        _address: u64,
        _profile: &'static super::profile::SemanticProfile,
    ) -> Option<std::sync::Arc<super::library_types::BodySignature>> {
        None
    }

    /// What the callers in the image do with what the function at
    /// `address` leaves in its result registers (the return-types layer,
    /// see `return_uses::CallerIndex::result_use`): the call sites and the
    /// jumps to its entry, and which registers some of them read (`reads`,
    /// `None` when none does), or that only the loader's lifecycle arrays
    /// reach it. Evidence for `return_type::classify`, never proof. Asked
    /// only under that layer. The answer must be a function of the image
    /// and the address alone.
    fn unread_result(
        &self,
        _address: u64,
    ) -> Option<std::sync::Arc<super::return_uses::UnreadResult>> {
        None
    }

    /// What the direct calls of the function at `address` do with what it
    /// leaves in RAX and XMM0 (`CallerIndex::direct_reads`). For guesses only: a
    /// caller may ignore a result, and code outside the image may call the
    /// function. A function of the image and the address alone.
    fn direct_reads(&self, _address: u64) -> super::return_uses::DirectReads {
        super::return_uses::DirectReads::Unknown
    }

    /// Whether some direct caller of the function at `address` reads more
    /// of what it leaves in XMM0 than the low lane of `lane_bits`
    /// (`CallerIndex::xmm0_vector_read`), or a decorated name says that the
    /// function returns a vector. A function of the image, the address and
    /// the width alone.
    fn xmm0_vector_read(&self, _address: u64, _lane_bits: u16) -> bool {
        false
    }

    /// Whether some caller of the function at `address` the image shows is
    /// not proven to use only the low lane of `lane_bits` of XMM0
    /// (`CallerIndex::xmm0_vector_possible`), or a decorated name says that
    /// it returns a vector. A function of the image, the address and the
    /// width alone.
    fn xmm0_vector_possible(&self, _address: u64, _lane_bits: u16) -> bool {
        false
    }

    /// Whether some direct caller of the function at `address` reads the XMM1
    /// it leaves (`CallerIndex::xmm1_read`). A function of the image and the
    /// address alone.
    fn xmm1_read(&self, _address: u64) -> bool {
        false
    }

    /// Whether the image's code clears call-used registers before its
    /// returns (`CallerIndex::clears_call_used`). A function of the image
    /// alone.
    fn clears_call_used(&self) -> bool {
        false
    }

    /// The NUL-terminated string a read-only string section of the image
    /// holds starting at `address` (observed bytes), and whether it is
    /// UTF-16. A call argument equal to the address is printed as the
    /// string's literal.
    fn string_at(&self, _address: u64) -> Option<(String, bool)> {
        None
    }

    /// The name a symbol table gives the data object at `address`, shown
    /// beside a call argument equal to it.
    fn data_name(&self, _address: u64) -> Option<String> {
        None
    }

    /// The function that starts at `address`, for printing a constant
    /// address of code as its name (`literals`, readable-structure layer):
    /// the name to print and whether the start is only inferred (by
    /// discovery, not by a table of the image).
    fn function_start(&self, _address: u64) -> Option<(String, bool)> {
        None
    }

    /// The image's read-only strings and named data, for printing constant
    /// addresses as what they point at (`literals`).
    fn constant_literals(&self) -> Option<&dyn super::literals::LiteralSource> {
        None
    }

    /// What the image holds at `address`, for printing a constant address
    /// no constant-literal rule names (the names layer, `super::names`):
    /// an import thunk, an indirect-branch landing, a constant `CFString`,
    /// or a mapped section that is not executable.
    fn address_name(&self, _address: u64) -> Option<super::names::AddressName> {
        None
    }

    /// What a plain number in the image's code may be
    /// (`super::address_constants`).
    fn address_model(&self) -> super::address_constants::AddressModel {
        super::address_constants::AddressModel::Unexamined
    }

    /// Whether the loader writes an address to the field at `field` (a
    /// relocation of the image is for exactly this place).
    fn address_field(&self, _field: u64) -> bool {
        false
    }

    /// The note on the image resource a resource-loading call names, or the
    /// image facts it needs (`resource_calls`; `query` packs kind and IDs).
    fn resource_note(&self, _query: u64) -> Option<String> {
        None
    }

    /// The function whose code the function at `entry` is a part of, when
    /// a table of the image says so (a chained PE x64 unwind row, an x86-64
    /// ELF cold part), and whether that function's own graph reaches
    /// `entry`. A line before the part's own text names the owner
    /// (`pipeline`). The answer must be a function of the image and the
    /// address alone.
    fn part_owner(&self, _entry: u64) -> Option<PartOwner> {
        None
    }

    /// Whether the image shows that the function at `entry` is entered by a
    /// call, is no part, landing pad or funclet of another, and never goes on
    /// after other code has run in its frame
    /// ([`crate::entered_by_call::never_resumed`]). `code` are the ranges of its
    /// instructions, which follow from the entry; the answer must be a function
    /// of the image and the address alone.
    fn never_resumed(&self, _entry: u64, _code: &[(u64, u64)]) -> bool {
        false
    }
}

/// The function a part of another function belongs to
/// ([`CalleeSource::part_owner`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartOwner {
    /// The owner's entry, as the image's tables state it.
    pub owner: u64,
    /// Whether the owner's graph reaches the part's first instruction. Its
    /// text may still leave the part's code out, in full or in places.
    pub covered: bool,
    /// What makes it a part.
    pub kind: PartKind,
}

/// The table that makes code a part of another function
/// ([`PartOwner::kind`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartKind {
    /// A PE x64 unwind row chained to the owner's.
    ChainedUnwind,
    /// An x86-64 ELF unwind row that starts in a frame entered elsewhere,
    /// jumped into by the owner's row alone (`crate::elf_cold_parts`);
    /// `landing_pad` when one of the owner's landing pads jumps into it.
    ColdPart { landing_pad: bool },
}

impl PartKind {
    /// The encoding of a recorded answer: bits 1 and 2 of its byte.
    pub fn code(self) -> u8 {
        match self {
            Self::ChainedUnwind => 0,
            Self::ColdPart { landing_pad: false } => 1,
            Self::ColdPart { landing_pad: true } => 2,
        }
    }

    pub fn from_code(code: u8) -> Option<Self> {
        Some(match code {
            0 => Self::ChainedUnwind,
            1 => Self::ColdPart { landing_pad: false },
            2 => Self::ColdPart { landing_pad: true },
            _ => return None,
        })
    }
}

/// What a name table says starts at an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    /// A function under the image's convention.
    Function,
    /// A function Go's function table lists: compiled Go code, entered
    /// through its register convention.
    Go,
    /// A part of another function the compiler split off under its own
    /// symbol (GCC's and LLVM's `name.cold`): it runs in that function's
    /// frame and jumps back into it, so a jump to it is not a call.
    Fragment,
}

/// Whether a symbol names a part a compiler split off another function:
/// GCC's `f.cold`, `f.cold.N` and LLVM's hot/cold splitting `f.cold.N`.
pub fn is_split_fragment(raw: &str) -> bool {
    raw.split('.').skip(1).any(|part| part == "cold")
}

/// A callee source without names or prototypes.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoCallees;

impl CalleeSource for NoCallees {}

/// The convention the lifter assumes for calls in an image, by format and
/// architecture. It mirrors the IR's own table, which is not exported.
pub fn convention_for_image(format: &str, architecture: &str) -> Option<CallConvention> {
    match (format, architecture) {
        ("elf" | "macho", "x86_64") => Some(CallConvention::SysvAmd64),
        ("pe", "x86_64") => Some(CallConvention::MicrosoftX64),
        ("elf" | "pe" | "macho", isa) if crate::aarch64::is_aarch64(isa) => {
            Some(CallConvention::Aapcs64)
        }
        ("elf", crate::riscv::RV64_ARCHITECTURE) => Some(CallConvention::RiscvLp64),
        ("elf", architecture) => crate::power::Variant::for_architecture(architecture)
            .map(crate::power_ir::convention)
            .or_else(|| {
                crate::sparc::Variant::for_architecture(architecture)
                    .map(crate::sparc_ir::convention)
            })
            .or_else(|| {
                (architecture == crate::avr::ARCHITECTURE).then_some(CallConvention::AvrGcc)
            })
            .or_else(|| {
                crate::xtensa::is_xtensa(architecture)
                    .then(|| crate::xtensa_ir::convention(architecture))
            })
            .or_else(|| {
                crate::mips64::Variant::for_architecture(architecture)
                    .map(crate::mips64_ir::convention)
            }),
        _ => None,
    }
}

/// Go's register convention (`ABIInternal`) on an architecture.
pub fn go_register_convention(architecture: &str) -> Option<CallConvention> {
    match architecture {
        "x86_64" => Some(CallConvention::GoInternalAmd64),
        isa if crate::aarch64::is_aarch64(isa) => Some(CallConvention::GoInternalArm64),
        _ => None,
    }
}

/// The convention a function's own interface is summarised under: Go's
/// register convention for a function the Go runtime tables list as the
/// caller of one of its calls, and the image's convention otherwise.
pub fn function_convention(
    ir: &FunctionIr,
    side: Option<&GraphSideInfo>,
) -> Option<CallConvention> {
    let side = side?;
    // This model describes the current MIPS function's interface. Call sites
    // get their convention only from the delayed-transfer lifter, which knows
    // when the target and the entire delay pair support that assumption.
    if ir.schema_version >= crate::ir::MIPS_O32_IR_SCHEMA_VERSION
        && AbiId::default_for(&side.format, &side.architecture) == Some(AbiId::MipsO32)
    {
        return Some(CallConvention::MipsO32);
    }
    let go = ir
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .flat_map(|instruction| &instruction.effects)
        .any(|effect| {
            matches!(effect, Effect::AbiCall {
                convention: CallConvention::GoInternalAmd64 | CallConvention::GoInternalArm64,
                go_evidence: Some(evidence),
                ..
            } if evidence.caller_entry == ir.entry)
        });
    match go {
        true => go_register_convention(&side.architecture),
        false
            if ir.schema_version >= crate::ir::I386_ABI_IR_SCHEMA_VERSION
                && side.format == "pe"
                && side.architecture == "i386" =>
        {
            Some(crate::x86_32_abi::own_convention(ir))
        }
        false => convention_for_image(&side.format, &side.architecture),
    }
}

/// Whether call recovery names what a call under `convention` leaves in
/// its first integer result register as a result of the call: the C
/// conventions' return register, and the first of Go's result registers
/// (see `ssa_build::integer_return_register`, where both are named).
pub fn names_integer_result(convention: CallConvention) -> bool {
    integer_return_register(convention).is_some()
}

/// Assume Go's register convention at every call from Go code whose callee
/// the runtime tables do not prove to use it. Returns how many calls
/// changed.
///
/// The lifter proves the convention of a direct call only when the
/// callee's table entry carries argument-liveness data, which the Go
/// compiler emits for few functions; every other call from a function the
/// table lists is `GoUnresolved`, which preserves nothing, not even the
/// stack pointer. The tables the lifter reads exist only from Go 1.18 on,
/// and from Go 1.17 on amd64 and Go 1.18 on arm64 compiled Go code calls
/// every function through its `ABIInternal` entry: an assembly function
/// with the stack convention is reached through a generated wrapper that
/// has the register one, and an indirect call (a closure or an interface
/// method) always uses it. So every such call is taken to follow
/// `ABIInternal`. This is an assumption about the callee, like the C
/// convention assumed in C code: the call keeps its Go evidence, which
/// still has no proven callee, and the built function records the
/// convention as inferred rather than unresolved.
pub fn assume_go_register_abi(ir: &mut FunctionIr, side: Option<&GraphSideInfo>) -> u32 {
    let Some(assumed) = side.and_then(|side| go_register_convention(&side.architecture)) else {
        return 0;
    };
    // Go's stack-growth call (`call runtime.morestack*; jmp entry`)
    // restarts the function and returns no result: it stays unresolved,
    // for the builder to treat as the restart it is (see
    // `ssa_build`, `Plan::restarts`). A block whose last instruction
    // jumps to the entry, or whose only successor is such a jump alone,
    // holds one.
    let entry = ir.entry;
    let jumps_to_entry = |instructions: &[crate::ir::InstructionIr]| {
        instructions
            .last()
            .and_then(|last| super::tailcall::jump_destination(&last.effects))
            == Some(entry)
    };
    let restarting: Vec<bool> = ir
        .blocks
        .iter()
        .map(|block| {
            jumps_to_entry(&block.instructions)
                || matches!(block.successors[..], [next] if ir.blocks.iter().any(|other| {
                    other.start == next
                        && other.instructions.len() == 1
                        && jumps_to_entry(&other.instructions)
                }))
        })
        .collect();
    let mut changed = 0;
    for (block, restarts) in ir.blocks.iter_mut().zip(restarting) {
        if restarts {
            continue;
        }
        for instruction in &mut block.instructions {
            for effect in &mut instruction.effects {
                if let Effect::AbiCall {
                    convention,
                    go_evidence: Some(_),
                    ..
                } = effect
                    && *convention == CallConvention::GoUnresolved
                {
                    *convention = assumed;
                    changed += 1;
                }
            }
        }
    }
    changed
}

/// Turn the unknown `id` of register `var` into the integer result of the
/// call `call` in block `block`, placed right after the call and its
/// other results. The caller recounts uses.
fn make_result(
    function: &mut Function,
    block: usize,
    call: ValueId,
    id: ValueId,
    var: VarId,
) -> bool {
    let body = &mut function.blocks[block].body;
    let Some(mut at) = body.iter().position(|&value| value == call) else {
        return false;
    };
    at += 1;
    while at < body.len()
        && matches!(&function.values[body[at] as usize].op,
            Op::CallResult { call: of, .. } | Op::Result { of, .. } if *of == call)
    {
        at += 1;
    }
    body.insert(at, id);
    let value = &mut function.values[id as usize];
    value.op = Op::CallResult {
        call,
        loc: RetLoc::Integer(var),
    };
    value.basis = Basis::Assumed;
    true
}

/// What a Go runtime routine with its own register contract changes, by
/// the routine's name in Go's function table: the registers it does not
/// preserve and the one it returns its result in.
///
/// The write barrier entry points (`runtime.gcWriteBarrier1` through
/// `runtime.gcWriteBarrier8`, Go 1.21 and later) do not follow the Go ABI:
/// by their own documentation in the runtime's assembly they reserve
/// buffer space for the write barrier and return a pointer to it in R25 on
/// arm64 and R11 on amd64, and clobber no other general-purpose register
/// except R27 on arm64; the call itself clobbers LR. The older single
/// `runtime.gcWriteBarrier` takes the slot and value in registers, returns
/// nothing and clobbers no general-purpose register.
///
/// `name` is the name as a callee source prints it, where the table's
/// `runtime.gcWriteBarrier2` reads `runtime_gcWriteBarrier2` (see
/// `callees::c_identifier`); both spellings are accepted. The caller makes
/// sure the name comes from Go's function table.
fn go_runtime_contract(
    name: &str,
    convention: CallConvention,
) -> Option<(&'static [&'static str], Option<&'static str>)> {
    // `runtime.spillArgs` (asm_arm64.s, asm_amd64.s) stores the integer
    // and floating-point argument registers to the buffer R20 (amd64: R12)
    // points to and changes no register: only the link register the call
    // itself writes.
    let base = name
        .strip_suffix(".abi0")
        .or_else(|| name.strip_suffix("_abi0"))
        .unwrap_or(name);
    if matches!(base, "runtime.spillArgs" | "runtime_spillArgs") {
        return match convention {
            CallConvention::GoInternalArm64 => Some((&["x30"], None)),
            CallConvention::GoInternalAmd64 => Some((&[], None)),
            _ => None,
        };
    }
    let rest = name
        .strip_prefix("runtime.gcWriteBarrier")
        .or_else(|| name.strip_prefix("runtime_gcWriteBarrier"))?;
    let numbered = match rest {
        "" => false,
        digit if digit.len() == 1 && matches!(digit.as_bytes()[0], b'1'..=b'8') => true,
        _ => return None,
    };
    match (convention, numbered) {
        (CallConvention::GoInternalArm64, true) => {
            Some((&["x16", "x17", "x25", "x27", "x30"], Some("x25")))
        }
        (CallConvention::GoInternalArm64, false) => Some((&["x16", "x17", "x30"], None)),
        (CallConvention::GoInternalAmd64, true) => Some((&["r11"], Some("r11"))),
        (CallConvention::GoInternalAmd64, false) => Some((&[], None)),
        _ => None,
    }
}

/// Let the general-purpose registers a Go runtime routine with its own
/// register contract preserves (see [`go_runtime_contract`]) pass through
/// calls to it, and name the register it returns its result in as the
/// call's result. Returns how many calls were treated so.
///
/// The builder left every register the assumed `ABIInternal` does not
/// preserve unknown after such a call, and the first result register as
/// its result. A register the routine preserves holds after the call what
/// it held before, which the call's argument list records for every input
/// register of the convention; reads of the unknown, or of the named
/// result, are replaced by that value. This is an assumption about the
/// callee, as the convention is, read from the routine's name.
pub fn keep_go_runtime_registers(function: &mut Function, callees: &dyn CalleeSource) -> u32 {
    // By call instruction: the call, what each kept register held before
    // it, and the register of its result.
    let mut calls: HashMap<InsnIx, (ValueId, Vec<(VarId, ValueId)>, Option<VarId>)> =
        HashMap::new();
    let mut blocks: HashMap<ValueId, usize> = HashMap::new();
    for (index, block) in function.blocks.iter().enumerate() {
        for &id in &block.body {
            let value = function.value(id);
            let Op::Call(site) = &value.op else {
                continue;
            };
            let (Target::Direct { address }, Some(convention)) = (site.target, site.convention)
            else {
                continue;
            };
            // Only a routine Go's function table names has the runtime's
            // contract.
            if callees.start(address) != Some(Start::Go) {
                continue;
            }
            let Some((clobbered, result)) = callees
                .name(address)
                .and_then(|name| go_runtime_contract(&name, convention))
            else {
                continue;
            };
            let kept: Vec<(VarId, ValueId)> = site
                .args
                .iter()
                .filter_map(|arg| {
                    let ArgLoc::Register(var) = arg.loc;
                    match function.vars.get(usize::from(var)).map(|var| &var.variable) {
                        Some(Variable::Register { root })
                            if !clobbered.contains(&root.as_str())
                                && !root.starts_with("xmm")
                                && root != "rsp"
                                && root != "sp" =>
                        {
                            Some((var, arg.value))
                        }
                        _ => None,
                    }
                })
                .collect();
            let result = result.and_then(|root| register(function, root));
            if let Some(&instruction) = function.origins.members(value.origin).first() {
                calls.insert(instruction, (id, kept, result));
                blocks.insert(id, index);
            }
        }
    }
    if calls.is_empty() {
        return 0;
    }
    let by_call: HashMap<ValueId, InsnIx> = calls
        .iter()
        .map(|(&instruction, (call, _, _))| (*call, instruction))
        .collect();
    let mut forward: HashMap<ValueId, ValueId> = HashMap::new();
    // The named first result of a call, and the unknown of the register
    // the routine really returns in.
    let mut named: HashMap<ValueId, ValueId> = HashMap::new();
    let mut returned: HashMap<ValueId, ValueId> = HashMap::new();
    for (id, value) in function.values.iter().enumerate() {
        let id = id as ValueId;
        let (var, instruction) = match value.op {
            Op::Unknown { var, cause } if function.origins.members(value.origin) == [cause] => {
                (var, cause)
            }
            // A further result of Go's register convention the builder
            // named in a register the routine keeps: the value from before.
            Op::CallResult {
                call,
                loc: RetLoc::Live(var),
            } => match by_call.get(&call) {
                Some(&instruction) => (var, instruction),
                None => continue,
            },
            Op::CallResult {
                call,
                loc: RetLoc::Integer(var),
            } => match by_call.get(&call) {
                Some(&instruction) => {
                    named.insert(call, id);
                    (var, instruction)
                }
                None => continue,
            },
            _ => continue,
        };
        let Some((call, kept, result)) = calls.get(&instruction) else {
            continue;
        };
        if let Some(&(_, before)) = kept.iter().find(|(kept, _)| *kept == var) {
            forward.insert(id, before);
        } else if *result == Some(var) && matches!(value.op, Op::Unknown { .. }) {
            returned.insert(*call, id);
        }
    }
    // A kept register may hold, before one such call, what an earlier one
    // left: follow the chain, a bounded number of steps.
    let resolve = |mut id: ValueId| {
        for _ in 0..MAX_CHECK_CHAIN {
            match forward.get(&id) {
                Some(&next) => id = next,
                None => break,
            }
        }
        id
    };
    for value in &mut function.values {
        value.op.map_operands(resolve);
    }
    for block in &mut function.blocks {
        block.term.map_operands(resolve);
    }
    // The named first result now stands for the register the routine
    // returns in: it takes over that register's unknown.
    let mut renamed: HashMap<ValueId, ValueId> = HashMap::new();
    for (&call, &unknown) in &returned {
        let Op::Unknown { var, .. } = function.value(unknown).op else {
            continue;
        };
        let Some(&result) = named.get(&call) else {
            // Nothing read the first result register: the unknown itself
            // becomes the result.
            if let Some(&block) = blocks.get(&call) {
                make_result(function, block, call, unknown, var);
            }
            continue;
        };
        // The first result can stand for another register only when its
        // own reads were all given the value from before the call.
        if !forward.contains_key(&result) {
            continue;
        }
        function.values[result as usize].op = Op::CallResult {
            call,
            loc: RetLoc::Integer(var),
        };
        renamed.insert(unknown, result);
    }
    if !renamed.is_empty() {
        let rename = |id: ValueId| renamed.get(&id).copied().unwrap_or(id);
        for value in &mut function.values {
            value.op.map_operands(rename);
        }
        for block in &mut function.blocks {
            block.term.map_operands(rename);
        }
    }
    function.recount();
    calls.len() as u32
}

/// Integer argument registers of a C convention, in parameter order.
pub fn argument_registers(convention: CallConvention) -> &'static [&'static str] {
    match convention {
        CallConvention::SysvAmd64 => &["rdi", "rsi", "rdx", "rcx", "r8", "r9"],
        CallConvention::MicrosoftX64 => &["rcx", "rdx", "r8", "r9"],
        CallConvention::Aapcs64 => &["x0", "x1", "x2", "x3", "x4", "x5", "x6", "x7"],
        CallConvention::MipsO32 => MIPS_O32.int_args,
        CallConvention::RiscvLp64 => super::abi::RISCV_LP64D.int_args,
        CallConvention::Ppc64ElfV2 => super::abi::PPC64_ELFV2.int_args,
        CallConvention::Ppc64ElfV1 => super::abi::PPC64_ELFV1.int_args,
        CallConvention::Ppc32Sysv => super::abi::PPC32_SYSV.int_args,
        CallConvention::Sparc32 => super::abi::SPARC32.int_args,
        CallConvention::Sparc64 => super::abi::SPARC64.int_args,
        CallConvention::XtensaCall0 | CallConvention::XtensaWindowed => {
            &["xt_a2", "xt_a3", "xt_a4", "xt_a5", "xt_a6", "xt_a7"]
        }
        CallConvention::XtensaCall4 => &["xt_a6", "xt_a7", "xt_a8", "xt_a9", "xt_a10", "xt_a11"],
        CallConvention::XtensaCall8 => {
            &["xt_a10", "xt_a11", "xt_a12", "xt_a13", "xt_a14", "xt_a15"]
        }
        CallConvention::XtensaCall12 => &["xt_a14", "xt_a15"],
        // avr-gcc: one pair per argument of up to 16 bits, from r25:r24 down.
        CallConvention::AvrGcc => &[
            "avr_w24", "avr_w22", "avr_w20", "avr_w18", "avr_w16", "avr_w14", "avr_w12", "avr_w10",
            "avr_w8",
        ],
        CallConvention::Mips32O32 | CallConvention::Mips32O32Be => super::abi::MIPS32_O32.int_args,
        CallConvention::MipsN32
        | CallConvention::MipsN32Be
        | CallConvention::MipsN64
        | CallConvention::MipsN64Be => super::abi::MIPS_N64.int_args,
        // Go's register ABI (`ABIInternal`, Go 1.17 and later): the integer
        // argument registers in assignment order, as the Go internal ABI
        // specification lists them.
        CallConvention::GoInternalAmd64 => {
            &["rax", "rbx", "rcx", "rdi", "rsi", "r8", "r9", "r10", "r11"]
        }
        CallConvention::GoInternalArm64 => &[
            "x0", "x1", "x2", "x3", "x4", "x5", "x6", "x7", "x8", "x9", "x10", "x11", "x12", "x13",
            "x14", "x15",
        ],
        CallConvention::GoStackI386
        | CallConvention::GoUnresolved
        | CallConvention::GoMorestackAmd64
        | CallConvention::GoMorestackArm64
        | CallConvention::GoWriteBarrierAmd64
        | CallConvention::GoWriteBarrierArm64 => &[],
        CallConvention::I386(call) => call.kind.argument_registers(),
    }
}

pub fn stack_pointer(convention: CallConvention) -> Option<&'static str> {
    match convention {
        CallConvention::SysvAmd64
        | CallConvention::MicrosoftX64
        | CallConvention::GoInternalAmd64 => Some("rsp"),
        CallConvention::Aapcs64 | CallConvention::GoInternalArm64 => Some("sp"),
        CallConvention::MipsO32 => Some(MIPS_O32.stack_pointer),
        CallConvention::RiscvLp64 => Some("sp"),
        CallConvention::Ppc64ElfV2 | CallConvention::Ppc64ElfV1 => Some("ppc_r1"),
        CallConvention::Ppc32Sysv => Some("ppc32_r1"),
        CallConvention::Sparc32 => Some(super::abi::SPARC32.stack_pointer),
        CallConvention::Sparc64 => Some(super::abi::SPARC64.stack_pointer),
        CallConvention::AvrGcc => Some("avr_sp"),
        CallConvention::XtensaCall0
        | CallConvention::XtensaWindowed
        | CallConvention::XtensaCall4
        | CallConvention::XtensaCall8
        | CallConvention::XtensaCall12 => Some("xt_a1"),
        CallConvention::Mips32O32 | CallConvention::Mips32O32Be => Some("mips32_r29"),
        CallConvention::MipsN32
        | CallConvention::MipsN32Be
        | CallConvention::MipsN64
        | CallConvention::MipsN64Be => Some("mips64_r29"),
        CallConvention::I386(_) => Some("esp"),
        _ => None,
    }
}

/// Offset from the stack pointer at a call instruction to the first
/// stack-passed argument, after any caller-allocated register home space.
pub fn outgoing_stack_base(convention: CallConvention) -> Option<i64> {
    match convention {
        CallConvention::MicrosoftX64 => Some(0x20),
        CallConvention::SysvAmd64 | CallConvention::Aapcs64 | CallConvention::RiscvLp64 => Some(0),
        CallConvention::MipsO32 => Some(i64::from(MIPS_O32.shadow)),
        CallConvention::Ppc64ElfV2
        | CallConvention::Ppc64ElfV1
        | CallConvention::Ppc32Sysv
        | CallConvention::Sparc32
        | CallConvention::Sparc64 => Some(power_stack_base(convention)),
        // AVR pushes post-decrement: the first stack argument is the byte
        // above the free one SP addresses.
        CallConvention::AvrGcc => Some(1),
        // Xtensa: stack arguments start at the stack pointer.
        CallConvention::XtensaCall0
        | CallConvention::XtensaWindowed
        | CallConvention::XtensaCall4
        | CallConvention::XtensaCall8
        | CallConvention::XtensaCall12 => Some(0),
        // MIPS: no pushed return address; O32 keeps a 16-byte home area.
        CallConvention::Mips32O32 | CallConvention::Mips32O32Be => {
            Some(i64::from(super::abi::MIPS32_O32.shadow))
        }
        CallConvention::MipsN32
        | CallConvention::MipsN32Be
        | CallConvention::MipsN64
        | CallConvention::MipsN64Be => Some(0),
        // i386: the arguments start at the stack pointer of the call.
        CallConvention::I386(_) => Some(0),
        _ => None,
    }
}

/// Offset from the stack pointer at function entry to the first
/// stack-passed parameter. An x86-64 call pushes the return address, and
/// the Microsoft convention's home space follows it. MIPS O32 puts its
/// link address in a register and allocates four words of home space.
pub fn incoming_stack_base(convention: CallConvention) -> Option<i64> {
    match convention {
        CallConvention::MicrosoftX64 => Some(0x28),
        CallConvention::SysvAmd64 => Some(8),
        CallConvention::Aapcs64 | CallConvention::RiscvLp64 => Some(0),
        CallConvention::MipsO32 => Some(i64::from(MIPS_O32.shadow)),
        CallConvention::Ppc64ElfV2
        | CallConvention::Ppc64ElfV1
        | CallConvention::Ppc32Sysv
        | CallConvention::Sparc32
        | CallConvention::Sparc64 => Some(power_stack_base(convention)),
        // Above the two-byte return address the call pushed.
        CallConvention::AvrGcc => Some(3),
        CallConvention::XtensaCall0
        | CallConvention::XtensaWindowed
        | CallConvention::XtensaCall4
        | CallConvention::XtensaCall8
        | CallConvention::XtensaCall12 => Some(0),
        // MIPS: no pushed return address; O32 keeps a 16-byte home area.
        CallConvention::Mips32O32 | CallConvention::Mips32O32Be => {
            Some(i64::from(super::abi::MIPS32_O32.shadow))
        }
        CallConvention::MipsN32
        | CallConvention::MipsN32Be
        | CallConvention::MipsN64
        | CallConvention::MipsN64Be => Some(0),
        // i386: above the four-byte return address.
        CallConvention::I386(_) => Some(4),
        _ => None,
    }
}

/// Offset of the first stack-only argument from the stack pointer at the
/// call (PowerPC pushes no return address): the linkage area, then on the
/// 64-bit ABIs the parameter save doublewords of r3-r10.
fn power_stack_base(convention: CallConvention) -> i64 {
    let model = match convention {
        CallConvention::Ppc64ElfV2 => &super::abi::PPC64_ELFV2,
        CallConvention::Ppc64ElfV1 => &super::abi::PPC64_ELFV1,
        // SPARC: the register save area and the argument home slots.
        CallConvention::Sparc32 => &super::abi::SPARC32,
        CallConvention::Sparc64 => &super::abi::SPARC64,
        _ => &super::abi::PPC32_SYSV,
    };
    i64::from(model.stack_arg_base) + i64::from(model.shadow)
}

/// Scalar stack argument stride used by the caller and callee heuristics.
pub(crate) fn stack_argument_slot_bytes(convention: CallConvention) -> i64 {
    match convention {
        CallConvention::MipsO32 => i64::from(MIPS_O32.stack_slot),
        CallConvention::Ppc32Sysv => i64::from(super::abi::PPC32_SYSV.stack_slot),
        CallConvention::Sparc32 => i64::from(super::abi::SPARC32.stack_slot),
        CallConvention::AvrGcc => 2,
        CallConvention::XtensaCall0
        | CallConvention::XtensaWindowed
        | CallConvention::XtensaCall4
        | CallConvention::XtensaCall8
        | CallConvention::XtensaCall12 => 4,
        CallConvention::Mips32O32 | CallConvention::Mips32O32Be => {
            i64::from(super::abi::MIPS32_O32.stack_slot)
        }
        CallConvention::I386(_) => 4,
        _ => 8,
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ArgPlace {
    Register(VarId),
    /// Bytes above the stack pointer at the call instruction.
    Stack {
        offset: u32,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct RecoveredArg {
    pub place: ArgPlace,
    pub value: ValueId,
    pub confidence: Confidence,
    /// The argument is passed in an XMM register (Microsoft x64, semantic
    /// row 74): what its low lane holds. `value` is then that lane where
    /// the function has it as a value of its own, and otherwise the whole
    /// register, of which the printer shows the lane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub float: Option<FloatLane>,
}

/// What a floating-point argument or return register holds, by the width
/// of the instruction that wrote it. The convention passes a `float` or a
/// `double` in the low lane of an XMM register; which of the two is not
/// recorded anywhere, so it is inferred from the scalar width the function
/// wrote (`ss` forms and 32-bit moves: 32 bits; `sd` forms and 64-bit
/// moves: 64 bits) and not claimed where the function wrote the register
/// some other way.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FloatLane {
    /// The low 32 bits, written by a single-precision instruction.
    Float,
    /// The low 64 bits, written by a double-precision instruction.
    Double,
    /// The whole register: the width of what is passed is not known.
    Register,
}

impl FloatLane {
    pub const fn bits(self) -> u16 {
        match self {
            Self::Float => 32,
            Self::Double => 64,
            Self::Register => 128,
        }
    }

    pub(super) const fn of_bits(bits: u16) -> Option<Self> {
        match bits {
            32 => Some(Self::Float),
            64 => Some(Self::Double),
            _ => None,
        }
    }
}

/// What a sign idiom does to the low lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SignOp {
    /// XOR with the lane's sign bit: C's `-x`.
    Negate,
    /// AND with every bit of the lane but its sign: `fabsf(x)`/`fabs(x)`.
    Absolute,
}

/// The sign idioms compilers emit for `-x` and `fabsf(x)` on a value in an
/// XMM register: XORPS/PXOR with a mask whose low lane is the sign bit
/// alone (`0x80000000` for a float, `0x8000000000000000` for a double), and
/// ANDPS with one whose low lane is every other bit (`0x7fffffff`,
/// `0x7fffffffffffffff`). The mask is a constant or a load of a read-only
/// section (`Function::read_only`), of the whole register or of the lane
/// alone; its other lanes do not matter to the low lane. Gives the
/// operation, the operand and the lane.
pub(crate) fn sign_idiom(function: &Function, id: ValueId) -> Option<(SignOp, ValueId, FloatLane)> {
    let value = function.value(id);
    if value.class != Class::Int || value.bits != 128 {
        return None;
    }
    let Op::Bin(op @ (BinaryOp::Xor | BinaryOp::And), a, b) = value.op else {
        return None;
    };
    let known = |operand: ValueId| match function.value(operand).op {
        Op::Const(constant) => Some(constant.get()),
        Op::Load { .. } => function.read_only.get(&operand).copied(),
        _ => None,
    };
    let mask_of = |operand: ValueId| match function.value(operand).op {
        // A scalar load of the mask (MOVSS, MOVSD): zeros above it.
        Op::Ext { signed: false, v } => known(v),
        _ => known(operand),
    };
    let (operand, mask) = match mask_of(b) {
        Some(mask) => (a, mask),
        None => (b, mask_of(a)?),
    };
    let (double, single) = (mask as u64, mask as u32);
    match op {
        BinaryOp::Xor if double == 1 << 63 => Some((SignOp::Negate, operand, FloatLane::Double)),
        BinaryOp::Xor if single == 1 << 31 => Some((SignOp::Negate, operand, FloatLane::Float)),
        BinaryOp::And if double == u64::MAX >> 1 => {
            Some((SignOp::Absolute, operand, FloatLane::Double))
        }
        BinaryOp::And if single == u32::MAX >> 1 => {
            Some((SignOp::Absolute, operand, FloatLane::Float))
        }
        _ => None,
    }
}

/// What the XMM register value `value` holds for the convention: the
/// scalar lane an instruction wrote into its low end, or the register as a
/// whole where the function only hands on what it received (an entry
/// value, what a call left) or a constant. `None` for anything else: the
/// result of a packed instruction, a 128-bit load, a bitwise operation on
/// two such values. That is a vector, which the convention passes no
/// floating-point argument as, and it is not shown as one.
///
/// A bitwise operation (ANDPS, XORPS, ORPS: the idioms for an absolute
/// value and a negation) on a scalar lane and a mask keeps the lane.
///
/// A packed conversion of a register whose low lane alone an instruction
/// wrote converts that scalar, as MSVC does to avoid a dependency on the
/// destination (`cvtpd2ps xmm0, xmm0` for a double to a float, `movd xmm0,
/// eax; cvtdq2pd xmm0, xmm0` for an integer to a double): its low lane is
/// the scalar result. The conversions to integers leave integers.
///
/// Where paths meet, a scalar lane one path wrote is the lane of the join
/// when the other paths hand the register on whole; two different scalar
/// lanes leave the join a register. With `joins`, joins of joins, which a
/// loop closes, are one join of what the paths wrote.
fn written_lane(function: &Function, value: ValueId, joins: bool, depth: u8) -> Option<FloatLane> {
    if let Some((_, _, lane)) = sign_idiom(function, value) {
        return Some(lane);
    }
    match &function.value(value).op {
        // A compare mask (CMPSS) is no floating-point lane.
        Op::Insert { lo: 0, v, .. } if x86_mask_lane(function, *v) => None,
        Op::Ext { signed: false, v } | Op::Insert { lo: 0, v, .. } => {
            FloatLane::of_bits(function.value(*v).bits)
        }
        Op::LiveIn(_) | Op::CallResult { .. } | Op::Const(_) => Some(FloatLane::Register),
        Op::Bin(BinaryOp::And | BinaryOp::Or | BinaryOp::Xor, a, b) if depth < 4 => {
            let scalar = |lane: Option<FloatLane>| lane.filter(|lane| *lane != FloatLane::Register);
            match (
                scalar(written_lane(function, *a, joins, depth + 1)),
                scalar(written_lane(function, *b, joins, depth + 1)),
            ) {
                (Some(left), Some(right)) => (left == right).then_some(left),
                (lane, None) | (None, lane) => lane,
            }
        }
        Op::Result { of, index } => {
            let Op::Intrinsic { name, args } = &function.value(*of).op else {
                return None;
            };
            let super::hir::IntrinsicDef::Effect {
                effect,
                reads,
                writes,
                ..
            } = function.intrinsics.get(*name as usize)?
            else {
                return None;
            };
            let Effect::X86Float {
                op, bits, register, ..
            } = effect.as_ref()
            else {
                return None;
            };
            let written = writes.get(usize::from(*index))?;
            if function.var_name(*written) != register.root
                || op.to_integer()
                || op.is_comparison()
                || op.gives_mask()
            {
                return None;
            }
            if op.is_packed() {
                use crate::ir::X86FloatOp::{PackedFromSigned, PackedNarrow, PackedWiden};
                // The lane the scalar idiom converts from.
                let from = match op {
                    PackedNarrow => FloatLane::Double,
                    PackedWiden | PackedFromSigned => FloatLane::Float,
                    _ => return None,
                };
                let source = reads
                    .iter()
                    .zip(args.iter())
                    .find(|&(&var, _)| function.var_name(var).starts_with("xmm"))
                    .map(|(_, &arg)| arg)?;
                return (depth < 4
                    && written_lane(function, source, joins, depth + 1) == Some(from))
                .then(|| FloatLane::of_bits(*bits))
                .flatten();
            }
            FloatLane::of_bits(*bits)
        }
        Op::Phi { inputs, .. } if depth < 4 && (joins || inputs.len() <= 16) => {
            let mut lane = None;
            let (mut seen, mut work) = (Vec::new(), vec![value]);
            while let Some(input) = work.pop() {
                if seen.contains(&input) {
                    continue;
                }
                if seen.len() >= 64 {
                    return None;
                }
                seen.push(input);
                if let Op::Phi { inputs, .. } = &function.value(input).op
                    && (joins || input == value)
                {
                    work.extend(inputs.iter().map(|&(_, input)| input));
                    continue;
                }
                let here = written_lane(function, input, joins, depth + 1)?;
                lane = Some(match lane {
                    Some(FloatLane::Register) | None => here,
                    Some(known) if here == FloatLane::Register || here == known => known,
                    Some(_) => return Some(FloatLane::Register),
                });
            }
            lane
        }
        _ => None,
    }
}

/// Whether `value` is the lane of a CMPSS/CMPSD compare mask.
fn x86_mask_lane(function: &Function, value: ValueId) -> bool {
    let Op::Intrinsic { name, .. } = function.value(value).op else {
        return false;
    };
    matches!(
        function.intrinsics.get(name as usize),
        Some(super::hir::IntrinsicDef::Value {
            op: super::hir::ValueOp::X86Float { op, .. },
        }) if op.gives_mask()
    )
}

/// Whether the XMM register value `value` is the result of an SSE packed
/// operation (IR schemas 17, 48, 61 and 62) on every path, or a bitwise
/// operation on one: a 16-byte vector.
pub(crate) fn packed_vector(function: &Function, value: ValueId) -> bool {
    fn packed(function: &Function, value: ValueId, depth: u8) -> bool {
        match &function.value(value).op {
            Op::Intrinsic { name, .. } => match function.intrinsics.get(*name as usize) {
                Some(super::hir::IntrinsicDef::Value {
                    op: super::hir::ValueOp::X86Float { op, .. },
                }) => op.is_packed() && !op.is_packed_conversion(),
                // An SSE2 packed integer operation (IR schemas 17 and 62).
                Some(super::hir::IntrinsicDef::Value {
                    op: super::hir::ValueOp::PackedBinary { op, .. },
                }) => {
                    function.value(value).bits == 128 && *op != crate::ir::PackedBinaryOp::AddPairs
                }
                _ => false,
            },
            Op::Result { of, .. } => {
                let Op::Intrinsic { name, .. } = &function.value(*of).op else {
                    return false;
                };
                matches!(
                    function.intrinsics.get(*name as usize),
                    Some(super::hir::IntrinsicDef::Effect { effect, .. })
                        if matches!(effect.as_ref(), Effect::X86Float { op, .. } if op.is_packed() && !op.is_packed_conversion())
                ) && function.value(value).bits == 128
            }
            Op::Phi { inputs, .. } if depth < 4 && inputs.len() <= 16 => inputs
                .iter()
                .all(|&(_, input)| input == value || packed(function, input, depth + 1)),
            // CMPSS/CMPSD: the mask lane with the register's other lanes.
            Op::Insert { lo: 0, v, .. } => x86_mask_lane(function, *v),
            // A bitwise operation on such a vector (a compare mask selecting
            // lanes) is one.
            Op::Bin(BinaryOp::And | BinaryOp::Or | BinaryOp::Xor, a, b) if depth < 4 => {
                packed(function, *a, depth + 1) || packed(function, *b, depth + 1)
            }
            _ => false,
        }
    }
    packed(function, value, 0)
}

/// The scalar conversion the low lane of `value` is when `value` is the
/// register a packed conversion wrote from a register's low lanes under the
/// MXCSR the function received (MSVC's `cvtdq2ps xmm0, xmm0` for
/// `(float)i`): the scalar operation, the whole source register and the
/// width of the result's lane. The other lanes are not described.
pub(crate) fn packed_conversion(
    function: &Function,
    value: ValueId,
) -> Option<(crate::ir::X86FloatOp, ValueId, u16)> {
    use crate::ir::X86FloatOp;
    let Op::Result { of, index } = function.value(value).op else {
        return None;
    };
    let Op::Intrinsic { name, args } = &function.value(of).op else {
        return None;
    };
    let super::hir::IntrinsicDef::Effect {
        effect,
        reads,
        writes,
        ..
    } = function.intrinsics.get(*name as usize)?
    else {
        return None;
    };
    let Effect::X86Float {
        op,
        bits,
        integer_bits,
        register,
        source,
        first: None,
    } = effect.as_ref()
    else {
        return None;
    };
    let scalar = match op {
        X86FloatOp::PackedFromSigned if *integer_bits == Some(32) => X86FloatOp::FromSigned,
        X86FloatOp::PackedWiden => X86FloatOp::Widen,
        X86FloatOp::PackedNarrow => X86FloatOp::Narrow,
        _ => return None,
    };
    let written = writes.get(usize::from(index))?;
    if function.var_name(*written) != register.root || function.value(value).bits != 128 {
        return None;
    }
    let crate::ir::Value::Read { location } = source else {
        return None;
    };
    let crate::ir::Location::Register { slice } = location.as_ref() else {
        return None;
    };
    if slice.low_bit != 0 {
        return None;
    }
    let read = |root: &str| {
        reads
            .iter()
            .zip(args.iter())
            .find(|&(&var, _)| function.var_name(var) == root)
            .map(|(&var, &arg)| (var, arg))
    };
    let (mxcsr, control) = read("mxcsr")?;
    if !matches!(function.value(control).op, Op::LiveIn(same) if same == mxcsr) {
        return None;
    }
    let (_, whole) = read(slice.root.as_str())?;
    (function.value(whole).bits == 128).then_some((scalar, whole, *bits))
}

/// The value shown for the XMM register value `value` as a floating-point
/// argument or return value, and its lane: the lane itself where the
/// register holds it extended with zeroes (a scalar load, a 32- or 64-bit
/// move), which is the same number; otherwise the register.
///
/// `None` when the register holds a vector (see [`written_lane`]) or is
/// not 128 bits wide.
pub(super) fn float_lane(function: &Function, value: ValueId) -> Option<(ValueId, FloatLane)> {
    lane_shown(function, value, false)
}

/// [`float_lane`] of a value returned: where the code settles that it is the
/// result (`Function::float_result`), a loop's joins are looked through.
pub(super) fn returned_lane(function: &Function, value: ValueId) -> Option<(ValueId, FloatLane)> {
    lane_shown(function, value, function.float_result.is_some())
}

fn lane_shown(function: &Function, value: ValueId, joins: bool) -> Option<(ValueId, FloatLane)> {
    if function.value(value).bits != 128 || function.value(value).class != Class::Int {
        return None;
    }
    if let Op::Ext { signed: false, v } = &function.value(value).op
        && function.value(*v).class == Class::Int
        && let Some(lane) = FloatLane::of_bits(function.value(*v).bits)
    {
        return Some((*v, lane));
    }
    // A scalar result written over the register's low lane (MOVSD from
    // memory into a register, a scalar operation): the lane is that value,
    // whatever the other lanes hold.
    if let Op::Insert { lo: 0, v, .. } = &function.value(value).op
        && function.value(*v).class == Class::Int
        && let Some(lane) = FloatLane::of_bits(function.value(*v).bits)
        && written_lane(function, value, joins, 0) == Some(lane)
    {
        return Some((*v, lane));
    }
    Some((value, written_lane(function, value, joins, 0)?))
}

/// [`held`] for an XMM argument register: a value the function moved
/// there is set, also when it is what an earlier call returned: the
/// unknown a call left in another register (`float f = g(); h(p, f);`
/// keeps XMM0 in XMM6 over a call and moves it to XMM1).
fn float_held(function: &Function, arg: &Arg) -> Held {
    let ArgLoc::Register(var) = arg.loc;
    let mut seen: Vec<ValueId> = Vec::new();
    let mut work = vec![(arg.value, 0u8)];
    let mut result = Held::Entry;
    while let Some((id, depth)) = work.pop() {
        if seen.contains(&id) {
            continue;
        }
        seen.push(id);
        match &function.value(id).op {
            Op::Unknown { var: source, .. } if *source != var && arg.written => result = Held::Set,
            Op::Unknown { .. } => return Held::Unknown,
            Op::LiveIn(same) if *same == var => {
                if depth == 0 && arg.written {
                    result = Held::Set;
                }
            }
            Op::Phi { inputs, .. } if depth < 6 && seen.len() < 64 => {
                work.extend(inputs.iter().map(|&(_, input)| (input, depth + 1)));
            }
            // A join too deep to follow is not known to be set.
            Op::Phi { .. } => return Held::Unknown,
            _ => result = Held::Set,
        }
    }
    result
}

/// The lane of the XMM argument register `arg` where the function moved into
/// it what a call or an instruction the IR does not model left in another
/// register, on every path or on some of them (`f(p, q ? g(q) : 1.0f)`):
/// the scalar lane the other paths agree on, which is the type of the one
/// variable the paths fill, or the whole register. `None` where nothing
/// such is moved, or where a path leaves a vector or this register as a
/// call left it.
fn moved_unknown(function: &Function, arg: &Arg) -> Option<FloatLane> {
    let ArgLoc::Register(var) = arg.loc;
    if !arg.written {
        return None;
    }
    let mut seen: Vec<ValueId> = Vec::new();
    let mut work = vec![arg.value];
    let mut unknown = false;
    let mut lane = FloatLane::Register;
    while let Some(id) = work.pop() {
        if seen.contains(&id) {
            continue;
        }
        if seen.len() >= 64 {
            return None;
        }
        seen.push(id);
        match &function.value(id).op {
            Op::Unknown { var: source, .. } if *source != var => unknown = true,
            Op::Unknown { .. } => return None,
            Op::Phi { inputs, .. } => work.extend(inputs.iter().map(|&(_, input)| input)),
            _ => match written_lane(function, id, false, 0)? {
                FloatLane::Register => {}
                here if lane == FloatLane::Register || lane == here => lane = here,
                // Two scalar widths: no one lane says what is passed.
                _ => return None,
            },
        }
    }
    unknown.then_some(lane)
}

/// The XMM argument registers of a Microsoft x64 call (bit N for XMM N)
/// whose position is ambiguous: the recovered argument list `args` shows
/// the integer register of that position, which holds what the function
/// received (`this` handed on, say) or a leftover, while an instruction
/// read the XMM register after writing it (`Arg::spare`), so it may be a
/// temporary of that computation or the argument. Either may be the
/// argument; [`float_arguments`] shows the integer register, and the
/// function keeps its floating-point issue. A position past the list
/// needs no argument, and its XMM register is a temporary, as it is when
/// the callee's own code reads the integer register of the position and
/// not the XMM register (`reads`, from [`positional_reads`]).
pub(super) fn ambiguous_floats(
    function: &Function,
    site: &CallSite,
    args: &[RecoveredArg],
    reads: u32,
) -> u8 {
    if site.convention != Some(CallConvention::MicrosoftX64) {
        return 0;
    }
    let integers = argument_registers(CallConvention::MicrosoftX64);
    let listed = |root: &str| {
        let var = register(function, root)?;
        site.args
            .iter()
            .find(|arg| arg.loc == ArgLoc::Register(var))
    };
    let mut mask = 0;
    for (index, root) in super::ssa_build::MICROSOFT_X64_FLOAT_ARGUMENTS
        .iter()
        .enumerate()
    {
        let Some(arg) = listed(root) else {
            continue;
        };
        let Some(integer_root) = integers.get(index) else {
            continue;
        };
        // The list shows the integer register at this position.
        let shown = args.get(index).is_some_and(|shown| {
            shown.float.is_none()
                && matches!(shown.place, ArgPlace::Register(var)
                    if function.var_name(var) == *integer_root)
        });
        let integer_read = reads & (1 << index) != 0
            && reads >> super::callee_reads::FLOAT_READS_SHIFT & (1 << index) == 0;
        if !shown
            || integer_read
            || !arg.spare
            || float_held(function, arg) != Held::Set
            || float_lane(function, arg.value).is_none()
        {
            continue;
        }
        let ambiguous = match listed(integer_root).map(|integer| (integer, held(function, integer)))
        {
            Some((_, Held::Entry)) => true,
            Some((integer, Held::Set)) => integer.spare || leftover(function, integer.value, false),
            _ => false,
        };
        if ambiguous {
            mask |= 1 << index;
        }
    }
    mask
}

/// [`RecoveredCall::rivals`]: the numbers of the positions `withheld`
/// names ([`ambiguous_floats`]), and those of the positions both of whose
/// registers the function wrote for the call alone. A call of a variadic
/// function passes one number in both: there is no doubt then.
fn rival_floats(
    function: &Function,
    site: &CallSite,
    args: &[RecoveredArg],
    reads: u32,
    withheld: u8,
) -> Vec<RecoveredArg> {
    if site.convention != Some(CallConvention::MicrosoftX64) {
        return Vec::new();
    }
    let integers = argument_registers(CallConvention::MicrosoftX64);
    let mut rivals = Vec::new();
    for (index, (root, integer)) in super::ssa_build::MICROSOFT_X64_FLOAT_ARGUMENTS
        .iter()
        .zip(integers)
        .enumerate()
    {
        let Some(shown) = args.get(index).filter(|shown| {
            shown.float.is_none()
                && matches!(shown.place, ArgPlace::Register(var)
                    if function.var_name(var) == *integer)
        }) else {
            continue;
        };
        let Some(var) = register(function, root) else {
            continue;
        };
        let Some(arg) = site
            .args
            .iter()
            .find(|arg| arg.loc == ArgLoc::Register(var))
        else {
            continue;
        };
        // The object a virtual call finds its target through, or in.
        if index == 0
            && (target_through(function, site, shown.value)
                || target_table(function, site, shown.value))
        {
            continue;
        }
        let taken = (reads | reads >> super::callee_reads::FLOAT_READS_SHIFT) & (1 << index) != 0;
        let both = !taken
            && !arg.spare
            && float_held(function, arg) == Held::Set
            && !made_from(function, shown.value, arg.value);
        if withheld & (1 << index) == 0 && !both {
            continue;
        }
        // What the register held at the entry or an earlier call left there
        // on some path is no value this function wrote: the text names the
        // register alone.
        let (value, float) = float_lane(function, arg.value)
            .filter(|_| super::emit::computed_on_every_path(function, arg.value))
            .map_or((shown.value, None), |(value, lane)| (value, Some(lane)));
        rivals.push(RecoveredArg {
            place: ArgPlace::Register(var),
            value,
            confidence: Confidence::Low,
            float,
        });
    }
    rivals
}

/// Whether the argument `shown` was given to this call for certain: a stack
/// slot, or a register written for the call alone.
pub(super) fn written_for_call(function: &Function, site: &CallSite, shown: &RecoveredArg) -> bool {
    let ArgPlace::Register(var) = shown.place else {
        return true;
    };
    (site.args.iter())
        .find(|arg| arg.loc == ArgLoc::Register(var))
        .is_some_and(|arg| {
            !arg.spare
                && shown.confidence > Confidence::Low
                && (shown.float.is_some() || held(function, arg) == Held::Set)
                && !target_table(function, site, arg.value)
        })
}

/// Whether `value` is the table the call's target is loaded from:
/// `table[2](...)`.
pub(super) fn target_table(function: &Function, site: &CallSite, value: ValueId) -> bool {
    let Target::Indirect { value: target } = site.target else {
        return false;
    };
    let Op::Load { addr, .. } = function.value(target).op else {
        return false;
    };
    // What the function received there may be its argument as well.
    !matches!(function.value(value).op, Op::LiveIn(_) | Op::Phi { .. })
        && (addr == value
            || matches!(function.value(addr).op, Op::Bin(BinaryOp::Add, left, right)
                if left == value && matches!(function.value(right).op, Op::Const(_))))
}

/// Whether the call's target is loaded from the table `object` points to:
/// `object->f(...)`.
fn target_through(function: &Function, site: &CallSite, object: ValueId) -> bool {
    let base = |id: ValueId| match function.value(id).op {
        Op::Bin(BinaryOp::Add, left, right) if matches!(function.value(right).op, Op::Const(_)) => {
            left
        }
        _ => id,
    };
    let loaded = |id: ValueId| match function.value(id).op {
        Op::Load { addr, .. } => Some(addr),
        _ => None,
    };
    let Target::Indirect { value } = site.target else {
        return false;
    };
    loaded(value)
        .and_then(|slot| loaded(base(slot)))
        .is_some_and(|table| table == object || base(table) == base(object))
}

/// The object whose table a call finds its target in, where the first
/// argument register still holds it as this function received it and the call
/// shows no integer argument: what a virtual call passes as `this`. A
/// function pointer in a table of a C structure is called in the same way
/// whether it takes the structure or nothing, so the argument is a possible
/// one ([`Confidence::Low`]), and the list stays open behind it.
fn received_object(
    function: &Function,
    site: &CallSite,
    args: &[RecoveredArg],
    arity: Source,
) -> Option<RecoveredArg> {
    let convention = site.convention.filter(|convention| {
        matches!(
            convention,
            CallConvention::SysvAmd64 | CallConvention::MicrosoftX64
        )
    })?;
    if arity != Source::Heuristic || args.iter().any(|arg| arg.float.is_none()) {
        return None;
    }
    // Microsoft x64: a number in XMM0 is the first argument.
    let first_number = register(function, "xmm0");
    if convention == CallConvention::MicrosoftX64
        && (args.iter())
            .any(|arg| matches!(arg.place, ArgPlace::Register(var) if Some(var) == first_number))
    {
        return None;
    }
    let first = argument_registers(convention).first()?;
    let var = register(function, first)?;
    let arg = (site.args.iter()).find(|arg| arg.loc == ArgLoc::Register(var))?;
    (held(function, arg) == Held::Entry && target_through(function, site, arg.value)).then_some(
        RecoveredArg {
            place: ArgPlace::Register(var),
            value: arg.value,
            confidence: Confidence::Low,
            float: None,
        },
    )
}

/// Whether the text of `value` is `source` or its bits.
fn made_from(function: &Function, value: ValueId, source: ValueId) -> bool {
    let bits = |mut id: ValueId| {
        for _ in 0..8 {
            match function.value(id).op {
                Op::Ext { v, .. } | Op::Extract { v, .. } | Op::Insert { lo: 0, v, .. } => id = v,
                _ => break,
            }
        }
        id
    };
    bits(value) == bits(source)
}

/// Whether the XMM register of `rival` and the integer register of `arg`
/// are those of one position.
fn positions_match(function: &Function, rival: &RecoveredArg, arg: &RecoveredArg) -> bool {
    let place = |arg: &RecoveredArg, names: &[&str]| match arg.place {
        ArgPlace::Register(var) => {
            let name = function.var_name(var);
            names.iter().position(|root| *root == name)
        }
        ArgPlace::Stack { .. } => None,
    };
    let number = place(rival, &super::ssa_build::MICROSOFT_X64_FLOAT_ARGUMENTS);
    number.is_some() && number == place(arg, argument_registers(CallConvention::MicrosoftX64))
}

/// The XMM registers (bit N for XMM N) that a direct callee, read whole with
/// everything it calls, neither reads nor writes. What the function has
/// there it may keep for itself over the call. XMM0 only where the callee
/// takes RCX: another may return the argument it received there.
fn untouched_floats(function: &Function, site: &CallSite, callees: &dyn CalleeSource) -> u32 {
    let Some(convention) = site.convention.filter(|convention| {
        matches!(
            convention,
            CallConvention::MicrosoftX64 | CallConvention::SysvAmd64
        )
    }) else {
        return 0;
    };
    reads_address(function, site, convention).map_or(0, |address| {
        let untouched =
            callees.left_alone(address, convention) >> super::register_flow::UNTOUCHED_SHIFT;
        match convention {
            CallConvention::MicrosoftX64 => {
                untouched & !maybe_handed_back(address, convention, callees)
            }
            _ => untouched & !super::register_flow::result_vectors(convention),
        }
    })
}

/// Whether the function put the value of the XMM register `arg` there and no
/// instruction of it reads that value, whole or by its low lane.
fn read_by_nothing(function: &Function, arg: &Arg) -> bool {
    float_held(function, arg) == Held::Set
        && !read_by_an_instruction(function, arg.value)
        && match &function.value(arg.value).op {
            Op::Ext { v, .. } | Op::Insert { lo: 0, v, .. } => {
                !read_by_another(function, *v, arg.value)
            }
            Op::Phi { .. } => false,
            _ => true,
        }
}

/// Whether `value` is what the function was entered with in some register,
/// moved. Where nothing else reads that, no parameter of the text's header
/// carries it, and the text would name a register nothing declares.
fn received_elsewhere(function: &Function, mut value: ValueId) -> bool {
    while let Op::Ext { v, .. } | Op::Insert { lo: 0, v, .. } | Op::Extract { lo: 0, v } =
        &function.value(value).op
    {
        value = *v;
    }
    matches!(function.value(value).op, Op::LiveIn(_))
}

/// How many vector registers a System V call says in AL that its variable
/// arguments use; `None` where the function sets no such number.
fn vector_count(function: &Function, site: &CallSite) -> Option<u8> {
    let var = register(function, "rax")?;
    let arg = site
        .args
        .iter()
        .find(|arg| arg.loc == ArgLoc::Register(var))?;
    let mut value = arg.value;
    while let Op::Ext { v, .. } | Op::Insert { lo: 0, v, .. } = &function.value(value).op {
        value = *v;
    }
    match &function.value(value).op {
        Op::Const(constant) => u8::try_from(constant.get())
            .ok()
            .filter(|&count| count <= 8),
        _ => None,
    }
}

/// Whether a System V call passes numbers the list `args` does not show: a
/// variadic callee, or one nothing is known of, is told in AL of more than
/// the list has. A variadic one where AL is not known may take any.
fn numbers_left_out(
    function: &Function,
    site: &CallSite,
    prototype: Option<Prototype>,
    args: &[RecoveredArg],
    callees: &dyn CalleeSource,
) -> bool {
    if site.convention != Some(CallConvention::SysvAmd64) {
        return false;
    }
    let variadic = told_arguments(function, site, prototype, callees).saved != 0;
    let unknown = prototype.is_none()
        && reads_address(function, site, CallConvention::SysvAmd64).is_none_or(|address| {
            callees
                .argument_reads(address, CallConvention::SysvAmd64)
                .is_none()
        });
    let shown = args.iter().filter(|arg| arg.float.is_some()).count();
    (variadic || unknown)
        && vector_count(function, site).map_or(variadic, |count| usize::from(count) > shown)
}

/// The integer argument registers that a call of the function at `address` is
/// shown neither to take nor to write, by position.
pub(super) fn passed_over(
    address: u64,
    convention: CallConvention,
    callees: &dyn CalleeSource,
) -> u8 {
    let kept = kept_arguments(callees.left_alone(address, convention), convention) & 0xff;
    if kept == 0 {
        return 0;
    }
    let uses = callees.argument_uses(address, convention);
    // RDX may only be where the high half of a result goes.
    let high = u32::from(uses.high_result) << 2;
    let taken = uses.used & !high | uses.late | uses.listed;
    (kept & (uses.unread | high) & !taken) as u8
}

/// The argument registers among `kept` (`CalleeSource::left_alone`), in the
/// layout of `register_flow::AfterCalls`.
fn kept_arguments(kept: u32, convention: CallConvention) -> u32 {
    if kept == 0 {
        return 0;
    }
    argument_registers(convention)
        .iter()
        .enumerate()
        .filter(|(_, name)| {
            super::register_flow::number(name).is_some_and(|number| kept & (1 << number) != 0)
        })
        .fold((kept >> 16 & 0xff) << 8, |mask, (index, _)| {
            mask | 1 << index
        })
}

/// The XMM registers (bit N for XMM N) in which the function at `address`,
/// whose code leaves them alone, may take a number to return it: `float
/// same(float x) { return x; }` has no instruction for it. One that reads its
/// first argument in RCX has none in XMM0 (Microsoft x64). Under System V the
/// position says nothing; one that reads no argument register at all may well
/// be such a function.
fn maybe_handed_back(address: u64, convention: CallConvention, callees: &dyn CalleeSource) -> u32 {
    let first = match convention {
        CallConvention::MicrosoftX64 => 1,
        _ => (1 << argument_registers(convention).len()) - 1,
    };
    if callees
        .argument_reads(address, convention)
        .is_some_and(|reads| reads & first != 0)
    {
        0
    } else {
        super::register_flow::result_vectors(convention)
    }
}

/// The XMM registers (bit N for XMM N) of the argument positions that the
/// direct callee of `site` reads in their integer register: under Microsoft
/// x64 a position is passed in one of the two.
fn integer_positions(function: &Function, site: &CallSite, callees: &dyn CalleeSource) -> u8 {
    let convention = CallConvention::MicrosoftX64;
    if site.convention != Some(convention) {
        return 0;
    }
    reads_address(function, site, convention)
        .and_then(|address| callees.argument_reads(address, convention))
        .map_or(0, |reads| {
            (reads & !(reads >> super::callee_reads::FLOAT_READS_SHIFT) & 0xf) as u8
        })
}

/// What a call of the function at `address` does with the argument registers
/// (`register_flow::after_calls`).
pub(super) fn at_call(
    address: u64,
    convention: CallConvention,
    callees: &dyn CalleeSource,
) -> super::register_flow::AtCall {
    let keeps = kept_arguments(callees.left_alone(address, convention), convention);
    let reads = callees.argument_reads(address, convention);
    let uses = callees.argument_uses(address, convention);
    super::register_flow::AtCall {
        destroys: uses.destroyed,
        keeps,
        takes: reads.map_or(0, |reads| {
            reads & 0xff
                | (reads >> super::callee_reads::FLOAT_READS_SHIFT & 0xff
                    | listed_floats(uses.listed))
                    << 8
        }),
    }
}

/// The XMM registers (bit N for XMM N) of a header's registers `listed`
/// (`ArgumentUses::listed`).
fn listed_floats(listed: u32) -> u32 {
    // A function without an answer of its own has all of them.
    let floats = listed >> 8 & 0xff;
    if floats == 0xff { 0 } else { floats }
}

/// The XMM registers (bit N for XMM N) the header of the function at
/// `address` has as parameters without an instruction that computes with them
/// (`if (p->n > 3) return d;`), 0 where nothing says so.
fn named_floats(address: u64, convention: CallConvention, callees: &dyn CalleeSource) -> u32 {
    if callees.argument_reads(address, convention).is_none() {
        return 0;
    }
    listed_floats(callees.argument_uses(address, convention).listed)
}

/// What [`kept_for_later`] takes from the end of a call's list.
#[derive(Default)]
struct Kept {
    /// The integer arguments (Microsoft x64: every position).
    integers: Vec<RecoveredArg>,
    /// The XMM registers of a System V call.
    numbers: Vec<RecoveredArg>,
    /// Every XMM register (bit N for XMM N) that holds a kept value.
    floats: u8,
}

/// End `args`, inferred, before the registers that hold what this function
/// keeps for itself over the call: the direct callee neither reads them nor
/// writes them, and something after the call reads them there (`after`; GCC's
/// `-fipa-ra`, MSVC within one unit). The first integer argument stays, and
/// so does whatever stands before one the callee may take.
///
/// The machine code is the same where the callee has a parameter it ignores,
/// or returns as it came (`struct pair mk(long a, long b, long c) { return
/// (struct pair){ a, c }; }` leaves `c` in RDX). So what is taken away is
/// given back ([`Kept`]), and the text names it as only possible.
fn kept_for_later(
    function: &Function,
    site: &CallSite,
    args: &mut Vec<RecoveredArg>,
    callees: &dyn CalleeSource,
    after: &dyn Fn() -> Option<super::register_flow::AfterCalls>,
) -> Kept {
    let Some(convention) = site.convention.filter(|convention| {
        matches!(
            convention,
            CallConvention::MicrosoftX64 | CallConvention::SysvAmd64
        )
    }) else {
        return Kept::default();
    };
    let Target::Direct { address } = site.target else {
        return Kept::default();
    };
    let numbered = args.iter().any(|arg| arg.float.is_some());
    if args.len() < 2 && !numbered {
        return Kept::default();
    }
    let left = callees.left_alone(address, convention);
    let keeps = kept_arguments(left, convention) & if numbered { !0 } else { 0xff };
    if keeps & !1 == 0 {
        return Kept::default();
    }
    let uses = callees.argument_uses(address, convention);
    let told = told_arguments(function, site, None, callees);
    let whole = (1u32 << argument_registers(convention).len()) - 1;
    // RDX behind an unread register: that it may still be there when the
    // callee returns makes it no argument.
    let unread = (uses.unread | u32::from(uses.high_result) << 2) & whole;
    let untouched = left >> super::register_flow::UNTOUCHED_SHIFT
        & 0xff
        & !maybe_handed_back(address, convention, callees);
    let free = keeps & (unread | untouched << 8);
    if free == 0 {
        return Kept::default();
    }
    let bit = |arg: &RecoveredArg| {
        let ArgPlace::Register(var) = arg.place else {
            return None;
        };
        if arg.float.is_some() {
            let name = function.var_name(var);
            let index = name.strip_prefix("xmm")?.parse::<u32>().ok()?;
            return (index < 8 && index >= u32::from(told.floats)).then_some(8 + index);
        }
        argument_registers(convention)
            .iter()
            .position(|root| register(function, root) == Some(var))
            .filter(|&index| index > 0 && index >= usize::from(told.least))
            .map(|index| index as u32)
    };
    if !args
        .iter()
        .any(|arg| bit(arg).is_some_and(|bit| free & (1 << bit) != 0))
    {
        return Kept::default();
    }
    let needed = after().map_or(0, |after| after.needed) & free;
    let end = |args: &mut Vec<RecoveredArg>, range: std::ops::Range<usize>| -> Vec<RecoveredArg> {
        let mut from = range.end;
        for index in range.clone().rev() {
            let Some(bit) = bit(&args[index]) else {
                break;
            };
            let ArgPlace::Register(var) = args[index].place else {
                break;
            };
            // One before it that this function received and the callee does
            // not read is listed for the sake of the last alone.
            if needed & (1 << bit) == 0
                && (from == range.end
                    || (unread | untouched << 8) & (1 << bit) == 0
                    || !entry_on_every_path(function, var, args[index].value))
            {
                break;
            }
            from = index;
        }
        args.drain(from..range.end)
            .map(|arg| RecoveredArg {
                confidence: Confidence::Low,
                ..arg
            })
            .collect()
    };
    let numbers = match convention {
        CallConvention::SysvAmd64 => args
            .iter()
            .rev()
            .take_while(|arg| arg.float.is_some())
            .count(),
        _ => 0,
    };
    let integers = args.len() - numbers;
    Kept {
        numbers: end(args, integers..integers + numbers),
        integers: end(args, 0..integers),
        floats: (needed >> 8) as u8,
    }
}

/// The XMM registers after the arguments `args` that this function wrote and
/// something after the call reads again, or nothing reads at all, where the
/// callee leaves them alone and the list ended before them ([`end_before_untouched`]): the callee may
/// have parameters it ignores there (`int first(int *p, double x) { return
/// *p; }`). They join the arguments that are only possible.
fn waiting_numbers(
    function: &Function,
    site: &CallSite,
    args: &[RecoveredArg],
    kept: &mut Kept,
    callees: &dyn CalleeSource,
    after: &dyn Fn() -> Option<super::register_flow::AfterCalls>,
) {
    if let Some(result) = result_handed_back(function, site, args, kept, callees, after) {
        kept.integers.push(result);
        return;
    }
    let untouched = untouched_floats(function, site, callees);
    if untouched == 0 {
        return;
    }
    let win64 = site.convention == Some(CallConvention::MicrosoftX64);
    let registers: &[&str] = if win64 {
        &super::ssa_build::MICROSOFT_X64_FLOAT_ARGUMENTS
    } else {
        &super::ssa_build::SYSV_FLOAT_ARGUMENTS
    };
    let first = if win64 {
        args.len() + kept.integers.len()
    } else {
        args.iter().filter(|arg| arg.float.is_some()).count() + kept.numbers.len()
    };
    let list = if win64 {
        &mut kept.integers
    } else {
        &mut kept.numbers
    };
    for (index, root) in registers.iter().enumerate().skip(first) {
        let Some(var) = register(function, root).filter(|_| untouched & (1 << index) != 0) else {
            break;
        };
        let held = site
            .args
            .iter()
            .find(|arg| arg.loc == ArgLoc::Register(var))
            .filter(|arg| float_held(function, arg) == Held::Set)
            .and_then(|arg| float_lane(function, arg.value));
        let Some((value, lane)) = held else {
            break;
        };
        // Compiled code writes no register for nothing: a number that no
        // instruction reads is there for the call.
        let alone = (site.args.iter())
            .find(|arg| arg.loc == ArgLoc::Register(var))
            .is_some_and(|arg| {
                !arg.spare
                    && read_by_nothing(function, arg)
                    && !received_elsewhere(function, arg.value)
            });
        if !alone && after().is_none_or(|after| after.needed >> 8 & (1 << index) == 0) {
            break;
        }
        list.push(RecoveredArg {
            place: ArgPlace::Register(var),
            value,
            float: Some(lane),
            confidence: Confidence::Low,
        });
    }
}

/// The number an earlier call returned, still in XMM0 at a Microsoft x64 call
/// without arguments, where something after the call reads XMM0 and the
/// callee's code leaves it alone. `float same(float x) { return x; }` is a
/// `ret`: `same(get())` and `get(); nothing();` are the same code, so the
/// number is only possible.
fn result_handed_back(
    function: &Function,
    site: &CallSite,
    args: &[RecoveredArg],
    kept: &Kept,
    callees: &dyn CalleeSource,
    after: &dyn Fn() -> Option<super::register_flow::AfterCalls>,
) -> Option<RecoveredArg> {
    let convention = CallConvention::MicrosoftX64;
    if site.convention != Some(convention) || !args.is_empty() || !kept.integers.is_empty() {
        return None;
    }
    let address = reads_address(function, site, convention)?;
    let untouched =
        callees.left_alone(address, convention) >> super::register_flow::UNTOUCHED_SHIFT;
    if untouched & maybe_handed_back(address, convention, callees) & 1 == 0 {
        return None;
    }
    let var = register(function, "xmm0")?;
    let arg = (site.args.iter()).find(|arg| arg.loc == ArgLoc::Register(var))?;
    let Op::CallResult { loc, .. } = &function.value(arg.value).op else {
        return None;
    };
    if loc.var() != var || after()?.needed >> 8 & 1 == 0 {
        return None;
    }
    Some(RecoveredArg {
        place: ArgPlace::Register(var),
        value: arg.value,
        float: Some(FloatLane::Register),
        confidence: Confidence::Low,
    })
}

/// End the list `floats`, by XMM register, before the `untouched` ones that
/// no other argument stands behind; `integers` positions are taken anyway.
/// One before another argument keeps its place.
fn end_before_untouched<T>(floats: &mut [Option<T>], integers: usize, untouched: u32) {
    for (index, entry) in floats.iter_mut().enumerate().skip(integers).rev() {
        if entry.is_some() && untouched & (1 << index) == 0 {
            break;
        }
        *entry = None;
    }
}

/// Whether the callee of `site` is not known (System V: a call through a
/// pointer), or a direct one has code its analysis did not follow
/// ([`ArgumentUses::unfollowed`](super::callee_reads::ArgumentUses)), a
/// switch it could not resolve, say. What it was found to read is then less
/// than what it may read: an XMM register that nothing shows it to take
/// may be an argument all the same (`movsd xmm2, [c]; movapd xmm0, xmm2;
/// call f` sets the third of three), and is shown as one the callee may
/// not take.
fn unfollowed_callee(site: &CallSite, callees: &dyn CalleeSource) -> bool {
    let Some(convention) = site.convention.filter(|convention| {
        matches!(
            convention,
            CallConvention::MicrosoftX64 | CallConvention::SysvAmd64
        )
    }) else {
        return false;
    };
    match site.target {
        Target::Direct { address } => callees.argument_uses(address, convention).unfollowed,
        // Under Microsoft x64 the integer register of the position may be the
        // argument instead (`this`), and neither is taken for it.
        Target::Indirect { .. } => convention == CallConvention::SysvAmd64,
    }
}

/// Microsoft x64: what the direct callee of `site` reads at entry
/// ([`CalleeSource::argument_reads`], XMM N at bit
/// `callee_reads::FLOAT_READS_SHIFT + N`), asked when the call has an XMM
/// argument register. The callee's own code settles a position its XMM
/// register and its integer register both claim: compiled code reads
/// only the register its parameter of that position is passed in. A
/// register reported read is read on some path of the callee, so the
/// register it reads decides; the reads are a lower bound (a limit stops
/// them, a register handed to an import is not followed), so that the
/// other register is not reported read only withholds the answer, it
/// never gives one. Where it is known to read neither, the one its own text
/// hands on ([`ArgumentUses::listed`](super::callee_reads::ArgumentUses)) is
/// its parameter there, unless the registers at the call say otherwise
/// ([`number_put_there`]): the text hands on the integer register also where
/// it cannot tell which of the two the next function takes. Zero for any
/// other call.
fn positional_reads(function: &Function, site: &CallSite, callees: &dyn CalleeSource) -> u32 {
    let Target::Direct { address } = site.target else {
        return 0;
    };
    if site.convention != Some(CallConvention::MicrosoftX64)
        || !super::ssa_build::MICROSOFT_X64_FLOAT_ARGUMENTS
            .iter()
            .filter_map(|root| register(function, root))
            .any(|var| site.args.iter().any(|arg| arg.loc == ArgLoc::Register(var)))
    {
        return 0;
    }
    let shift = super::callee_reads::FLOAT_READS_SHIFT;
    let reads = callees
        .argument_reads(address, CallConvention::MicrosoftX64)
        .unwrap_or(0);
    // Where it hands a register on to code nobody knows, that may take
    // either of the position.
    let open =
        !(reads | reads >> shift | callees.handed_unknown(address, CallConvention::MicrosoftX64))
            & 0xf;
    if open == 0 {
        return reads;
    }
    let listed = callees
        .argument_uses(address, CallConvention::MicrosoftX64)
        .listed;
    let numbers = (0..4)
        .filter(|&index| listed & open & (1 << index) != 0)
        .filter(|&index| number_put_there(function, site, index))
        .fold(0, |mask, index| mask | 1 << index);
    reads | listed & open & !numbers | (listed >> 8 & open) << shift
}

/// Whether the function put a number in the XMM argument register of
/// position `index` for this Microsoft x64 call and nothing in the integer
/// register: no instruction reads the one after it was written, and the
/// other holds what the function received or a value of other work.
fn number_put_there(function: &Function, site: &CallSite, index: usize) -> bool {
    let argument = |root: &str| {
        let var = register(function, root)?;
        site.args
            .iter()
            .find(|arg| arg.loc == ArgLoc::Register(var))
    };
    let number = super::ssa_build::MICROSOFT_X64_FLOAT_ARGUMENTS
        .get(index)
        .and_then(|root| argument(root));
    let integer = argument_registers(CallConvention::MicrosoftX64)
        .get(index)
        .and_then(|root| argument(root));
    number.is_some_and(|arg| {
        !arg.spare && float_held(function, arg) == Held::Set && !temporary_on_a_path(function, arg)
    }) && integer.is_none_or(|arg| {
        held(function, arg) != Held::Set || arg.spare || leftover(function, arg.value, false)
    })
}

/// Whether the XMM register of `arg` holds at the call what the function
/// received on one path and on every other a number an instruction read:
/// `if (c) n = (int)(x += x);` leaves the parameter `x` or a temporary, and
/// neither was put there for the call. A tail jump does not say so by
/// `Arg::spare` where the register is one the callee may take
/// (`Sites::results`).
fn temporary_on_a_path(function: &Function, arg: &Arg) -> bool {
    let ArgLoc::Register(var) = arg.loc;
    let (mut entry, mut temporary) = (false, false);
    let mut seen: Vec<ValueId> = Vec::new();
    let mut work = vec![arg.value];
    while let Some(id) = work.pop() {
        if seen.contains(&id) {
            continue;
        }
        seen.push(id);
        match &function.value(id).op {
            Op::Phi { inputs, .. } => work.extend(inputs.iter().map(|&(_, input)| input)),
            Op::LiveIn(same) if *same == var => entry = true,
            // The scalar written over the low lane.
            Op::Ext { v, .. } | Op::Insert { lo: 0, v, .. }
                if read_by_another(function, *v, id) =>
            {
                temporary = true;
            }
            _ if read_by_an_instruction(function, id) => temporary = true,
            _ => return false,
        }
    }
    entry && temporary
}

/// Whether the callee of `site` takes XMM register `var` as an argument,
/// by its own reads at entry: under Microsoft x64 a direct callee that
/// reads XMM N as a number and not the integer register of position N
/// ([`positional_reads`]), under System V a callee that reads XMM N as a
/// number. A library function takes the registers of the numbers it declares,
/// and a System V callee those below one it reads and the function set
/// ([`handed_below`]). A result an earlier call left in the register is
/// handed on to such a callee (`xmm_results::Sites::results`).
pub(super) fn callee_takes_float(
    function: &Function,
    site: &CallSite,
    var: VarId,
    callees: &dyn CalleeSource,
) -> bool {
    let name = function.var_name(var);
    let callee = match site.target {
        Target::Direct { address } => Some(Callee::Address(address)),
        Target::Indirect { value } => loaded_slot(function, value).map(Callee::Slot),
    };
    if callee
        .and_then(|callee| callees.prototype(&callee))
        .and_then(|prototype| prototype.numbers(site.convention?))
        .is_some_and(|places| {
            (places.iter()).any(|&(root, number)| root == name && number.is_some())
        })
    {
        return true;
    }
    if (site.args.iter())
        .find(|arg| arg.loc == ArgLoc::Register(var))
        .is_some_and(|arg| handed_below(function, site, arg, callees))
    {
        return true;
    }
    match site.convention {
        Some(CallConvention::MicrosoftX64) => {
            let Some(index) = super::xmm_results::argument_register(&name) else {
                return false;
            };
            let reads = positional_reads(function, site, callees);
            reads >> super::callee_reads::FLOAT_READS_SHIFT & (1 << index) != 0
                && reads & (1 << index) == 0
        }
        Some(CallConvention::SysvAmd64) => {
            let Some(index) =
                super::xmm_results::argument_register_of(&name, super::xmm_results::Abi::SystemV)
            else {
                return false;
            };
            reads_address(function, site, CallConvention::SysvAmd64)
                .and_then(|address| callees.argument_reads(address, CallConvention::SysvAmd64))
                .is_some_and(|mask| {
                    mask >> super::callee_reads::FLOAT_READS_SHIFT & (1 << index) != 0
                })
        }
        _ => false,
    }
}

/// Whether an instruction of the function reads `value` as an operand:
/// not a candidate argument list, not what an exit observes, not a join.
pub(super) fn read_by_an_instruction(function: &Function, value: ValueId) -> bool {
    // A 128-bit store split into its halves read the value whole.
    function.split_reads.contains(&value)
        || function.blocks.iter().any(|block| {
        let target = |site: &CallSite| matches!(site.target, Target::Indirect { value: target } if target == value);
        block.body.iter().any(|&id| match &function.value(id).op {
            Op::Call(site) => target(site),
            Op::Phi { .. } => false,
            op => {
                let mut found = false;
                op.for_each_operand(|operand| found |= operand == value);
                found
            }
        }) || match &block.term {
            Terminator::Branch { cond, .. } => *cond == value,
            Terminator::Switch { sel, .. } => *sel == value,
            Terminator::IndirectJump { target, .. } => *target == value,
            Terminator::TailCall { site, .. } => target(site),
            _ => false,
        }
    })
}

/// [`read_by_an_instruction`], not counting the value `except`.
fn read_by_another(function: &Function, value: ValueId, except: ValueId) -> bool {
    function.split_reads.contains(&value)
        || function.blocks.iter().any(|block| {
        let target = |site: &CallSite| matches!(site.target, Target::Indirect { value: target } if target == value);
        block.body.iter().any(|&id| match &function.value(id).op {
            _ if id == except => false,
            Op::Call(site) => target(site),
            Op::Phi { .. } => false,
            op => {
                let mut found = false;
                op.for_each_operand(|operand| found |= operand == value);
                found
            }
        }) || match &block.term {
            Terminator::Branch { cond, .. } => *cond == value,
            Terminator::Switch { sel, .. } => *sel == value,
            Terminator::IndirectJump { target, .. } => *target == value,
            Terminator::TailCall { site, .. } => target(site),
            _ => false,
        }
    })
}

/// Whether what an integer register holds at a call or a return is a
/// leftover of other work and not a value the function made for that
/// place: on every path it is the entry value, what a call or an unmodeled
/// instruction left, or a value an instruction of the function reads. A
/// value nothing reads, a constant and (at a call) the result of an
/// earlier call moved into the register were put there on purpose. At a
/// return, what an earlier call left in the return register and the entry
/// stack pointer (`mov rax, rsp` of a prologue) are leftovers.
pub(super) fn leftover(function: &Function, value: ValueId, at_return: bool) -> bool {
    let mut seen: Vec<ValueId> = Vec::new();
    let mut work = vec![(value, 0u8)];
    while let Some((id, depth)) = work.pop() {
        if seen.contains(&id) {
            continue;
        }
        seen.push(id);
        match &function.value(id).op {
            Op::Phi { inputs, .. } if depth < 6 && seen.len() < 64 => {
                work.extend(inputs.iter().map(|&(_, input)| (input, depth + 1)));
            }
            Op::Phi { .. } => return false,
            Op::CallResult { .. } if at_return => {}
            Op::LiveIn(var) if at_return && function.var_name(*var) == "rsp" => {}
            // Below a join: a path on which the function did not set the
            // register.
            Op::LiveIn(_) | Op::Unknown { .. } if depth > 0 => {}
            op if op.is_leaf() || matches!(op, Op::CallResult { .. }) => return false,
            // A 32-bit write zero-extends into the register: an
            // instruction that read the 32 bits read the register's value.
            // The extension itself is no such instruction.
            Op::Ext { signed: false, v }
                if read_by_an_instruction(function, id) || read_by_another(function, *v, id) => {}
            _ => {
                if !read_by_an_instruction(function, id) {
                    return false;
                }
            }
        }
    }
    true
}

/// The number of positions up to the last register the function set.
fn last_set(state: &[Option<(&Arg, Held)>]) -> usize {
    state
        .iter()
        .rposition(|arg| arg.is_some_and(|(_, held)| held == Held::Set))
        .map_or(0, |last| last + 1)
}

/// Whether the number in the XMM argument register `arg` was loaded for
/// this call alone and copied to another argument register of it
/// (`Arg::copied`): `f(p, 1.0f, 1.0f)` loads one register and copies it to
/// the next. A compiler that wanted the value only there would have loaded
/// it there. A computed value says less: it stands where its operands were,
/// a parameter's register say, and is then moved to its place. The
/// positions between the two must hold arguments of this call as well
/// (`state`: the integer registers): a number loaded into XMM3 and moved to
/// XMM0 alone does not make four arguments. Nor does it take the place of
/// the object a virtual call finds its target through, or of an integer
/// register the function wrote for the call or hands on as it received it:
/// there either may be the argument.
fn copied_on(
    function: &Function,
    site: &CallSite,
    state: &[Option<(&Arg, Held)>],
    index: usize,
    arg: &Arg,
) -> bool {
    let number = |position: usize| {
        let root = super::ssa_build::MICROSOFT_X64_FLOAT_ARGUMENTS.get(position)?;
        let loc = ArgLoc::Register(register(function, root)?);
        site.args.iter().find(|other| other.loc == loc)
    };
    let passes = |position: usize| {
        state
            .get(position)
            .is_some_and(|held| held.is_some_and(|(_, held)| held == Held::Set))
            || number(position).is_some_and(|other| float_held(function, other) == Held::Set)
    };
    let integer_may = match state.get(index).copied().flatten() {
        Some((integer, held)) => {
            held == Held::Set && !integer.spare
                || index == 0 && target_through(function, site, integer.value)
                || held == Held::Entry && !read_by_an_instruction(function, integer.value)
        }
        None => false,
    };
    arg.copied
        && !integer_may
        && super::emit::loaded_or_constant(function, arg.value)
        && !read_by_an_instruction(function, arg.value)
        && (0..super::ssa_build::MICROSOFT_X64_FLOAT_ARGUMENTS.len()).any(|other| {
            other != index
                && number(other).is_some_and(|copy| copy.value == arg.value)
                && (index.min(other) + 1..index.max(other)).all(passes)
        })
}

/// The floating-point arguments of a Microsoft x64 call, by position: the
/// XMM register of a position when the call lists it (the builder does so
/// only where it holds a value nothing else shows, `xmm_results`) and the
/// function set it on every path. The convention passes the argument of a
/// position in its integer register or in its XMM register, never in both
/// (a variadic callee's duplicate aside), so a value written into XMM N
/// and not read again before the call is argument N. Where the function
/// also set the integer register of that position for the call alone, the
/// two contend and neither is taken here: the position keeps its integer
/// register and the function its floating-point issue. A register that
/// holds a vector is not taken either ([`float_lane`]).
///
/// A register an instruction read after writing it (`Arg::spare`) holds an
/// argument or a temporary. It is taken, as uncertain, only where the
/// integer register of its position holds no known value (what a call
/// left there), and it does not extend the argument list. Where the
/// integer register holds the function's entry value (a method hands
/// `this` on in RCX) or a leftover, it is shown instead and the position
/// is ambiguous ([`ambiguous_floats`]). For a callee not followed
/// (`unfollowed`, [`unfollowed_callee`]) it does extend the list, and is
/// taken past the last integer register the function set.
///
/// A direct callee of the image decides a position its own code settles:
/// one whose body reads XMM N as a number and not the integer register of
/// that position takes the floating-point argument there (`reads`, from
/// `callee_reads`), whatever the integer register holds.
///
/// Each entry is the register's argument record, the value shown, its
/// lane, and whether it is uncertain.
fn float_arguments<'a>(
    function: &Function,
    site: &'a CallSite,
    convention: CallConvention,
    state: &[Option<(&Arg, Held)>],
    reads: u32,
    unfollowed: bool,
) -> Vec<Option<(&'a Arg, ValueId, FloatLane, bool)>> {
    if convention != CallConvention::MicrosoftX64 {
        return Vec::new();
    }
    let set = last_set(state);
    super::ssa_build::MICROSOFT_X64_FLOAT_ARGUMENTS
        .iter()
        .enumerate()
        .map(|(index, root)| {
            let var = register(function, root)?;
            let arg = site
                .args
                .iter()
                .find(|arg| arg.loc == ArgLoc::Register(var))?;
            let takes = reads >> super::callee_reads::FLOAT_READS_SHIFT & (1 << index) != 0
                && reads & (1 << index) == 0;
            // The callee takes the integer register of the position, also
            // where the text cannot say what that holds.
            if reads & (1 << index) != 0
                && reads >> super::callee_reads::FLOAT_READS_SHIFT & (1 << index) == 0
            {
                return None;
            }
            match float_held(function, arg) {
                Held::Set => {}
                // The callee takes it whatever it holds: the function's
                // own parameter handed on in its position, or one the text
                // cannot say, which leaves the function partial rather
                // than the argument out.
                Held::Entry if takes => {}
                Held::Unknown if takes => {
                    return Some((arg, arg.value, FloatLane::Register, false));
                }
                _ => return None,
            }
            // A register moved from one a call left holds the whole
            // register the callee returned: its width is the callee's.
            // So does one the callee takes, whose content no width is known of.
            let (value, lane) = float_lane(function, arg.value).or_else(|| {
                moved_unknown(function, arg)
                    .or(takes.then_some(FloatLane::Register))
                    .map(|lane| (arg.value, lane))
            })?;
            let (value, lane) = against_read(arg, value, lane, reads, index);
            let spare = arg.spare && !copied_on(function, site, state, index, arg);
            if reads >> super::callee_reads::FLOAT_READS_SHIFT & (1 << index) != 0
                && reads & (1 << index) == 0
            {
                return Some((arg, value, lane, false));
            }
            // A register that may be a temporary gives way to an integer
            // register the position has at all, also one that still holds
            // the function's entry value (`this` handed on to a method).
            // An earlier call's result the function also works with (a
            // pointer it loads through, copied on to another register) is
            // no more put there for this call than any other value an
            // instruction reads.
            let contended = match state.get(index).copied().flatten() {
                Some((integer, Held::Set)) => {
                    spare
                        || !(integer.spare
                            || leftover(function, integer.value, false)
                            || (matches!(function.value(integer.value).op, Op::CallResult { .. })
                                && read_by_an_instruction(function, integer.value)))
                }
                // Past the integers the function set, one that holds what
                // it received is no evidence of an argument.
                Some(_) => spare && !(unfollowed && index >= set),
                None => false,
            };
            (!contended).then_some((arg, value, lane, spare))
        })
        .collect()
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CalleeKind {
    /// An observed import slot names the callee.
    Import,
    /// A symbol names the function at the target address.
    Symbol,
    /// A direct target without a name: printed as `sub_<address>`.
    Address,
    /// The target is a computed value.
    Indirect,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RecoveredCall {
    pub instruction: InsnIx,
    pub kind: CalleeKind,
    /// The name the call is printed under. An indirect call has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Index into the function's observed import uses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<u64>,
    /// The pointer slot an indirect call loads its target from, when a
    /// table names the import bound to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub convention: Option<CallConvention>,
    pub args: Vec<RecoveredArg>,
    pub arity: Source,
    /// The callee's prototype declares a floating-point result: XMM0 holds
    /// it after the call.
    #[serde(skip)]
    pub(crate) float_result: bool,
    /// The width of that result where the prototype is the callee's own and
    /// it is a `float` or a `double`: the call itself has the value.
    #[serde(skip)]
    pub(crate) scalar_result: Option<u16>,
    /// Why a fixed arity is trusted beyond the general prototype database.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature_evidence: Option<SignatureEvidence>,
    #[serde(skip)]
    pub(super) incomplete_arguments: bool,
    /// The XMM argument registers (bit N for XMM N) this call was given a
    /// value in that the text does not show, and whether it was given a
    /// stack argument the list does not show: what the function is partial
    /// for (`pipeline::mark_unshown_floats`, `dropped_stack_arguments`). The
    /// text says so at the call.
    #[serde(skip)]
    pub(crate) unshown_floats: u8,
    #[serde(skip)]
    pub(crate) unshown_stack: bool,
    /// The callee takes the address of a stack parameter, and which slots it
    /// reads through it is not known: the list may lack a stack argument, or
    /// its last one may be none ([`last_may_align`]).
    /// Nothing else is missing that `unshown_stack` says
    /// (`pipeline::dropped_stack_arguments`).
    #[serde(skip)]
    pub(crate) stack_count_in_doubt: bool,
    /// XMM argument registers (bit N for XMM N) that hold a value the
    /// function computed and may equally be a temporary, at a position
    /// whose integer register may be the argument instead
    /// ([`ambiguous_floats`]). The text shows neither as the other, and the
    /// function keeps its floating-point issue (`xmm_results::discharge`).
    #[serde(skip)]
    pub(super) float_withheld: u8,
    /// Microsoft x64: at a position whose integer register the list shows,
    /// the XMM register the function wrote instead or as well, with nothing
    /// to say which of the two the callee takes ([`rival_floats`]). The
    /// text names it beside the integer one, which it marks as uncertain.
    /// Without a `float` lane its `value` is that of the integer register,
    /// and the text gives no value.
    #[serde(skip)]
    pub(crate) rivals: Vec<RecoveredArg>,
    /// XMM registers (bit N for XMM N) the callee is proven neither to read
    /// nor to write ([`untouched_floats`]): the call needs no value there.
    #[serde(skip)]
    pub(super) float_untouched: u8,
    /// The XMM argument registers past the numbers the callee's own symbols
    /// say it takes, none of which its code reads either, and those of the
    /// positions it reads in the integer register (`integer_positions`):
    /// what one holds is no argument, and nothing is left out by not showing
    /// it.
    #[serde(skip)]
    pub(super) float_past: u8,
    #[serde(skip)]
    pub(super) hide_arguments: bool,
    /// Whether the callee's declared prototype is variadic; `None` without
    /// one. A System V variadic callee reads AL, the count of the vector
    /// registers its arguments use.
    #[serde(skip)]
    pub(crate) variadic: Option<bool>,
    /// The callee has a declared prototype: a database row, or the
    /// parameters its C++ symbol gives, every one passed in an integer
    /// register (`Prototype::from_itanium_symbol`).
    #[serde(skip)]
    pub(crate) prototyped: bool,
    /// A call of a function with no known prototype that may also take a
    /// floating-point argument the function received in XMM0 and hands on
    /// untouched, with nothing to say whether it does
    /// (`pipeline::unknown_float_passthroughs`): the text says so.
    #[serde(skip)]
    pub(crate) float_unshown: bool,
    /// A call of a function with no known prototype where the integer
    /// argument register right after those shown still holds what the
    /// function received, with nothing to say whether the callee reads it
    /// (`pipeline::unknown_float_passthroughs`): the text says so.
    #[serde(skip)]
    pub(crate) integer_unshown: bool,
    /// Microsoft x64 positions (bits 0 to 3) whose integer register the
    /// list shows although the position may pass its XMM register
    /// instead: the function hands on both as it received them, and
    /// nothing says which the callee reads
    /// (`pipeline::unknown_float_passthroughs`). The text shows `?` there.
    #[serde(skip)]
    pub(crate) undecided_positions: u8,
    /// An argument shown is the table the call finds its target in, and an
    /// XMM register this function never uses may still hold a number it
    /// received at that position (`pipeline::unknown_float_passthroughs`).
    #[serde(skip)]
    pub(crate) table_or_number: bool,
    /// A stack argument slot the caller wrote less than the whole of (a
    /// 32-bit store into a 64-bit slot) whose callee may read more than
    /// was written: the bytes above the store are whatever the slot held
    /// before, so the argument is not known. The list stops before it
    /// ([`narrow_stack_argument`]) and the call is reported as dropping a
    /// stack argument.
    /// So is one that may take another argument behind the last it shows
    /// ([`further_argument_in_doubt`]).
    #[serde(skip)]
    pub(crate) narrow_stack: bool,
    /// The callee may hand its stack argument slots on to a destination
    /// not known, and a slot the stores for this call leave unknown may
    /// hold what this function stored there for an earlier call
    /// (`stale_stack_slots`), which the callee's own code does not read:
    /// the text marks the call `?` after its arguments and says so.
    #[serde(skip)]
    pub(crate) stale_stack: bool,
    /// The arguments a call through a pointer may have past its list, as a
    /// note after it names them: up to the last of the values this function
    /// stored in the stack argument slots from the first on. A local variable may lie there instead
    /// ([`placed_past_registers`]).
    #[serde(skip)]
    pub(crate) maybe_more: Option<String>,
    /// How many of the last `args` are registers the callee is proven not
    /// to use ([`CalleeSource::argument_uses`]) and whose value this
    /// function read since it was written: left over from that read, or
    /// arguments the callee ignores. The text names them.
    #[serde(skip)]
    pub(crate) unread: usize,
    /// How many of the last `args` are registers holding [`base_address`],
    /// read since it was written.
    #[serde(skip)]
    pub(crate) bases: usize,
    /// The positions in `args` of stack arguments the caller wrote only
    /// the low bits of (32, 16 or 8, beside each), which the callee reads
    /// no more of: the text marks them `/*low 32*/`.
    #[serde(skip)]
    pub(crate) low_stack: Vec<(usize, u32)>,
    /// One of `low_stack` is a slot code that is not known, which the callee
    /// hands it on to, may read more of ([`narrow_stack_argument`]).
    #[serde(skip)]
    pub(crate) low_in_doubt: bool,
    /// A call shown without arguments whose callee is known to take none.
    #[serde(skip)]
    pub(crate) takes_nothing: bool,
    /// The one argument shown is [`received_object`]: nothing else of what
    /// the callee takes is known.
    #[serde(skip)]
    pub(crate) object_only: bool,
    /// How many of the last integer (System V: before the numbers) and of
    /// the last floating-point arguments are only possible: nothing but
    /// what the register still holds speaks for them ([`only_possible`]).
    /// The text names them in a note after the list, and they are no
    /// evidence of a parameter of this function.
    #[serde(skip)]
    pub(crate) possible: [u8; 2],
    /// How many of those hold what this function keeps over the call
    /// ([`kept_for_later`]): `unread` and `bases` count without them.
    #[serde(skip)]
    pub(crate) kept: [u8; 2],
    /// How many of the integer register arguments, the last ones, are only
    /// registers this function received and hands on to a variadic callee
    /// that saves them (`/*?*/`), where nothing says how many parameters
    /// this function has: no evidence of a parameter of its own.
    #[serde(skip)]
    pub(crate) handed_on: usize,
    /// The selector stub does not prove the method's full arity, but x0 is
    /// still its receiver. Keep that one observed input in the text.
    #[serde(skip)]
    pub(super) show_objc_receiver: bool,
    /// The value holding the integer result, when the convention names one
    /// and something may read it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<ValueId>,
    /// A jump to the callee: it returns to this function's caller.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tail: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assumption: Option<AssumptionId>,
    /// What the convention's return register held at the call, when the
    /// function computed it on every path and nothing but the call can
    /// read it. The convention passes nothing there, so a compiler that
    /// sets it for the call contradicts the assumed convention: the callee
    /// reads the register (an indirect-call guard is handed its target
    /// this way, a stack probe its size) or leaves it in place. The value
    /// is shown with the call instead of being dropped as dead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carried: Option<RecoveredArg>,
    /// The call has the shape of a stack-cookie check and is taken to
    /// leave the return register as it was: see `keep_checked_results`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keeps_result: bool,
    /// An Objective-C message send whose selector argument (x1 / rsi) is
    /// loaded from a selector reference: the selector it holds (observed).
    /// The argument is printed as the selector's string literal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
    /// Arguments of an Objective-C runtime call loaded from a class
    /// reference, by position, with the class it names (observed). Shown as
    /// a comment after the argument.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arg_classes: Vec<(u32, String)>,
    /// The routine the call instruction reaches when the name is that of
    /// the target it forwards to: `_guard_dispatch_icall` for a CFG
    /// dispatch whose target register holds a known callee.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    /// The name is inferred, not read from a table: what it rests on
    /// (`vtable_slot`, `entry_argument`, `libid:<rule>`; see
    /// `CalleeSource::name_evidence`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inferred: Option<String>,
    /// An unnamed direct callee's resemblance to library code
    /// (`CalleeSource::library_resemblance`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resembles: Option<String>,
    /// Constant arguments that point at the start of a string in a
    /// read-only string section, by position: the string (observed bytes)
    /// and whether it is UTF-16. Printed as the literal, with the address
    /// in a comment.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arg_strings: Vec<(u32, String, bool)>,
    /// Constant arguments a symbol table names as data, by position: shown
    /// as `/* &name */` after the argument.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arg_symbols: Vec<(u32, String)>,
    /// A Control Flow Guard dispatch whose target no table names (row 81):
    /// `carried` holds the target register, and the call is printed as a
    /// call through it, `name` naming the dispatcher in a note.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cfg_dispatch: bool,
}

impl RecoveredCall {
    /// The width of the `float` or `double` the callee returns by its
    /// prototype, or by the C library's declaration of the name a symbol
    /// gives it.
    pub(super) fn stated_scalar(&self) -> Option<u16> {
        self.scalar_result.or_else(|| {
            (self.name.as_deref())
                .filter(|_| self.kind == CalleeKind::Symbol)
                .and_then(library_scalar)
        })
    }
}

impl RecoveredCall {
    /// The name of the function the call goes to, where the image says it.
    /// The name of a variable that holds the address says none, nor does the
    /// dispatcher of Control Flow Guard.
    pub(crate) fn known_callee(&self) -> Option<&str> {
        let known = match self.kind {
            CalleeKind::Import | CalleeKind::Address => true,
            CalleeKind::Symbol => self.target.is_some() || self.slot.is_some(),
            CalleeKind::Indirect => false,
        };
        self.name
            .as_deref()
            .filter(|name| known && !self.cfg_dispatch && *name != GUARD_DISPATCH)
    }
}

impl RecoveredCall {
    /// The values the text shows with the call that are not in its
    /// argument list.
    pub(crate) fn beside(&self) -> impl Iterator<Item = &RecoveredArg> {
        self.carried.iter().chain(self.rival_values())
    }

    /// The [`RecoveredCall::rivals`] the text shows with their value.
    pub(crate) fn rival_values(&self) -> impl Iterator<Item = &RecoveredArg> {
        self.rivals.iter().filter(|rival| rival.float.is_some())
    }

    /// How many arguments hold what this function keeps over the call.
    pub(crate) fn kept(&self) -> usize {
        self.kept.iter().map(|&count| usize::from(count)).sum()
    }

    pub(super) fn displayed_arguments(&self) -> &[RecoveredArg] {
        if self.hide_arguments {
            if self.show_objc_receiver {
                &self.args[..1]
            } else {
                &[]
            }
        } else {
            &self.args
        }
    }

    /// Whether the call shows one argument, only possible, and it is what an
    /// earlier call returned ([`result_handed_back`]): no evidence that the
    /// function passed it, nor that it did not keep it for its own return.
    pub(super) fn possible_result(&self, function: &Function) -> bool {
        self.possible[0] == 1
            && matches!(self.args.as_slice(), [arg] if arg.float.is_some()
                && matches!(function.value(arg.value).op, Op::CallResult { .. }))
    }

    pub fn lowest_confidence(&self) -> Option<Confidence> {
        self.args.iter().map(|arg| arg.confidence).min()
    }
}

#[derive(Debug, Clone, Default)]
pub struct CallTable {
    pub calls: Vec<RecoveredCall>,
    /// The function's own name as the name source gives it for its entry,
    /// and whether it is inferred (a vtable slot) rather than read from a
    /// table. Printed above the definition unless the definition carries
    /// it ([`definition_name`](Self::definition_name)).
    pub own_name: Option<(String, bool)>,
    /// The name the definition is printed under: the function's own name
    /// from a table that names functions (`CalleeSource::defined_name`).
    /// A stub, a thunk or an inferred name keeps `sub_<entry>`.
    pub definition_name: Option<String>,
    /// What the function's own symbols say of its parameters, where its
    /// code agrees ([`own_arguments`]).
    pub(crate) own_arguments: Option<DeclaredArguments>,
    /// Constants printed as the strings and data names they point at.
    pub constants: super::literals::Constants,
    by_value: HashMap<ValueId, u32>,
    by_block: HashMap<BlockId, u32>,
    /// Microsoft x64, in a function that spills argument registers to its
    /// home space: what each direct call's callee reads, as
    /// [`CalleeSource::argument_reads`] gives it, for
    /// [`super::home_space::call_may_read`].
    callee_reads: HashMap<super::home_space::CallAt, Option<u32>>,
}

impl CallTable {
    /// What the callee of the direct call at `at` reads, when the table
    /// asked: `None` when it did not or the callee has no answer.
    pub fn callee_reads(&self, at: super::home_space::CallAt) -> Option<u32> {
        self.callee_reads.get(&at).copied().flatten()
    }

    /// The recovered form of a call value.
    pub fn of_value(&self, call: ValueId) -> Option<&RecoveredCall> {
        self.by_value
            .get(&call)
            .and_then(|&index| self.calls.get(index as usize))
    }

    /// The recovered form of the tail call that ends a block.
    pub fn of_block(&self, block: BlockId) -> Option<&RecoveredCall> {
        self.by_block
            .get(&block)
            .and_then(|&index| self.calls.get(index as usize))
    }
}

/// A printable name for an import. Import strings come from the image and
/// may hold anything, so only characters that occur in exported C and
/// decorated C++ names are kept.
pub fn import_name(target: &PeImportTarget) -> String {
    match (&target.name, target.ordinal) {
        (Some(name), _) if !name.text.is_empty() => sanitize(&name.text),
        (_, Some(ordinal)) => {
            let library = target
                .library
                .text
                .rsplit_once('.')
                .map_or(target.library.text.as_str(), |(stem, _)| stem);
            // A dotted library stem (`Windows.Storage.dll`) would print a
            // member access; the dots become underscores.
            format!("{}_ordinal_{ordinal}", sanitize(library).replace('.', "_"))
        }
        _ => format!("import_{:x}", target.slot_address),
    }
}

/// The name an import is printed under: the qualified name of a decorated
/// C++ import, which `crate::demangle_msvc` reads from an MSVC decoration
/// and `callees::itanium_qualified_name` from an Itanium one (an ELF slot's
/// relocation symbol), and [`import_name`] otherwise. The decorated name
/// stays in the provenance.
pub fn import_display_name(target: &PeImportTarget) -> String {
    target
        .name
        .as_ref()
        .and_then(|name| {
            crate::demangle_msvc::qualified_name(&name.text)
                .or_else(|| super::callees::itanium_qualified_name(&name.text))
        })
        .map(|qualified| super::callees::c_identifier(&qualified))
        .unwrap_or_else(|| import_name(target))
}

/// The pointer an AArch64 authentication (`AUTIA`, or the check of
/// `BLRAA`/`BLRAAZ`/`BRAA`) produced `value` from: its result is that
/// pointer with the signature removed, under the module's assumption that
/// authentication succeeds (see `pac`). `None` for any other value.
fn authenticated_pointer(function: &Function, value: ValueId) -> Option<ValueId> {
    let Op::Result { of, index } = function.values.get(value as usize)?.op else {
        return None;
    };
    let Op::Intrinsic { name, args } = &function.values.get(of as usize)?.op else {
        return None;
    };
    let Some(crate::decompile::hir::IntrinsicDef::Effect {
        effect,
        reads,
        writes,
        ..
    }) = function.intrinsics.get(*name as usize)
    else {
        return None;
    };
    let crate::ir::Effect::Aarch64PointerAuth {
        op: crate::ir::Aarch64PacOp::Authenticate,
        pointer: crate::ir::Value::Read { location },
        destination: Some(destination),
        ..
    } = effect.as_ref()
    else {
        return None;
    };
    let crate::ir::Location::Register { slice } = location.as_ref() else {
        return None;
    };
    if slice.root != destination.root || slice.bits != 64 || reads.len() != args.len() {
        return None;
    }
    let register = |var: &VarId| {
        matches!(&function.vars.get(*var as usize)?.variable,
            Variable::Register { root } if *root == destination.root)
        .then_some(())
    };
    // The result read is the destination register's new value.
    register(writes.get(usize::from(index))?)?;
    let position = reads.iter().position(|var| register(var).is_some())?;
    args.get(position).copied()
}

/// The address of the fixed slot an indirect target is loaded from, also
/// through an authentication of the loaded pointer.
pub(super) fn loaded_slot(function: &Function, target: ValueId) -> Option<u64> {
    let target = authenticated_pointer(function, target).unwrap_or(target);
    let Op::Load { addr, .. } = function.values.get(target as usize)?.op else {
        return None;
    };
    match function.values.get(addr as usize)?.op {
        Op::Const(address) => u64::try_from(address.get()).ok(),
        _ => None,
    }
}

/// Keep identifier characters and the punctuation of decorated names;
/// replace everything else, so a name can neither end a comment nor start
/// another token.
pub fn sanitize(name: &str) -> String {
    let mut text: String = name
        .chars()
        .take(MAX_NAME_BYTES)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '?' | '@' | '$' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if text.is_empty() || text.starts_with(|c: char| c.is_ascii_digit()) {
        text.insert(0, '_');
    }
    text
}

fn register(function: &Function, root: &str) -> Option<VarId> {
    function
        .vars
        .iter()
        .position(|var| matches!(&var.variable, Variable::Register { root: name } if name == root))
        .map(|index| index as VarId)
}

fn assumption(function: &mut Function, convention: CallConvention) -> AssumptionId {
    let kind = AssumptionKind::CallAbi { convention };
    if let Some(known) = function.assumptions.iter().find(|known| known.kind == kind) {
        return known.id;
    }
    let id = function.assumptions.len() as AssumptionId;
    function.assumptions.push(Assumption { id, kind });
    id
}

/// Turn every jump through an observed import slot into a tail call under
/// the image's convention, on x86-64 also every jump in tail position
/// through a fixed pointer slot, and every direct jump in tail position to
/// the start of another function: one the graph names as a tail jump
/// (`GraphSideInfo::tail_jumps`) or one the decompiler left out of the
/// function (`GraphSideInfo::tail_targets`, see `tailcall::trim`). Returns
/// how many jumps were converted.
///
/// A jump is in tail position when the stack pointer is as at entry and,
/// where the return address is a register, that register still holds the
/// caller's return address (see [`in_tail_position`]). A direct jump to a
/// start the decompiler left out that is not in tail position stays
/// unrecovered; [`refused_tail_targets`] lists such starts, and the
/// pipeline then decompiles them as part of the function again.
///
/// A jump to a start is a tail call under Go's register convention when
/// Go's function table lists the start (`GraphSideInfo::go_tail_targets`)
/// or the function's own calls follow it, under the image's convention
/// otherwise.
///
/// The jump's continuation was unknown, so every register reaching it was
/// observed. A callee under the convention reads its argument registers
/// and memory, and must leave what the convention preserves as this
/// function's caller expects it; nothing else is observed any more.
pub fn prepare(function: &mut Function, side: Option<&GraphSideInfo>) -> u32 {
    let Some(image_convention) =
        side.and_then(|side| convention_for_image(&side.format, &side.architecture))
    else {
        return 0;
    };
    // A jump to a function start is a tail call under the convention of
    // the function's own calls when those are Go's, under the image's
    // otherwise.
    let direct_convention = function
        .assumptions
        .iter()
        .find_map(|assumption| match assumption.kind {
            AssumptionKind::CallAbi {
                convention:
                    convention @ (CallConvention::GoInternalAmd64 | CallConvention::GoInternalArm64),
            } => Some(convention),
            _ => None,
        })
        .unwrap_or(image_convention);
    let tail_targets: &[u64] = side.map_or(&[], |side| &side.tail_targets);
    let tail_jumps: &[u64] = side.map_or(&[], |side| &side.tail_jumps);
    // A start Go's function table lists is entered under Go's convention,
    // whatever this function's own calls show (a wrapper that only jumps
    // has none).
    let go_tail_targets: &[u64] = side.map_or(&[], |side| &side.go_tail_targets);
    let go_convention = side.and_then(|side| go_register_convention(&side.architecture));
    let mut converted = 0;
    let mut left_by_jump = false;
    let x86_64 = matches!(
        image_convention,
        CallConvention::SysvAmd64 | CallConvention::MicrosoftX64
    );
    // A function that names no stack pointer leaves it as it was at entry
    // at every jump. The first conversion below adds the variable (the
    // callee reads it), which a later jump's observed values then lack.
    let entry_stack =
        stack_pointer(image_convention).is_some_and(|root| register(function, root).is_none());
    // Likewise a register the function never names that a conversion below
    // adds as an input: the later jumps' observed values lack it too.
    let named = function.vars.len();
    let in_tail_position =
        |function: &Function, values: &[(RetLoc, ValueId)], convention: CallConvention| {
            in_tail_position(function, values, convention)
                || (entry_stack
                    && super::structure_tail::link_is_the_callers(function, values, convention))
        };
    for index in 0..function.blocks.len() {
        let block = &function.blocks[index];
        // The stub of a conditional jump's taken arm stands for the jump
        // when the graph names that jump as a tail jump: the arm is the
        // tail call.
        let stub = block.insn_count == 0;
        let Some(insn) = exit_insn(function, index, tail_jumps) else {
            continue;
        };
        let (target, values, convention, fresh) = match &block.term {
            _ if stub && !matches!(block.term, Terminator::Unrecovered { .. }) => continue,
            // A jump through an observed import slot.
            Terminator::IndirectJump {
                target,
                targets,
                values,
            } if targets.is_empty() && insn.import.is_some() => (
                Target::Indirect { value: *target },
                values,
                image_convention,
                false,
            ),
            // An x86-64 jump in tail position to a code pointer that is not
            // computed from an index: one read from a fixed slot (an ELF
            // GOT entry, a PE pointer the loader fills) or through an
            // object, or an entry register.
            Terminator::IndirectJump {
                target,
                targets,
                values,
            } if targets.is_empty()
                && x86_64
                && code_pointer(function, *target)
                && in_tail_position(function, values, image_convention) =>
            {
                (
                    Target::Indirect { value: *target },
                    values,
                    image_convention,
                    true,
                )
            }
            // A direct jump in tail position to the start of another
            // function: one the graph did not follow, or one whose blocks
            // the decompiler left out.
            Terminator::Unrecovered {
                target: Some(destination),
                targets,
                values,
            } if targets.is_empty()
                && (tail_jumps.contains(&insn.address) || tail_targets.contains(destination))
                && in_tail_position(function, values, image_convention) =>
            {
                (
                    Target::Direct {
                        address: *destination,
                    },
                    values,
                    match go_convention {
                        Some(go) if go_tail_targets.contains(destination) => go,
                        _ => direct_convention,
                    },
                    true,
                )
            }
            _ => continue,
        };
        let address = insn.address;
        // Without the memory state the call has nothing to read memory
        // through; such a jump through a slot stays as it is (decided
        // before anything is added to the function).
        let has_memory = values
            .iter()
            .any(|(loc, _)| matches!(loc, RetLoc::Memory(_)));
        if !has_memory && !matches!(target, Target::Direct { .. }) {
            continue;
        }
        let mut values = values.clone();
        let mut inputs: Vec<VarId> = convention
            .input_registers()
            .iter()
            .filter_map(|root| register(function, root))
            .collect();
        // A jump to a Go function may enter the write barrier's common
        // body, which reads one register outside the convention (see
        // `go_contract_input`): it is a candidate input too.
        let contract = match convention {
            CallConvention::GoInternalArm64 => Some("x25"),
            CallConvention::GoInternalAmd64 => Some("r11"),
            _ => None,
        };
        if let Some(var) = contract.and_then(|root| register(function, root))
            && matches!(target, Target::Direct { .. })
            && !inputs.contains(&var)
        {
            inputs.push(var);
        }
        // The XMM registers that reach the jump with a floating-point
        // value nothing else shows (semantic row 74, `xmm_results`), and
        // those holding the function's entry value that the callee reads
        // as its argument (`Sites::results`).
        let mut spare: Vec<VarId> = Vec::new();
        let mut elsewhere: Vec<VarId> = Vec::new();
        let mut for_more: Vec<VarId> = Vec::new();
        let mut carried: Vec<VarId> = Vec::new();
        if let Some(sites) = side.map(|side| &side.float_sites) {
            let handed = sites.results.get(&address).copied().unwrap_or(0);
            let mask = sites.candidates(address) | handed;
            let read = sites.spare.get(&address).copied().unwrap_or(0);
            for (position, root) in super::ssa_build::float_argument_registers(convention)
                .iter()
                .enumerate()
            {
                if mask & (1 << position) == 0 {
                    continue;
                }
                let var = match register(function, root) {
                    Some(var)
                        if usize::from(var) < named
                            || values.iter().any(|(loc, _)| loc.var() == var) =>
                    {
                        var
                    }
                    // A register below an argument (System V) that the
                    // function never names reaches the jump with its entry
                    // value, as long as nothing may have changed it.
                    _ if fresh && !unnamed_may_change(function, index) => {
                        let (var, value) = entry_value(
                            function,
                            Variable::Register {
                                root: (*root).into(),
                            },
                            128,
                            Class::Int,
                        );
                        values.push((RetLoc::Live(var), value));
                        var
                    }
                    _ => continue,
                };
                if !inputs.contains(&var) {
                    inputs.push(var);
                    if read & (1 << position) != 0 {
                        spare.push(var);
                    }
                }
            }
        }
        if fresh && !unnamed_may_change(function, index) {
            // An input register the function never names reaches the jump
            // with its entry value; without it, a later argument register
            // the function set could not be placed. After a call or an
            // unmodeled instruction it is not known to (see
            // `unnamed_may_change`).
            for root in convention.input_registers() {
                let added = register(function, root).filter(|&var| usize::from(var) >= named);
                if let Some(var) = added
                    && !values.iter().any(|(loc, _)| loc.var() == var)
                {
                    let (_, value) = entry_value(
                        function,
                        Variable::Register {
                            root: (*root).into(),
                        },
                        64,
                        Class::Int,
                    );
                    values.push((RetLoc::Live(var), value));
                } else if register(function, root).is_none() {
                    let (var, value) = entry_value(
                        function,
                        Variable::Register {
                            root: (*root).into(),
                        },
                        64,
                        Class::Int,
                    );
                    values.push((RetLoc::Live(var), value));
                    inputs.push(var);
                }
            }
        }
        // A function that touches no memory before a direct tail jump
        // passes the memory as it was at entry.
        let mem = match values
            .iter()
            .find(|(loc, _)| matches!(loc, RetLoc::Memory(_)))
        {
            Some(&(_, mem)) => mem,
            None if matches!(target, Target::Direct { .. }) => {
                let (var, mem) = entry_memory(function);
                values.push((RetLoc::Memory(var), mem));
                mem
            }
            None => continue,
        };
        if let Some(side) = side {
            let sites = &side.float_sites;
            let registers = |read: &_| read_integers(function, read, address, convention);
            spare.extend(registers(&sites.read_integers));
            elsewhere.extend(registers(&sites.read_elsewhere));
            for_more.extend(registers(&sites.read_for_more));
            carried.extend(registers(&sites.carried));
        }
        let args: Vec<Arg> = inputs
            .iter()
            .filter_map(|&var| {
                let &(_, value) = values.iter().find(|(loc, _)| loc.var() == var)?;
                // Whether the register was written is not recorded at a
                // jump. A register that still holds its entry value was
                // either never written, restored, or kept by the calls
                // on the way.
                let written = !entry_on_every_path(function, var, value);
                Some(Arg {
                    loc: ArgLoc::Register(var),
                    value,
                    written,
                    spare: spare.contains(&var),
                    elsewhere: elsewhere.contains(&var),
                    for_more: for_more.contains(&var),
                    carried: carried.contains(&var),
                    copied: false,
                })
            })
            .collect();
        let kept: Vec<(RetLoc, ValueId)> = values
            .iter()
            .filter_map(|&(loc, value)| match loc {
                RetLoc::Memory(_) => Some((loc, value)),
                _ => {
                    let var = loc.var();
                    let preserved = matches!(
                        function.vars.get(usize::from(var)).map(|var| &var.variable),
                        Some(Variable::Register { root }) if convention.preserves_register(root)
                    );
                    preserved.then_some((RetLoc::Preserved(var), value))
                }
            })
            .collect();
        left_by_jump |= matches!(target, Target::Direct { .. });
        if stub {
            // The arm now ends in a call of the function it leaves for.
            function.blocks[index].kind = BlockKind::Code;
        }
        let assumption = assumption(function, convention);
        function.blocks[index].term = Terminator::TailCall {
            site: Box::new(CallSite {
                target,
                convention: Some(convention),
                args,
                mem,
                link_address: None,
                assumption: Some(assumption),
                preserved: Default::default(),
                stack: Vec::new(),
            }),
            values: kept,
        };
        function.issues.retain(|issue| {
            !(matches!(
                issue.kind,
                IssueKind::UnresolvedContinuation | IssueKind::MissingSuccessor
            ) && issue.address == Some(address))
        });
        if !function.has_issue(IssueKind::InferredCallAbi) {
            function.issues.push(Issue {
                kind: IssueKind::InferredCallAbi,
                address: None,
            });
            function
                .issues
                .sort_by_key(|issue| (issue.kind, issue.address));
        }
        converted += 1;
    }
    // The function-wide note that an edge leaves the recovered blocks
    // stays only while such an edge may: any unrecovered exit (a direct
    // one, a stub of a branch target, or one whose recorded successors
    // are not all blocks) or a jump table whose rows may name a
    // destination outside the blocks keeps it.
    let table_complete = |block: &super::hir::Block, targets: &[BlockId]| {
        let last = (block.first_insn + block.insn_count).checked_sub(1);
        let Some(insn) = last.and_then(|last| function.insns.get(last as usize)) else {
            return false;
        };
        side.and_then(|side| {
            side.jump_tables
                .iter()
                .find(|(address, _)| *address == insn.address)
        })
        .is_some_and(|(_, table)| {
            let rows: std::collections::BTreeSet<u64> = table
                .entries
                .iter()
                .map(|entry| entry.target_address)
                .collect();
            rows.len() == targets.len()
        })
    };
    if left_by_jump
        && !function.blocks.iter().any(|block| {
            block.kind == BlockKind::Leave
                || match &block.term {
                    Terminator::Unrecovered { .. } => true,
                    Terminator::IndirectJump { targets, .. } => {
                        !targets.is_empty() && !table_complete(block, targets)
                    }
                    _ => false,
                }
        })
    {
        function
            .issues
            .retain(|issue| issue.kind != IssueKind::MissingSuccessor);
    }
    if converted > 0 {
        function.recount();
    }
    converted
}

/// The instruction of the tail call that ends block `index`: the block's
/// last instruction, or for a conditional tail jump's taken arm (an empty
/// block, see [`prepare`]) the jump that ends its only predecessor.
pub(crate) fn tail_call_insn(function: &Function, index: usize) -> Option<InsnIx> {
    let block = function.blocks.get(index)?;
    if let Some(last) = block.insn_count.checked_sub(1) {
        return Some(block.first_insn + last);
    }
    let [pred] = block.preds[..] else {
        return None;
    };
    let pred = function.blocks.get(pred as usize)?;
    match pred.term {
        Terminator::Branch { then_, .. } if then_ as usize == index => {
            Some(pred.first_insn + pred.insn_count.checked_sub(1)?)
        }
        _ => None,
    }
}

/// The instruction by which block `index` leaves: its last one, or for the
/// stub of a conditional tail jump's taken arm the jump
/// ([`conditional_tail_jump`]).
pub(crate) fn exit_insn<'f>(
    function: &'f Function,
    index: usize,
    tail_jumps: &[u64],
) -> Option<&'f super::hir::Insn> {
    let block = function.blocks.get(index)?;
    match block.insn_count.checked_sub(1) {
        Some(last) => function.insns.get((block.first_insn + last) as usize),
        None => conditional_tail_jump(function, index, tail_jumps),
    }
}

/// The conditional jump whose taken arm is the empty block `index` (the
/// stub of a destination outside the recovered blocks), when the graph
/// names that jump as a tail jump (`tail_jumps`) and the stub's only
/// predecessor ends in it.
fn conditional_tail_jump<'f>(
    function: &'f Function,
    index: usize,
    tail_jumps: &[u64],
) -> Option<&'f super::hir::Insn> {
    let block = &function.blocks[index];
    if block.kind != BlockKind::Leave {
        return None;
    }
    let Terminator::Unrecovered {
        target: Some(destination),
        targets,
        ..
    } = &block.term
    else {
        return None;
    };
    let [pred] = block.preds[..] else {
        return None;
    };
    let pred = function.blocks.get(pred as usize)?;
    let Terminator::Branch { then_, .. } = pred.term else {
        return None;
    };
    if !targets.is_empty() || then_ as usize != index || pred.insn_count == 0 {
        return None;
    }
    let insn = function
        .insns
        .get((pred.first_insn + pred.insn_count - 1) as usize)?;
    (tail_jumps.contains(&insn.address) && block.start == *destination).then_some(insn)
}

/// Replace a named integer call result with an unknown register value when
/// the exact imported callee has a documented void return. The call stays
/// in the HIR as an effect, and later uses of the clobbered register stay
/// visible without falsely flowing from the call as a returned object.
pub(super) fn forget_void_results(function: &mut Function, callees: &dyn CalleeSource) -> u32 {
    let mut void_calls = HashMap::new();
    for (id, value) in function.values.iter().enumerate() {
        let Op::Call(site) = &value.op else { continue };
        let Target::Direct { address } = site.target else {
            continue;
        };
        if callees.returns_void(&Callee::Address(address))
            && let Some(&cause) = function.origins.members(value.origin).first()
        {
            void_calls.insert(id as ValueId, cause);
        }
    }
    let mut changed = 0;
    for value in &mut function.values {
        let Op::CallResult {
            call,
            loc: RetLoc::Integer(var),
        } = value.op
        else {
            continue;
        };
        let Some(&cause) = void_calls.get(&call) else {
            continue;
        };
        value.op = Op::Unknown { var, cause };
        value.basis = Basis::Unknown;
        changed += 1;
    }
    if changed > 0 {
        function.recount();
    }
    changed
}

/// Leave out of the registers an exit hands over to other code of the
/// function (`Function::routine_exits`) each that holds the integer
/// result of a direct call whose callee returns nothing: a documented
/// void import (`CalleeSource::returns_void`) or one its Itanium symbol
/// says is void (`CalleeSource::symbol_no_result`). What such a call
/// leaves in the register is no value of the callee's, and the code there
/// does not read it. Returns how many were left out.
pub(super) fn void_handovers(function: &mut Function, callees: &dyn CalleeSource) -> u32 {
    if function.routine_exits.is_empty() {
        return 0;
    }
    let mut void_calls: HashMap<ValueId, bool> = HashMap::new();
    let mut is_void = |function: &Function, value: ValueId| -> bool {
        let Op::CallResult {
            call,
            loc: RetLoc::Integer(_),
        } = function.value(value).op
        else {
            return false;
        };
        *void_calls.entry(call).or_insert_with(|| {
            let Op::Call(site) = &function.value(call).op else {
                return false;
            };
            let Target::Direct { address } = site.target else {
                return false;
            };
            let callee = Callee::Address(address);
            callees.returns_void(&callee) || callees.symbol_no_result(&callee).is_some()
        })
    };
    let exits: Vec<u64> = function
        .routine_exits
        .iter()
        .map(|(start, _)| *start)
        .collect();
    let mut dropped = 0;
    for index in 0..function.blocks.len() {
        let Terminator::Unrecovered {
            target: Some(target),
            targets,
            values,
        } = &function.blocks[index].term
        else {
            continue;
        };
        if !targets.is_empty() || !exits.contains(target) {
            continue;
        }
        let keep: Vec<bool> = values
            .iter()
            .map(|&(_, value)| !is_void(function, value))
            .collect();
        if keep.iter().all(|keep| *keep) {
            continue;
        }
        if let Terminator::Unrecovered { values, .. } = &mut function.blocks[index].term {
            let mut kept = keep.iter();
            values.retain(|_| *kept.next().unwrap_or(&true));
            dropped += keep.iter().filter(|keep| !**keep).count() as u32;
        }
    }
    if dropped > 0 {
        function.recount();
    }
    dropped
}

/// The stack arguments of each direct tail call under Microsoft x64 and
/// System V (`CallSite::stack`). A jump in tail position leaves the stack
/// pointer as the function was entered with it, so the callee finds its
/// stack arguments where the function found its own: the slot `k` words
/// above the first, past the return address and the convention's home
/// area. Every slot up to the last its callee loads
/// (`CalleeSource::stack_argument_reads`) is what memory holds there at the
/// jump: a value the function stored for the call, or the function's own
/// stack parameter handed on. A jump whose stack pointer is not known to be
/// the entry one gets none. Returns how many tail calls got them.
pub fn tail_stack_arguments(function: &mut Function, callees: &dyn CalleeSource) -> u32 {
    let mut converted = 0;
    for index in 0..function.blocks.len() {
        let Terminator::TailCall { site, values } = &function.blocks[index].term else {
            continue;
        };
        let Some(convention) = site.convention else {
            continue;
        };
        let Some(address) = reads_address(function, site, convention) else {
            continue;
        };
        if !matches!(
            convention,
            CallConvention::SysvAmd64 | CallConvention::MicrosoftX64
        ) || !site.stack.is_empty()
        {
            continue;
        }
        let (Some(base), Some(root)) = (outgoing_stack_base(convention), stack_pointer(convention))
        else {
            continue;
        };
        // The stack pointer at the jump is the entry one: observed so, or
        // never named.
        let entry = match register(function, root) {
            Some(sp) => values.iter().any(|&(loc, value)| {
                loc == RetLoc::Preserved(sp) && sp_entry_offset(function, value, sp) == Some(0)
            }),
            None => true,
        };
        if !entry {
            continue;
        }
        let Some(reads) = callees
            .stack_argument_reads(address, convention)
            // What it takes by address is not listed: the call says so
            // (`pipeline::drops_stack_argument`).
            .map(|reads| reads & STACK_ARGUMENT_SLOTS)
            .filter(|&reads| reads != 0)
        else {
            continue;
        };
        // The stack arguments come after every register position, which
        // the call must show too: where one holds nothing known, the call
        // gets none of them (`tail_stack_args`).
        let known = argument_registers(convention).iter().all(|root| {
            register(function, root).is_some_and(|var| {
                site.args.iter().any(|arg| {
                    arg.loc == ArgLoc::Register(var) && held(function, arg) != Held::Unknown
                })
            })
        });
        if !known {
            continue;
        }
        let mem = site.mem;
        let count = ((u32::BITS - reads.leading_zeros()) as usize).min(MAX_STACK_ARGUMENTS);
        let origin = match tail_call_insn(function, index) {
            Some(instruction) => function.origins.single(instruction),
            None => EMPTY_ORIGIN,
        };
        let (_, sp) = entry_value(
            function,
            Variable::Register { root: root.into() },
            64,
            Class::Int,
        );
        let slot_bytes = stack_argument_slot_bytes(convention);
        let push = |function: &mut Function, op: Op, positioned: bool| {
            let id = function.values.len() as ValueId;
            function.values.push(Value {
                op,
                bits: 64,
                class: Class::Int,
                origin,
                basis: Basis::Derived,
                uses: 0,
                tainted: false,
                address: 0,
                for_effect: false,
                rule: None,
            });
            if positioned {
                function.blocks[index].body.push(id);
            }
            id
        };
        let mut stack = Vec::with_capacity(count);
        for slot in 0..count {
            let offset = 8 + base + slot_bytes * slot as i64;
            let constant = push(
                function,
                Op::Const(super::hir::Const128::new(u128::from(offset as u64))),
                false,
            );
            let addr = push(function, Op::Bin(BinaryOp::Add, sp, constant), true);
            stack.push(push(function, Op::Load { mem, addr }, true));
        }
        if let Terminator::TailCall { site, .. } = &mut function.blocks[index].term {
            site.stack = stack;
            converted += 1;
        }
    }
    if converted > 0 {
        function.recount();
    }
    converted
}

/// Give every tail call an argument for each argument register of its
/// convention that the function never names: the register reaches the
/// callee with its entry value, so it is placed and not a gap. Without it,
/// a later argument register the function set could not be shown (a
/// message-send stub sets the selector register and hands the receiver
/// on as it came). Returns how many arguments were added.
pub fn complete_tail_inputs(function: &mut Function) -> u32 {
    let mut added = 0;
    // The registers the function's own body never names, decided before
    // any is added.
    let named: Vec<String> = function
        .vars
        .iter()
        .filter_map(|var| match &var.variable {
            Variable::Register { root } => Some(root.clone()),
            _ => None,
        })
        .collect();
    for index in 0..function.blocks.len() {
        let Terminator::TailCall { site, .. } = &function.blocks[index].term else {
            continue;
        };
        let Some(convention) = site.convention else {
            continue;
        };
        if unnamed_may_change(function, index) {
            continue;
        }
        let missing: Vec<&'static str> = argument_registers(convention)
            .iter()
            .copied()
            .filter(|root| !named.iter().any(|name| name == root))
            .collect();
        for root in missing {
            let (var, value) = entry_value(
                function,
                Variable::Register { root: root.into() },
                64,
                Class::Int,
            );
            if let Terminator::TailCall { site, .. } = &mut function.blocks[index].term
                && !site.args.iter().any(|arg| arg.loc == ArgLoc::Register(var))
            {
                site.args.push(Arg {
                    loc: ArgLoc::Register(var),
                    value,
                    written: false,
                    spare: false,
                    elsewhere: false,
                    for_more: false,
                    carried: false,
                    copied: false,
                });
                added += 1;
            }
        }
    }
    if added > 0 {
        function.recount();
    }
    added
}

/// Whether a register the function never names may hold something other
/// than its entry value at the end of block `index`: a call or an
/// unmodeled instruction lies on some path from the entry to it (the
/// block's own body included). The builder models what a call or an
/// unmodeled instruction changes only over the variables the function
/// names, so a register it never names is not shown as unknown there; it
/// is not known to hold its entry value either.
pub(crate) fn unnamed_may_change(function: &Function, index: usize) -> bool {
    let mut seen = vec![false; function.blocks.len()];
    let mut work = vec![index];
    while let Some(block) = work.pop() {
        let Some(slot) = seen.get_mut(block) else {
            continue;
        };
        if std::mem::replace(slot, true) {
            continue;
        }
        let block = &function.blocks[block];
        let changes = block.body.iter().any(|&id| {
            matches!(
                function.values.get(id as usize).map(|value| &value.op),
                Some(Op::Call(_) | Op::OpaqueEffect { .. })
            )
        });
        if changes {
            return true;
        }
        work.extend(block.preds.iter().map(|&pred| pred as usize));
    }
    false
}

/// Whether a jump with `values` reaching it leaves the function in tail
/// position under the image's convention `convention`: the stack pointer
/// is as at entry, so the jump hands its target the caller's frame, and
/// where the return address is a register (AAPCS64's X30) that register
/// still holds the caller's return address (see
/// `structure_tail::link_is_the_callers`). A function that never names
/// the stack pointer leaves it as it was.
pub(crate) fn in_tail_position(
    function: &Function,
    values: &[(RetLoc, ValueId)],
    convention: CallConvention,
) -> bool {
    let sp = stack_pointer(convention).and_then(|root| register(function, root));
    let stack = match sp {
        None => true,
        Some(sp) => {
            values
                .iter()
                .find(|(loc, _)| loc.var() == sp)
                .and_then(|&(_, value)| sp_entry_offset(function, value, sp))
                == Some(0)
        }
    };
    stack && super::structure_tail::link_is_the_callers(function, values, convention)
}

/// The starts the decompiler left out of the function
/// (`GraphSideInfo::tail_targets`) that a direct jump still reaches after
/// [`prepare`]: a jump not in tail position, which is no tail call. The
/// pipeline decompiles their blocks as part of the function again.
pub fn refused_tail_targets(function: &Function, side: Option<&GraphSideInfo>) -> Vec<u64> {
    let Some(side) = side else {
        return Vec::new();
    };
    let mut refused: Vec<u64> = function
        .blocks
        .iter()
        .filter_map(|block| match block.term {
            Terminator::Unrecovered {
                target: Some(destination),
                ..
            } if side.tail_targets.contains(&destination) => Some(destination),
            _ => None,
        })
        .collect();
    refused.sort_unstable();
    refused.dedup();
    refused
}

/// Whether an indirect jump's target is a code pointer as such rather than
/// a destination computed from an index (a dispatch table): a value read
/// from a fixed address or through an object, or a register's entry value,
/// or a join of such values. A call's result is not one: a jump to what a
/// call returned is a resolver thunk's (a delay-load helper's), which
/// forwards arguments it reloads from its own spills and is printed as the
/// jump it is (as `structure_tail` decides for every other shape).
fn code_pointer(function: &Function, target: ValueId) -> bool {
    let op = |value: ValueId| function.values.get(value as usize).map(|value| &value.op);
    // A pointer read from an object: `*p` or `*(p + k)` with `p` itself
    // read from memory or an entry register (a method slot).
    let object = |value: ValueId| matches!(op(value), Some(Op::Load { .. } | Op::LiveIn(_)));
    let field = |addr: ValueId| match op(addr) {
        Some(Op::Bin(BinaryOp::Add, a, b)) => {
            (object(*a) && matches!(op(*b), Some(Op::Const(_))))
                || (object(*b) && matches!(op(*a), Some(Op::Const(_))))
        }
        _ => object(addr),
    };
    let simple = |value: ValueId| match op(value) {
        Some(Op::Load { addr, .. }) => matches!(op(*addr), Some(Op::Const(_))) || field(*addr),
        Some(Op::LiveIn(_)) => true,
        _ => false,
    };
    match function.values.get(target as usize).map(|value| &value.op) {
        Some(Op::Phi { inputs, .. }) => {
            !inputs.is_empty() && inputs.iter().all(|&(_, value)| simple(value))
        }
        Some(_) => simple(target),
        None => false,
    }
}

/// The memory variable and its value at entry, added when the function has
/// neither.
pub(super) fn entry_memory(function: &mut Function) -> (VarId, ValueId) {
    entry_value(function, Variable::Memory, 0, Class::Mem)
}

/// A variable and its value at entry, added when the function has neither:
/// state the function never names is as it was at entry.
fn entry_value(
    function: &mut Function,
    variable: Variable,
    bits: u16,
    class: Class,
) -> (VarId, ValueId) {
    let var = match function
        .vars
        .iter()
        .position(|var| var.variable == variable)
    {
        Some(index) => index as VarId,
        None => {
            function.vars.push(Var {
                variable,
                bits,
                class,
            });
            (function.vars.len() - 1) as VarId
        }
    };
    if let Some(index) = function
        .values
        .iter()
        .position(|value| value.op == Op::LiveIn(var))
    {
        return (var, index as ValueId);
    }
    let bits = function.vars[usize::from(var)].bits;
    function.values.push(Value {
        op: Op::LiveIn(var),
        bits,
        class,
        origin: EMPTY_ORIGIN,
        basis: Basis::Derived,
        uses: 0,
        tainted: false,
        address: 0,
        for_effect: false,
        rule: None,
    });
    (var, (function.values.len() - 1) as ValueId)
}

/// Most operations followed back from a stack pointer value to its entry
/// value.
const MAX_STACK_CHAIN: usize = 256;

/// `value`, a value of the stack pointer `sp`, as an offset from its value
/// at function entry: a chain of additions and subtractions of constants
/// (pushes, pops, frame allocation and release) ending at the entry value.
fn sp_entry_offset(function: &Function, mut value: ValueId, sp: VarId) -> Option<i64> {
    let mut offset: i64 = 0;
    for _ in 0..MAX_STACK_CHAIN {
        let current = function.values.get(value as usize)?;
        let constant = |id: ValueId| match function.values.get(id as usize).map(|v| &v.op) {
            Some(Op::Const(constant)) => match current.bits {
                64 => Some(constant.get() as u64 as i64),
                32 => Some(i64::from(constant.get() as u32 as i32)),
                _ => None,
            },
            _ => None,
        };
        match current.op {
            Op::LiveIn(var) if var == sp => return Some(offset),
            Op::Bin(BinaryOp::Add, a, b) => match (constant(a), constant(b)) {
                (None, Some(c)) => {
                    offset = offset.checked_add(c)?;
                    value = a;
                }
                (Some(c), None) => {
                    offset = offset.checked_add(c)?;
                    value = b;
                }
                _ => return None,
            },
            Op::Bin(BinaryOp::Subtract, a, b) => {
                offset = offset.checked_sub(constant(b)?)?;
                value = a;
            }
            _ => return None,
        }
    }
    None
}

/// `value` as an offset from the stack pointer at function entry.
pub fn entry_stack_offset(function: &Function, value: ValueId, sp: VarId) -> Option<i64> {
    let value = function.values.get(value as usize)?;
    let leaf = |id: ValueId| match function.values.get(id as usize).map(|value| &value.op) {
        Some(Op::LiveIn(var)) if *var == sp => Some(None),
        Some(Op::Const(constant)) => Some(Some(constant.get())),
        _ => None,
    };
    let signed = |constant: u128| match value.bits {
        64 => Some(constant as u64 as i64),
        32 => Some(i64::from(constant as u32 as i32)),
        _ => None,
    };
    match &value.op {
        Op::LiveIn(var) if *var == sp => Some(0),
        Op::Bin(BinaryOp::Add, a, b) => match (leaf(*a)?, leaf(*b)?) {
            (None, Some(constant)) | (Some(constant), None) => signed(constant),
            _ => None,
        },
        Op::Bin(BinaryOp::Subtract, a, b) => match (leaf(*a)?, leaf(*b)?) {
            (None, Some(constant)) => signed(constant).and_then(i64::checked_neg),
            _ => None,
        },
        _ => None,
    }
}

/// The entry stack offset `value` is, following sums and differences
/// with constants down to the entry stack pointer (`[rdx - 16]` after
/// `lea rdx, [rsp + 16]`, the slot `pop [rsp]` writes); `None` past
/// [`MAX_OFFSET_STEPS`] steps or at anything else.
pub fn entry_stack_offset_through(function: &Function, value: ValueId, sp: VarId) -> Option<i64> {
    const MAX_OFFSET_STEPS: usize = 16;
    let mut total: i64 = 0;
    let mut id = value;
    for _ in 0..MAX_OFFSET_STEPS {
        if let Some(offset) = entry_stack_offset(function, id, sp) {
            return total.checked_add(offset);
        }
        let current = function.values.get(id as usize)?;
        let constant = |operand: ValueId| match function.values.get(operand as usize)?.op {
            Op::Const(constant) => match current.bits {
                64 => Some(constant.get() as u64 as i64),
                32 => Some(i64::from(constant.get() as u32 as i32)),
                _ => None,
            },
            _ => None,
        };
        match current.op {
            Op::Bin(BinaryOp::Add, a, b) => {
                let (next, step) = match (constant(a), constant(b)) {
                    (None, Some(step)) => (a, step),
                    (Some(step), None) => (b, step),
                    _ => return None,
                };
                total = total.checked_add(step)?;
                id = next;
            }
            Op::Bin(BinaryOp::Subtract, a, b) => {
                total = total.checked_sub(constant(b)?)?;
                id = a;
            }
            _ => return None,
        }
    }
    None
}

/// The least constant the uses of `sum` add to it: `0x40` where the only one
/// is `sum + 0x40` (MSVC's `[rsp + rax*4 + 40h]`, an array at `rsp + 40h`),
/// 0 where one uses it as it is.
fn least_step(function: &Function, sum: ValueId) -> i64 {
    let constant = |id: ValueId| match function.value(id).op {
        Op::Const(constant) => Some(constant.get() as u64 as i64),
        _ => None,
    };
    let mut least: Option<i64> = None;
    let mut found = |step: i64| least = Some(least.map_or(step, |least| least.min(step)));
    for value in &function.values {
        match value.op {
            Op::Bin(BinaryOp::Add, a, b) if a == sum && constant(b).is_some() => {
                found(constant(b).unwrap_or(0));
            }
            Op::Bin(BinaryOp::Add, a, b) if b == sum && constant(a).is_some() => {
                found(constant(a).unwrap_or(0));
            }
            _ => value.op.for_each_operand(|operand| {
                if operand == sum {
                    found(0);
                }
            }),
        }
    }
    for block in &function.blocks {
        block.term.for_each_operand(|operand| {
            if operand == sum {
                found(0);
            }
        });
    }
    least.unwrap_or(0)
}

/// Whether `value` is an address on the stack at an offset not proved: not
/// an entry stack offset itself, but a sum or difference with one among
/// its parts. A sum too deep to follow counts as one.
fn unplaced_stack_address(function: &Function, value: ValueId, sp: VarId) -> bool {
    let mut work = vec![value];
    let mut visited = 0;
    while let Some(id) = work.pop() {
        visited += 1;
        if visited > 64 {
            return true;
        }
        if entry_stack_offset(function, id, sp).is_some() {
            return true;
        }
        if let Some(Op::Bin(BinaryOp::Add | BinaryOp::Subtract, a, b)) =
            function.values.get(id as usize).map(|value| &value.op)
        {
            work.extend([*a, *b]);
        }
    }
    false
}

/// The entry-relative offset an address made of a stack address, parts that
/// are not constants and constants has when the former are all zero. `None`
/// for a stack address without a variable part or less one.
fn indexed_start(function: &Function, id: ValueId, sp: VarId, depth: usize) -> Option<i64> {
    let (add, a, b) = match function.value(id).op {
        Op::Bin(BinaryOp::Add, a, b) => (true, a, b),
        Op::Bin(BinaryOp::Subtract, a, b) => (false, a, b),
        _ => return None,
    };
    // Sums followed back from an address.
    if depth == 16 {
        return None;
    }
    let constant = |id: ValueId| match function.value(id).op {
        Op::Const(c) if function.value(id).bits == 64 => Some(c.get() as u64 as i64),
        _ => None,
    };
    let start = |id| indexed_start(function, id, sp, depth + 1);
    match (constant(a), constant(b)) {
        (_, Some(c)) if add => start(a).map(|at| at.wrapping_add(c)),
        (_, Some(c)) => start(a).map(|at| at.wrapping_sub(c)),
        (Some(c), _) if add => start(b).map(|at| at.wrapping_add(c)),
        _ if add => [a, b]
            .into_iter()
            .find_map(|part| entry_stack_offset(function, part, sp).or_else(|| start(part))),
        // Less a variable part (`alloca`): the bytes below the address.
        _ => None,
    }
}

/// Stack bytes the function itself reads back or whose address it uses as
/// a value. A slot among them is a local, not an outgoing argument.
pub(crate) struct Frame {
    pub(crate) sp: VarId,
    /// Entry-relative offset and width in bytes of every load.
    loaded: Vec<(i64, i64)>,
    /// The memory state each of those loads reads, in the same order.
    load_states: Vec<ValueId>,
    /// Entry-relative offsets whose address is used as a value.
    escaped: BTreeSet<i64>,
    /// Those of `escaped` whose address is used as a value other than to
    /// derive another stack address from it: a variable index added to it
    /// (a frame pointer indexing a local array), a mask realigning it or a
    /// variable size taken from it (`and rsp, -16` and `sub rsp, rax`
    /// right after a push, which leaves RSP at the pushed slot).
    taken: BTreeSet<i64>,
    /// The lowest entry-relative offset to which a part that is not a
    /// constant is added: every byte from there up may be reached.
    indexed: Option<i64>,
    /// The least offset the constants of a stack address with a variable part
    /// give (`indexed_start`). An array starts there, or above where the index
    /// is never zero (`text[c - '0']`).
    array: Option<i64>,
    /// Entry-relative offsets of the stores.
    stored: BTreeSet<i64>,
}

impl Frame {
    /// Whether 32 bytes or more of the frame from `offset` on are never read,
    /// written or addressed. A compiler fills the argument slots it reserves
    /// and leaves up to 16 bytes behind them to align them and the frame, code
    /// written by hand somewhat more, so these are likely the rest of a local
    /// variable that begins before them. One that begins behind the slots and
    /// whose first bytes nothing uses looks the same.
    fn unused_from(&self, offset: i64) -> bool {
        let next = |set: &BTreeSet<i64>| set.range(offset..).next().copied();
        // The return address ends the frame.
        [
            Some(0),
            next(&self.stored),
            next(&self.escaped),
            (self.loaded.iter())
                .filter(|&&(start, width)| start.saturating_add(width) > offset)
                .map(|&(start, _)| start)
                .min(),
            self.indexed,
            self.array,
        ]
        .into_iter()
        .flatten()
        .min()
        .is_some_and(|next| next.saturating_sub(offset) >= 32)
    }

    /// Whether the address of any of the eight bytes at `offset` is used
    /// as a value.
    pub(crate) fn escapes(&self, offset: i64) -> bool {
        self.escapes_slot(offset, 8)
    }

    /// Whether the address of any of the `bytes` bytes at `offset` is used
    /// as a value other than to derive another stack address from it
    /// (`taken`).
    pub(crate) fn taken(&self, offset: i64, bytes: i64) -> bool {
        self.taken
            .range(offset..offset.saturating_add(bytes))
            .next()
            .is_some()
    }

    fn escapes_slot(&self, offset: i64, bytes: i64) -> bool {
        self.escaped
            .range(offset..offset.saturating_add(bytes))
            .next()
            .is_some()
    }

    /// Whether an address of the slot is used as a value, or a stack
    /// address plus a variable part may reach it: the slot may be read or
    /// written other than as an outgoing argument.
    fn reached(&self, offset: i64, bytes: i64) -> bool {
        self.reached_from_base(offset, bytes)
            || self
                .array
                .is_some_and(|start| offset.saturating_add(bytes) > start)
    }

    /// `reached`, but for the slots only an `array` may cover.
    fn reached_from_base(&self, offset: i64, bytes: i64) -> bool {
        self.escapes_slot(offset, bytes)
            || self
                .indexed
                .is_some_and(|base| offset.saturating_add(bytes) > base)
    }

    /// Notes that a variable part is added to the entry-relative `offset`.
    fn index_from(&mut self, offset: i64) {
        self.indexed = Some(self.indexed.map_or(offset, |base| base.min(offset)));
    }

    /// Whether nothing but an address with an index in it reaches the slot.
    fn indexed_only(&self, offset: i64, bytes: i64) -> bool {
        let end = offset.saturating_add(bytes);
        self.reached(offset, bytes)
            && !self.escapes_slot(offset, bytes)
            && !self
                .loaded
                .iter()
                .any(|&(start, width)| start < end && offset < start.saturating_add(width))
    }

    pub(crate) fn new(function: &Function, sp: VarId) -> Self {
        Self::without(function, sp, &HashSet::new())
    }

    /// The frame as [`new`](Self::new) finds it, but for the loads of
    /// `ignored`: loads of stack slots whose value the text does not show
    /// (`unshown_stack_loads`).
    fn without(function: &Function, sp: VarId, ignored: &HashSet<ValueId>) -> Self {
        let mut frame = Self {
            sp,
            loaded: Vec::new(),
            load_states: Vec::new(),
            escaped: BTreeSet::new(),
            taken: BTreeSet::new(),
            indexed: None,
            array: None,
            stored: BTreeSet::new(),
        };
        let escape = |frame: &mut Self, id: ValueId| {
            if let Some(offset) = entry_stack_offset(function, id, sp)
                && !matches!(function.value(id).op, Op::LiveIn(_))
            {
                frame.escaped.insert(offset);
                frame.taken.insert(offset);
            }
        };
        // A use that derives another stack address: escaped, not taken.
        let derive = |frame: &mut Self, id: ValueId| {
            if let Some(offset) = entry_stack_offset(function, id, sp)
                && !matches!(function.value(id).op, Op::LiveIn(_))
            {
                frame.escaped.insert(offset);
            }
        };
        let constant = |id: ValueId| matches!(function.value(id).op, Op::Const(_));
        // The sums of a stack address and an index that is not negative.
        let mut sums: Vec<(ValueId, i64)> = Vec::new();
        for (id, value) in function.values.iter().enumerate() {
            match &value.op {
                Op::Load { mem, addr } if !ignored.contains(&(id as ValueId)) => {
                    if let Some(offset) = entry_stack_offset(function, *addr, sp) {
                        frame
                            .loaded
                            .push((offset, i64::from(value.bits.div_ceil(8))));
                        frame.load_states.push(*mem);
                    }
                }
                Op::Load { .. } => {}
                Op::Store { addr, v, .. } => {
                    frame.stored.extend(entry_stack_offset(function, *addr, sp));
                    escape(&mut frame, *v);
                }
                Op::Call(site) => {
                    for arg in &site.args {
                        let ArgLoc::Register(var) = arg.loc;
                        if var != sp {
                            escape(&mut frame, arg.value);
                        }
                    }
                }
                // The parts of a stack address are not uses of it. A constant
                // after a variable part says where the bytes start
                // (`[rbp + rax*4 - 20h]`).
                Op::Bin(BinaryOp::Add | BinaryOp::Subtract, a, b)
                    if matches!(function.value(*b).op, Op::Const(_))
                        || matches!(function.value(*a).op, Op::Const(_)) =>
                {
                    if let Some(start) = indexed_start(function, id as ValueId, sp, 0) {
                        frame.array = Some(frame.array.map_or(start, |base| base.min(start)));
                    }
                }
                // A stack address plus a variable part reaches the bytes
                // above it, not only the address itself.
                Op::Bin(BinaryOp::Add, a, b) => {
                    for (operand, index) in [(*a, *b), (*b, *a)] {
                        if let Some(offset) = entry_stack_offset(function, operand, sp) {
                            if super::inferred_types::never_negative(function, index) {
                                sums.push((id as ValueId, offset));
                                continue;
                            }
                            frame.index_from(offset);
                        }
                        derive(&mut frame, operand);
                    }
                }
                // A stack address realigned (`and rsp, -16`) or lowered by
                // a variable size (`sub rsp, rax`): a new stack address.
                Op::Bin(BinaryOp::And, a, b) if constant(*a) || constant(*b) => {
                    derive(&mut frame, *a);
                    derive(&mut frame, *b);
                }
                Op::Bin(BinaryOp::Subtract, a, b) => {
                    derive(&mut frame, *a);
                    escape(&mut frame, *b);
                }
                // A stack address compared (the bound of a stack probe
                // loop) is handed to nothing.
                Op::Cmp { a, b, .. } => {
                    derive(&mut frame, *a);
                    derive(&mut frame, *b);
                }
                op => op.for_each_operand(|operand| escape(&mut frame, operand)),
            }
        }
        for (sum, offset) in sums {
            // What is addressed starts there, not at the stack pointer the
            // sum counts from: GCC's pushes leave that at an argument.
            let start = offset.saturating_add(least_step(function, sum));
            frame.index_from(start);
            frame.escaped.insert(start);
        }
        frame
    }

    /// Whether `store`, of the slot at `offset`, only passes a call its
    /// argument: no address in the slot is used as a value, and no load of
    /// it may read what the store wrote (its memory state does not go back
    /// to the store through stores, calls and joins). A load that reads the
    /// slot before the store (a chained part of a function reading its
    /// owner's frame, a slot reused for the arguments of a later call) is
    /// no use of it.
    fn passes_only(&self, function: &Function, store: ValueId, offset: i64, bytes: i64) -> bool {
        let end = offset.saturating_add(bytes);
        !self.reached(offset, bytes)
            && !self
                .loaded
                .iter()
                .zip(&self.load_states)
                .any(|(&(start, width), &state)| {
                    start < end
                        && offset < start.saturating_add(width)
                        && may_follow(function, self.sp, state, store, (start, width))
                })
    }

    /// Whether this slot is free of loads and escapes.
    pub(crate) fn is_outgoing(&self, offset: i64, bytes: i64) -> bool {
        let end = offset.saturating_add(bytes);
        !self
            .loaded
            .iter()
            .any(|&(start, bytes)| start < end && offset < start.saturating_add(bytes))
            && !self.reached(offset, bytes)
    }
}

/// The loads of a stack slot of one of `frames` whose every use is an
/// argument register of a call or tail call that `table` does not show as
/// an argument.
fn unshown_stack_loads(
    function: &Function,
    frames: &[(VarId, Frame)],
    table: &CallTable,
) -> HashSet<ValueId> {
    let mut candidates: HashSet<ValueId> = function
        .values
        .iter()
        .enumerate()
        .filter(|(_, value)| match value.op {
            Op::Load { addr, .. } => frames
                .iter()
                .any(|&(sp, _)| entry_stack_offset(function, addr, sp).is_some()),
            _ => false,
        })
        .map(|(id, _)| id as ValueId)
        .collect();
    if candidates.is_empty() {
        return candidates;
    }
    let shown = |call: Option<&u32>, id: ValueId| {
        call.and_then(|&index| table.calls.get(index as usize))
            .is_none_or(|call| call.args.iter().any(|arg| arg.value == id))
    };
    // Whether `site` uses `id` only as an argument register it does not show.
    let unshown = |site: &CallSite, call: Option<&u32>, id: ValueId| {
        !matches!(site.target, Target::Indirect { value } if value == id)
            && !site.stack.contains(&id)
            && site.mem != id
            && !shown(call, id)
    };
    for (index, value) in function.values.iter().enumerate() {
        let call = table.by_value.get(&(index as ValueId));
        let site = match &value.op {
            Op::Call(site) => Some(site),
            _ => None,
        };
        value.op.for_each_operand(|operand| {
            if candidates.contains(&operand)
                && !site.is_some_and(|site| unshown(site, call, operand))
            {
                candidates.remove(&operand);
            }
        });
    }
    for (index, block) in function.blocks.iter().enumerate() {
        let call = table.by_block.get(&(index as BlockId));
        let site = match &block.term {
            Terminator::TailCall { site, values } => Some((site, values)),
            _ => None,
        };
        block.term.for_each_operand(|operand| {
            if candidates.contains(&operand)
                && !site.is_some_and(|(site, values)| {
                    unshown(site, call, operand)
                        && !values.iter().any(|&(_, value)| value == operand)
                })
            {
                candidates.remove(&operand);
            }
        });
    }
    candidates
}

/// Whether a call of `table` shows one of `values` as an argument.
fn shows_any(table: &CallTable, values: &HashSet<ValueId>) -> bool {
    table
        .calls
        .iter()
        .any(|call| call.args.iter().any(|arg| values.contains(&arg.value)))
}

/// The 128-bit stores that write two whole stack argument slots of a later
/// ordinary call under System V or Microsoft x64, found as `stack_slots`
/// finds a call's stores: from the call's memory state back, in the slots
/// the function itself neither reads nor takes the address of. The slots
/// are 8 bytes by the convention, so the store is the two slot values
/// (`wide_stores::split`).
pub(crate) fn wide_argument_stores(function: &Function) -> HashSet<ValueId> {
    let mut found = HashSet::new();
    let mut frames: Vec<(VarId, Frame)> = Vec::new();
    for block in &function.blocks {
        for &id in &block.body {
            let Op::Call(site) = &function.value(id).op else {
                continue;
            };
            let Some(convention) = site.convention.filter(|convention| {
                matches!(
                    convention,
                    CallConvention::SysvAmd64 | CallConvention::MicrosoftX64
                )
            }) else {
                continue;
            };
            let (Some(sp), Some(base)) = (
                stack_pointer(convention).and_then(|root| register(function, root)),
                outgoing_stack_base(convention),
            ) else {
                continue;
            };
            let position = match frames.iter().position(|(known, _)| *known == sp) {
                Some(position) => position,
                None => {
                    frames.push((sp, Frame::new(function, sp)));
                    frames.len() - 1
                }
            };
            let frame = &frames[position].1;
            let Some(sp_at_call) = site
                .args
                .iter()
                .find(|arg| arg.loc == ArgLoc::Register(sp))
                .and_then(|arg| entry_stack_offset(function, arg.value, sp))
            else {
                continue;
            };
            let end = 8 * MAX_STACK_ARGUMENTS as i64;
            let mut memory = site.mem;
            for _ in 0..MAX_STORE_WALK {
                let Some(Op::Store { mem_in, addr, v }) =
                    function.values.get(memory as usize).map(|value| &value.op)
                else {
                    break;
                };
                // A register's entry value stored whole is a save of it.
                if function.value(*v).bits == 128
                    && !matches!(function.value(*v).op, Op::LiveIn(_))
                    && let Some(offset) = entry_stack_offset(function, *addr, sp)
                {
                    let relative = offset.wrapping_sub(sp_at_call).wrapping_sub(base);
                    if relative >= 0
                        && relative % 8 == 0
                        && relative + 16 <= end
                        && frame.is_outgoing(offset, 16)
                    {
                        found.insert(memory);
                    }
                }
                memory = *mem_in;
            }
        }
    }
    found
}

/// The return register of a convention that passes nothing in it.
fn carried_register(function: &Function, convention: CallConvention) -> Option<VarId> {
    let root = integer_return_register(convention)?;
    if convention.input_registers().contains(&root) {
        return None;
    }
    register(function, root)
}

/// Whether a call has the shape of a stack-cookie check: its first
/// argument is a value loaded from memory, combined by exclusive or with
/// the stack pointer or an address at a fixed distance from it. Compilers
/// that protect a frame this way emit the check after the return value is
/// in place and rely on the checking routine to change no register a
/// caller reads; no other callee is handed a loaded value scrambled with
/// the stack pointer. The slot the value is loaded from is not required
/// to be at a known place in the frame: a fragment that starts inside a
/// function addresses it through a frame register it did not set up.
fn is_stack_check(function: &Function, site: &CallSite) -> bool {
    let Some(convention) = site.convention else {
        return false;
    };
    let (Some(first), Some(sp)) = (
        argument_registers(convention)
            .first()
            .and_then(|root| register(function, root)),
        stack_pointer(convention).and_then(|root| register(function, root)),
    ) else {
        return false;
    };
    let Some(argument) = site
        .args
        .iter()
        .find(|arg| arg.loc == ArgLoc::Register(first))
    else {
        return false;
    };
    let Op::Bin(BinaryOp::Xor, a, b) = function.value(argument.value).op else {
        return false;
    };
    let frame_address = |id: ValueId| entry_stack_offset(function, id, sp).is_some();
    let loaded = |id: ValueId| matches!(function.value(id).op, Op::Load { .. });
    (loaded(a) && frame_address(b)) || (loaded(b) && frame_address(a))
}

/// What the return register held before a call that has the shape of a
/// stack-cookie check, under a convention that passes nothing in that
/// register.
fn kept_through(function: &Function, site: &CallSite) -> Option<ValueId> {
    let var = carried_register(function, site.convention?)?;
    if !is_stack_check(function, site) {
        return None;
    }
    site.args
        .iter()
        .find(|arg| arg.loc == ArgLoc::Register(var))
        .map(|arg| arg.value)
}

/// Let the return register pass through every call that has the shape of
/// a stack-cookie check, under a convention that passes nothing in that
/// register. Returns how many calls were treated so.
///
/// The assumed convention says a call replaces the return register. For
/// this one callee that is known to be false in the way that matters: the
/// function's own return value is already in the register when the check
/// runs. Reading the register after such a call therefore reads what it
/// held before. This is an assumption about the callee, recorded on the
/// call (`keeps_result`) and listed in the output's header.
pub fn keep_checked_results(function: &mut Function) -> u32 {
    let mut forward: HashMap<ValueId, ValueId> = HashMap::new();
    let mut kept: HashMap<ValueId, ValueId> = HashMap::new();
    for block in &function.blocks {
        for &id in &block.body {
            match &function.value(id).op {
                Op::Call(site) => {
                    if let Some(before) = kept_through(function, site) {
                        kept.insert(id, before);
                    }
                }
                Op::CallResult {
                    call,
                    loc: RetLoc::Integer(_),
                } => {
                    if let Some(&before) = kept.get(call) {
                        forward.insert(id, before);
                    }
                }
                _ => {}
            }
        }
    }
    if forward.is_empty() {
        return 0;
    }
    // A result is defined after its call and the value it stands for
    // before it, so the replacement dominates every reader. One check may
    // follow another: each result is resolved through a bounded number of
    // such steps, and one left unresolved is still the result of a check.
    let resolved: HashMap<ValueId, ValueId> = forward
        .iter()
        .map(|(&result, &before)| {
            let mut id = before;
            for _ in 0..MAX_CHECK_CHAIN {
                match forward.get(&id) {
                    Some(&next) => id = next,
                    None => break,
                }
            }
            (result, id)
        })
        .collect();
    let resolve = |id: ValueId| resolved.get(&id).copied().unwrap_or(id);
    for value in &mut function.values {
        value.op.map_operands(resolve);
    }
    for block in &mut function.blocks {
        block.term.map_operands(resolve);
    }
    function.recount();
    forward.len() as u32
}

/// Whether `value`, found in register `var` at a call, was computed by the
/// function on every path: not the register's entry value, not unknown,
/// not the result of an earlier call, and not a join some path reaches
/// with one of those.
fn computed_on_every_path(function: &Function, var: VarId, value: ValueId) -> bool {
    let mut seen: Vec<ValueId> = Vec::new();
    let mut work = vec![(value, 0u8)];
    while let Some((id, depth)) = work.pop() {
        if seen.contains(&id) {
            continue;
        }
        seen.push(id);
        match &function.value(id).op {
            Op::Unknown { .. } | Op::CallResult { .. } | Op::Result { .. } => return false,
            Op::LiveIn(same) if *same == var => return false,
            Op::Phi { inputs, .. } => {
                if depth >= 6 || seen.len() >= 64 {
                    return false;
                }
                work.extend(inputs.iter().map(|&(_, input)| (input, depth + 1)));
            }
            _ => {}
        }
    }
    true
}

/// What an argument register holds before a call, as evidence of an
/// argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Held {
    /// A value the function put there on every path.
    Set,
    /// Its entry value, untouched on every path, or set on some.
    Entry,
    /// Unknown on some path: a compiler does not pass that as an argument.
    Unknown,
}

/// Whether `value` is the entry value of `var` on every path, looking
/// through at most 64 joined values.
fn entry_on_every_path(function: &Function, var: VarId, value: ValueId) -> bool {
    let mut seen = vec![value];
    let mut at = 0;
    while let Some(&id) = seen.get(at) {
        at += 1;
        match &function.value(id).op {
            Op::LiveIn(same) if *same == var => {}
            Op::Phi { inputs, .. } if seen.len() <= 64 => {
                for &(_, input) in inputs {
                    if !seen.contains(&input) {
                        seen.push(input);
                    }
                }
            }
            _ => return false,
        }
    }
    true
}

/// Whether the register of `arg` holds its entry value on some path, and
/// something else on another.
fn entry_on_some_path(function: &Function, arg: &Arg) -> bool {
    let ArgLoc::Register(var) = arg.loc;
    let mut seen = vec![arg.value];
    let mut at = 0;
    let mut entry = false;
    while let Some(&id) = seen.get(at) {
        at += 1;
        match &function.value(id).op {
            Op::LiveIn(same) if *same == var => entry = true,
            Op::Phi { inputs, .. } if seen.len() <= 64 => {
                for &(_, input) in inputs {
                    if !seen.contains(&input) {
                        seen.push(input);
                    }
                }
            }
            _ => {}
        }
    }
    entry && !entry_on_every_path(function, var, arg.value)
}

/// Classify the value of an argument register, looking through joins: one
/// path that leaves the register unknown makes the whole value unknown,
/// and otherwise one path that sets it makes it set. A register still
/// holding its entry value was not set unless the builder saw a write
/// reach the call, as when a saved copy is moved back.
pub(super) fn held(function: &Function, arg: &Arg) -> Held {
    let ArgLoc::Register(var) = arg.loc;
    let mut seen: Vec<ValueId> = Vec::new();
    let mut work = vec![(arg.value, 0u8)];
    let mut result = Held::Entry;
    while let Some((id, depth)) = work.pop() {
        if seen.contains(&id) {
            continue;
        }
        seen.push(id);
        match &function.value(id).op {
            Op::Unknown { .. } => return Held::Unknown,
            Op::LiveIn(same) if *same == var => {
                if depth == 0 && arg.written {
                    result = Held::Set;
                }
            }
            Op::Phi { inputs, .. } if depth < 6 && seen.len() < 64 => {
                // On a way that leaves the address of a `case` there, the
                // register holds nothing the source has a name for.
                let before = work.len();
                work.extend(
                    inputs
                        .iter()
                        .filter(|&&(_, input)| !case_address(function, input))
                        .map(|&(_, input)| (input, depth + 1)),
                );
                if work.len() == before {
                    return Held::Unknown;
                }
            }
            _ if depth == 0 && case_address(function, id) => return Held::Unknown,
            // What an earlier Go call left in a further result register is
            // no evidence that this call takes the register: as an unknown
            // would, it ends the list unless a read of this call's own
            // further results asks for more (`arguments`).
            Op::CallResult {
                loc: RetLoc::Live(_),
                ..
            } => return Held::Unknown,
            _ => result = Held::Set,
        }
    }
    result
}

/// Whether `id` is the address a jump table's dispatch jumps to, the table's
/// base and an entry of it added: a compiler computes that for the jump
/// alone, and no source passes the address of a `case`.
fn case_address(function: &Function, id: ValueId) -> bool {
    let value = function.value(id);
    let Op::Bin(BinaryOp::Add, a, b) = value.op else {
        return false;
    };
    let entry = |mut id: ValueId| {
        if let Op::Ext { v, .. } = function.value(id).op {
            id = v;
        }
        matches!(function.value(id).op, Op::Load { .. })
    };
    value.bits == 64
        && (entry(a) || entry(b))
        && function.blocks.iter().any(|block| {
            matches!(&block.term, Terminator::IndirectJump { target, targets, .. }
                if *target == id && !targets.is_empty())
        })
}

/// Whether call recovery asks a callee source which argument registers a
/// callee reads, for a call under `convention`: the C conventions, whose
/// callees the image's own code implements.
fn reads_are_asked(convention: CallConvention) -> bool {
    matches!(
        convention,
        CallConvention::MicrosoftX64
            | CallConvention::SysvAmd64
            | CallConvention::Aapcs64
            | CallConvention::RiscvLp64
            | CallConvention::Ppc64ElfV2
            | CallConvention::Ppc64ElfV1
            | CallConvention::Ppc32Sysv
            | CallConvention::Sparc32
            | CallConvention::Sparc64
            | CallConvention::AvrGcc
            | CallConvention::XtensaCall0
            | CallConvention::XtensaWindowed
            | CallConvention::XtensaCall4
            | CallConvention::XtensaCall8
            | CallConvention::XtensaCall12
            | CallConvention::Mips32O32
            | CallConvention::Mips32O32Be
            | CallConvention::MipsN32
            | CallConvention::MipsN32Be
            | CallConvention::MipsN64
            | CallConvention::MipsN64Be
    )
}

/// The address whose argument reads a call's callee has: a direct
/// target, or under System V a loader-bound import slot the call goes
/// through (an ELF PLT entry the graph follows), for which the name source
/// answers with the function the slot's relocation binds when the image
/// defines it.
pub(super) fn reads_address(
    function: &Function,
    site: &CallSite,
    convention: CallConvention,
) -> Option<u64> {
    match site.target {
        Target::Direct { address } => Some(address),
        Target::Indirect { value } if convention == CallConvention::SysvAmd64 => {
            loaded_slot(function, value).filter(|slot| {
                function
                    .imports
                    .iter()
                    .any(|transfer| transfer.target.slot_address == *slot)
            })
        }
        Target::Indirect { .. } => None,
    }
}

/// The functions a pointer is chosen from, each named in this function
/// (`(k > 0 ? &C::up : &C::down)`): the constants behind selects and joins,
/// or the slots the loader puts their addresses in. Empty where anything else may be in the pointer.
fn picked_functions(function: &Function, target: ValueId) -> Vec<u64> {
    let mut seen = vec![target];
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(&id) = seen.get(at) {
        at += 1;
        let next = match &function.value(id).op {
            Op::Const(address) => {
                match u64::try_from(address.get()) {
                    // A call through a null pointer goes nowhere.
                    Ok(0) => {}
                    Ok(address) => found.push(address),
                    Err(_) => return Vec::new(),
                }
                continue;
            }
            &Op::Select { t, f, .. } => vec![t, f],
            Op::Phi { inputs, .. } => inputs.iter().map(|&(_, input)| input).collect(),
            Op::Load { .. } => {
                let Some(slot) = loaded_slot(function, id) else {
                    return Vec::new();
                };
                found.push(slot);
                continue;
            }
            _ => return Vec::new(),
        };
        for input in next {
            if !seen.contains(&input) {
                seen.push(input);
            }
        }
        if seen.len() > 16 {
            return Vec::new();
        }
    }
    found.sort_unstable();
    found.dedup();
    found
}

/// The integer argument registers that the callee of a call reads. For a call
/// through a pointer chosen from known functions ([`picked_functions`]), what
/// any of them reads: one pointer has one type, so a parameter of one is a
/// parameter of all. `None` where nothing is known of the callee, and for a
/// pointer unless all is known of each function and none takes a number or
/// anything on the stack: which argument is where is not settled then.
fn integer_reads(
    function: &Function,
    site: &CallSite,
    convention: CallConvention,
    callees: &dyn CalleeSource,
) -> Option<u32> {
    if let Some(address) = reads_address(function, site, convention) {
        return callees.argument_reads(address, convention);
    }
    let Target::Indirect { value } = site.target else {
        return None;
    };
    if !matches!(
        convention,
        CallConvention::SysvAmd64 | CallConvention::MicrosoftX64
    ) {
        return None;
    }
    (picked_functions(function, value).into_iter())
        .map(|address| {
            let reads = callees.argument_reads(address, convention)?;
            let uses = callees.argument_uses(address, convention);
            (reads >> super::callee_reads::FLOAT_READS_SHIFT == 0
                && uses.listed >> 8 == 0
                && !uses.unfollowed
                && callees.handed_unknown(address, convention) == 0
                && callees.stack_argument_reads(address, convention) == Some(0)
                && !may_hand_on_stack(callees, address, convention))
            .then_some(reads)
        })
        .reduce(|left, right| Some(left? | right?))?
}

/// Whether one of the known functions a call's pointer is chosen from loads a
/// stack parameter that `args` does not show.
fn picked_drops_stack(
    function: &Function,
    site: &CallSite,
    args: &[RecoveredArg],
    callees: &dyn CalleeSource,
) -> bool {
    let (Some(convention), Target::Indirect { value }) = (site.convention, site.target) else {
        return false;
    };
    if args.is_empty()
        || !matches!(
            convention,
            CallConvention::SysvAmd64 | CallConvention::MicrosoftX64
        )
        || reads_address(function, site, convention).is_some()
    {
        return false;
    }
    let Some(base) = outgoing_stack_base(convention) else {
        return false;
    };
    let shown = |slot: u32| {
        let offset = base + stack_argument_slot_bytes(convention) * i64::from(slot);
        args.iter().any(|arg| {
            matches!(arg.place, ArgPlace::Stack { offset: shown } if i64::from(shown) == offset)
        })
    };
    picked_functions(function, value)
        .into_iter()
        // A variadic function loads what lies past its registers for `va_arg`:
        // how much of it there is only the caller says.
        .filter(|&address| {
            callees
                .declared_arguments(address, convention)
                .is_none_or(|told| told.saved == 0)
        })
        .filter_map(|address| callees.stack_argument_reads(address, convention))
        .map(|reads| reads & STACK_ARGUMENT_SLOTS)
        .any(|reads| (0..u32::BITS).any(|slot| reads & (1 << slot) != 0 && !shown(slot)))
}

/// The argument count a callee's own reads give a call that shows no
/// argument otherwise: up to the last argument register the callee reads,
/// when the caller hands every register up to it in a known state. The
/// registers the callee reads are `Medium`; one the callee does not read
/// but that comes before one it does is `Low`.
fn read_arguments(
    function: &Function,
    state: &[Option<(&Arg, Held)>],
    site: &CallSite,
    convention: CallConvention,
    callees: &dyn CalleeSource,
    calls_at: &BTreeSet<InsnIx>,
) -> Option<Vec<RecoveredArg>> {
    if !reads_are_asked(convention) {
        return None;
    }
    let mask = integer_reads(function, site, convention, callees)?
        & ((1 << super::callee_reads::FLOAT_READS_SHIFT) - 1);
    let count = (32 - mask.leading_zeros()) as usize;
    if count == 0 || count > state.len() {
        return None;
    }
    let mut args = Vec::with_capacity(count);
    for (index, entry) in state.iter().take(count).enumerate() {
        // A register the caller left unknown cannot be shown.
        let (arg, _) = (*entry)?;
        let ArgLoc::Register(var) = arg.loc;
        args.push(RecoveredArg {
            place: ArgPlace::Register(var),
            float: None,
            value: narrow_argument(function, arg.value, calls_at),
            confidence: if mask & (1 << index) != 0 {
                Confidence::Medium
            } else {
                Confidence::Low
            },
        });
    }
    Some(args)
}

/// The stack arguments of a direct call whose register arguments are its
/// callee's own reads, all of them (`read_arguments`): the slots its callee
/// loads, in order, each what the caller stored there, up to the last slot
/// it loads, or as far as the caller wrote them where the callee takes the
/// address of one. A slot the caller's stores do not show ends them; the call
/// then does not show a stack argument its callee loads, and the function
/// says so (`pipeline::dropped_stack_arguments`). A tail call's stack
/// arguments are read where the jump is (`tail_stack_arguments`).
fn read_stack_arguments(
    function: &Function,
    site: &CallSite,
    frame: Option<&Frame>,
    convention: CallConvention,
    callees: &dyn CalleeSource,
) -> Vec<RecoveredArg> {
    let mut args = Vec::new();
    if !matches!(
        convention,
        CallConvention::SysvAmd64 | CallConvention::MicrosoftX64
    ) || !matches!(site.target, Target::Direct { .. })
    {
        return args;
    }
    let (Some(address), Some(base)) = (
        reads_address(function, site, convention),
        outgoing_stack_base(convention),
    ) else {
        return args;
    };
    let reads = callees
        .stack_argument_reads(address, convention)
        .unwrap_or(0);
    let wanted = ((u32::BITS - reads.leading_zeros()) as usize).min(MAX_STACK_ARGUMENTS);
    if wanted == 0 {
        return args;
    }
    let Some(slots) = stack_slots(function, site, frame, convention, wanted, false, callees, 0)
    else {
        return args;
    };
    let slot_bytes = stack_argument_slot_bytes(convention);
    for (index, slot) in slots.iter().enumerate() {
        let Some(value) = slot else {
            break;
        };
        args.push(RecoveredArg {
            place: ArgPlace::Stack {
                offset: (base + slot_bytes * index as i64) as u32,
            },
            float: None,
            value: *value,
            confidence: if reads & (1 << index) != 0 {
                Confidence::Medium
            } else {
                Confidence::Low
            },
        });
    }
    args
}

/// The argument a register holds when the function set only its low bits
/// over a value an earlier call left unknown (`mov dl, al` after a call):
/// those low bits. The convention leaves a register the earlier call
/// clobbers with no defined upper bits, so a caller that sets only the low
/// bits passes a narrow argument (the callee reads only the parameter's
/// width) and the unknown upper part is no part of what is passed. Over
/// what an unmodeled instruction left unknown the upper bits may be
/// meaningful, so there, as for any other value, the argument is the whole
/// register. `calls_at` holds the instructions of the function's calls.
fn narrow_argument(function: &Function, value: ValueId, calls_at: &BTreeSet<InsnIx>) -> ValueId {
    match function.value(value).op {
        Op::Insert { lo: 0, into, v }
            if matches!(function.value(into).op,
                Op::Unknown { cause, .. } if calls_at.contains(&cause))
                && function.value(v).class == Class::Int =>
        {
            v
        }
        _ => value,
    }
}

/// Whether a convention is Go's register convention (`ABIInternal`).
fn is_go_register_convention(convention: CallConvention) -> bool {
    matches!(
        convention,
        CallConvention::GoInternalAmd64 | CallConvention::GoInternalArm64
    )
}

/// For each Go call whose further results something reads, how many
/// argument positions reach the last such result register: one more than
/// its position among the convention's argument registers.
fn further_positions(function: &Function) -> HashMap<ValueId, usize> {
    // What the function itself reads: an operand of anything but a call's
    // candidate argument list (every tracked Go argument register is a
    // candidate, read or not), and a returned integer result.
    let mut read: BTreeSet<ValueId> = BTreeSet::new();
    for value in &function.values {
        match &value.op {
            Op::Call(site) => {
                if let Target::Indirect { value } = site.target {
                    read.insert(value);
                }
            }
            op => op.for_each_operand(|operand| {
                read.insert(operand);
            }),
        }
    }
    for block in &function.blocks {
        match &block.term {
            Terminator::TailCall { site, .. } => {
                if let Target::Indirect { value } = site.target {
                    read.insert(value);
                }
            }
            Terminator::Return { values, .. } => {
                for &(loc, value) in values {
                    if matches!(loc, RetLoc::Integer(_)) {
                        read.insert(value);
                    }
                }
            }
            term => term.for_each_operand(|operand| {
                read.insert(operand);
            }),
        }
    }
    let mut reach: HashMap<ValueId, usize> = HashMap::new();
    for (id, value) in function.values.iter().enumerate() {
        let Op::CallResult {
            call,
            loc: RetLoc::Live(var),
        } = value.op
        else {
            continue;
        };
        if !read.contains(&(id as ValueId)) {
            continue;
        }
        let Some(Op::Call(site)) = function.values.get(call as usize).map(|call| &call.op) else {
            continue;
        };
        let Some(convention) = site
            .convention
            .filter(|&convention| is_go_register_convention(convention))
        else {
            continue;
        };
        let name = function.var_name(var);
        if let Some(position) = argument_registers(convention)
            .iter()
            .position(|&root| root == name)
        {
            let entry = reach.entry(call).or_default();
            *entry = (*entry).max(position + 1);
        }
    }
    reach
}

/// The candidate argument in register `root` of a Go call when it holds
/// what an earlier Go call left there as a further result, and the earlier
/// call's argument list reaches that register. Either way the register
/// holds that further result at this call, so showing it is true of the
/// machine state; whether this call takes it is the heuristic. It is
/// shown only where the earlier call was handed the register too, so a
/// register a call only returns in (most results go unread) does not
/// extend the list. `calls_at` as for `narrow_argument`.
fn passed_through<'a>(
    function: &Function,
    site: &'a CallSite,
    root: &str,
    callees: &dyn CalleeSource,
    calls_at: &BTreeSet<InsnIx>,
) -> Option<&'a Arg> {
    let var = register(function, root)?;
    let arg = site
        .args
        .iter()
        .find(|arg| arg.loc == ArgLoc::Register(var))?;
    let Op::CallResult {
        call,
        loc: RetLoc::Live(result),
    } = function.value(arg.value).op
    else {
        return None;
    };
    let Some(Op::Call(earlier)) = function.values.get(call as usize).map(|value| &value.op) else {
        return None;
    };
    // The earlier call's own argument list, as recovered without further
    // results, must reach the register.
    let (handed, _) = arguments(
        function, earlier, None, None, callees, 0, calls_at, false, &mut 0,
    );
    handed
        .iter()
        .any(|handed| handed.place == ArgPlace::Register(result))
        .then_some(arg)
}

/// `further` is how many argument positions the further results the
/// function reads after a Go call reach (`further_positions`); `calls_at`
/// as for `narrow_argument`.
///
/// System V passes integer and floating-point arguments in two separate
/// register sequences, and without a prototype their interleaving is not
/// known: the floating-point arguments (`sysv_float_arguments`) follow
/// every other one. A call with a prototype shows none, and keeps its
/// floating-point issue.
#[allow(clippy::too_many_arguments)]
fn arguments(
    function: &Function,
    site: &CallSite,
    frame: Option<&Frame>,
    prototype: Option<Prototype>,
    callees: &dyn CalleeSource,
    further: usize,
    calls_at: &BTreeSet<InsnIx>,
    tail: bool,
    on_stack: &mut u32,
) -> (Vec<RecoveredArg>, Source) {
    let (mut args, source) = ordered_arguments(
        function, site, frame, prototype, callees, further, calls_at, tail, on_stack,
    );
    if !site.stack.is_empty() {
        tail_stack_args(function, site, prototype, source, callees, &mut args);
    }
    // A count a C++ symbol gives a prototype for has no floating-point
    // parameter.
    if site.convention == Some(CallConvention::SysvAmd64)
        && source != Source::Prototype
        && prototype.is_none_or(|prototype| prototype.open_bounds().is_none())
    {
        let told = told_arguments(function, site, prototype, callees);
        args.extend(sysv_float_arguments(
            function,
            site,
            prototype.is_some(),
            told,
            callees,
        ));
    }
    (args, source)
}

/// The registers the parameters of the library function `row` declares
/// travel in, in the order declared, and whether each is a number and of
/// which width; `None` unless one of them is a floating-point number and all
/// of them travel in registers of `convention`.
pub(super) fn declared_numbers(
    convention: CallConvention,
    row: super::protos::Prototype,
) -> Option<Vec<(&'static str, Option<FloatLane>)>> {
    use super::protos::{FloatKind, TypeKind};
    let abi = match convention {
        CallConvention::SysvAmd64 => super::abi::AbiId::SysvAmd64,
        CallConvention::MicrosoftX64 => super::abi::AbiId::MicrosoftX64,
        _ => return None,
    };
    if row.is_unprototyped() || row.is_variadic() {
        return None;
    }
    let assignment = row.assign(abi)?;
    if assignment.status != super::abi::AssignStatus::Complete {
        return None;
    }
    let places = row
        .params()
        .zip(&assignment.params)
        .map(|(param, loc)| {
            let super::abi::Place::Regs(list) = &loc.place else {
                return None;
            };
            let [register] = list.as_slice() else {
                return None;
            };
            let lane = match param.ty.resolved().kind() {
                TypeKind::Float(FloatKind::Float) => Some(FloatLane::Float),
                TypeKind::Float(FloatKind::Double) => Some(FloatLane::Double),
                _ if register.starts_with("xmm") => return None,
                _ => None,
            };
            loc.certain.then_some((*register, lane))
        })
        .collect::<Option<Vec<_>>>()?;
    (places.len() == row.param_count() && places.iter().any(|(_, lane)| lane.is_some()))
        .then_some(places)
}

/// What the registers of `places` ([`declared_numbers`]) hold at a call. A
/// register that holds nothing known ends the list, which is then shorter
/// than the declaration.
fn declared_arguments(
    function: &Function,
    site: &CallSite,
    places: &[(&'static str, Option<FloatLane>)],
    calls_at: &BTreeSet<InsnIx>,
) -> Vec<RecoveredArg> {
    places
        .iter()
        .map_while(|&(root, declared)| {
            let var = register(function, root)?;
            let arg = site
                .args
                .iter()
                .find(|arg| arg.loc == ArgLoc::Register(var))?;
            let Some(declared) = declared else {
                return (held(function, arg) != Held::Unknown).then(|| RecoveredArg {
                    place: ArgPlace::Register(var),
                    value: narrow_argument(function, arg.value, calls_at),
                    confidence: Confidence::High,
                    float: None,
                });
            };
            // What an earlier call left there is handed on.
            if float_held(function, arg) == Held::Unknown && !left_by_a_call(function, arg) {
                return None;
            }
            // The parameter is the low lane of the register, whatever wrote it.
            let value = float_lane(function, arg.value)
                .filter(|(_, lane)| *lane == declared)
                .map_or(arg.value, |(value, _)| value);
            Some(RecoveredArg {
                place: ArgPlace::Register(var),
                value,
                confidence: Confidence::High,
                float: Some(declared),
            })
        })
        .collect()
}

/// A tail call's stack arguments (`CallSite::stack`) appended to `args`,
/// the register arguments in the convention's order. Stack arguments
/// follow a full set of register positions: a position the list did not
/// reach is shown with what its integer register holds at the jump, as an
/// argument the callee may not take (`/*?*/`) unless the callee reads that
/// register. A position whose register holds nothing known leaves the
/// stack arguments out. A declared prototype bounds them under Microsoft
/// x64; each slot below the last the callee loads is shown, those it does
/// not load as arguments it may not take.
fn tail_stack_args(
    function: &Function,
    site: &CallSite,
    prototype: Option<Prototype>,
    source: Source,
    callees: &dyn CalleeSource,
    args: &mut Vec<RecoveredArg>,
) {
    let Some(convention) = site.convention else {
        return;
    };
    let Some(address) = reads_address(function, site, convention) else {
        return;
    };
    let registers = argument_registers(convention);
    if args.len() > registers.len()
        || args
            .iter()
            .any(|arg| matches!(arg.place, ArgPlace::Stack { .. }))
    {
        return;
    }
    let Some(base) = outgoing_stack_base(convention) else {
        return;
    };
    let register_reads = callees.argument_reads(address, convention).unwrap_or(0);
    let mut full = args.clone();
    for (position, root) in registers.iter().enumerate().skip(args.len()) {
        let Some(arg) = register(function, root)
            .and_then(|var| {
                site.args
                    .iter()
                    .find(|arg| arg.loc == ArgLoc::Register(var))
            })
            .filter(|arg| held(function, arg) != Held::Unknown)
        else {
            return;
        };
        let ArgLoc::Register(var) = arg.loc;
        full.push(RecoveredArg {
            place: ArgPlace::Register(var),
            value: arg.value,
            confidence: if register_reads & (1 << position) != 0 {
                Confidence::Medium
            } else {
                Confidence::Low
            },
            float: None,
        });
    }
    let mut count = site.stack.len();
    if source == Source::Prototype
        && convention == CallConvention::MicrosoftX64
        && let Some(prototype) = prototype
    {
        count = count.min(usize::from(prototype.parameters).saturating_sub(registers.len()));
    }
    if count == 0 {
        return;
    }
    let stack_reads = callees
        .stack_argument_reads(address, convention)
        .unwrap_or(0);
    let slot_bytes = stack_argument_slot_bytes(convention);
    for (slot, &value) in site.stack.iter().take(count).enumerate() {
        full.push(RecoveredArg {
            place: ArgPlace::Stack {
                offset: (base + slot_bytes * slot as i64) as u32,
            },
            value,
            confidence: if stack_reads & (1 << slot) != 0 {
                Confidence::Medium
            } else {
                Confidence::Low
            },
            float: None,
        });
    }
    *args = full;
}

/// The value and lane shown for the XMM argument `arg` at `index`, given
/// its own `value` and `lane` and the callee's reads (`mask`, from
/// [`CalleeSource::argument_reads`]): where the callee reads the register
/// at one width and the function wrote a scalar lane of the other, the
/// whole register is shown, without a width.
fn against_read(
    arg: &Arg,
    value: ValueId,
    lane: FloatLane,
    mask: u32,
    index: usize,
) -> (ValueId, FloatLane) {
    use super::callee_reads::{FLOAT_DOUBLE_SHIFT, FLOAT_SINGLE_SHIFT};
    let read = if index >= 4 {
        None
    } else if mask >> FLOAT_DOUBLE_SHIFT & (1 << index) != 0 {
        Some(FloatLane::Double)
    } else if mask >> FLOAT_SINGLE_SHIFT & (1 << index) != 0 {
        Some(FloatLane::Float)
    } else {
        None
    };
    match read {
        Some(read) if lane != FloatLane::Register && lane != read => {
            (arg.value, FloatLane::Register)
        }
        _ => (value, lane),
    }
}

/// The System V floating-point arguments of a call without a prototype:
/// XMM0 up to the last register the function wrote for the call, nothing
/// having read it since (the row-74 rule, `Arg::spare`), or that a direct
/// callee reads at entry (`callee_reads::FLOAT_READS_SHIFT`). The
/// convention assigns the registers in order, so every register before
/// that one is an argument too, a parameter handed on included (shown as
/// the whole register); one unknown on some path ends the list, and its
/// issue stays. A register read since it was written may hold a
/// temporary: unless the callee reads it, it is shown as an argument the
/// callee may not take, and it ends the list only where the callee was not
/// followed ([`unfollowed_callee`]) or nothing is known of it. The callee's
/// symbols (`told`) say how many there are at least, and at most.
fn sysv_float_arguments(
    function: &Function,
    site: &CallSite,
    declared: bool,
    told: DeclaredArguments,
    callees: &dyn CalleeSource,
) -> Vec<RecoveredArg> {
    let float_registers = super::ssa_build::SYSV_FLOAT_ARGUMENTS
        .iter()
        .filter_map(|root| register(function, root))
        .any(|var| site.args.iter().any(|arg| arg.loc == ArgLoc::Register(var)));
    if !float_registers {
        return Vec::new();
    }
    let mask = reads_address(function, site, CallConvention::SysvAmd64)
        .and_then(|address| callees.argument_reads(address, CallConvention::SysvAmd64));
    let unfollowed = unfollowed_callee(site, callees) || (mask.is_none() && !declared);
    let mask = mask.unwrap_or(0);
    // A variadic callee is told in AL how many of them the call uses.
    let used = vector_count(function, site)
        .filter(|_| told.saved != 0)
        .unwrap_or(0);
    let reads = mask >> super::callee_reads::FLOAT_READS_SHIFT
        | ((1u32 << told.floats.max(used).min(8)) - 1);
    let named = std::cell::LazyCell::new(|| {
        reads_address(function, site, CallConvention::SysvAmd64).map_or(0, |address| {
            named_floats(address, CallConvention::SysvAmd64, callees)
        })
    });
    let mut entries: Vec<Option<(&Arg, ValueId, FloatLane)>> =
        super::ssa_build::SYSV_FLOAT_ARGUMENTS
            .iter()
            .enumerate()
            .map(|(index, root)| {
                let var = register(function, root)?;
                let arg = site
                    .args
                    .iter()
                    .find(|arg| arg.loc == ArgLoc::Register(var))?;
                let held = float_held(function, arg);
                // One only named in the callee's header needs a value here.
                let reads = match held {
                    Held::Unknown => reads,
                    _ if reads & (1 << index) != 0 => reads,
                    _ => reads | *named,
                };
                match held {
                    // A register the callee reads is its argument whatever it
                    // holds: one the text cannot say leaves the function
                    // partial rather than the argument out.
                    Held::Unknown if reads & (1 << index) != 0 => {
                        Some((arg, arg.value, FloatLane::Register))
                    }
                    Held::Unknown if handed_below(function, site, arg, callees) => {
                        Some((arg, arg.value, FloatLane::Register))
                    }
                    Held::Unknown => None,
                    // One the callee reads is its argument also where the width
                    // of its content is not known.
                    Held::Set => {
                        let (value, lane) = float_lane(function, arg.value).or_else(|| {
                            moved_unknown(function, arg)
                                .or((reads & (1 << index) != 0).then_some(FloatLane::Register))
                                .map(|lane| (arg.value, lane))
                        })?;
                        Some((arg, value, lane))
                    }
                    // Its entry value: an argument only below one written for
                    // the call or that the callee reads, and of no known lane.
                    Held::Entry => {
                        let (value, lane) = float_lane(function, arg.value)
                            .unwrap_or((arg.value, FloatLane::Register));
                        Some((arg, value, lane))
                    }
                }
            })
            .collect();
    // What nothing in the function reads it does not keep over the call: it
    // was loaded for the call, whatever the callee does with it.
    let loaded = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            entry.is_some_and(|(arg, ..)| !arg.spare && read_by_nothing(function, arg))
        })
        .fold(0, |mask, (index, _)| mask | 1 << index);
    let untouched = untouched_floats(function, site, callees) & !loaded;
    end_before_untouched(&mut entries, 0, untouched);
    if entries.iter().all(Option::is_none) {
        return Vec::new();
    }
    // The header of the callee names a register without an instruction that
    // computes with it: what an earlier call or read left there stays a guess,
    // and what this function may have received there makes no parameter of it.
    let guessed = *named & !reads;
    let reads = reads | *named;
    let count = entries
        .iter()
        .enumerate()
        .filter(|(index, entry)| {
            entry.is_some_and(|(arg, ..)| {
                (!arg.spare || unfollowed) && float_held(function, arg) == Held::Set
            }) || reads & (1 << index) != 0
                && !(guessed & (1 << index) != 0
                    && entry.is_some_and(|(arg, ..)| entry_on_some_path(function, arg)))
        })
        .map(|(index, _)| index + 1)
        .max()
        .unwrap_or(0);
    let pairs = reads_address(function, site, CallConvention::SysvAmd64)
        .filter(|_| {
            entries
                .iter()
                .flatten()
                .any(|(.., lane)| *lane == FloatLane::Float)
        })
        .map_or(0, |address| {
            callees
                .argument_uses(address, CallConvention::SysvAmd64)
                .pairs
        });
    let count = told
        .floats_most
        .map_or(count, |most| count.min(usize::from(most)));
    let doubtful = made_for_more(function, &entries[..count]);
    let mut args = Vec::new();
    for (index, entry) in entries.iter().take(count).enumerate() {
        let Some((arg, value, lane)) = *entry else {
            break;
        };
        let (value, lane) = against_read(arg, value, lane, mask, index);
        // The callee reads more than the low number: a structure of two
        // `float`s is passed in one register.
        let (value, lane) = if lane == FloatLane::Float && pairs & (1 << index) != 0 {
            (arg.value, FloatLane::Register)
        } else {
            (value, lane)
        };
        let ArgLoc::Register(var) = arg.loc;
        args.push(RecoveredArg {
            place: ArgPlace::Register(var),
            value,
            float: Some(lane),
            confidence: if (arg.spare || doubtful & (1 << index) != 0)
                && reads & !guessed & (1 << index) == 0
                || guessed & (1 << index) != 0 && float_held(function, arg) != Held::Set
            {
                Confidence::Low
            } else {
                Confidence::Medium
            },
        });
    }
    args
}

/// The registers of `entries` (bit N for XMM N) that may hold a value made for
/// something else than the call, with no surer argument above them: one that
/// no instruction reads and some path returns that does not make the call
/// (`movss xmm0, [one]; test rdi, rdi; je .ret; call [rax+8]`); one past XMM0
/// that an instruction reads (`cvtss2sd xmm1, xmm0; comisd xmm1, [limit]; ja
/// callee`); and what paths joined and a lower register holds too, which may
/// be the source of the copy there (`movaps xmm0, xmm1`).
fn made_for_more(function: &Function, entries: &[Option<(&Arg, ValueId, FloatLane)>]) -> u32 {
    let mut mask = 0;
    for (index, entry) in entries.iter().enumerate().rev() {
        let Some((arg, ..)) = entry else {
            continue;
        };
        let copied = || {
            matches!(function.value(arg.value).op, Op::Phi { .. })
                && (entries[..index].iter().flatten()).any(|(lower, ..)| lower.value == arg.value)
        };
        let read = read_by_an_instruction(function, arg.value)
            || matches!(&function.value(arg.value).op,
                Op::Ext { v, .. } | Op::Insert { lo: 0, v, .. }
                    if read_by_another(function, *v, arg.value));
        // A jump out of the function does not say by `Arg::spare` that
        // something read the value.
        let other = if read {
            index > 0
        } else {
            returned_elsewhere(function, arg.value)
        };
        if !arg.spare && !other && !copied() {
            break;
        }
        mask |= 1 << index;
    }
    mask
}

/// Whether some return finds `value` in a vector register, alone or joined
/// with what other paths leave there.
fn returned_elsewhere(function: &Function, value: ValueId) -> bool {
    let mut seen = Vec::new();
    let mut work: Vec<ValueId> = (function.blocks.iter())
        .filter_map(|block| match &block.term {
            Terminator::Return { values, .. } => Some(values),
            _ => None,
        })
        .flatten()
        .filter(|(loc, _)| matches!(loc, RetLoc::Vector(_)))
        .map(|&(_, id)| id)
        .collect();
    while let Some(id) = work.pop() {
        if id == value {
            return true;
        }
        if !seen.contains(&id) {
            seen.push(id);
            if let Op::Phi { inputs, .. } = &function.value(id).op {
                work.extend(inputs.iter().map(|&(_, input)| input));
            }
        }
    }
    false
}

/// Whether the result register `arg` holds what an earlier call left in it.
fn left_by_a_call(function: &Function, arg: &Arg) -> bool {
    let ArgLoc::Register(var) = arg.loc;
    matches!(function.value(arg.value).op, Op::Unknown { var: source, cause }
    if source == var
        && matches!(function.var_name(var).as_str(), "xmm0" | "xmm1")
        && function.blocks.iter().flat_map(|block| &block.body).any(|&id| {
            matches!(function.value(id).op, Op::Call(_))
                && function.origins.members(function.value(id).origin) == [cause]
        }))
}

/// Whether `arg` of the System V call `site` holds what an earlier call left
/// in XMM0 or XMM1, below a register the function set for this one: it is
/// handed on. The callee's code reads one above; what is set above for a
/// callee without known code may be the function's own (a 0 it returns on
/// another path).
fn handed_below(
    function: &Function,
    site: &CallSite,
    arg: &Arg,
    callees: &dyn CalleeSource,
) -> bool {
    let ArgLoc::Register(var) = arg.loc;
    let reads = reads_address(function, site, CallConvention::SysvAmd64)
        .and_then(|address| callees.argument_reads(address, CallConvention::SysvAmd64))
        .map_or(0, |mask| {
            u64::from(mask) >> super::callee_reads::FLOAT_READS_SHIFT
        });
    site.convention == Some(CallConvention::SysvAmd64)
        && left_by_a_call(function, arg)
        && (super::ssa_build::SYSV_FLOAT_ARGUMENTS.iter())
            .position(|root| *root == function.var_name(var))
            .is_some_and(|index| {
                (index + 1..super::ssa_build::SYSV_FLOAT_ARGUMENTS.len())
                    .any(|above| reads & (1 << above) != 0 && set_for_call(function, site, above))
            })
}

/// Whether the function set the System V argument register XMM `index` for
/// the call `site`: nothing has read it since.
fn set_for_call(function: &Function, site: &CallSite, index: usize) -> bool {
    register(function, super::ssa_build::SYSV_FLOAT_ARGUMENTS[index])
        .and_then(|var| (site.args.iter()).find(|arg| arg.loc == ArgLoc::Register(var)))
        .is_some_and(|arg| !arg.spare && float_held(function, arg) == Held::Set)
}

/// [`RecoveredCall::handed_on`] of a call with arguments `args`.
fn handed_on_to_variadic(
    function: &Function,
    site: &CallSite,
    prototype: Option<Prototype>,
    args: &[RecoveredArg],
    callees: &dyn CalleeSource,
) -> usize {
    let Some(convention) = site.convention else {
        return 0;
    };
    let told = told_arguments(function, site, prototype, callees);
    if told.saved == 0
        || own_arguments(function, convention, callees)
            .and_then(|own| own.most)
            .is_some()
        || args
            .iter()
            .any(|arg| matches!(arg.place, ArgPlace::Stack { .. }))
    {
        return 0;
    }
    args.iter()
        .rev()
        .filter(|arg| arg.float.is_none())
        .take_while(|arg| {
            arg.confidence == Confidence::Low
                && matches!(arg.place, ArgPlace::Register(var)
                    if entry_on_every_path(function, var, arg.value))
        })
        .count()
}

/// What the symbols of `function` itself say of its parameters
/// (`CalleeSource::declared_arguments`), where its own code does not read
/// an argument register past them.
pub(super) fn own_arguments(
    function: &Function,
    convention: CallConvention,
    callees: &dyn CalleeSource,
) -> Option<DeclaredArguments> {
    let own = callees.declared_arguments(function.entry, convention)?;
    let reads = callees
        .argument_reads(function.entry, convention)
        .unwrap_or(0);
    (!own.passed_by(reads, convention)).then_some(own)
}

/// What is known of the integer arguments of a call (System V and
/// Microsoft x64) beside a prototype of its own: the counts the symbols of
/// a function the image defines allow, and the registers a variadic one
/// saves (`CalleeSource::declared_arguments`); every argument register for
/// a variadic prototype whose function is not in the image. Nothing where
/// the code of the callee reads an argument register past what its symbols
/// allow: they then do not describe it.
fn told_arguments(
    function: &Function,
    site: &CallSite,
    prototype: Option<Prototype>,
    callees: &dyn CalleeSource,
) -> DeclaredArguments {
    let Some(convention) = site.convention.filter(|convention| {
        matches!(
            convention,
            CallConvention::SysvAmd64 | CallConvention::MicrosoftX64
        )
    }) else {
        return DeclaredArguments::default();
    };
    let address = reads_address(function, site, convention);
    let registers = argument_registers(convention).len();
    let Some(told) = address.and_then(|address| callees.declared_arguments(address, convention))
    else {
        return DeclaredArguments {
            saved: match prototype {
                Some(prototype) if prototype.variadic && !prototype.only_named() => {
                    ((1u32 << registers) - 1) as u8
                }
                _ => 0,
            },
            ..DeclaredArguments::default()
        };
    };
    let past = address
        .and_then(|address| callees.argument_reads(address, convention))
        .is_some_and(|reads| told.passed_by(reads, convention));
    if past {
        return DeclaredArguments {
            saved: told.saved,
            ..DeclaredArguments::default()
        };
    }
    told
}

/// [`arguments`] in the order of the convention's integer registers and
/// stack slots, with the Microsoft x64 floating-point arguments at their
/// positions.
#[allow(clippy::too_many_arguments)]
fn ordered_arguments(
    function: &Function,
    site: &CallSite,
    frame: Option<&Frame>,
    prototype: Option<Prototype>,
    callees: &dyn CalleeSource,
    further: usize,
    calls_at: &BTreeSet<InsnIx>,
    tail: bool,
    on_stack: &mut u32,
) -> (Vec<RecoveredArg>, Source) {
    let Some(convention) = site.convention else {
        return (Vec::new(), Source::Unknown);
    };
    if let CallConvention::I386(call) = convention {
        return i386::arguments(function, site, frame, call, calls_at);
    }
    let mips_o32 = convention == CallConvention::MipsO32;
    if mips_o32 && !matches!(site.target, Target::Direct { .. }) {
        return (Vec::new(), Source::Unknown);
    }
    let registers = argument_registers(convention);
    if registers.is_empty() {
        return (Vec::new(), Source::Unknown);
    }
    // One entry per argument register: the value before the call, absent
    // when an earlier call or an unmodeled instruction left it unknown on
    // some path.
    let state: Vec<Option<(&Arg, Held)>> = registers
        .iter()
        .map(|root| {
            let var = register(function, root)?;
            let arg = site
                .args
                .iter()
                .find(|arg| arg.loc == ArgLoc::Register(var))?;
            let held = held(function, arg);
            (held != Held::Unknown).then_some((arg, held))
        })
        .collect();
    let reads = positional_reads(function, site, callees);
    let unfollowed = convention == CallConvention::MicrosoftX64 && unfollowed_callee(site, callees);
    let mut floats = float_arguments(function, site, convention, &state, reads, unfollowed);
    // The integer positions the function set or the callee reads.
    let integers = last_set(&state).max((u32::BITS - (reads & 0xf).leading_zeros()) as usize);
    let untouched = untouched_floats(function, site, callees);
    end_before_untouched(&mut floats[..], integers, untouched);
    // A C++ symbol that leaves a `this` or a hidden result pointer open
    // bounds what the caller's registers show: positions below the least
    // count are arguments, and none past the most. A call that sets no
    // register (one handing on its own) stays without a count: the symbol
    // does not say which of the counts it is.
    let bounds = prototype.and_then(Prototype::open_bounds);
    let told = told_arguments(function, site, prototype, callees);
    // The last register the function set itself bounds the count: a
    // register still holding its entry value past that point is not
    // evidence of an argument.
    let set = last_set(&state);
    let (count, source, read_count) = match (prototype, bounds) {
        (_, Some((least, most))) => {
            let count = if set == 0 { 0 } else { set.clamp(least, most) };
            (count, Source::Heuristic, count)
        }
        (Some(prototype), None) if !prototype.variadic => {
            let count = usize::from(prototype.parameters);
            (count, Source::Prototype, count)
        }
        _ => {
            let declared = prototype
                .map_or(0, |prototype| usize::from(prototype.parameters))
                .max(usize::from(told.least));
            // A floating-point argument is one the function set. One
            // that may be a temporary is no evidence of a position.
            let float = floats
                .iter()
                .rposition(|entry| entry.is_some_and(|(.., uncertain)| !uncertain))
                .map_or(0, |last| last + 1);
            let count = set.max(float).max(declared);
            let count = told.most.map_or(count, |most| count.min(usize::from(most)));
            // A variadic callee: the registers it saves for `va_arg` may
            // hold variable arguments this function hands on. One past the
            // parameters of this function's own symbol holds nothing.
            let saved = (u8::BITS - told.saved.leading_zeros()) as usize;
            let own = own_arguments(function, convention, callees).and_then(|own| own.most);
            let handed = (count..saved)
                .take_while(|&index| {
                    state.get(index).copied().flatten().is_some_and(|(arg, _)| {
                        let ArgLoc::Register(var) = arg.loc;
                        own.is_none_or(|own| index < usize::from(own))
                            || !entry_on_every_path(function, var, arg.value)
                    })
                })
                .count();
            // System V and Microsoft x64: past the positions the function
            // set, an integer position the direct callee reads at entry
            // (its own header's parameters, through the functions it jumps
            // to in tail position) is an argument too, as for a call that
            // sets none (`read_arguments`): the function hands on what
            // the register holds. A position left unknown on the way ends
            // the list, and the text shows `?` there (`reads_past`).
            let reads = if count > 0
                && matches!(
                    convention,
                    CallConvention::SysvAmd64 | CallConvention::MicrosoftX64
                ) {
                integer_reads(function, site, convention, callees)
                    .map_or(0, |reads| reads & ((1 << registers.len()) - 1))
            } else {
                0
            };
            let last = (u32::BITS - reads.leading_zeros()) as usize;
            let last = told.most.map_or(last, |most| last.min(most.into()));
            // One that may be a temporary, for a callee not followed.
            let spare = floats
                .iter()
                .rposition(|entry| unfollowed && entry.is_some())
                .map_or(0, |last| last + 1);
            (
                (count + handed).max(last).max(spare),
                Source::Heuristic,
                count,
            )
        }
    };
    // Microsoft x64: the stack parameters a direct callee loads, asked
    // when the caller stored the first stack argument slot and every
    // register position holds a known value. A callee that loads one
    // takes all four register positions before it; each position the
    // caller did not set is shown with what it holds, marked uncertain
    // (`/*?*/`) unless the callee reads that register too.
    let mut walked = None;
    let mut stack_reads = 0u32;
    // Those of them at which a local variable seems to begin.
    let mut in_local = 0u32;
    // The positions past those the function set that the callee reads.
    let mut register_reads = if count > read_count && source == Source::Heuristic {
        integer_reads(function, site, convention, callees).unwrap_or(0)
    } else {
        u32::MAX
    };
    let set_count = read_count;
    if source == Source::Heuristic
        && convention == CallConvention::MicrosoftX64
        && let Target::Direct { address } = site.target
        && (0..registers.len())
            .all(|index| state[index].is_some() || floats.get(index).copied().flatten().is_some())
    {
        let slots = stack_slots(
            function,
            site,
            frame,
            convention,
            MAX_STACK_ARGUMENTS,
            tail,
            callees,
            0,
        );
        if slots
            .as_ref()
            .is_some_and(|slots| slots.first().copied().flatten().is_some())
        {
            stack_reads = callees
                .stack_argument_reads(address, convention)
                .unwrap_or(0);
            if may_hand_on_stack(callees, address, convention) {
                // One the callee is not seen to load is an argument where the
                // registers before it are, or where it was written whole and
                // no local variable is seen to begin there.
                let number = (floats.iter().skip(2))
                    .any(|entry| entry.is_some_and(|(.., uncertain)| !uncertain));
                let placed = placed_slots(function, slots.as_deref());
                let local = placed != 0
                    && frame.is_some_and(|frame| {
                        first_slot_offset(function, site, frame, convention, tail).is_some_and(
                            |first| {
                                let slots = i64::from(placed.count_ones());
                                let bytes = slots * stack_argument_slot_bytes(convention);
                                !tail && frame.unused_from(first + bytes)
                            },
                        )
                    });
                let whole = || {
                    let first = slots.as_ref().and_then(|slots| slots.first()?.as_ref());
                    first.is_some_and(|&value| function.value(value).bits >= 64)
                };
                let filled = number || fills_registers(function, &state);
                stack_reads = if filled || !local && whole() {
                    if local {
                        in_local = placed & !stack_reads;
                    }
                    stack_reads | placed
                } else {
                    up_to_last(stack_reads)
                };
            }
            if stack_reads != 0 && count < registers.len() {
                register_reads = callees.argument_reads(address, convention).unwrap_or(0);
            }
        }
        walked = slots;
    }
    // Nothing is known of a function reached through a pointer: a value in
    // the first stack argument slot is no proof of a fifth argument, and none
    // is listed. A register position left unknown before it disproves one.
    if source == Source::Heuristic
        && prototype.is_none()
        && count < registers.len()
        && (told.most).is_none_or(|most| usize::from(most) > registers.len())
        && (0..registers.len())
            .all(|index| state[index].is_some() || floats.get(index).copied().flatten().is_some())
    {
        *on_stack = placed_past_registers(function, site, frame, tail, callees);
    }
    // System V: past six register arguments, the stack slots a direct
    // callee loads are its parameters too. They raise no count: a
    // parameter passed in memory (a large structure by value) leaves the
    // integer registers to the others.
    if source == Source::Heuristic
        && convention == CallConvention::SysvAmd64
        && count >= registers.len()
        && let Some(address) = reads_address(function, site, convention)
    {
        stack_reads = callees
            .stack_argument_reads(address, convention)
            .unwrap_or(0);
        if may_hand_on_stack(callees, address, convention) {
            stack_reads |= stored_slots(
                stack_slots(
                    function,
                    site,
                    frame,
                    convention,
                    MAX_STACK_ARGUMENTS,
                    tail,
                    callees,
                    0,
                )
                .as_deref(),
            );
        }
    }
    let count = if stack_reads != 0 && convention == CallConvention::MicrosoftX64 {
        count.max(registers.len())
    } else {
        count
    };
    // Nothing the caller wrote and no declaration shows an argument: the
    // callee's own reads may (a wrapper forwarding its arguments, a tail
    // jump).
    if count == 0
        && source == Source::Heuristic
        && let Some(mut args) =
            read_arguments(function, &state, site, convention, callees, calls_at)
    {
        if let Some((_, most)) = bounds {
            args.truncate(most);
        } else if args.len() == registers.len() && !tail {
            args.extend(read_stack_arguments(
                function, site, frame, convention, callees,
            ));
        }
        return (args, Source::Summary);
    }
    let mut args = Vec::new();
    for (index, arg) in state.iter().take(count).enumerate() {
        // The position's XMM register holds the argument.
        if let Some((float, value, lane, uncertain)) = floats.get(index).copied().flatten() {
            let ArgLoc::Register(var) = float.loc;
            args.push(RecoveredArg {
                place: ArgPlace::Register(var),
                value,
                confidence: match source {
                    _ if uncertain => Confidence::Low,
                    Source::Prototype => Confidence::High,
                    _ => Confidence::Medium,
                },
                float: Some(lane),
            });
            continue;
        }
        // An argument register left unknown ends the list: what follows it
        // cannot be placed.
        let Some((arg, _)) = arg else {
            return (args, source);
        };
        let ArgLoc::Register(var) = arg.loc;
        args.push(RecoveredArg {
            place: ArgPlace::Register(var),
            float: None,
            value: narrow_argument(function, arg.value, calls_at),
            confidence: match source {
                Source::Prototype => Confidence::High,
                _ if index >= set_count && register_reads & (1 << index) == 0 => Confidence::Low,
                _ => Confidence::Medium,
            },
        });
    }
    // A Go call whose further results the function reads (in `x4`, say)
    // may take every register below as an argument: the convention passes
    // and returns in the same registers, and no signature says how many
    // the callee takes. The registers the list did not reach are shown
    // with what they hold at the call, marked as arguments the callee may
    // not take (`/*?*/`): a value the function computed, an entry value or
    // a further result an earlier Go call left there. A register left
    // unknown ends them.
    if source == Source::Heuristic && is_go_register_convention(convention) {
        for (position, root) in registers.iter().enumerate().take(further).skip(args.len()) {
            let held = state[position]
                .map(|(arg, _)| arg)
                .or_else(|| passed_through(function, site, root, callees, calls_at));
            let Some(arg) = held else {
                break;
            };
            let ArgLoc::Register(var) = arg.loc;
            args.push(RecoveredArg {
                place: ArgPlace::Register(var),
                float: None,
                value: narrow_argument(function, arg.value, calls_at),
                confidence: Confidence::Low,
            });
        }
    }
    // Stack arguments exist only past a full set of register arguments,
    // and not past a C++ symbol's most.
    if args.len() < registers.len() || count < registers.len() || bounds.is_some() {
        return (args, source);
    }
    let wanted = match (source, told.most) {
        (Source::Prototype, _) => count - registers.len(),
        (_, Some(most)) if !told.by_value => usize::from(most).saturating_sub(registers.len()),
        _ => MAX_STACK_ARGUMENTS,
    }
    .min(MAX_STACK_ARGUMENTS);
    // The slots a declaration says the call fills.
    let declared = match source {
        Source::Prototype => wanted,
        _ => usize::from(told.least).saturating_sub(registers.len()),
    };
    let declared = (0..declared.min(MAX_STACK_ARGUMENTS)).fold(0, |mask, slot| mask | 1 << slot);
    stack_reads |= declared;
    let Some(base) = outgoing_stack_base(convention) else {
        return (args, source);
    };
    let Some(slots) = walked.or_else(|| {
        stack_slots(
            function, site, frame, convention, wanted, tail, callees, declared,
        )
    }) else {
        return (args, source);
    };
    let slot_bytes = stack_argument_slot_bytes(convention);
    for (index, slot) in slots.iter().enumerate() {
        let Some(value) = slot else {
            break;
        };
        // A register that passes nothing, still as the function received it,
        // was pushed to save it or to align the stack (`push rax`): the
        // variable arguments end before it.
        if told.saved != 0
            && stack_reads & (1 << index) == 0
            && let Op::LiveIn(var) = function.value(*value).op
            && !registers
                .iter()
                .any(|root| register(function, root) == Some(var))
        {
            break;
        }
        args.push(RecoveredArg {
            place: ArgPlace::Stack {
                offset: (base + slot_bytes * index as i64) as u32,
            },
            float: None,
            value: *value,
            // A slot the callee loads is its parameter.
            // So is one written for a variadic callee since the last call.
            confidence: match source {
                Source::Prototype => Confidence::Medium,
                _ if in_local & (1 << index) != 0 => Confidence::Low,
                _ if stack_reads & (1 << index) != 0 || told.saved != 0 => Confidence::Medium,
                _ => Confidence::Low,
            },
        });
    }
    (args, source)
}

/// The position in `args` of the first stack argument (System V or
/// Microsoft x64) whose value is narrower than its slot, unless the callee
/// reads no more of it than was written: a declared parameter no wider than
/// the store, a direct callee whose loads of the slot take only its low 8,
/// 16 or 32 bits, as the store wrote (`CalleeSource::stack_argument_widths`),
/// or a callee nothing is known of, which the convention says reads no
/// more of an 8-, 16- or 32-bit argument than its width. Where only code
/// that is not known may load more, and all the loads seen take no more
/// than was written, the argument stays in the list, and the last value
/// returned says that this is in doubt.
/// A store narrower than the slot leaves the bytes above it as they were,
/// which nothing here knows. A slot a Microsoft x64 callee computes with as a
/// `float` takes one: its position becomes a floating-point argument (a type
/// stated for the parameter decides over that where the text is shown,
/// `types::present`). Also the
/// positions before the one returned that the second rule admits, which the text marks with the width the callee reads
/// (`RecoveredCall::low_stack`).
fn narrow_stack_argument(
    function: &Function,
    site: &CallSite,
    args: &mut [RecoveredArg],
    prototype: Option<Prototype>,
    callees: &dyn CalleeSource,
) -> (Option<usize>, Vec<(usize, u32)>, bool) {
    use super::protos::{DataModel, RowId, TypeKind, by_row_id};
    let Some(convention) = site.convention else {
        return (None, Vec::new(), false);
    };
    let model = match convention {
        CallConvention::MicrosoftX64 => DataModel::Llp64,
        CallConvention::SysvAmd64 => DataModel::Lp64,
        _ => return (None, Vec::new(), false),
    };
    let Some(base) = outgoing_stack_base(convention) else {
        return (None, Vec::new(), false);
    };
    let slot_bytes = stack_argument_slot_bytes(convention);
    let registers = argument_registers(convention).len();
    // The declared size of the parameter of each stack slot, in order:
    // those past the register positions (System V: past the integer
    // registers, floating-point parameters travelling in XMM registers).
    let declared: Option<Vec<Option<u32>>> = prototype
        .filter(|prototype| !prototype.from_itanium_symbol())
        .and_then(|prototype| by_row_id(RowId(prototype.row)))
        .map(|row| {
            row.params()
                .filter(|param| {
                    convention == CallConvention::MicrosoftX64
                        || !matches!(param.ty.resolved().kind(), TypeKind::Float(_))
                })
                .skip(registers)
                .map(|param| param.ty.size(model))
                .collect()
        });
    let mut widths = None;
    let mut low = Vec::new();
    let mut in_doubt = false;
    for (position, arg) in args.iter_mut().enumerate() {
        let ArgPlace::Stack { offset } = arg.place else {
            continue;
        };
        let bits = u32::from(function.value(arg.value).bits);
        if arg.float.is_some() || i64::from(bits) >= slot_bytes * 8 {
            continue;
        }
        let Ok(index) = usize::try_from((i64::from(offset) - base) / slot_bytes) else {
            return (Some(position), low, in_doubt);
        };
        if declared
            .as_ref()
            .and_then(|declared| declared.get(index).copied().flatten())
            .is_some_and(|size| size * 8 <= bits)
        {
            continue;
        }
        let widths = *widths.get_or_insert_with(|| {
            reads_address(function, site, convention)
                .and_then(|address| callees.stack_argument_widths(address, convention))
        });
        // Under System V the first eight floating-point arguments travel in
        // XMM registers: a slot is next to never a `float` parameter.
        if bits == 32
            && convention == CallConvention::MicrosoftX64
            && widths.is_some_and(|widths| super::callee_reads::stack_slot_single(widths, index))
        {
            arg.float = Some(FloatLane::Float);
            continue;
        }
        // Without an answer, the convention's: a compiler stores part of
        // a slot only for a parameter that narrow, and the bits above it
        // are undefined to the callee (docs/pseudocode-semantics.md).
        if matches!(bits, 8 | 16 | 32)
            && widths
                .is_none_or(|widths| super::callee_reads::stack_slot_within(widths, index, bits))
        {
            low.push((position, bits));
        } else if widths
            .is_some_and(|widths| super::callee_reads::stack_slot_seen_within(widths, index, bits))
            && reads_address(function, site, convention)
                .and_then(|address| callees.stack_argument_reads(address, convention))
                .is_some_and(|reads| index < 32 && reads & (1 << index) != 0)
        {
            low.push((position, bits));
            in_doubt = true;
        } else {
            return (Some(position), low, in_doubt);
        }
    }
    (None, low, in_doubt)
}

/// The stack argument slots `slots` (`stack_slots`) holds a known value
/// in, from the first up to the first unknown one, as a mask (bit `k` for
/// slot `k`): what a call whose callee may load any of them
/// (`CalleeSource::hands_on_stack`) is handed.
fn stored_slots(slots: Option<&[Option<ValueId>]>) -> u32 {
    let known = slots.map_or(0, |slots| {
        slots.iter().take_while(|slot| slot.is_some()).count()
    });
    (0..known.min(MAX_STACK_ARGUMENTS)).fold(0, |mask, slot| mask | 1 << slot)
}

/// The values the caller stored in the first `wanted` stack argument slots
/// of a call (at most [`MAX_STACK_ARGUMENTS`]), slot by slot, `tail` when
/// the call is a jump; `None` when the call's stack pointer is not known
/// relative to the entry.
///
/// A slot loaded again after its store may be a local of the function, but
/// not where the callee is known to take it (`declared`, a mask, by its
/// declaration; or by its own code, `CalleeSource::stack_argument_reads`): the
/// call is handed what the last store before it wrote, and a load after
/// the call (`pop rdx`, which only gives the stack back) changes nothing
/// about that.
#[allow(clippy::too_many_arguments)]
fn stack_slots(
    function: &Function,
    site: &CallSite,
    frame: Option<&Frame>,
    convention: CallConvention,
    wanted: usize,
    tail: bool,
    callees: &dyn CalleeSource,
    declared: u32,
) -> Option<Vec<Option<ValueId>>> {
    walked_slots(
        function, site, frame, convention, wanted, tail, callees, declared,
    )
    .map(|walked| walked.slots)
}

/// Whether the function wrote the first integer register after those `args`
/// shows since the call before, with a value that call left unknown (`mov
/// rsi, rdx` of a second result), and the callee, a variadic one or one
/// nothing is known of, may take it.
fn moved_unknown_left_out(
    function: &Function,
    site: &CallSite,
    prototype: Option<Prototype>,
    args: &[RecoveredArg],
    callees: &dyn CalleeSource,
    after: &dyn Fn() -> Option<super::register_flow::AfterCalls>,
) -> bool {
    let Some(convention) = site.convention.filter(|convention| {
        matches!(
            convention,
            CallConvention::SysvAmd64 | CallConvention::MicrosoftX64
        )
    }) else {
        return false;
    };
    let shown = args
        .iter()
        .filter(|arg| {
            matches!(arg.place, ArgPlace::Register(_))
                && (arg.float.is_none() || convention == CallConvention::MicrosoftX64)
        })
        .count();
    let Some(var) = argument_registers(convention)
        .get(shown)
        .and_then(|root| register(function, root))
    else {
        return false;
    };
    // A register that holds nothing known is not among the call's own.
    if site.args.iter().any(|arg| arg.loc == ArgLoc::Register(var)) {
        return false;
    }
    let told = told_arguments(function, site, prototype, callees);
    told.most.is_none_or(|most| shown < usize::from(most))
        && (told.saved & (1 << shown) != 0
            || reads_address(function, site, convention)
                .and_then(|address| callees.argument_reads(address, convention))
                .is_none())
        // A call came before, as other registers show.
        && after().is_some_and(|after| after.over != 0 && after.over & (1 << shown) == 0)
}

/// Whether the first stack argument slot after those `args` shows was
/// written for this call of a variadic function, whose code does not say how
/// many it takes, and is no argument only because an index into the frame
/// may reach it.
fn variable_argument_in_doubt(
    function: &Function,
    site: &CallSite,
    frame: Option<&Frame>,
    prototype: Option<Prototype>,
    args: &[RecoveredArg],
    tail: bool,
    callees: &dyn CalleeSource,
) -> bool {
    let Some(convention) = site.convention else {
        return false;
    };
    if told_arguments(function, site, prototype, callees).saved == 0 {
        return false;
    }
    let shown = args
        .iter()
        .filter(|arg| matches!(arg.place, ArgPlace::Stack { .. }))
        .count();
    walked_slots(
        function,
        site,
        frame,
        convention,
        MAX_STACK_ARGUMENTS,
        tail,
        callees,
        0,
    )
    .is_some_and(|walked| walked.indexed & (1 << shown) != 0)
}

/// Whether the call shows a stack argument that [`SlotWalk::below`] has, and
/// it is not proven that none follows the last one shown. What a callee is
/// seen to read is the least it takes (`CalleeSource::stack_argument_reads`),
/// so the slot behind may be an argument whatever is known of it: only bytes
/// that nothing wrote for the call are none.
fn further_argument_in_doubt(
    function: &Function,
    site: &CallSite,
    frame: Option<&Frame>,
    args: &[RecoveredArg],
    tail: bool,
    callees: &dyn CalleeSource,
) -> bool {
    let Some(convention @ (CallConvention::SysvAmd64 | CallConvention::MicrosoftX64)) =
        site.convention
    else {
        return false;
    };
    let (Some(base), Some(frame)) = (outgoing_stack_base(convention), frame) else {
        return false;
    };
    let word = stack_argument_slot_bytes(convention);
    let shown: Vec<i64> = args
        .iter()
        .filter_map(|arg| match arg.place {
            ArgPlace::Stack { offset } => Some((i64::from(offset) - base) / word),
            _ => None,
        })
        .collect();
    let Some(last) = shown.iter().max() else {
        return false;
    };
    // The list ends where the slots end, and the callee loads one behind them:
    // a jump hands that one on where it lies, and no store shows it.
    if *last + 1 >= MAX_STACK_ARGUMENTS as i64
        && reads_address(function, site, convention)
            .and_then(|address| callees.stack_argument_reads(address, convention))
            .is_some_and(|reads| reads & PAST_STACK_ARGUMENTS != 0)
    {
        return true;
    }
    // The list ends where the slots end, and the next one was written for
    // the call too.
    if *last + 1 >= MAX_STACK_ARGUMENTS as i64
        && walked_slots(
            function,
            site,
            Some(frame),
            convention,
            MAX_STACK_ARGUMENTS + 1,
            tail,
            callees,
            0,
        )
        .is_some_and(|walked| walked.slots.last().is_some_and(Option::is_some))
    {
        return true;
    }
    // Every slot asked for as one the callee takes: whichever way the
    // argument was found, it is in the mask.
    let Some(walked) = walked_slots(
        function,
        site,
        Some(frame),
        convention,
        MAX_STACK_ARGUMENTS,
        tail,
        callees,
        u32::MAX,
    ) else {
        return false;
    };
    if !shown
        .iter()
        .any(|&slot| u32::try_from(slot).is_ok_and(|slot| walked.below & (1 << slot) != 0))
    {
        return false;
    }
    first_slot_offset(function, site, frame, convention, tail)
        .and_then(|first| first.checked_add(word * (last + 1)))
        .is_none_or(|end| !unwritten_from(function, site.mem, end, frame.sp))
}

/// Whether the last stack argument of a System V call may be none, which marks
/// it as only possible: gcc -Os pushes some register that is
/// free (`push rdx`) to align the stack, before it pushes the arguments. It
/// stays in the list, since a prototype may say that it is one. Asked
/// only of a callee that takes the address of its stack parameters, past the
/// last one it loads; what another callee takes past its loads is not decided
/// here. A value pushed from memory, or one the function computes for nothing
/// but this push, is an argument.
fn last_may_align(
    function: &Function,
    site: &CallSite,
    frame: Option<&Frame>,
    args: &mut [RecoveredArg],
    callees: &dyn CalleeSource,
) -> bool {
    let Some(convention @ CallConvention::SysvAmd64) = site.convention else {
        return false;
    };
    let Some(reads) = reads_address(function, site, convention)
        .and_then(|address| callees.stack_argument_reads(address, convention))
        .filter(|reads| reads & (STACK_ARGUMENTS_BY_ADDRESS | STACK_ARGUMENT_HANDED) != 0)
    else {
        return false;
    };
    let Some((last, value)) = args
        .iter()
        .enumerate()
        .filter_map(|(index, arg)| match arg.place {
            ArgPlace::Stack { offset } => Some((offset, index, arg.value)),
            _ => None,
        })
        .max()
        .map(|(_, index, value)| (index, value))
    else {
        return false;
    };
    let shown = (args.iter())
        .filter(|arg| matches!(arg.place, ArgPlace::Stack { .. }))
        .count();
    let loaded = (u32::BITS - (reads & STACK_ARGUMENT_SLOTS).leading_zeros()) as usize;
    let told = usize::from(told_arguments(function, site, None, callees).least);
    if shown <= loaded.max(told.saturating_sub(argument_registers(convention).len())) {
        return false;
    }
    let computed = matches!(
        function.value(value).op,
        Op::Load { .. }
            | Op::Bin(..)
            | Op::Not(_)
            | Op::Neg(_)
            | Op::Ext { .. }
            | Op::Extract { .. }
            | Op::Insert { .. }
            | Op::Select { .. }
    );
    if computed && function.value(value).uses == 1 {
        return false;
    }
    let at = (frame.and_then(|frame| first_slot_offset(function, site, frame, convention, false)))
        .and_then(|first| {
            first.checked_add(stack_argument_slot_bytes(convention) * (shown as i64 - 1))
        });
    let sp = frame.map(|frame| frame.sp);
    let mut stores = function.values.iter().filter_map(|stored| match stored.op {
        Op::Store { addr, v, .. }
            if v == value && at.is_some() && sp_entry_offset(function, addr, sp?) == at =>
        {
            Some(stored.origin)
        }
        _ => None,
    });
    // `push reg` has one byte, or two; `mov [rsp + 8], reg` more.
    let pushed = |origin| {
        let members = function.origins.members(origin);
        members.is_empty()
            || (members.iter())
                .filter_map(|&at| function.insns.get(at as usize))
                .any(|insn| insn.size <= 2)
    };
    let stored = stores.next();
    if stored.is_some_and(|first| !pushed(first)) && stores.all(|other| !pushed(other)) {
        return false;
    }
    args[last].confidence = Confidence::Low;
    true
}

/// Whether nothing between the call before `memory` and `memory` can have
/// written a byte at or above `end`, an offset from the entry stack pointer:
/// on every path there are only stores proven to lie below it or outside the
/// frame, and that call was handed no stack address.
fn unwritten_from(function: &Function, memory: ValueId, end: i64, sp: VarId) -> bool {
    // An address made of constants and of what the function received alone
    // is none of its own frame.
    let outside = |addr: ValueId| {
        let mut work = vec![addr];
        for _ in 0..64 {
            let Some(id) = work.pop() else {
                return true;
            };
            match &function.value(id).op {
                Op::Const(_) => {}
                Op::LiveIn(var) if *var != sp => {}
                Op::Bin(BinaryOp::Add | BinaryOp::Subtract, a, b) => work.extend([*a, *b]),
                _ => return false,
            }
        }
        false
    };
    // What a call is handed that may hold a stack address, followed through
    // sums, joins and parts.
    let on_stack = |value: ValueId| {
        let mut work = vec![value];
        let mut seen = BTreeSet::new();
        while let Some(id) = work.pop() {
            if !seen.insert(id) {
                continue;
            }
            if seen.len() > 64 {
                return true;
            }
            match &function.value(id).op {
                Op::LiveIn(var) if *var == sp => return true,
                Op::Call(_) => {}
                op => op.for_each_operand(|operand| {
                    if function.value(operand).class != Class::Mem {
                        work.push(operand);
                    }
                }),
            }
        }
        false
    };
    let mut work = vec![memory];
    let mut seen = BTreeSet::new();
    while let Some(memory) = work.pop() {
        if !seen.insert(memory) {
            continue;
        }
        if seen.len() > MAX_STORE_WALK {
            return false;
        }
        match &function.value(memory).op {
            Op::LiveIn(_) => {}
            Op::Phi { inputs, .. } => work.extend(inputs.iter().map(|(_, input)| *input)),
            Op::Store { mem_in, addr, v } => {
                let bytes = i64::from(function.value(*v).bits.div_ceil(8));
                let below = entry_stack_offset_through(function, *addr, sp)
                    .and_then(|at| at.checked_add(bytes))
                    .is_some_and(|past| past <= end);
                if !below && !outside(*addr) {
                    return false;
                }
                work.push(*mem_in);
            }
            Op::Call(site) => {
                if site.convention.is_none() || site.args.iter().any(|arg| on_stack(arg.value)) {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}

/// What [`walked_slots`] found.
struct Walked {
    slots: Vec<Option<ValueId>>,
    /// [`SlotWalk::indexed`].
    indexed: u32,
    /// [`SlotWalk::below`].
    below: u32,
}

/// [`stack_slots`], with the slots (a mask) that [`SlotWalk::indexed`] has.
#[allow(clippy::too_many_arguments)]
fn walked_slots(
    function: &Function,
    site: &CallSite,
    frame: Option<&Frame>,
    convention: CallConvention,
    wanted: usize,
    tail: bool,
    callees: &dyn CalleeSource,
    declared: u32,
) -> Option<Walked> {
    let mips_o32 = convention == CallConvention::MipsO32;
    let frame = frame?;
    let relative_to = first_slot_offset(function, site, frame, convention, tail)?;
    // Walk the stores that lead to the call's memory state. The walk ends
    // at the previous call, or at anything else that is not a store or a
    // join: beyond it a slot's content is not known to be for this call.
    let wanted = wanted.min(MAX_STACK_ARGUMENTS + 1);
    let taken = || match reads_address(function, site, convention) {
        // `tail_stack_arguments` already found what a jump passes there.
        _ if !site.stack.is_empty() => declared,
        Some(address)
            if matches!(
                convention,
                CallConvention::SysvAmd64 | CallConvention::MicrosoftX64
            ) =>
        {
            declared
                | callees
                    .stack_argument_reads(address, convention)
                    .unwrap_or(0)
        }
        _ => declared,
    };
    let mut walk = SlotWalk {
        function,
        frame,
        mips_o32,
        relative_to,
        slot_bytes: stack_argument_slot_bytes(convention),
        budget: MAX_STORE_WALK,
        joins: Vec::new(),
        taken: &taken,
        pops: convention == CallConvention::SysvAmd64
            && told_arguments(function, site, None, callees).saved != 0,
        indexed: 0,
        unplaced: false,
        below: 0,
    };
    let (mut slots, _) = walk.walk(site.mem, vec![None; wanted], vec![false; wanted]);
    if convention == CallConvention::MicrosoftX64
        && let Some(first) = exception_state_slot(function, relative_to, &slots)
    {
        slots[first..].fill(None);
        walk.indexed &= (1 << first) - 1;
    }
    Some(Walked {
        slots,
        indexed: walk.indexed,
        below: walk.below,
    })
}

/// The slot of `slots`, the first at `relative_to` from the entry stack
/// pointer, that is no stack argument but the runtime's exception state:
/// the function's FH3 `FuncInfo` names the slot, and what it holds is the
/// state every such function starts in (`mov qword ptr [rsp+20h], -2`).
/// The compiler gives the state a slot above every call's stack arguments,
/// so the slots after it are none either.
fn exception_state_slot(
    function: &Function,
    relative_to: i64,
    slots: &[Option<ValueId>],
) -> Option<usize> {
    let offset = function
        .assumptions
        .iter()
        .find_map(|known| match known.kind {
            super::hir::AssumptionKind::ExceptionState { offset } => Some(offset),
            _ => None,
        })?;
    let above = offset.checked_sub(relative_to)?;
    let index = usize::try_from(above).ok().filter(|above| above % 8 == 0)? / 8;
    let state = function.value((*slots.get(index)?)?);
    (state.bits == 64 && matches!(state.op, Op::Const(value) if value.get() as u64 as i64 == -2))
        .then_some(index)
}

/// [`CalleeSource::hands_on_stack`], unless a call of the function shows that
/// it takes nothing there ([`CalleeSource::unset_arguments`]).
fn may_hand_on_stack(callees: &dyn CalleeSource, address: u64, convention: CallConvention) -> bool {
    callees.hands_on_stack(address, convention)
        && !callees.unset_arguments(address, convention).no_stack
}

/// Whether the list of a call stays open although another call of the
/// callee leaves the register or the stack unset that would speak for more
/// arguments. That says nothing of a register set for the call that the list
/// leaves out, nor of an XMM register
/// ([`UnsetArguments::nothing_behind`]). And where the list shows a register
/// left unset elsewhere as an argument like any other, one of the two calls
/// is not understood: it may hold what other code left there. So may an XMM
/// register the callee is not seen to read. `args` end with `numbers` listed
/// by themselves (System V); the text marks the last `possible` of those
/// before them, and of these.
fn stays_open(
    function: &Function,
    site: &CallSite,
    args: &[RecoveredArg],
    numbers: usize,
    possible: [usize; 2],
    callees: &dyn CalleeSource,
) -> bool {
    let Some((address, convention)) = site
        .convention
        .and_then(|convention| Some((reads_address(function, site, convention)?, convention)))
    else {
        return true;
    };
    let (args, apart) = args.split_at(args.len() - numbers);
    let registers = (args.iter())
        .filter(|arg| matches!(arg.place, ArgPlace::Register(_)))
        .count();
    let win64 = convention == CallConvention::MicrosoftX64;
    let known = callees.unset_arguments(address, convention);
    if !known.nothing_behind(win64, registers, numbers, 0) {
        return true;
    }
    let known = known.unset | known.disputed;
    let reads = callees.argument_reads(address, convention).unwrap_or(0);
    let floats = reads >> super::callee_reads::FLOAT_READS_SHIFT;
    let doubtful = |args: &[RecoveredArg], possible: usize| {
        args.iter()
            .take(args.len().saturating_sub(possible))
            .take(8)
            .enumerate()
            .any(|(position, arg)| {
                let number = arg.float.is_some();
                arg.confidence != Confidence::Low
                    && matches!(arg.place, ArgPlace::Register(_))
                    && (known & 1 << (position + if number { 8 } else { 0 }) != 0
                        || number && floats & 1 << position == 0)
            })
    };
    doubtful(args, possible[0]) || doubtful(apart, possible[1])
}

/// Whether the direct callee of a call (System V or Microsoft x64) reads an
/// argument register at entry past the arguments `args` shows, or lists one
/// among the parameters of its own text
/// ([`ArgumentUses::listed`](super::callee_reads::ArgumentUses)): a register
/// the call leaves unknown, or that it did not set, ended the list before it
/// (`ordered_arguments`), so the text shows `?` there. No call has fewer
/// arguments than its callee's header without saying so. A register in
/// `unset` ([`UnsetArguments::unset`]) is none the callee only lists.
fn reads_past(
    function: &Function,
    site: &CallSite,
    args: &[RecoveredArg],
    callees: &dyn CalleeSource,
    after: &dyn Fn() -> Option<super::register_flow::AfterCalls>,
    unset: u16,
) -> bool {
    let Some(convention) = site.convention else {
        return false;
    };
    if !matches!(
        convention,
        CallConvention::MicrosoftX64 | CallConvention::SysvAmd64
    ) {
        return false;
    }
    let registers = argument_registers(convention);
    // The symbols of the callee say it takes more: a register or a stack
    // slot the call leaves unknown ended the list.
    let told = told_arguments(function, site, None, callees);
    let integers = args.iter().filter(|arg| arg.float.is_none()).count();
    if integers < usize::from(told.least) || args.len() - integers < usize::from(told.floats) {
        return true;
    }
    let bounded = |mask: u32, most: Option<u8>| {
        most.and_then(|most| 1u32.checked_shl(most.into()))
            .map_or(mask, |past| mask & (past - 1))
    };
    let Some(address) = reads_address(function, site, convention) else {
        return false;
    };
    // A function without an answer of its own has `listed` for all of them.
    let reads = callees.argument_reads(address, convention).unwrap_or(0);
    // The stack slots it loads.
    let slots = callees
        .stack_argument_reads(address, convention)
        .unwrap_or(0)
        & STACK_ARGUMENT_SLOTS;
    let stacked = args
        .iter()
        .filter(|arg| matches!(arg.place, ArgPlace::Stack { .. }))
        .count();
    if (u32::BITS - slots.leading_zeros()) as usize > stacked {
        return true;
    }
    let mut numbers = reads >> super::callee_reads::FLOAT_READS_SHIFT & 0xff;
    let mut reads = reads & ((1 << registers.len()) - 1);
    if told.fixed {
        reads = bounded(reads, told.most);
        numbers = bounded(numbers, told.floats_most);
    }
    // Microsoft x64: a position passes its integer or its XMM register.
    let shown = args
        .iter()
        .filter(|arg| {
            matches!(arg.place, ArgPlace::Register(_))
                && (arg.float.is_none() || convention == CallConvention::MicrosoftX64)
        })
        .count();
    let mut listed = callees.argument_uses(address, convention).listed;
    let whole = (1 << registers.len()) - 1;
    // Nothing says which stack slots a function not read whole takes.
    if listed & 0xffff == whole | 0xff00 && stacked == 0 && shown >= registers.len() {
        return true;
    }
    // A register only named there that an earlier call destroyed holds no
    // argument: nothing this function relies on is left in it.
    if listed & !(reads | numbers << 8) != 0 {
        listed &= !after().map_or(0, |after| after.lost);
        listed &= !u32::from(unset);
    }
    // What the callee's text names past its symbols' parameters is left over
    // there.
    reads |= bounded(listed & 0xff, told.most);
    numbers |= bounded(listed >> 8 & 0xff, told.floats_most);
    let numbers_past = if convention == CallConvention::MicrosoftX64 {
        // The register shown at a position is not the one the callee has
        // there. A variadic callee is handed a double in both.
        if args.iter().enumerate().take(shown).any(|(index, arg)| {
            let bit = 1 << index;
            match arg.float {
                None => numbers & bit != 0 && reads & bit == 0,
                Some(FloatLane::Double) => false,
                Some(_) => reads & bit != 0 && numbers & bit == 0,
            }
        }) {
            return true;
        }
        reads |= numbers & 0xf;
        false
    } else {
        let shown = args.iter().filter(|arg| arg.float.is_some()).count();
        (u32::BITS - numbers.leading_zeros()) as usize > shown
    };
    numbers_past || (u32::BITS - reads.leading_zeros()) as usize > shown
}

/// Integer registers among `args` that nothing but an earlier call's leaving
/// them alone puts there (GCC's `-fipa-ra`, MSVC within one unit): they hold
/// what they held before that call, and a direct callee that is not shown to
/// take them may find them there by chance. The list ends before one that
/// only holds what this function received where the callee is proven to use
/// neither it nor anything behind it: it is no parameter of this function
/// either. Any other is marked and stays, with what stands behind it.
fn carried_over(
    function: &Function,
    site: &CallSite,
    args: &mut Vec<RecoveredArg>,
    callees: &dyn CalleeSource,
    after: &dyn Fn() -> Option<super::register_flow::AfterCalls>,
) {
    let Some(convention) = site.convention.filter(|convention| {
        matches!(
            convention,
            CallConvention::MicrosoftX64 | CallConvention::SysvAmd64
        )
    }) else {
        return;
    };
    let Some(address) = reads_address(function, site, convention) else {
        return;
    };
    let registers = argument_registers(convention);
    // Position in the list, register, and what it holds.
    let integers: Vec<(usize, usize, Held)> = args
        .iter()
        .enumerate()
        .filter(|(_, arg)| arg.float.is_none())
        .filter_map(|(at, arg)| {
            let ArgPlace::Register(var) = arg.place else {
                return None;
            };
            let index = registers
                .iter()
                .position(|root| register(function, root) == Some(var))?;
            let raw = site
                .args
                .iter()
                .find(|raw| raw.loc == ArgLoc::Register(var))?;
            // What an earlier call left alone stands there as if written.
            let kept = Arg {
                written: false,
                ..*raw
            };
            Some((at, index, held(function, &kept)))
        })
        .collect();
    if !integers.iter().any(|&(_, index, _)| index > 0) {
        return;
    }
    let over = after().map_or(0, |after| after.over);
    if !integers
        .iter()
        .any(|&(_, index, _)| index > 0 && over & (1 << index) != 0)
    {
        return;
    }
    let every = (1u32 << registers.len()) - 1;
    let uses = callees.argument_uses(address, convention);
    let reads = callees.argument_reads(address, convention).unwrap_or(0);
    // A callee without an answer of its own lists all of them, which marks a
    // register here, but shows none unread.
    let named = if uses.listed & every == every {
        0
    } else {
        uses.listed
    };
    let taken = (reads | uses.used | uses.late | named) & every;
    // Something other than these registers stands behind them.
    let behind = args.iter().any(|arg| match arg.place {
        ArgPlace::Stack { .. } => true,
        _ => convention == CallConvention::MicrosoftX64 && arg.float.is_some(),
    });
    for (place, &(at, index, held)) in integers.iter().enumerate() {
        if index == 0 || over & (1 << index) == 0 || taken & (1 << index) != 0 {
            continue;
        }
        // RDX behind an unread register: that it may still be there when the
        // callee returns makes it no argument.
        let unread = match index {
            1 => uses.unread | u32::from(uses.high_result) << 2,
            _ => uses.unread,
        };
        let rest = integers[place..]
            .iter()
            .fold(0, |all, &(_, index, _)| all | 1 << index);
        if held == Held::Entry && !behind && rest & (taken | uses.listed | !unread) == 0 {
            let last = integers.last().map_or(at, |&(last, ..)| last);
            args.drain(at..=last);
            return;
        }
        args[at].confidence = Confidence::Low;
    }
}

/// Whether a jump (System V or Microsoft x64) to a destination whose reads
/// are not known (an import, a pointer), or to a function of the image that
/// hands registers on to one, may take more than the arguments `args`
/// shows: an argument register past them (one that function hands on)
/// still holds what this function received, or every register position is
/// shown and the stack arguments this function received are handed on with
/// them. `unset` as for [`reads_past`].
fn hands_on_received(
    function: &Function,
    site: &CallSite,
    args: &[RecoveredArg],
    callees: &dyn CalleeSource,
    unset: u16,
) -> bool {
    let Some(convention) = site.convention else {
        return false;
    };
    if args.is_empty()
        || !matches!(
            convention,
            CallConvention::MicrosoftX64 | CallConvention::SysvAmd64
        )
    {
        return false;
    }
    // A function of the image whose reads are known takes past them only
    // the registers it hands on to a destination whose reads are not
    // (`CalleeSource::handed_unknown`).
    let open = match reads_address(function, site, convention) {
        Some(address) if callees.argument_reads(address, convention).is_some() => {
            callees.handed_unknown(address, convention) & !u32::from(unset)
        }
        _ => u32::MAX,
    };
    if open == 0 {
        return false;
    }
    let registers = argument_registers(convention);
    let shown = args
        .iter()
        .filter(|arg| arg.float.is_none() && matches!(arg.place, ArgPlace::Register(_)))
        .count();
    // What this function's own symbols say it does not receive is left over
    // from its caller, and what the callee's say it does not take is no
    // argument.
    let own = own_arguments(function, convention, callees)
        .filter(|own| !own.by_value)
        .and_then(|own| own.most);
    let taken = told_arguments(function, site, None, callees)
        .most
        .map_or(registers.len(), usize::from);
    let received = own.map_or(registers.len(), usize::from);
    (shown >= registers.len() && open == u32::MAX && own.is_none_or(|most| most > 6))
        || registers
            .iter()
            .enumerate()
            .take(taken.min(received))
            .skip(shown)
            .any(|(index, root)| {
                // A register the function never names holds what it received.
                open & (1 << index) != 0
                    && register(function, root).is_none_or(|var| {
                        site.args
                            .iter()
                            .find(|arg| arg.loc == ArgLoc::Register(var))
                            .is_some_and(|arg| held(function, arg) == Held::Entry)
                    })
            })
}

/// The slots of [`stored_slots`] that may be arguments of a callee not seen
/// to load them: none from one on that holds what a caller of this function
/// left in a register that passes nothing, which is where the function saved
/// that register.
fn placed_slots(function: &Function, slots: Option<&[Option<ValueId>]>) -> u32 {
    let registers = argument_registers(CallConvention::MicrosoftX64);
    let saved = |slot: &Option<ValueId>| {
        slot.is_some_and(|value| match function.value(value).op {
            Op::LiveIn(var) => !registers
                .iter()
                .any(|root| register(function, root) == Some(var)),
            _ => false,
        })
    };
    let slots = slots.unwrap_or_default();
    let end = slots.iter().position(saved).unwrap_or(slots.len());
    stored_slots(Some(&slots[..end]))
}

/// The slots before the last one in `slots` too: a callee that takes a stack
/// argument has the ones below it, whether it reads them or hands them on.
fn up_to_last(slots: u32) -> u32 {
    u32::MAX.checked_shr(slots.leading_zeros()).unwrap_or(0)
}

/// Whether the registers of a Microsoft x64 call (`state`) show that all four
/// pass something: the function set none of them and hands its own on, it made
/// the third or fourth for this call alone, or its code uses what it received
/// in R9 for something else than a call, so that it has four parameters and
/// the registers it leaves alone hold them.
fn fills_registers(function: &Function, state: &[Option<(&Arg, Held)>]) -> bool {
    let set = |entry: &Option<(&Arg, Held)>| entry.is_some_and(|(_, held)| held == Held::Set);
    // A constant is no value of other work, even where an earlier call took it.
    let made = |entry: &Option<(&Arg, Held)>| {
        set(entry)
            && entry.is_some_and(|(arg, _)| {
                !arg.spare || matches!(function.value(arg.value).op, Op::Const(_))
            })
    };
    !state.iter().any(set) || state.iter().skip(2).any(made) || receives_all(function)
}

/// Whether the code of a function uses what it received in R9, the last
/// argument register of Microsoft x64, for something else than a call.
fn receives_all(function: &Function) -> bool {
    let Some(last) = argument_registers(CallConvention::MicrosoftX64)
        .last()
        .and_then(|root| register(function, root))
    else {
        return false;
    };
    let received = |id: ValueId| matches!(function.value(id).op, Op::LiveIn(var) if var == last);
    let mut found = false;
    for &id in function.blocks.iter().flat_map(|block| &block.body) {
        let op = &function.value(id).op;
        if !matches!(op, Op::Call(_) | Op::CallResult { .. }) {
            op.for_each_operand(|operand| found |= received(operand));
        }
    }
    found
}

/// How many stack argument slots of a Microsoft x64 call through a pointer,
/// from the first on, the function stored something in since the last call
/// that it does not read back and whose address it uses nowhere. They are the
/// fifth argument and those after it, or part of a local variable: one that is
/// only written, or whose address is only used past what lies there. 0 where
/// 32 bytes that nothing touches follow the stored slots.
fn placed_past_registers(
    function: &Function,
    site: &CallSite,
    frame: Option<&Frame>,
    tail: bool,
    callees: &dyn CalleeSource,
) -> u32 {
    let convention = CallConvention::MicrosoftX64;
    if site.convention != Some(convention) || !matches!(site.target, Target::Indirect { .. }) {
        return 0;
    }
    let wanted = MAX_STACK_ARGUMENTS;
    let slots = stack_slots(function, site, frame, convention, wanted, tail, callees, 0);
    let placed = placed_slots(function, slots.as_deref());
    let Some((frame, first)) = frame.and_then(|frame| {
        let first = first_slot_offset(function, site, frame, convention, tail)?;
        Some((frame, first))
    }) else {
        return 0;
    };
    let bytes = i64::from(placed.count_ones()) * stack_argument_slot_bytes(convention);
    if !tail && frame.unused_from(first + bytes) {
        return 0;
    }
    placed.trailing_ones()
}

/// What the note of a call that lists `args` and may pass `on_stack` stack
/// arguments calls those it does not list (`RecoveredCall::maybe_more`). It
/// names no register: passes that read the text take a name in a comment for
/// a use of it.
fn maybe_more(args: &[RecoveredArg], on_stack: u32) -> Option<String> {
    let registers = argument_registers(CallConvention::MicrosoftX64).len();
    if on_stack == 0 {
        return None;
    }
    super::maybe_more::wording(args.len() + 1, registers + on_stack as usize)
}

/// Whether the function stored something in the first stack argument slot of
/// a direct Microsoft x64 call whose list (`args`) has no stack argument, and
/// the callee hands its slots on to code not known: the slot may be an
/// argument, or a local variable that lies there.
fn placed_slot_left_out(
    function: &Function,
    site: &CallSite,
    frame: Option<&Frame>,
    args: &[RecoveredArg],
    since: Option<&[[super::register_flow::Since; 2]; 4]>,
    tail: bool,
    callees: &dyn CalleeSource,
) -> bool {
    let convention = CallConvention::MicrosoftX64;
    let Target::Direct { address } = site.target else {
        return false;
    };
    let registers = argument_registers(convention).len();
    site.convention == Some(convention)
        && args
            .iter()
            .all(|arg| matches!(arg.place, ArgPlace::Register(_)))
        && callees.hands_on_stack(address, convention)
        && told_arguments(function, site, None, callees)
            .most
            .is_none_or(|most| usize::from(most) > registers)
        && !passes_no_stack_argument(function, site, address, convention, since, callees)
        && stack_slots(function, site, frame, convention, 1, tail, callees, 0)
            .is_some_and(|slots| placed_slots(function, Some(&slots)) != 0)
}

/// The entry offset of the first stack argument slot of a call, `tail`
/// when the call is a jump; `None` when the call's stack pointer is not
/// known relative to the entry.
fn first_slot_offset(
    function: &Function,
    site: &CallSite,
    frame: &Frame,
    convention: CallConvention,
    tail: bool,
) -> Option<i64> {
    let mut base = outgoing_stack_base(convention)?;
    // A jump pushes no return address: the callee finds its stack
    // arguments a slot further from the stack pointer at the jump.
    if tail {
        base += 8;
    }
    let sp_at_call = site
        .args
        .iter()
        .find(|arg| arg.loc == ArgLoc::Register(frame.sp))
        .and_then(|arg| entry_stack_offset(function, arg.value, frame.sp))?;
    Some(sp_at_call.wrapping_add(base))
}

/// The last arguments of a call whose registers may only be left over from
/// a read before it: how many the callee is proven not to use
/// (`RecoveredCall::unread`), how many hold [`base_address`]
/// (`RecoveredCall::bases`), and how many it is not known to use, without and
/// with those it only hands on to code not known. One written for the call and
/// read by nothing else is an argument, whatever the callee does with it, and so is
/// everything before it, also where calls that leave the register alone stand
/// between. So are the function's own parameter handed on,
/// and the first argument: `if (p) p->empty();` reads `p` before it passes
/// it to a member function that ignores its object.
///
/// A parameter of the function's own that is listed only because a register
/// past it is, is as doubtful as that register: `behind` says that such a
/// one was taken from the end of the list ([`kept_for_later`]).
fn leftovers(
    function: &Function,
    site: &CallSite,
    args: &[RecoveredArg],
    behind: bool,
    callees: &dyn CalleeSource,
) -> (usize, usize, [usize; 2]) {
    let Some(convention) = site.convention.filter(|convention| {
        matches!(
            convention,
            CallConvention::MicrosoftX64 | CallConvention::SysvAmd64
        )
    }) else {
        return (0, 0, [0; 2]);
    };
    // The position a Microsoft x64 XMM register passes.
    let number = |var: VarId| match &function.vars[usize::from(var)].variable {
        Variable::Register { root } if convention == CallConvention::MicrosoftX64 => root
            .strip_prefix("xmm")
            .and_then(|number| number.parse::<usize>().ok())
            .filter(|&number| number < 4),
        _ => None,
    };
    let (unread, used, handed, numbers) = match site.target {
        Target::Direct { address } if !args.is_empty() => {
            let uses = callees.argument_uses(address, convention);
            let reads = callees.argument_reads(address, convention);
            let numbers = reads
                .filter(|_| !uses.unfollowed)
                .map_or(u32::MAX, |reads| {
                    // One it returns as it came is taken too.
                    reads >> super::callee_reads::FLOAT_READS_SHIFT | listed_floats(uses.listed)
                });
            (
                uses.unread,
                uses.used | uses.late | reads.unwrap_or(0) & 0xffff,
                callees.handed_unknown(address, convention) & !(uses.late | reads.unwrap_or(0)),
                numbers,
            )
        }
        // What the functions a pointer is chosen from read is no leftover.
        _ => {
            let reads = integer_reads(function, site, convention, callees);
            (0, reads.unwrap_or(0) & 0xffff, 0, u32::MAX)
        }
    };
    // Whether one path leaves in the register what the function received
    // there, and another does not.
    let joined = |value: ValueId| {
        let mut seen = vec![value];
        let mut at = 0;
        while let Some(&id) = seen.get(at) {
            at += 1;
            match &function.value(id).op {
                Op::LiveIn(_) => return at > 1,
                Op::Phi { inputs, .. } if seen.len() < 64 => {
                    for &(_, input) in inputs {
                        if !seen.contains(&input) {
                            seen.push(input);
                        }
                    }
                }
                _ => {}
            }
        }
        false
    };
    // The first position after the first with such a value: a source passes
    // nothing there, nor after it.
    let unset = if handed == 0 {
        usize::MAX
    } else {
        args.iter()
            .enumerate()
            .skip(1)
            .find(|(_, arg)| arg.float.is_none() && joined(arg.value))
            .map_or(usize::MAX, |(index, _)| index)
    };
    // Nothing is known of a function reached through a pointer: a value that
    // something on another path uses for itself may be left over from there.
    let used_elsewhere = |raw: &Arg| raw.for_more && matches!(site.target, Target::Indirect { .. });
    // One written before calls that all leave the register alone was kept for
    // this call.
    let carried = |arg: &RecoveredArg| {
        site.args.iter().any(|raw| {
            raw.carried
                && matches!(arg.place, ArgPlace::Register(var) if raw.loc == ArgLoc::Register(var))
        })
    };
    // The stack arguments the callee is not seen to load: the registers
    // before them are as doubtful as without them.
    let loaded = reads_address(function, site, convention)
        .and_then(|address| callees.stack_argument_reads(address, convention))
        .unwrap_or(0)
        & STACK_ARGUMENT_SLOTS;
    let base = outgoing_stack_base(convention).unwrap_or(0);
    let placed = args
        .iter()
        .rev()
        .take_while(|arg| {
            let ArgPlace::Stack { offset } = arg.place else {
                return false;
            };
            let slot = (i64::from(offset) - base) / stack_argument_slot_bytes(convention);
            let slot = u32::try_from(slot).unwrap_or(u32::MAX);
            loaded.checked_shr(slot).is_none_or(|reads| reads == 0)
        })
        .count();
    let last = |placed: usize, wanted: &dyn Fn(usize, &RecoveredArg) -> bool| {
        let mut any = behind || placed > 0;
        // That doubt says nothing of a parameter handed on in a lower
        // register.
        let mut only_elsewhere = false;
        let doubtful = args
            .iter()
            .rev()
            .skip(placed)
            .take_while(|arg| {
                let ArgPlace::Register(var) = arg.place else {
                    return false;
                };
                let position = argument_registers(convention)
                    .iter()
                    .position(|root| register(function, root) == Some(var));
                if let (Some(_), Some(index)) = (arg.float, number(var)) {
                    // The callee is read whole and takes neither register
                    // of the position.
                    let last = index > 0 && wanted(index, arg);
                    any |= last;
                    return last;
                }
                let doubtful = site
                    .args
                    .iter()
                    .find(|raw| raw.loc == ArgLoc::Register(var))
                    .is_some_and(|raw| match held(function, raw) {
                        // The register the call goes through held its target.
                        Held::Set => {
                            raw.spare
                                || matches!(site.target, Target::Indirect { value } if value == raw.value)
                                // Read on another way than the one to the
                                // call: it was not made for the call alone.
                                // Where nothing speaks against the callee's
                                // taking it, it is an argument all the same.
                                || position.is_some_and(|index| {
                                    let unread = unread & (1 << index) != 0;
                                    raw.elsewhere && (unread || index >= unset)
                                        || unread && leftover(function, raw.value, false)
                                })
                        }
                        Held::Entry => any && !only_elsewhere,
                        Held::Unknown => false,
                    });
                let elsewhere = !doubtful
                    && site.args.iter().any(|raw| {
                        raw.loc == ArgLoc::Register(var)
                            && used_elsewhere(raw)
                            && held(function, raw) == Held::Set
                    });
                let doubtful = doubtful || elsewhere;
                let last = arg.float.is_none()
                    && doubtful
                    && position.is_some_and(|index| index > 0 && wanted(index, arg));
                any |= last;
                only_elsewhere |= last && elsewhere;
                last
            })
            .count();
        if doubtful == 0 { 0 } else { placed + doubtful }
    };
    (
        last(0, &|index, arg| {
            arg.float.is_none() && unread & (1 << index) != 0
        }),
        last(0, &|_, arg| base_address(function, arg.value).is_some()),
        // The callee hands it to a function not known, which may or may not
        // take it. A number is an argument unless one path never set it, or
        // one before it. So is a constant before a stack slot stored for the
        // call, which an earlier call may have taken as well.
        [false, true].map(|any| {
            last(placed, &|index, arg| {
                let bit = 1 << index;
                let kept = placed > 0 && matches!(function.value(arg.value).op, Op::Const(_));
                let neither =
                    handed & bit != 0 && (index >= unset || any && arg.float.is_none() && !kept);
                (used & bit == 0 || neither)
                    && (arg.float.is_none() || numbers & bit == 0)
                    && !(any && carried(arg))
            })
        }),
    )
}

/// The last integer arguments of a System V call past the least the callee's
/// symbols ask for, in the places of a `this` or a hidden result pointer the
/// symbols leave open: where nothing but the register's old content speaks
/// for one (what the function received, or a value an instruction read before
/// the call) and the callee's code is not known to read it, it is only
/// possible ([`Confidence::Low`]). It is no argument where all of the
/// callee's code is known, does not read it and does not list it: the
/// callee's header has no such parameter either. The first argument stays,
/// marked: `if (p) p->empty();` reads the object before it passes it.
fn settle_open_places(
    function: &Function,
    site: &CallSite,
    prototype: Option<Prototype>,
    args: &mut Vec<RecoveredArg>,
    callees: &dyn CalleeSource,
) {
    let Some(convention @ CallConvention::SysvAmd64) = site.convention else {
        return;
    };
    let told = told_arguments(function, site, prototype, callees);
    let (least, most) = match prototype.map(Prototype::open_bounds) {
        Some(Some(bounds)) => bounds,
        Some(None) => return,
        None => match told.most {
            Some(most) => (usize::from(told.least), usize::from(most)),
            None => return,
        },
    };
    let integers = args.iter().take_while(|arg| arg.float.is_none()).count();
    if integers <= least || integers > most.min(argument_registers(convention).len()) {
        return;
    }
    let (reads, uses) = match reads_address(function, site, convention) {
        Some(address) => (
            callees.argument_reads(address, convention).unwrap_or(0),
            callees.argument_uses(address, convention),
        ),
        None => Default::default(),
    };
    let read = reads | uses.used | uses.late;
    let ignored = uses.unread & !uses.listed & !read;
    for index in (least..integers).rev() {
        let ArgPlace::Register(var) = args[index].place else {
            return;
        };
        let bit = 1 << index;
        let old = site
            .args
            .iter()
            .find(|raw| raw.loc == ArgLoc::Register(var))
            .is_some_and(|raw| raw.spare || held(function, raw) != Held::Set);
        if !old || read & bit != 0 {
            return;
        }
        if ignored & bit == 0 && index == 0 {
            return;
        }
        if ignored & bit != 0 && index > 0 {
            args.remove(index);
        } else {
            args[index].confidence = Confidence::Low;
        }
    }
}

/// Mark as doubtful ([`Confidence::Low`]) the arguments of a System V call
/// that hold what this function found in a register its own symbols say it
/// does not receive: its caller left it there. An argument the symbols of
/// the callee ask for is not.
fn doubt_unreceived(
    function: &Function,
    site: &CallSite,
    args: &mut [RecoveredArg],
    callees: &dyn CalleeSource,
) {
    let Some(convention @ CallConvention::SysvAmd64) = site.convention else {
        return;
    };
    let Some(own) = own_arguments(function, convention, callees) else {
        return;
    };
    let told = told_arguments(function, site, None, callees);
    let past = |arg: &RecoveredArg, most: Option<u8>| {
        let Op::LiveIn(var) = function.value(arg.value).op else {
            return false;
        };
        let place = match (&function.vars[usize::from(var)].variable, arg.float) {
            (Variable::Register { root }, None) => argument_registers(convention)
                .iter()
                .position(|name| name == root),
            (Variable::Register { root }, Some(_)) => root
                .strip_prefix("xmm")
                .and_then(|number| number.parse().ok()),
            _ => None,
        };
        place
            .zip(most)
            .is_some_and(|(place, most)| place >= usize::from(most))
    };
    let (mut integers, mut numbers) = (0, 0);
    for arg in args {
        let (index, least, most) = match arg.float {
            None => (&mut integers, told.least, own.most),
            Some(_) => (&mut numbers, told.floats, own.floats_most),
        };
        if *index >= usize::from(least) && past(arg, most) {
            arg.confidence = Confidence::Low;
        }
        *index += 1;
    }
}

/// Mark as doubtful ([`Confidence::Low`]) the last integer arguments of a
/// call of a variadic function that no format string among its arguments has
/// a conversion for, where nothing was written to the register for the call
/// alone. The function saves every register for `va_arg`, so its code does
/// not say how many it takes, and what looks like a format string may be
/// none: the arguments stay in the list.
fn doubt_past_format(
    function: &Function,
    site: &CallSite,
    prototype: Option<Prototype>,
    args: &mut [RecoveredArg],
    callees: &dyn CalleeSource,
) {
    if !matches!(
        site.convention,
        Some(CallConvention::SysvAmd64 | CallConvention::MicrosoftX64)
    ) || told_arguments(function, site, prototype, callees).saved == 0
    {
        return;
    }
    let Some(asked) = (args.iter().enumerate())
        .filter_map(|(index, arg)| {
            let Op::Const(constant) = function.value(arg.value).op else {
                return None;
            };
            let address = u64::try_from(constant.get()).ok()?;
            let (text, _) = callees.string_at(address)?;
            Some(index + 1 + conversions(&text))
        })
        .max()
    else {
        return;
    };
    let integers = args.iter().take_while(|arg| arg.float.is_none()).count();
    // Microsoft x64 places a number after the integers before it.
    if integers < args.len() && site.convention == Some(CallConvention::MicrosoftX64) {
        return;
    }
    for arg in args[..integers].iter_mut().skip(asked).rev() {
        let ArgPlace::Register(var) = arg.place else {
            return;
        };
        let left = (site.args.iter())
            .find(|raw| raw.loc == ArgLoc::Register(var))
            .is_some_and(|raw| raw.spare || held(function, raw) == Held::Entry);
        if !left {
            return;
        }
        arg.confidence = Confidence::Low;
    }
}

/// The most arguments the conversions of a `printf` or `scanf` format string
/// `text` take: one each, and one for each `*`.
fn conversions(text: &str) -> usize {
    let mut rest = text;
    let mut count = 0;
    while let Some(at) = rest.find('%') {
        rest = &rest[at + 1..];
        if let Some(after) = rest.strip_prefix('%') {
            rest = after;
            continue;
        }
        let number = rest.trim_start_matches(|c: char| c.is_ascii_digit());
        if number.starts_with('$') {
            // `%2$s` names its argument by number.
            return usize::MAX / 2;
        }
        count += 1;
    }
    count + text.matches('*').count()
}

/// Whether the function a call without arguments goes to is known to take
/// none: its symbols say so, or all of its code is known and reads no
/// argument.
fn takes_nothing(function: &Function, site: &CallSite, callees: &dyn CalleeSource) -> bool {
    let Some(convention) = site.convention.filter(|convention| {
        matches!(
            convention,
            CallConvention::SysvAmd64 | CallConvention::MicrosoftX64
        )
    }) else {
        return false;
    };
    let told = told_arguments(function, site, None, callees);
    if told.most == Some(0) && told.floats_most == Some(0) && !told.by_value {
        return true;
    }
    let Target::Direct { address } = site.target else {
        return false;
    };
    let whole = (1u32 << argument_registers(convention).len()) - 1;
    let uses = callees.argument_uses(address, convention);
    if callees.argument_reads(address, convention) != Some(0)
        || callees.stack_argument_reads(address, convention) != Some(0)
        || told.least != 0
        || told.floats != 0
        || told.saved != 0
        || may_hand_on_stack(callees, address, convention)
    {
        return false;
    }
    let followed = uses.listed == 0 && !uses.unfollowed;
    if uses.unread & whole == whole && followed {
        return true;
    }
    // Every register the symbols leave open is one the callee is proven not
    // to use or one that another call leaves unset.
    let known = callees.unset_arguments(address, convention);
    let past = |most: Option<u8>| {
        (most.filter(|_| !told.by_value)).map_or(0, |most| !0u32 << u32::from(most).min(31))
    };
    let win64 = convention == CallConvention::MicrosoftX64;
    let unread = if uses.unfollowed { 0 } else { uses.unread };
    (u32::from(known.unset) | unread | past(told.most)) & whole == whole
        && known.nothing_behind(win64, 0, 0, past(told.floats_most))
}

/// How many of the last arguments of a call (System V: of its integer ones
/// and of its numbers, which follow them) are only possible: marked as
/// ones the callee may not take ([`Confidence::Low`]), and in a register
/// that holds what this function received, the address the call goes to, or
/// what something else needed before the call. The first integer argument is none of them.
fn only_possible(
    function: &Function,
    site: &CallSite,
    args: &[RecoveredArg],
    callees: &dyn CalleeSource,
) -> [u8; 2] {
    let numbers = match site.convention {
        Some(CallConvention::MicrosoftX64) => 0,
        Some(CallConvention::SysvAmd64) => args
            .iter()
            .rev()
            .take_while(|arg| arg.float.is_some())
            .count(),
        _ => return [0, 0],
    };
    // A parameter of this function, by its own symbols, still in its register
    // at a call of a variadic function that saves it for `va_arg`: a
    // wrapper's variable argument, more often than not.
    let own = site
        .convention
        .filter(|_| told_arguments(function, site, None, callees).saved != 0)
        .and_then(|convention| {
            let most = own_arguments(function, convention, callees)?.most?;
            Some(&argument_registers(convention)[..usize::from(most).min(6)])
        })
        .unwrap_or_default();
    let last = |args: &[RecoveredArg]| {
        args.iter()
            .rev()
            .take_while(|arg| {
                let ArgPlace::Register(var) = arg.place else {
                    return false;
                };
                if own.iter().any(|root| register(function, root) == Some(var))
                    && entry_on_every_path(function, var, arg.value)
                {
                    return false;
                }
                arg.confidence == Confidence::Low
                    && site
                        .args
                        .iter()
                        .find(|raw| raw.loc == ArgLoc::Register(var))
                        .is_some_and(|raw| {
                            raw.spare
                                || arg.float.is_some() && numbers == 0
                                || held(function, raw) != Held::Set
                                || matches!(site.target, Target::Indirect { value } if value == raw.value)
                        })
            })
            .count()
    };
    let integers = args.len() - numbers;
    let first = usize::from(numbers == 0 || integers != 0);
    [
        last(&args[first.min(integers)..integers]) as u8,
        last(&args[integers..]) as u8,
    ]
}

/// How many of the last arguments, all in integer registers, a direct callee
/// is proven not to use and nothing was written to for the call alone.
fn unread_arguments(
    function: &Function,
    site: &CallSite,
    args: &[RecoveredArg],
    callees: &dyn CalleeSource,
) -> usize {
    let (Target::Direct { address }, Some(convention)) = (site.target, site.convention) else {
        return 0;
    };
    let unread = callees.argument_uses(address, convention).unread;
    let registers = argument_registers(convention);
    args.iter()
        .rev()
        .take_while(|arg| {
            let ArgPlace::Register(var) = arg.place else {
                return false;
            };
            registers
                .iter()
                .position(|root| register(function, root) == Some(var))
                .is_some_and(|index| unread & (1 << index) != 0)
                && site
                    .args
                    .iter()
                    .find(|raw| raw.loc == ArgLoc::Register(var))
                    .is_some_and(|raw| raw.spare || held(function, raw) == Held::Entry)
        })
        .count()
}

/// The integer argument registers of `convention` that reach the jump at
/// `address` with nothing written for it alone, by what `read` lists there
/// (`xmm_results::Sites::read_integers`: `Arg::spare` of a tail call;
/// `Sites::read_elsewhere`: `Arg::elsewhere`).
pub(super) fn read_integers(
    function: &Function,
    read: &std::collections::BTreeMap<u64, u8>,
    address: u64,
    convention: CallConvention,
) -> Vec<VarId> {
    if !matches!(
        convention,
        CallConvention::MicrosoftX64 | CallConvention::SysvAmd64
    ) {
        return Vec::new();
    }
    let read = read.get(&address).copied().unwrap_or(0);
    argument_registers(convention)
        .iter()
        .enumerate()
        .filter(|(index, _)| read & (1 << index) != 0)
        .filter_map(|(_, root)| register(function, root))
        .collect()
}

/// The constant `value` is, when it looks like the base of this image: a
/// multiple of 64 KiB less than 2 GiB below the function. MSVC's code
/// keeps the base in a register to read its tables of 32-bit offsets.
pub(crate) fn base_address(function: &Function, value: ValueId) -> Option<u64> {
    let Op::Const(constant) = function.value(value).op else {
        return None;
    };
    let base = u64::try_from(constant.get()).ok()?;
    (base != 0
        && base & 0xffff == 0
        && function
            .entry
            .checked_sub(base)
            .is_some_and(|above| above < 1 << 31))
    .then_some(base)
}

/// Whether a direct call under Microsoft x64 is known to pass nothing on
/// the stack. The convention gives the first four arguments a register
/// position each, so a call with a stack argument also has a third and a
/// fourth one: in R8 and R9, or in XMM2 and XMM3. A position has none where
/// both its registers hold what an earlier call left there: on every way to
/// the call (`since`), a callee shown to destroy the register follows the
/// last write of it. That a callee is not known to keep a register proves
/// nothing: MSVC keeps values in volatile registers over a call of a
/// function that leaves them alone.
/// A compiler that sees that the callee never uses a register may leave it
/// as it is, so only a position whose register the callee is proven to use
/// says so ([`ArgumentUses::used`](super::callee_reads::ArgumentUses)).
/// System V assigns stack slots apart from the registers (a structure
/// passed by value takes them with registers left over): never known.
fn passes_no_stack_argument(
    function: &Function,
    site: &CallSite,
    address: u64,
    convention: CallConvention,
    since: Option<&[[super::register_flow::Since; 2]; 4]>,
    callees: &dyn CalleeSource,
) -> bool {
    let Some(since) = since.filter(|_| convention == CallConvention::MicrosoftX64) else {
        return false;
    };
    let used = callees.argument_uses(address, convention).used;
    argument_registers(convention)
        .iter()
        .enumerate()
        .zip(since)
        .filter(|((index, _), _)| used & (1 << index) != 0)
        .any(|((index, root), [integer, float])| {
            // A register with an unknown nothing else needed is no
            // candidate of the site (`ssa_build::Sink::peek`).
            let unknown = register(function, root).is_some_and(|var| {
                site.args
                    .iter()
                    .find(|arg| arg.loc == ArgLoc::Register(var))
                    .is_none_or(|arg| held(function, arg) == Held::Unknown)
            });
            let listed = register(function, &format!("xmm{index}")).is_some_and(|float| {
                site.args
                    .iter()
                    .any(|arg| arg.loc == ArgLoc::Register(float))
            });
            let destroys = |register: usize| {
                move |callee| {
                    callees.argument_uses(callee, convention).destroyed & (1 << register) != 0
                }
            };
            unknown
                && !listed
                && integer.destroyed(destroys(index))
                && float.destroyed(destroys(8 + index))
        })
}

/// The stack argument slots of a call (bit `k` for the slot `k` words
/// above the first) that the stores for this call leave unknown and that
/// may hold a value this function stored there for an earlier call: a
/// callee that hands its stack argument slots on to a destination not
/// known (`CalleeSource::hands_on_stack`) may pass it on as an argument.
/// Every slot the stores leave unknown where the walk passes its bounds, which
/// the second value says.
/// Walking back from the call through stores, joins and calls, each earlier
/// direct call's own stored slots (`stack_slots`) are compared with this call's: a compiler that
/// knows that callee's code may rely on it leaving them as they were.
fn stale_stack_slots(
    function: &Function,
    site: &CallSite,
    frame: Option<&Frame>,
    convention: CallConvention,
    tail: bool,
    callees: &dyn CalleeSource,
) -> (u32, bool) {
    /// Memory states visited, and earlier calls compared, at most: past
    /// either, a slot may hold anything.
    const MAX_STATES: usize = 4096;
    const MAX_CALLS: usize = 16;
    let Some(frame) = frame else {
        return (0, false);
    };
    let (Some(here), Some(slots)) = (
        first_slot_offset(function, site, frame, convention, tail),
        stack_slots(
            function,
            site,
            Some(frame),
            convention,
            MAX_STACK_ARGUMENTS,
            tail,
            callees,
            0,
        ),
    ) else {
        return (0, false);
    };
    // Past a bound a slot may hold anything, but not one this call's own
    // stores fill.
    let open = (0..MAX_STACK_ARGUMENTS)
        .filter(|&slot| slots.get(slot).is_none_or(Option::is_none))
        .fold(0_u32, |mask, slot| mask | 1 << slot);
    let slot_bytes = stack_argument_slot_bytes(convention);
    let mut seen: HashSet<ValueId> = HashSet::new();
    let mut calls = 0;
    let mut stale = 0;
    let mut work = vec![site.mem];
    while let Some(id) = work.pop() {
        if !seen.insert(id) {
            continue;
        }
        if seen.len() > MAX_STATES {
            return (open, true);
        }
        let Some(value) = function.values.get(id as usize) else {
            continue;
        };
        match &value.op {
            Op::Store { mem_in, .. } => work.push(*mem_in),
            // A callee reached through a pointer is one no compiler sees
            // into: the stack argument slots it was given are its own
            // (Microsoft x64 and System V alike), so nothing a caller left
            // there is still an argument after it returns.
            Op::Call(earlier) if matches!(earlier.target, Target::Indirect { .. }) => {
                work.push(earlier.mem);
            }
            Op::Call(earlier) => {
                calls += 1;
                if calls > MAX_CALLS {
                    return (open, true);
                }
                let (Some(there), Some(stored)) = (
                    first_slot_offset(function, earlier, frame, convention, false),
                    stack_slots(
                        function,
                        earlier,
                        Some(frame),
                        convention,
                        MAX_STACK_ARGUMENTS,
                        false,
                        callees,
                        0,
                    ),
                ) else {
                    return (open, true);
                };
                let known = stored.iter().take_while(|slot| slot.is_some()).count();
                for slot in 0..known {
                    let relative = there + slot_bytes * slot as i64 - here;
                    if relative >= 0
                        && relative % slot_bytes == 0
                        && let index = (relative / slot_bytes) as usize
                        && slots.get(index).is_some_and(Option::is_none)
                    {
                        stale |= 1 << index;
                    }
                }
                work.push(earlier.mem);
            }
            Op::CallResult {
                call,
                loc: RetLoc::Memory(_),
            } => work.push(*call),
            Op::Phi { inputs, .. } => work.extend(inputs.iter().map(|&(_, input)| input)),
            _ => {}
        }
    }
    (stale, false)
}

/// Whether a load of the `bytes` (entry offset and width) in memory state
/// `state` may read what `store` wrote: walking back from it through
/// stores, calls and joins reaches the store without passing a store that
/// writes all of those bytes again. Anything else that makes a memory
/// state, or a walk past its bound, may.
pub(crate) fn may_follow(
    function: &Function,
    sp: VarId,
    state: ValueId,
    store: ValueId,
    bytes: (i64, i64),
) -> bool {
    /// Memory states visited at most.
    const MAX_STATES: usize = 4096;
    let mut seen: HashSet<ValueId> = HashSet::new();
    let mut work = vec![state];
    while let Some(id) = work.pop() {
        if id == store {
            return true;
        }
        if !seen.insert(id) {
            continue;
        }
        if seen.len() > MAX_STATES {
            return true;
        }
        let Some(value) = function.values.get(id as usize) else {
            return true;
        };
        match &value.op {
            Op::Store { mem_in, addr, v } => {
                let width = i64::from(function.value(*v).bits.div_ceil(8));
                let rewrites = entry_stack_offset(function, *addr, sp).is_some_and(|offset| {
                    offset <= bytes.0 && offset.saturating_add(width) >= bytes.0 + bytes.1
                });
                if !rewrites {
                    work.push(*mem_in);
                }
            }
            Op::Call(site) => work.push(site.mem),
            Op::CallResult {
                call,
                loc: RetLoc::Memory(_),
            } => work.push(*call),
            Op::Phi { inputs, .. } => work.extend(inputs.iter().map(|&(_, input)| input)),
            Op::LiveIn(_) => {}
            _ => return true,
        }
    }
    false
}

/// Joins of memory states a slot walk looks through, nested.
const MAX_SLOT_JOINS: usize = 4;

/// The walk of [`stack_slots`] back from a call's memory state.
struct SlotWalk<'a> {
    function: &'a Function,
    frame: &'a Frame,
    mips_o32: bool,
    /// The entry offset of the first stack argument slot.
    relative_to: i64,
    slot_bytes: i64,
    /// Memory states left to visit, over every path.
    budget: usize,
    /// The joins on the path walked: a loop back to one is no store.
    joins: Vec<ValueId>,
    /// The slots the callee is known to take, as a mask, asked for only
    /// where a slot is loaded again after its store.
    taken: &'a dyn Fn() -> u32,
    /// The call is of a variadic System V function.
    pops: bool,
    /// The slots, as a mask, a store wrote that nothing reads but, it may be,
    /// a load or a call through an address with an index in it.
    indexed: u32,
    /// A store through an address with an index in it stands between a slot's
    /// store and the call, on some path.
    unplaced: bool,
    /// The slots, as a mask, that are arguments only because the callee reads
    /// them: an index that may be negative reaches down to them.
    below: u32,
}

/// Whether anything but a call's argument registers uses a value loaded from
/// the `bytes` at `offset` of the frame. The stack argument slots belong to
/// the callee, which may write them: a compiler loads one again only to
/// give the stack back (`pop rdx`).
fn computes_with_slot(function: &Function, sp: VarId, offset: i64, bytes: i64) -> bool {
    let loads = |id: ValueId| {
        let Op::Load { addr, .. } = function.value(id).op else {
            return false;
        };
        let width = i64::from(function.value(id).bits.div_ceil(8));
        entry_stack_offset(function, addr, sp).is_some_and(|start| {
            start < offset.saturating_add(bytes) && offset < start.saturating_add(width)
        })
    };
    let mut held: BTreeSet<ValueId> = (0..function.values.len() as ValueId)
        .filter(|&id| loads(id))
        .collect();
    if held.is_empty() {
        return false;
    }
    // A register popped on one path only still holds the value where the
    // paths join, though nothing may read it there.
    loop {
        let before = held.len();
        for (id, value) in function.values.iter().enumerate() {
            if let Op::Phi { inputs, .. } = &value.op
                && inputs.iter().any(|(_, input)| held.contains(input))
            {
                held.insert(id as ValueId);
            }
        }
        if held.len() == before {
            break;
        }
    }
    let mut used = false;
    for value in &function.values {
        if !matches!(value.op, Op::Call(_) | Op::Phi { .. }) {
            value
                .op
                .for_each_operand(|operand| used |= held.contains(&operand));
        }
    }
    for block in &function.blocks {
        if let Terminator::Branch { cond: value, .. } | Terminator::Switch { sel: value, .. } =
            &block.term
        {
            used |= held.contains(value);
        }
    }
    used
}

/// Whether every load from the `bytes` at `offset` of the frame is a pop
/// (an instruction of one or two bytes: a load through RSP takes three)
/// whose value nothing computes with.
fn only_popped(function: &Function, sp: VarId, offset: i64, bytes: i64) -> bool {
    let popped = function.values.iter().all(|value| {
        let Op::Load { addr, .. } = value.op else {
            return true;
        };
        let width = i64::from(value.bits.div_ceil(8));
        entry_stack_offset(function, addr, sp).is_none_or(|start| {
            start >= offset.saturating_add(bytes)
                || offset >= start.saturating_add(width)
                || function.origins.members(value.origin).iter().all(|&insn| {
                    function
                        .insns
                        .get(insn as usize)
                        .is_some_and(|insn| insn.size <= 2)
                })
        })
    });
    popped && !computes_with_slot(function, sp, offset, bytes)
}

impl SlotWalk<'_> {
    /// The slots as the stores before `memory` leave them, given those a
    /// later store wrote (`slots`) or overwrote in a way not read as one
    /// slot value (`covered`). At a join of memory states (not under MIPS
    /// O32) a slot is known where every path into it stores the same value
    /// there: the same value, or equal constants.
    fn walk(
        &mut self,
        mut memory: ValueId,
        mut slots: Vec<Option<ValueId>>,
        mut covered: Vec<bool>,
    ) -> (Vec<Option<ValueId>>, Vec<bool>) {
        let function = self.function;
        let max_offset = self.slot_bytes * slots.len() as i64;
        loop {
            if self.budget == 0 {
                break;
            }
            self.budget -= 1;
            let op = function.values.get(memory as usize).map(|value| &value.op);
            if let Some(Op::Phi { inputs, .. }) = op
                && !self.mips_o32
                && function.value(memory).class == Class::Mem
            {
                if self.joins.len() >= MAX_SLOT_JOINS || self.joins.contains(&memory) {
                    break;
                }
                let open = |slots: &[Option<ValueId>], covered: &[bool]| {
                    slots
                        .iter()
                        .zip(covered)
                        .any(|(slot, covered)| slot.is_none() && !covered)
                };
                if !open(&slots, &covered) {
                    break;
                }
                self.joins.push(memory);
                let mut merged: Option<(Vec<Option<ValueId>>, Vec<bool>)> = None;
                for &(_, input) in inputs.iter() {
                    let found = self.walk(input, slots.clone(), covered.clone());
                    merged = Some(match merged {
                        None => found,
                        Some((known, known_covered)) => {
                            let slots = known
                                .iter()
                                .zip(&found.0)
                                .map(|(&a, &b)| match (a, b) {
                                    (Some(a), Some(b)) if same_value(function, a, b) => Some(a),
                                    _ => None,
                                })
                                .collect();
                            let covered = known_covered
                                .iter()
                                .zip(&found.1)
                                .map(|(&a, &b)| a || b)
                                .collect();
                            (slots, covered)
                        }
                    });
                }
                self.joins.pop();
                return merged.unwrap_or((slots, covered));
            }
            let Some(Op::Store { mem_in, addr, v }) = op else {
                break;
            };
            if let Some(offset) = entry_stack_offset(function, *addr, self.frame.sp) {
                let relative = offset.wrapping_sub(self.relative_to);
                let bits = function.value(*v).bits;
                let aligned = relative % self.slot_bytes == 0;
                if self.mips_o32 && (!aligned || bits != 32) {
                    // A partial or crossing write can supersede an older word.
                    if relative < max_offset
                        && relative.saturating_add(i64::from(bits.div_ceil(8))) > 0
                    {
                        break;
                    }
                } else if relative >= 0 && aligned && bits <= 64 {
                    let slot = (relative / self.slot_bytes) as usize;
                    if slot < slots.len()
                        && slots[slot].is_none()
                        && !covered[slot]
                        && (self
                            .frame
                            .passes_only(function, memory, offset, self.slot_bytes)
                            // An array may only seem to start here: a slot
                            // the callee reads is its argument. The store
                            // stays in the text (`is_outgoing`).
                            // An index that may be negative stays in its
                            // array: the argument area is no variable.
                            || (!self.frame.reached_from_base(offset, self.slot_bytes)
                                || !self.unplaced
                                    && !self.frame.escapes_slot(offset, self.slot_bytes))
                                && (self.taken)() & (1 << slot) != 0
                                && !computes_with_slot(
                                    function,
                                    self.frame.sp,
                                    offset,
                                    self.slot_bytes,
                                )
                            // GCC's code gives the slots of a variadic call
                            // back by popping them.
                            || self.pops
                                && !self.frame.reached(offset, self.slot_bytes)
                                && only_popped(
                                    function,
                                    self.frame.sp,
                                    offset,
                                    self.slot_bytes,
                                ))
                    {
                        slots[slot] = Some(*v);
                        if self.frame.reached_from_base(offset, self.slot_bytes)
                            && !self
                                .frame
                                .passes_only(function, memory, offset, self.slot_bytes)
                        {
                            self.below |= 1 << slot;
                        }
                    } else if slot < slots.len()
                        && slots[slot].is_none()
                        && !covered[slot]
                        && self.frame.indexed_only(offset, self.slot_bytes)
                    {
                        self.indexed |= 1 << slot;
                    }
                } else if !self.mips_o32 {
                    let end = relative.saturating_add(i64::from(bits.div_ceil(8)));
                    for (slot, covered) in covered.iter_mut().enumerate() {
                        let start = self.slot_bytes * slot as i64;
                        if relative < start + self.slot_bytes && end > start {
                            *covered = true;
                        }
                    }
                }
            } else if self.mips_o32 {
                break;
            } else if unplaced_stack_address(function, *addr, self.frame.sp) {
                // An unproved address could change any earlier stack argument,
                // but for those below the array it indexes: `a[i & 3] += 5`
                // between the arguments MSVC stores for one call. (Where the
                // index may be negative, `Frame::indexed` has the slots
                // below as well.)
                self.unplaced = true;
                let Some(start) = indexed_start(function, *addr, self.frame.sp, 0) else {
                    break;
                };
                let relative = start.saturating_sub(self.relative_to);
                for (slot, covered) in covered.iter_mut().enumerate() {
                    *covered |= self.slot_bytes * (slot as i64 + 1) > relative;
                }
                if covered.iter().all(|&covered| covered) {
                    break;
                }
            }
            memory = *mem_in;
        }
        (slots, covered)
    }
}

/// Whether two values are the same: one value, or constants of one width
/// and value.
fn same_value(function: &Function, a: ValueId, b: ValueId) -> bool {
    if a == b {
        return true;
    }
    let (a, b) = (function.value(a), function.value(b));
    matches!((&a.op, &b.op), (Op::Const(x), Op::Const(y)) if x == y) && a.bits == b.bits
}

fn describe(
    function: &Function,
    site: &CallSite,
    instruction: InsnIx,
    callees: &dyn CalleeSource,
    frame: Option<&Frame>,
    tail: bool,
    further: usize,
    calls_at: &BTreeSet<InsnIx>,
    objc_arc: Option<ObjcArcRegister>,
    explicit_call_arguments: bool,
    arc_contracts: bool,
    guard_dispatch: bool,
    since: Option<&[[super::register_flow::Since; 2]; 4]>,
    after: &dyn Fn() -> Option<super::register_flow::AfterCalls>,
) -> RecoveredCall {
    let import = function
        .insns
        .get(instruction as usize)
        .and_then(|insn| insn.import);
    let target = import.and_then(|index| function.imports.get(index as usize));
    let mut slot = None;
    let mut via = None;
    let mut inferred = None;
    let delay = match site.target {
        Target::Direct { address } if callees.name(address).is_none() => delay_row(function, site)
            .or_else(|| {
                callees
                    .delay_thunk(function.entry)
                    .filter(|&(merge, _)| tail && merge == address)
                    .map(|(_, row)| row)
            })
            .and_then(|row| Some((row, callees.delay_target(address, row)?))),
        _ => None,
    };
    let variable = match (site.target, target) {
        (Target::Indirect { value }, None) => {
            variable_slot(function, value).and_then(|address| callees.data_slot_name(address))
        }
        _ => None,
    };
    let (kind, name, address, callee) = match (site.target, target) {
        // An import slot is observed only on an instruction that transfers
        // through it, so it names an indirect target and nothing else.
        (Target::Indirect { .. }, Some(transfer)) => {
            let target = &transfer.target;
            (
                CalleeKind::Import,
                Some(import_display_name(target)),
                None,
                Some(Callee::Import {
                    library: &target.library.text,
                    name: target.name.as_ref().map(|name| name.text.as_str()),
                    ordinal: target.ordinal,
                }),
            )
        }
        (Target::Direct { address }, _) => match callees.name(address) {
            Some(name) => {
                // A delay-load thunk is named by the import it reaches; the
                // call itself goes to the thunk, which `via` keeps.
                if callees.delay_thunk(address).is_some() {
                    via = Some(format!("sub_{address:x}"));
                }
                (
                    CalleeKind::Symbol,
                    Some(super::callees::c_identifier(&name)),
                    Some(address),
                    Some(Callee::Address(address)),
                )
            }
            // MSVC's frame cookie check: the callee is handed the cookie
            // the function loaded, scrambled with its stack pointer, under
            // the Microsoft convention. The name is the routine's MSVC name,
            // taken from the shape of the call and not from a table, so
            // the callee stays an address and its name is derived.
            None if site.convention == Some(CallConvention::MicrosoftX64)
                && is_stack_check(function, site) =>
            {
                (
                    CalleeKind::Address,
                    Some(SECURITY_CHECK_COOKIE.to_owned()),
                    Some(address),
                    Some(Callee::Address(address)),
                )
            }
            // A jump or call to a delay-load tail merge with an import's
            // address table row in rax reaches that import (the merge
            // resolves the row and jumps to it with the arguments as
            // given): shown under the import's name, `via` the merge.
            None if delay.is_some() => {
                let Some((row, name)) = delay.clone() else {
                    unreachable!("checked by the guard")
                };
                slot = Some(row);
                via = Some(format!("sub_{address:x}"));
                (
                    CalleeKind::Symbol,
                    Some(super::callees::c_identifier(&name)),
                    None,
                    Some(Callee::Slot(row)),
                )
            }
            None => match callees.inferred_name(address) {
                Some(name) => {
                    inferred = callees
                        .name_evidence(address)
                        .or_else(|| Some("inferred".to_owned()));
                    (
                        CalleeKind::Address,
                        Some(super::callees::c_identifier(&name)),
                        Some(address),
                        Some(Callee::Address(address)),
                    )
                }
                None => (
                    CalleeKind::Address,
                    Some(format!("sub_{address:x}")),
                    Some(address),
                    Some(Callee::Address(address)),
                ),
            },
        },
        // A call through the pointer an imported variable holds (an ELF
        // data import: the slot holds the variable's address, the variable
        // a function pointer): `handler()` for `(**slot)()`, the C spelling
        // of a call through a function-pointer variable.
        (Target::Indirect { .. }, None) if variable.is_some() => (
            CalleeKind::Symbol,
            variable.as_deref().map(super::callees::c_identifier),
            None,
            None,
        ),
        (Target::Indirect { value }, None) => {
            // Big-endian MIPS code reads the slot through a byte swap of
            // the little-endian IR load.
            let value = site
                .convention
                .and_then(crate::mips64_ir::convention_variant)
                .is_some_and(|variant| variant.big_endian)
                .then(|| super::emit::whole_byte_swap(function, value))
                .flatten()
                .unwrap_or(value);
            match loaded_slot(function, value)
                .and_then(|address| Some((address, callees.slot_name(address)?)))
            {
                // The target is read from a fixed slot that a table binds
                // to an import: the call goes to that import as long as
                // nothing rewrote the slot, which is what the loader
                // tables promise for import slots.
                Some((address, name)) => {
                    slot = Some(address);
                    (
                        CalleeKind::Symbol,
                        Some(super::callees::c_identifier(&name)),
                        None,
                        Some(Callee::Slot(address)),
                    )
                }
                None => (CalleeKind::Indirect, None, None, None),
            }
        }
    };
    // A call through the Control Flow Guard dispatcher goes to the target
    // the caller put in the return register. When that is a constant or a
    // load from a named import slot, the call is shown under the target's
    // name; `via` keeps the dispatcher's. From semantic row 81
    // (`guard_dispatch`) a dispatch the load configuration does not name is
    // also recognised, by the routine it reaches (`jmp rax`; see
    // `CalleeSource::guard_dispatch_start`), and a dispatch whose target
    // has no name is shown as a call through the target (`cfg_dispatch`).
    let unnamed_dispatch = guard_dispatch
        && name.as_deref() != Some(GUARD_DISPATCH)
        && match site.target {
            Target::Direct { address } => callees.guard_dispatch_start(address),
            Target::Indirect { value } => {
                loaded_slot(function, value).is_some_and(|slot| callees.guard_dispatch_slot(slot))
            }
        };
    let dispatch = unnamed_dispatch || name.as_deref() == Some(GUARD_DISPATCH);
    let (kind, name, address, callee) = match dispatch {
        true => match guard_target(function, site, callees) {
            Some(resolved) => {
                via = name.clone();
                slot = resolved.slot;
                if resolved.kind == CalleeKind::Address
                    && let Some(target) = resolved.address
                {
                    inferred = callees
                        .name_evidence(target)
                        .or_else(|| Some("inferred".to_owned()));
                }
                (
                    resolved.kind,
                    Some(resolved.name),
                    resolved.address,
                    resolved.callee,
                )
            }
            None => (kind, name, address, callee),
        },
        false => (kind, name, address, callee),
    };
    // The target register of a dispatch nothing names, as the dispatcher
    // finds it: the call goes there with the arguments in place.
    let dispatched = (guard_dispatch && dispatch && via.is_none())
        .then(|| {
            let var = carried_register(function, site.convention?)?;
            let arg = site
                .args
                .iter()
                .find(|arg| arg.loc == ArgLoc::Register(var))?;
            Some(RecoveredArg {
                place: ArgPlace::Register(var),
                value: arg.value,
                confidence: Confidence::Medium,
                float: None,
            })
        })
        .flatten();
    // A call through the dispatch slot itself (`call [slot]`) has no name:
    // the note names the slot's routine by its role.
    let name = match (&dispatched, name) {
        (Some(_), None) => Some(GUARD_DISPATCH.to_owned()),
        (_, name) => name,
    };
    let prototype = callee
        .and_then(|callee| callees.prototype(&callee))
        .filter(|prototype| arc_contracts || prototype.row < u32::MAX - 2)
        // The image's own entry signature types the entry only.
        .filter(|prototype| !super::library_types::is_entry_row(prototype.row));
    // A library function with a declared number among its parameters: the
    // declaration says which registers it takes.
    let declared_numbers = prototype
        .filter(|_| explicit_call_arguments)
        .and_then(|prototype| prototype.numbers(site.convention?));
    let prototype = prototype.and_then(Prototype::of_integers);
    let contract_arg = site
        .darwin_stack_check(function)
        .map(|_| "x9")
        .or_else(|| objc_arc.and_then(ObjcArcRegister::register));
    let mut on_stack = 0;
    let (mut args, mut arity) = if let Some(places) = &declared_numbers {
        (
            declared_arguments(function, site, places, calls_at),
            Source::Summary,
        )
    } else if contract_arg.is_some() || objc_arc.is_some() {
        let argument = contract_arg
            .and_then(|root| register(function, root))
            .and_then(|var| {
                let arg = site
                    .args
                    .iter()
                    .find(|arg| arg.loc == ArgLoc::Register(var))?;
                Some(RecoveredArg {
                    place: ArgPlace::Register(var),
                    float: None,
                    value: arg.value,
                    confidence: Confidence::High,
                })
            });
        (argument.into_iter().collect(), Source::Summary)
    } else {
        arguments(
            function,
            site,
            frame,
            prototype,
            callees,
            further,
            calls_at,
            tail,
            &mut on_stack,
        )
    };
    let mut kept = Kept::default();
    if explicit_call_arguments
        && arity == Source::Heuristic
        && prototype.is_none()
        && declared_numbers.is_none()
    {
        carried_over(function, site, &mut args, callees, after);
    }
    if explicit_call_arguments
        && matches!(arity, Source::Heuristic | Source::Summary)
        && prototype.is_none()
        && declared_numbers.is_none()
        && contract_arg.is_none()
        && objc_arc.is_none()
    {
        kept = kept_for_later(function, site, &mut args, callees, after);
        waiting_numbers(function, site, &args, &mut kept, callees, after);
    }
    // Keep the candidate ABI inputs for use analysis and the recovered
    // caller signature. The selector stub does not establish the argument
    // list of the dynamically dispatched method.
    let hide_arguments = explicit_call_arguments
        && contract_arg.is_none()
        && objc_arc.is_none()
        && site.convention == Some(CallConvention::Aapcs64)
        && kind == CalleeKind::Symbol
        && prototype.is_none_or(|prototype| prototype.variadic)
        && name.as_deref().is_some_and(|name| {
            name.starts_with("objc_msgSend_")
                && !matches!(
                    name,
                    "objc_msgSend_fpret" | "objc_msgSend_fp2ret" | "objc_msgSend_stret"
                )
        });
    if hide_arguments {
        arity = Source::Heuristic;
        for argument in &mut args {
            argument.confidence = argument.confidence.min(Confidence::Medium);
        }
    }
    // What other calls of the callee leave unset, asked where this one would
    // show a `?` without it.
    let elsewhere = || {
        site.convention
            .and_then(|convention| Some((reads_address(function, site, convention)?, convention)))
            .map_or_else(UnsetArguments::default, |(address, convention)| {
                callees.unset_arguments(address, convention)
            })
    };
    // Whether that speaks against a `?` for a register, or for the stack.
    let mut settled = false;
    let show_objc_receiver = hide_arguments
        && register(function, "x0").is_some_and(|receiver| {
            args.first()
                .is_some_and(|argument| argument.place == ArgPlace::Register(receiver))
        });
    // Slots an earlier call's stores left that the callee may hand on to
    // a destination not known: the text marks the call `?` after its
    // arguments, and the function is partial only where the callee's own
    // code reads one of them (an argument the text does not show).
    let stale = match (arity, site.convention) {
        (Source::Heuristic, Some(convention))
            if matches!(
                convention,
                CallConvention::MicrosoftX64 | CallConvention::SysvAmd64
            ) =>
        {
            reads_address(function, site, convention)
                .filter(|&address| callees.hands_on_stack(address, convention))
                .map(|address| {
                    let (stale, bounded) =
                        stale_stack_slots(function, site, frame, convention, tail, callees);
                    let read = callees
                        .stack_argument_reads(address, convention)
                        .unwrap_or(0);
                    // Past the bounds nothing says which slots an earlier call
                    // filled, and one of those this callee reads may be behind.
                    let read = if bounded && read != 0 { u32::MAX } else { read };
                    // A callee that reads such a slot itself says there is
                    // an argument, whatever the registers say.
                    if stale & read == 0
                        && passes_no_stack_argument(
                            function, site, address, convention, since, callees,
                        )
                    {
                        (0, 0)
                    } else {
                        (stale, read)
                    }
                })
                .unwrap_or((0, 0))
        }
        _ => (0, 0),
    };
    // Without explicit call arguments there is no mark to give: partial.
    let mut stack_settled = stale.0 != 0 && elsewhere().no_stack;
    let stale_stack = stale.0 != 0 && stale.0 & stale.1 == 0 && explicit_call_arguments;
    // A prototype that says how many there are settles it.
    let all_declared = prototype.is_some_and(|prototype| {
        !prototype.variadic
            && !matches!(prototype.row, ITANIUM_ONE_MORE_ROW | ITANIUM_TWO_MORE_ROW)
            && args.len() >= usize::from(prototype.parameters)
    });
    let past = prototype.is_some_and(|prototype| {
        site.convention.is_some_and(|convention| {
            matches!(
                convention,
                CallConvention::SysvAmd64 | CallConvention::MicrosoftX64
            ) && usize::from(prototype.parameters)
                > argument_registers(convention).len() + MAX_STACK_ARGUMENTS
        })
    });
    let count_in_doubt = arity == Source::Summary || arity == Source::Heuristic;
    let count_in_doubt = count_in_doubt
        && !tail
        && prototype.is_none()
        && explicit_call_arguments
        && last_may_align(function, site, frame, &mut args, callees);
    let further = !all_declared
        && !count_in_doubt
        && (past || further_argument_in_doubt(function, site, frame, &args, tail, callees));
    // A value stored for the call, or in a local variable: the text says that
    // it is not shown.
    let placed = arity == Source::Heuristic
        && prototype.is_none()
        && placed_slot_left_out(function, site, frame, &args, since, tail, callees);
    stack_settled |= placed && elsewhere().no_stack;
    let mut settle = |open: &dyn Fn(u16) -> bool| {
        let unset = elsewhere().unset;
        let closed = unset != 0 && !open(unset);
        settled |= closed;
        closed
    };
    let incomplete_arguments = explicit_call_arguments
        && (further
            || i386::incomplete(site.convention, args.len())
            || (tail
                && arity == Source::Heuristic
                && hands_on_received(function, site, &args, callees, 0)
                && !settle(&|unset| hands_on_received(function, site, &args, callees, unset)))
            || (arity != Source::Prototype
                && prototype.is_none()
                && declared_numbers.is_none()
                && reads_past(function, site, &args, callees, after, 0)
                && !settle(&|unset| reads_past(function, site, &args, callees, after, unset)))
            || (arity != Source::Prototype
                && numbers_left_out(function, site, prototype, &args, callees))
            || (arity == Source::Heuristic
                && moved_unknown_left_out(function, site, prototype, &args, callees, after))
            || (arity == Source::Heuristic
                && variable_argument_in_doubt(
                    function, site, frame, prototype, &args, tail, callees,
                ))
            // Before a `...` the declared parameters are passed all the same.
            || (arity == Source::Heuristic
                && prototype.is_some_and(|prototype| {
                    prototype.variadic && args.len() < usize::from(prototype.parameters)
                }))
            || match arity {
                Source::Prototype => prototype
                    .is_some_and(|prototype| args.len() < usize::from(prototype.parameters)),
                Source::Summary if declared_numbers.is_some() => declared_numbers
                    .as_ref()
                    .is_some_and(|places| args.len() < places.len()),
                Source::Summary if contract_arg.is_some() || objc_arc.is_some() => args.is_empty(),
                _ => false,
            });
    let selector = objc_send_selector(name.as_deref(), &args, function, callees);
    let arg_classes = objc_class_arguments(name.as_deref(), &args, function, callees);
    let carried =
        dispatched.or_else(|| go_contract_input(function, site, name.as_deref(), callees));
    // `_guard_check_icall` validates the target it is handed in rcx and
    // returns: from row 81 it is shown with that one argument.
    if guard_dispatch
        && name.as_deref() == Some("_guard_check_icall")
        && site.convention == Some(CallConvention::MicrosoftX64)
        && let Some(var) = register(function, "rcx")
        && let Some(arg) = site
            .args
            .iter()
            .find(|arg| arg.loc == ArgLoc::Register(var))
    {
        args = vec![RecoveredArg {
            place: ArgPlace::Register(var),
            value: arg.value,
            confidence: Confidence::High,
            float: None,
        }];
        arity = Source::Summary;
    }
    let handed_on = handed_on_to_variadic(function, site, prototype, &args, callees);
    let (narrow, low_stack, low_in_doubt) =
        narrow_stack_argument(function, site, &mut args, prototype, callees);
    let incomplete_arguments = incomplete_arguments || low_in_doubt && explicit_call_arguments;
    let further = further
        || prototype.is_none()
            && !hide_arguments
            && picked_drops_stack(function, site, &args, callees);
    let narrow_stack = further || placed || narrow.is_some() || (stale.0 != 0 && !stale_stack);
    if let Some(position) = narrow {
        args.truncate(position);
    }
    // The stack probe takes its size in rax and no argument
    // (`x86_64_frame`'s contract); its own code uses no argument register.
    if kind != CalleeKind::Import
        && name.as_deref() == Some("__chkstk")
        && site.convention == Some(CallConvention::MicrosoftX64)
        && args
            .iter()
            .all(|arg| matches!(arg.place, ArgPlace::Register(_)))
        && let Target::Direct { address } = site.target
        && callees
            .argument_uses(address, CallConvention::MicrosoftX64)
            .unread
            == 0xf
    {
        args.clear();
        arity = Source::Summary;
    }
    // The parameters of a declaration found by the name alone are the call's
    // first arguments; what the function set past them may be left over.
    let named = prototype
        .filter(|prototype| prototype.only_named())
        .map(|prototype| usize::from(prototype.parameters));
    if explicit_call_arguments && !hide_arguments && arity == Source::Heuristic {
        settle_open_places(function, site, prototype, &mut args, callees);
    }
    let (unread, bases, noted) =
        if explicit_call_arguments && !hide_arguments && (prototype.is_none() || named.is_some()) {
            // System V passes numbers in registers of their own, listed last:
            // that a call has one says nothing about the integers before it.
            let numbers = match site.convention {
                Some(CallConvention::SysvAmd64) => args
                    .iter()
                    .rev()
                    .take_while(|arg| arg.float.is_some())
                    .count(),
                _ => 0,
            };
            let integers = args.len() - numbers;
            // One kept over the call may be the callee's all the same.
            let numbers = numbers + kept.numbers.len();
            // Beside a number, an integer register the callee is proven not to
            // use is no argument it needs, the first one included.
            let ignored = if numbers == 0 {
                0
            } else {
                unread_arguments(function, site, &args[..integers], callees)
            };
            let (unread, bases, [least, doubtful]) = leftovers(
                function,
                site,
                &args[..integers],
                !kept.integers.is_empty(),
                callees,
            );
            // The header names the last registers of a list: before numbers
            // those are marked instead.
            let (unread, bases) = if numbers == 0 {
                (unread, bases)
            } else {
                (0, 0)
            };
            // Nothing but the register's content speaks for these: an earlier
            // call or an instruction already had the value. The text marks them
            // (`/*?*/`), those the callee is proven not to use in its header.
            let (shown, listed) = (integers, integers - unread);
            if arity == Source::Heuristic {
                let first = listed.min(shown - doubtful.max(least).max(ignored));
                let doubted = &mut args[first.max(named.unwrap_or(0)).min(listed)..listed];
                // Behind a register the function set for other work a stack
                // slot is as doubtful; not behind one it only received.
                let stack = |arg: &RecoveredArg| matches!(arg.place, ArgPlace::Stack { .. });
                let set =
                    (doubted.iter()).any(|arg| !stack(arg) && arg.confidence != Confidence::Low);
                for arg in doubted.iter_mut().filter(|arg| set || !stack(arg)) {
                    arg.confidence = Confidence::Low;
                }
            }
            // What the callee hands on stays in the list: it needs a value
            // there where that code takes one.
            let noted = if doubtful > least {
                least.max(ignored)
            } else {
                usize::MAX
            };
            (unread, bases, noted)
        } else {
            (0, 0, usize::MAX)
        };
    if explicit_call_arguments && arity == Source::Heuristic && !hide_arguments {
        doubt_unreceived(function, site, &mut args, callees);
        doubt_past_format(function, site, prototype, &mut args, callees);
    }
    let takes_nothing = args.is_empty()
        && arity == Source::Heuristic
        && !incomplete_arguments
        && (!placed || stack_settled)
        // A jump may enter a part of a function, which reads what the
        // function computed in any register.
        && !tail
        && takes_nothing(function, site, callees);
    let mut possible = if explicit_call_arguments && arity != Source::Prototype && !hide_arguments {
        only_possible(function, site, &args, callees)
    } else {
        [0, 0]
    };
    let numbers = match site.convention {
        Some(CallConvention::SysvAmd64) => args
            .iter()
            .rev()
            .take_while(|arg| arg.float.is_some())
            .count(),
        _ => 0,
    };
    possible[0] = possible[0].min(u8::try_from(noted).unwrap_or(u8::MAX));
    let waiting = [kept.integers.len() as u8, kept.numbers.len() as u8];
    possible[0] += waiting[0];
    possible[1] += waiting[1];
    let integers = args.len() - numbers;
    let marked = [0, 1].map(|kind| usize::from(possible[kind] - waiting[kind]));
    let open =
        (settled || stack_settled) && stays_open(function, site, &args, numbers, marked, callees);
    let incomplete_arguments = incomplete_arguments || settled && open;
    // Nothing is passed on the stack.
    let (stale_stack, narrow_stack) = if stack_settled && !open {
        (false, narrow_stack && (further || narrow.is_some()))
    } else {
        (stale_stack, narrow_stack)
    };
    args.splice(integers..integers, kept.integers);
    args.extend(kept.numbers);
    let object = (explicit_call_arguments && !hide_arguments && !placed)
        .then(|| received_object(function, site, &args, arity))
        .flatten();
    let received = object.is_some();
    args.splice(0..0, object);
    let object_only = received && args.len() == 1;
    let incomplete_arguments = incomplete_arguments || received;
    let maybe_more = if explicit_call_arguments && !hide_arguments && arity == Source::Heuristic {
        maybe_more(&args, on_stack)
    } else {
        None
    };
    let (arg_strings, arg_symbols) = constant_arguments(&args, function, callees, &selector);
    let positional = positional_reads(function, site, callees);
    // The decoration of an import says whether its first argument is `this`.
    let this = target.is_some_and(|transfer| {
        (transfer.target.name.as_ref())
            .is_some_and(|name| crate::demangle_msvc::takes_this(&name.text))
    });
    let float_withheld = ambiguous_floats(function, site, &args, positional) & !u8::from(this);
    // A prototype says which registers pass the arguments.
    let rivals = if prototype.is_some() {
        Vec::new()
    } else {
        rival_floats(function, site, &args, positional, float_withheld)
    };
    for rival in &rivals {
        for arg in &mut args {
            if positions_match(function, rival, arg) {
                arg.confidence = Confidence::Low;
            }
        }
    }
    RecoveredCall {
        float_withheld,
        rivals,
        float_untouched: untouched_floats(function, site, callees) as u8 | kept.floats,
        float_past: told_arguments(function, site, prototype, callees)
            .floats_most
            .and_then(|most| 0xff_u8.checked_shl(most.into()))
            .unwrap_or(0)
            | integer_positions(function, site, callees),
        instruction,
        kind,
        name,
        import: import.filter(|_| kind == CalleeKind::Import),
        target: address,
        slot,
        convention: site.convention,
        args,
        arity,
        float_result: prototype.is_some_and(Prototype::returns_float),
        scalar_result: prototype.and_then(Prototype::scalar_result),
        signature_evidence: prototype.and_then(|prototype| match (arc_contracts, prototype.row) {
            (true, row) if row == u32::MAX - 1 => Some(SignatureEvidence::ObjcArcRuntimeContract),
            (true, row) if row == u32::MAX - 2 => Some(SignatureEvidence::DarwinRuntimeDeclaration),
            _ => None,
        }),
        incomplete_arguments,
        unshown_floats: 0,
        unshown_stack: false,
        stack_count_in_doubt: count_in_doubt,
        hide_arguments,
        variadic: prototype.map(|prototype| prototype.variadic),
        prototyped: prototype.is_some() || declared_numbers.is_some(),
        float_unshown: false,
        integer_unshown: false,
        undecided_positions: 0,
        table_or_number: false,
        narrow_stack,
        stale_stack,
        maybe_more,
        unread,
        bases,
        low_stack,
        low_in_doubt,
        possible,
        kept: waiting,
        takes_nothing,
        object_only,
        handed_on,
        show_objc_receiver,
        result: None,
        tail,
        assumption: site.assumption,
        carried,
        keeps_result: !tail && kept_through(function, site).is_some(),
        selector,
        arg_classes,
        via,
        resembles: address
            .filter(|_| inferred.is_none() && kind == CalleeKind::Address)
            .and_then(|address| callees.library_resemblance(address)),
        inferred,
        arg_strings,
        arg_symbols,
        cfg_dispatch: dispatched.is_some(),
    }
}

/// The address table row a call or jump finds in its convention's return
/// register (rax), when that holds a constant: what an MSVC delay-load
/// thunk loads before it jumps to its module's tail merge.
fn delay_row(function: &Function, site: &CallSite) -> Option<u64> {
    let var = carried_register(function, site.convention?)?;
    let value = site
        .args
        .iter()
        .find(|arg| arg.loc == ArgLoc::Register(var))?
        .value;
    match function.value(value).op {
        Op::Const(constant) => u64::try_from(constant.get()).ok(),
        _ => None,
    }
}

/// The slot of `(**slot)(...)`: a call target loaded from the address a
/// fixed slot holds.
fn variable_slot(function: &Function, target: ValueId) -> Option<u64> {
    let Op::Load { addr, .. } = function.values.get(target as usize)?.op else {
        return None;
    };
    loaded_slot(function, addr)
}

/// Constant arguments that are the address of a string in a read-only
/// string section or of a named data object (`CalleeSource::string_at`,
/// `CalleeSource::data_name`). The selector argument of a message send has
/// its own literal and is left out.
#[allow(clippy::type_complexity)]
fn constant_arguments(
    args: &[RecoveredArg],
    function: &Function,
    callees: &dyn CalleeSource,
    selector: &Option<String>,
) -> (Vec<(u32, String, bool)>, Vec<(u32, String)>) {
    let mut strings = Vec::new();
    let mut symbols = Vec::new();
    for (index, arg) in args.iter().enumerate() {
        if index == 1 && selector.is_some() {
            continue;
        }
        let Op::Const(constant) = function.value(arg.value).op else {
            continue;
        };
        if !super::address_constants::may_be_address(function, arg.value) {
            continue;
        }
        let Ok(address) = u64::try_from(constant.get()) else {
            continue;
        };
        if let Some((text, wide)) = callees.string_at(address) {
            if super::address_constants::needs_use(function, arg.value) {
                continue;
            }
            strings.push((index as u32, text, wide));
        } else if let Some(name) = callees.data_name(address) {
            symbols.push((index as u32, super::callees::c_identifier(&name)));
        }
    }
    (strings, symbols)
}

/// The name the load configuration gives the CFG dispatch routine's slot
/// (see `callees::guard_slots`).
const GUARD_DISPATCH: &str = "_guard_dispatch_icall";

/// The callee a CFG dispatch call reaches, as `describe` names callees.
struct Resolved<'a> {
    kind: CalleeKind,
    name: String,
    address: Option<u64>,
    slot: Option<u64>,
    callee: Option<Callee<'a>>,
}

/// The target of a call through the CFG dispatcher, when the value the
/// caller left in the return register (where `__guard_dispatch_icall_fptr`
/// takes it) is a constant code address or a load from a slot a table
/// binds to an import. A target computed otherwise (a vtable slot) has no
/// name and the call keeps the dispatcher's.
fn guard_target<'a>(
    function: &Function,
    site: &CallSite,
    callees: &dyn CalleeSource,
) -> Option<Resolved<'a>> {
    let var = carried_register(function, site.convention?)?;
    let value = site
        .args
        .iter()
        .find(|arg| arg.loc == ArgLoc::Register(var))?
        .value;
    if let Op::Const(constant) = function.value(value).op {
        let address = u64::try_from(constant.get()).ok()?;
        // Only an address a table or a vtable names is taken for code; any
        // other constant keeps the dispatcher's name.
        let (kind, name) = match callees.name(address) {
            Some(name) => (CalleeKind::Symbol, super::callees::c_identifier(&name)),
            None => (
                CalleeKind::Address,
                super::callees::c_identifier(&callees.inferred_name(address)?),
            ),
        };
        return Some(Resolved {
            kind,
            name,
            address: Some(address),
            slot: None,
            callee: Some(Callee::Address(address)),
        });
    }
    let slot = loaded_slot(function, value)?;
    let name = callees.slot_name(slot)?;
    if name == GUARD_DISPATCH || name == "_guard_check_icall" {
        return None;
    }
    Some(Resolved {
        kind: CalleeKind::Symbol,
        name: super::callees::c_identifier(&name),
        address: None,
        slot: Some(slot),
        callee: Some(Callee::Slot(slot)),
    })
}

/// The register outside the convention's arguments that a Go runtime
/// routine with its own register contract reads as its input, by the
/// runtime's assembly:
/// - the stack growth routines (`runtime.morestack`,
///   `runtime.morestack_noctxt`) read the prologue's copy of the link
///   register in R3 on arm64 (`asm_arm64.s`: "R3 prolog's LR");
/// - the write barrier's common body `gcWriteBarrier` (Go 1.21 and later,
///   entered by a jump from `runtime.gcWriteBarrier1` to `8`) "accepts the
///   number of bytes of buffer needed in R25" on arm64 and in R11 on amd64.
///
/// The register is shown when the function set it on every path; a
/// register still holding its entry value was handed on, not set for the
/// call. The routine's name and start come from Go's function table.
fn go_contract_input(
    function: &Function,
    site: &CallSite,
    name: Option<&str>,
    callees: &dyn CalleeSource,
) -> Option<RecoveredArg> {
    let root = match site.convention? {
        CallConvention::GoMorestackArm64 => "x3",
        convention @ (CallConvention::GoInternalArm64 | CallConvention::GoInternalAmd64) => {
            let Target::Direct { address } = site.target else {
                return None;
            };
            if name != Some("gcWriteBarrier") || callees.start(address) != Some(Start::Go) {
                return None;
            }
            match convention {
                CallConvention::GoInternalArm64 => "x25",
                _ => "r11",
            }
        }
        _ => return None,
    };
    let var = register(function, root)?;
    let arg = site
        .args
        .iter()
        .find(|arg| arg.loc == ArgLoc::Register(var))?;
    (held(function, arg) == Held::Set).then_some(RecoveredArg {
        place: ArgPlace::Register(var),
        float: None,
        value: arg.value,
        confidence: Confidence::Medium,
    })
}

/// Arguments of an Objective-C runtime call (`objc_*`, including the
/// `objc_msgSend$sel` stubs) that are loaded from a class reference.
fn objc_class_arguments(
    name: Option<&str>,
    args: &[RecoveredArg],
    function: &Function,
    callees: &dyn CalleeSource,
) -> Vec<(u32, String)> {
    if !name.is_some_and(|name| name.starts_with("objc_")) {
        return Vec::new();
    }
    args.iter()
        .enumerate()
        .filter_map(|(index, arg)| {
            let class = callees.objc_class_ref(loaded_slot(function, arg.value)?)?;
            Some((index as u32, class))
        })
        .collect()
}

/// The selector of an Objective-C message send: a call to `objc_msgSend`
/// or a super / floating-point-return variant whose second argument is
/// loaded from a slot the image's metadata lists as a selector reference.
/// The `_stret` variants are left out: on x86-64 their first argument is
/// the struct return pointer, so the selector is the third argument (and
/// arm64 has no `_stret` entry points).
fn objc_send_selector(
    name: Option<&str>,
    args: &[RecoveredArg],
    function: &Function,
    callees: &dyn CalleeSource,
) -> Option<String> {
    let name = name?;
    if !matches!(
        name,
        "objc_msgSend" | "objc_msgSendSuper" | "objc_msgSendSuper2" | "objc_msgSend_fpret"
    ) {
        return None;
    }
    let selector = args.get(1)?;
    callees.objc_selector(loaded_slot(function, selector.value)?)
}

/// Decide how every call of a simplified function is shown.
pub fn recover(function: &Function, callees: &dyn CalleeSource) -> CallTable {
    recover_with_objc_arc(
        function,
        callees,
        &BTreeMap::new(),
        false,
        false,
        false,
        false,
        &BTreeMap::new(),
        &|_| None,
    )
}

/// What the callee of each direct Microsoft x64 call reads, in a function
/// with home-space spills that `super::home_space::variadic_spills` would
/// take for `va_start` were every callee to leave the registers unread.
fn home_callee_reads(
    function: &Function,
    callees: &dyn CalleeSource,
) -> HashMap<super::home_space::CallAt, Option<u32>> {
    use super::home_space::CallAt;
    let mut reads = HashMap::new();
    let Some(sp) = register(function, "rsp") else {
        return reads;
    };
    let microsoft = |site: &CallSite| site.convention == Some(CallConvention::MicrosoftX64);
    let any = function
        .values
        .iter()
        .any(|value| matches!(&value.op, Op::Call(site) if microsoft(site)));
    if !any
        || super::home_space::variadic_spills(function, sp, &mut |_, _, _| false)
            .stores
            .is_empty()
    {
        return reads;
    }
    let mut ask = |site: &CallSite, at: CallAt| {
        if let Target::Direct { address } = site.target
            && microsoft(site)
        {
            reads.insert(
                at,
                callees.argument_reads(address, CallConvention::MicrosoftX64),
            );
        }
    };
    for (index, value) in function.values.iter().enumerate() {
        if let Op::Call(site) = &value.op {
            ask(site, CallAt::Value(index as ValueId));
        }
    }
    for (index, block) in function.blocks.iter().enumerate() {
        if let Terminator::TailCall { site, .. } = &block.term {
            ask(site, CallAt::Block(index as BlockId));
        }
    }
    reads
}

/// `carry_through_loads`: the profile shows a carried return register
/// whose value is a load whatever the history of the memory it reads
/// (`SemanticProfile::carries_registers_through_loads`). `guard_dispatch`:
/// the profile shows a Control Flow Guard dispatch as a call through its
/// target (`SemanticProfile::dispatches_guard_targets`).
#[allow(clippy::too_many_arguments)]
pub(super) fn recover_with_objc_arc(
    function: &Function,
    callees: &dyn CalleeSource,
    objc_arc_calls: &BTreeMap<u64, ObjcArcRegister>,
    explicit_call_arguments: bool,
    arc_contracts: bool,
    carry_through_loads: bool,
    guard_dispatch: bool,
    since_written: &BTreeMap<u64, [[super::register_flow::Since; 2]; 4]>,
    after_calls: &dyn Fn(u64) -> Option<super::register_flow::AfterCalls>,
) -> CallTable {
    let mut frames: Vec<(VarId, Frame)> = Vec::new();
    let mut frame_for = |convention: Option<CallConvention>| -> Option<usize> {
        let sp = register(function, stack_pointer(convention?)?)?;
        if let Some(position) = frames.iter().position(|(known, _)| *known == sp) {
            return Some(position);
        }
        frames.push((sp, Frame::new(function, sp)));
        Some(frames.len() - 1)
    };
    let mut sites: Vec<(Option<ValueId>, BlockId, InsnIx, &CallSite, Option<usize>)> = Vec::new();
    for (index, block) in function.blocks.iter().enumerate() {
        for &id in &block.body {
            let value = function.value(id);
            let Op::Call(site) = &value.op else {
                continue;
            };
            let Some(&instruction) = function.origins.members(value.origin).first() else {
                continue;
            };
            let frame = frame_for(site.convention);
            sites.push((Some(id), index as BlockId, instruction, site, frame));
        }
        if let Terminator::TailCall { site, .. } = &block.term
            && let Some(instruction) = tail_call_insn(function, index)
        {
            let frame = frame_for(site.convention);
            sites.push((None, index as BlockId, instruction, site, frame));
        }
    }
    let further = further_positions(function);
    // The instructions of the calls that return (not tail calls): what an
    // unknown caused there is a register the call clobbered.
    let calls_at: BTreeSet<InsnIx> = sites
        .iter()
        .filter(|(value, ..)| value.is_some())
        .map(|&(_, _, instruction, ..)| instruction)
        .collect();
    let describe_all = |frames: &[(VarId, Frame)]| {
        let mut table = CallTable::default();
        for &(value, block, instruction, site, frame) in &sites {
            let frame = frame.map(|index| &frames[index].1);
            let reach = value.and_then(|id| further.get(&id).copied()).unwrap_or(0);
            let call = describe(
                function,
                site,
                instruction,
                callees,
                frame,
                value.is_none(),
                reach,
                &calls_at,
                if value.is_some() {
                    function
                        .insns
                        .get(instruction as usize)
                        .and_then(|insn| objc_arc_calls.get(&insn.address))
                        .copied()
                } else {
                    None
                },
                explicit_call_arguments,
                arc_contracts,
                guard_dispatch,
                function
                    .insns
                    .get(instruction as usize)
                    .and_then(|insn| since_written.get(&insn.address)),
                &|| {
                    function
                        .insns
                        .get(instruction as usize)
                        .and_then(|insn| after_calls(insn.address))
                },
            );
            let index = table.calls.len() as u32;
            match value {
                Some(id) => table.by_value.insert(id, index),
                None => table.by_block.insert(block, index),
            };
            table.calls.push(call);
        }
        table
    };
    let first = describe_all(&frames);
    // A load of a stack slot whose value only stays in an argument
    // register of later calls that do not take it (the `pop` with which
    // GCC drops the arguments it pushed) is no read of the slot: the
    // frame is found again without such loads, and the calls with it,
    // unless one of them then takes the value.
    let ignored = unshown_stack_loads(function, &frames, &first);
    let mut table = if ignored.is_empty() {
        first
    } else {
        let again: Vec<(VarId, Frame)> = frames
            .iter()
            .map(|&(sp, _)| (sp, Frame::without(function, sp, &ignored)))
            .collect();
        let second = describe_all(&again);
        if shows_any(&second, &ignored) {
            first
        } else {
            second
        }
    };
    for (index, value) in function.values.iter().enumerate() {
        if let Op::CallResult {
            call,
            loc: RetLoc::Integer(_),
        } = value.op
            && let Some(&position) = table.by_value.get(&call)
        {
            table.calls[position as usize].result = Some(index as ValueId);
        }
    }
    carry_return_registers(function, &mut table, callees, carry_through_loads);
    table.callee_reads = home_callee_reads(function, callees);
    table.own_arguments = sites
        .first()
        .and_then(|&(_, _, _, site, _)| site.convention)
        .and_then(|convention| own_arguments(function, convention, callees));
    table.own_name = callees
        .name(function.entry)
        .map(|name| (super::callees::c_identifier(&name), false))
        .or_else(|| {
            callees
                .inferred_name(function.entry)
                .map(|name| (super::callees::c_identifier(&name), true))
        });
    table.definition_name = callees
        .defined_name(function.entry)
        .map(|name| super::callees::c_identifier(&name));
    table
}

/// Stack-cookie checks in a row whose kept value is followed back.
const MAX_CHECK_CHAIN: usize = 16;
/// Values of one carried candidate's own expression that are looked at.
const MAX_CARRIED_TREE: usize = 64;
/// Steps all candidates of one function may take together.
const MAX_CARRIED_WORK: usize = 4_000_000;

/// Fill in `carried` for every call whose convention passes nothing in
/// its return register and that finds there a value the function computed
/// for the call alone.
///
/// "For the call alone" has two parts. Nothing but calls finding it in the
/// return register reads the value. And the instructions that computed it
/// produced nothing that anything else reads: a register that merely still
/// holds the wide form of a value whose narrow form was stored is a
/// leftover and not something handed to the callee.
///
/// A callee proven not to read the register receives nothing in it.
fn carry_return_registers(
    function: &Function,
    table: &mut CallTable,
    callees: &dyn CalleeSource,
    through_loads: bool,
) {
    // The candidates: the register's value at each call.
    let mut candidates: Vec<(u32, VarId, ValueId)> = Vec::new();
    for (&id, &position) in &table.by_value {
        // A dispatch target is already shown as the callee.
        if table.calls[position as usize].cfg_dispatch {
            continue;
        }
        let Op::Call(site) = &function.value(id).op else {
            continue;
        };
        let Some(var) = site
            .convention
            .and_then(|convention| carried_register(function, convention))
        else {
            continue;
        };
        if let Some(arg) = site
            .args
            .iter()
            .find(|arg| arg.loc == ArgLoc::Register(var))
            && computed_on_every_path(function, var, arg.value)
        {
            candidates.push((position, var, arg.value));
        }
    }
    if candidates.is_empty() {
        return;
    }
    candidates.sort_unstable();
    let count = function.values.len();
    // Readers of every value among the values and terminators in use, as
    // one array with an offset per value.
    const TERMINATOR: u32 = u32::MAX;
    let mut offsets = vec![0u32; count + 1];
    for block in &function.blocks {
        for &id in block.phis.iter().chain(&block.body) {
            function.value(id).op.for_each_operand(|operand| {
                if let Some(slot) = offsets.get_mut(operand as usize + 1) {
                    *slot += 1;
                }
            });
        }
        block.term.for_each_operand(|operand| {
            if let Some(slot) = offsets.get_mut(operand as usize + 1) {
                *slot += 1;
            }
        });
    }
    for index in 0..count {
        offsets[index + 1] += offsets[index];
    }
    let mut readers = vec![0u32; offsets[count] as usize];
    let mut next = offsets.clone();
    let mut record = |operand: ValueId, reader: u32| {
        if let Some(slot) = next.get_mut(operand as usize) {
            readers[*slot as usize] = reader;
            *slot += 1;
        }
    };
    for block in &function.blocks {
        for &id in block.phis.iter().chain(&block.body) {
            function
                .value(id)
                .op
                .for_each_operand(|operand| record(operand, id));
        }
        block
            .term
            .for_each_operand(|operand| record(operand, TERMINATOR));
    }
    let readers_of =
        |id: ValueId| &readers[offsets[id as usize] as usize..offsets[id as usize + 1] as usize];
    // Values by the instructions their origin cites.
    let instructions = function.insns.len();
    let mut cited = vec![0u32; instructions + 1];
    for value in &function.values {
        for &instruction in function.origins.members(value.origin) {
            if let Some(slot) = cited.get_mut(instruction as usize + 1) {
                *slot += 1;
            }
        }
    }
    for index in 0..instructions {
        cited[index + 1] += cited[index];
    }
    let mut citing = vec![0u32; cited[instructions] as usize];
    let mut next = cited.clone();
    for (id, value) in function.values.iter().enumerate() {
        for &instruction in function.origins.members(value.origin) {
            if let Some(slot) = next.get_mut(instruction as usize) {
                citing[*slot as usize] = id as u32;
                *slot += 1;
            }
        }
    }
    let mut carried_reads = vec![0u32; count];
    for &(_, _, value) in &candidates {
        carried_reads[value as usize] += 1;
    }
    // Keep the candidates nothing but such calls read, and mark what their
    // own expressions are made of: the value and what it reads,
    // transitively. A step of one expression may be shared with another
    // call's, as two calls through one table slot share the slot address.
    // From semantic row 75 (`through_loads`) the memory state a load reads
    // is not a step of the expression: the load is printed as its address,
    // read where the call is. Following it walks every store and call
    // before the load, so that the size of the history of the object, not
    // of the expression, decided whether the register is shown, and a
    // dispatch then printed no target at all (shell32 0x180236a94 and
    // 0x1802785e4: a release through the vtable after the object was set
    // up and used). Earlier rows keep that walk and their saved bytes.
    let mut in_tree = vec![false; count];
    let mut tree: Vec<ValueId> = Vec::new();
    candidates.retain(|&(_, _, value)| {
        if readers_of(value).len() != carried_reads[value as usize] as usize {
            return false;
        }
        tree.clear();
        tree.push(value);
        let mut at = 0;
        while at < tree.len() && tree.len() <= MAX_CARRIED_TREE {
            let id = tree[at];
            at += 1;
            let mut step = |operand: ValueId| {
                if (operand as usize) < count && !tree.contains(&operand) {
                    tree.push(operand);
                }
            };
            match &function.value(id).op {
                Op::Load { addr, .. } if through_loads => step(*addr),
                op => op.for_each_operand(step),
            }
        }
        if tree.len() > MAX_CARRIED_TREE {
            return false;
        }
        for &id in &tree {
            in_tree[id as usize] = true;
        }
        true
    });
    let mut work = 0usize;
    for (position, var, value) in candidates {
        let is_constant = matches!(function.value(value).op, Op::Const(_));
        let mut alone = true;
        'instructions: for &instruction in function.origins.members(function.value(value).origin) {
            let Some((&start, &end)) = cited
                .get(instruction as usize)
                .zip(cited.get(instruction as usize + 1))
            else {
                continue;
            };
            for &other in &citing[start as usize..end as usize] {
                // A constant is one value wherever it is written; that
                // something else reads it says nothing about an
                // expression it is a step of.
                if other == value
                    || (!is_constant && matches!(function.value(other).op, Op::Const(_)))
                {
                    continue;
                }
                let read = readers_of(other);
                work += 1 + read.len();
                if work > MAX_CARRIED_WORK {
                    // The remaining calls show no carried register.
                    return;
                }
                if read
                    .iter()
                    .any(|&reader| reader == TERMINATOR || !in_tree[reader as usize])
                {
                    alone = false;
                    break 'instructions;
                }
            }
        }
        let call = &table.calls[position as usize];
        let ignored = call
            .target
            .zip(call.convention)
            .is_some_and(|(address, convention)| callees.ignores_rax(address, convention));
        if alone && !ignored {
            table.calls[position as usize].carried = Some(RecoveredArg {
                place: ArgPlace::Register(var),
                float: None,
                value,
                confidence: Confidence::Low,
            });
        }
    }
}

#[cfg(test)]
#[path = "calls_tests.rs"]
mod tests;

#[cfg(test)]
mod objc_arc_tests {
    use super::*;
    use crate::decompile::ssa_build::tests::{
        absolute, bounded_opaque, constant, instruction, read, store, straight_line, write,
    };
    use crate::decompile::{pipeline, profile, ssa_build};
    use crate::ir::LiftStatus;

    struct ArcImports;

    impl CalleeSource for ArcImports {
        fn name(&self, address: u64) -> Option<String> {
            let raw = match address {
                0x9000 => "objc_retain_x2",
                0x9004 => "objc_release_x22",
                0x9010 => "objc_release",
                0x9020 => "malloc",
                _ => return None,
            };
            Some(raw.to_owned())
        }

        fn returns_void(&self, callee: &Callee<'_>) -> bool {
            matches!(callee, Callee::Address(0x9010))
        }

        fn prototype(&self, callee: &Callee<'_>) -> Option<Prototype> {
            match callee {
                Callee::Address(0x9010) => Some(Prototype {
                    parameters: 1,
                    variadic: false,
                    row: u32::MAX - 1,
                }),
                Callee::Address(0x9020) => Some(Prototype {
                    parameters: 1,
                    variadic: false,
                    row: 1,
                }),
                _ => None,
            }
        }

        fn objc_arc_register(&self, address: u64) -> Option<ObjcArcRegister> {
            match address {
                0x9000 => ObjcArcRegister::from_symbol("_objc_retain_x2"),
                0x9004 => ObjcArcRegister::from_symbol("_objc_release_x22"),
                _ => None,
            }
        }
    }

    #[test]
    fn objc_arc_direct_calls_use_the_exact_operand_and_keep_unknown_clobbers() {
        let call = |address| Effect::AbiCall {
            target: ControlTarget::Direct { address },
            convention: CallConvention::Aapcs64,
            link_address: Some(0x1008),
            go_evidence: None,
        };
        let program = straight_line(
            [
                write("x0", constant(11)),
                write("x2", constant(22)),
                call(0x9000),
                store(absolute(0x5000), read("x0")),
                bounded_opaque(&["x22"], false, false),
                call(0x9004),
                store(absolute(0x5008), read("x0")),
                store(absolute(0x5010), read("x1")),
                Effect::RegisterReturn {
                    target: read("x30"),
                },
            ]
            .into_iter()
            .enumerate()
            .map(|(i, effect)| {
                let status = if matches!(effect, Effect::AbiCall { .. }) {
                    LiftStatus::Partial
                } else {
                    LiftStatus::Exact
                };
                instruction(0x1000 + 4 * i as u64, status, vec![effect])
            })
            .collect(),
        );
        let side = GraphSideInfo {
            format: "macho".to_owned(),
            architecture: "aarch64".to_owned(),
            ..GraphSideInfo::default()
        };
        let options = ssa_build::BuildOptions {
            call_results: true,
            ..Default::default()
        };
        let output = pipeline::native(
            program,
            Some(side),
            profile::profile(54).unwrap(),
            &options,
            &ArcImports,
        );
        let hir = output.ssa.hir().expect("valid HIR");
        let calls = &output.emitted.as_ref().unwrap().calls.calls;
        let [retain, release] = calls.as_slice() else {
            panic!("expected two calls, got {calls:?}")
        };
        for (actual, expected) in [(retain, "x2"), (release, "x22")] {
            let [arg] = actual.args.as_slice() else {
                panic!("{actual:?}")
            };
            let ArgPlace::Register(var) = arg.place else {
                panic!("{arg:?}")
            };
            assert_eq!(hir.var_name(var), expected);
            assert_eq!(actual.arity, Source::Summary);
        }
        assert!(
            matches!(hir.value(retain.args[0].value).op, Op::Const(constant) if constant.get() == 22)
        );
        assert!(matches!(hir.value(release.args[0].value).op,
            Op::Unknown { var, .. } if hir.var_name(var) == "x22"));
        assert!(retain.result.is_some() && release.result.is_none());
        for root in ["x0", "x1"] {
            assert!(hir.values.iter().any(|value| matches!(value.op,
                Op::Unknown { var, cause }
                if cause == release.instruction && hir.var_name(var) == root)));
        }
    }

    #[test]
    fn objc_arc_symbols_require_an_exact_exported_register() {
        for name in [
            "objc_retain_x2",
            "_objc_retain_x02",
            "_objc_release_x28.extra",
            "_objc_retain_x16",
            "_objc_retain_x18",
            "_objc_release_x29",
        ] {
            assert_eq!(ObjcArcRegister::from_symbol(name), None, "{name}");
        }
        assert_eq!(
            ObjcArcRegister::from_symbol("_objc_release_x22"),
            Some(ObjcArcRegister {
                index: 22,
                retain: false
            })
        );
    }

    #[test]
    fn documented_void_release_never_becomes_a_returned_object() {
        let program = straight_line(
            [
                write("x0", constant(11)),
                Effect::AbiCall {
                    target: ControlTarget::Direct { address: 0x9010 },
                    convention: CallConvention::Aapcs64,
                    link_address: Some(0x1008),
                    go_evidence: None,
                },
                store(absolute(0x5000), read("x0")),
                Effect::RegisterReturn {
                    target: read("x30"),
                },
            ]
            .into_iter()
            .enumerate()
            .map(|(i, effect)| {
                let status = if matches!(effect, Effect::AbiCall { .. }) {
                    LiftStatus::Partial
                } else {
                    LiftStatus::Exact
                };
                instruction(0x1000 + 4 * i as u64, status, vec![effect])
            })
            .collect(),
        );
        let side = GraphSideInfo {
            format: "macho".to_owned(),
            architecture: "aarch64".to_owned(),
            ..GraphSideInfo::default()
        };
        let historical = pipeline::native(
            program.clone(),
            Some(side.clone()),
            profile::profile(54).unwrap(),
            &ssa_build::BuildOptions {
                call_results: true,
                ..Default::default()
            },
            &ArcImports,
        );
        let historical_call = &historical.emitted.as_ref().unwrap().calls.calls[0];
        assert!(historical_call.result.is_some());
        assert_eq!(historical_call.arity, Source::Heuristic);
        assert_eq!(historical_call.signature_evidence, None);
        assert_eq!(
            historical
                .decompilation
                .confidence
                .as_ref()
                .unwrap()
                .documented_arc_signature_calls,
            0
        );
        assert!(
            serde_json::to_value(historical.decompilation.confidence.as_ref().unwrap())
                .unwrap()
                .get("documented_arc_signature_calls")
                .is_none()
        );
        let output = pipeline::native(
            program,
            Some(side),
            profile::with_objc_arc_contracts(profile::profile(54).unwrap()),
            &ssa_build::BuildOptions {
                call_results: true,
                ..Default::default()
            },
            &ArcImports,
        );
        let hir = output.ssa.hir().expect("valid HIR");
        let release = &output.emitted.as_ref().unwrap().calls.calls[0];
        assert_eq!(release.name.as_deref(), Some("objc_release"));
        assert_eq!(release.result, None);
        assert_eq!(release.arity, Source::Prototype);
        assert_eq!(
            release.signature_evidence,
            Some(SignatureEvidence::ObjcArcRuntimeContract)
        );
        let confidence = output.decompilation.confidence.as_ref().unwrap();
        assert_eq!(confidence.documented_arc_signature_calls, 1);
        assert_eq!(confidence.abi_assumed_calls, 1);
        assert_eq!(
            serde_json::to_value(confidence).unwrap()["documented_arc_signature_calls"],
            1
        );
        let text = output
            .decompilation
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(hir.values.iter().any(|value| matches!(value.op,
            Op::Unknown { var, cause } if cause == release.instruction && hir.var_name(var) == "x0")), "{text}");
        assert!(text.contains("objc_release("), "{text}");
        assert!(!text.contains("= objc_release("), "{text}");
    }

    #[test]
    fn archived_profile_keeps_preexisting_library_prototype() {
        let program = straight_line(vec![
            instruction(0x1000, LiftStatus::Exact, vec![write("x0", constant(24))]),
            instruction(
                0x1004,
                LiftStatus::Partial,
                vec![Effect::AbiCall {
                    target: ControlTarget::Direct { address: 0x9020 },
                    convention: CallConvention::Aapcs64,
                    link_address: Some(0x1008),
                    go_evidence: None,
                }],
            ),
            instruction(
                0x1008,
                LiftStatus::Exact,
                vec![Effect::RegisterReturn {
                    target: read("x30"),
                }],
            ),
        ]);
        let output = pipeline::native(
            program,
            Some(GraphSideInfo {
                format: "macho".to_owned(),
                architecture: "aarch64".to_owned(),
                ..GraphSideInfo::default()
            }),
            profile::profile(54).unwrap(),
            &ssa_build::BuildOptions {
                call_results: true,
                ..Default::default()
            },
            &ArcImports,
        );
        assert_eq!(
            output.emitted.as_ref().unwrap().calls.calls[0].arity,
            Source::Prototype
        );
    }

    #[test]
    fn darwin_errno_declaration_removes_spurious_argument_without_claiming_effects() {
        struct DarwinErrno;
        impl CalleeSource for DarwinErrno {
            fn name(&self, address: u64) -> Option<String> {
                (address == 0x9030).then(|| "__error".to_owned())
            }

            fn prototype(&self, callee: &Callee<'_>) -> Option<Prototype> {
                matches!(callee, Callee::Address(0x9030)).then_some(Prototype {
                    parameters: 0,
                    variadic: false,
                    row: u32::MAX - 2,
                })
            }
        }
        let program = straight_line(vec![
            instruction(0x1000, LiftStatus::Exact, vec![write("x0", constant(24))]),
            instruction(
                0x1004,
                LiftStatus::Partial,
                vec![Effect::AbiCall {
                    target: ControlTarget::Direct { address: 0x9030 },
                    convention: CallConvention::Aapcs64,
                    link_address: Some(0x1008),
                    go_evidence: None,
                }],
            ),
            instruction(
                0x1008,
                LiftStatus::Exact,
                vec![Effect::RegisterReturn {
                    target: read("x30"),
                }],
            ),
        ]);
        let run = |profile| {
            pipeline::native(
                program.clone(),
                Some(GraphSideInfo {
                    format: "macho".to_owned(),
                    architecture: "aarch64".to_owned(),
                    ..GraphSideInfo::default()
                }),
                profile,
                &ssa_build::BuildOptions {
                    call_results: true,
                    ..Default::default()
                },
                &DarwinErrno,
            )
        };
        let archived = run(profile::profile(54).unwrap());
        let old_call = &archived.emitted.as_ref().unwrap().calls.calls[0];
        assert_eq!(old_call.arity, Source::Heuristic);
        assert_eq!(old_call.signature_evidence, None);

        let current = run(profile::with_objc_arc_contracts(
            profile::profile(54).unwrap(),
        ));
        let call = &current.emitted.as_ref().unwrap().calls.calls[0];
        assert_eq!(call.arity, Source::Prototype);
        assert!(call.args.is_empty());
        assert_eq!(
            call.signature_evidence,
            Some(SignatureEvidence::DarwinRuntimeDeclaration)
        );
        assert_eq!(
            current
                .decompilation
                .confidence
                .as_ref()
                .unwrap()
                .abi_assumed_calls,
            1
        );
        let text = current
            .decompilation
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("__error()"), "{text}");
    }
}
