//! Text of the C-like emitter: the statement tree printed as bounded
//! pseudocode lines whose tokens carry provenance.
//!
//! The dialect is C with fixed-width semantics stated in the text itself.
//! Every value has a width of N bits and the type `uintN_t` (`bool` for one
//! bit). An infix operator is printed only where C's own rules give the
//! exact result at that width: at 32 and 64 bits directly, at 8 and 16
//! bits under a cast of the result, and for shifts only by a constant
//! smaller than the width. Signed comparison and sign extension go through
//! explicit `intN_t` casts. Everything else is a named intrinsic beginning
//! with two underscores, whose name carries the operation and the width.
//! A register name is that register's value at function entry and never
//! changes; `vN` is a variable of this function.
//!
//! Each token cites the instructions it was derived from. An instruction
//! that no token cites is reported with the reason, so the caller can
//! record what became of every instruction.

use std::fmt::Write as _;

#[path = "emit_text_inferred.rs"]
mod inferred;

#[path = "emit_text_casts.rs"]
mod casts;

#[path = "emit_text_float.rs"]
mod float;

#[path = "emit_text_lanes.rs"]
mod lanes;

#[path = "emit_text_vector.rs"]
mod vector;

pub(crate) use float::signed_conversion;
use serde::Serialize;

use crate::ir::{
    BinaryOp, Effect, FunctionIr, LiftStatus, Location, RegisterSlice, Value as IrValue,
    X86BitCountOp,
};
use crate::jump_table::JumpTableEvidence;
use crate::ssa::Variable;

use super::calls::{
    ArgPlace, CallTable, CalleeKind, FloatLane, RecoveredCall, Source, argument_registers,
};
use super::condense;
use super::confidence::Confidence;
use super::emit::{self, Cond, EmitError, Kind, Node, Stmt, SwitchCase, Tree, TreeStats, VarIx};
use super::hir::{
    BlockId, BlockKind, Class, CondCode, Elimination, Fate, Function, IntrinsicDef, IssueKind, Op,
    Pred, RetLoc, Target, Terminator, ValueId, VarId, X86Cc,
};
use super::inline_copy::Overlap;
use super::joined_tests::{Arms, Joined, Test};
use super::limits::Budget;
use super::listing::{function_issue_reason, issue_reason};
use super::origin::{AssumptionId, Basis, EMPTY_ORIGIN, InsnIx, OriginId};
use super::private_stores::FrameStore;
use super::profile::SemanticProfile;
use super::rides::Riders;
use super::ssa_build::integer_return_register;
use super::summary::{FunctionSummary, ParamPlace, Returns};
use super::switch;
use super::tokens::{EntityRef, Token, TokenKind};
use super::{
    CallSiteEvidence, Coverage, Decompilation, DecompilationStatus, MAX_LINES, MAX_TEXT_BYTES,
    SourceLine, SourceSpan,
};

/// The lane width of a scalar floating-point operation, its sign changes
/// and choices included (`float::lane_bits`).
pub(super) fn lane_operation(function: &Function, id: ValueId) -> Option<u16> {
    float::lane_bits(function, id)
}

/// How the `// assumes:` line's clause about a low lane shown alone
/// begins.
const LOW_LANE_CLAUSE: &str = "XMM0's result read as its low ";
const TOP: u8 = 0;
const TERNARY: u8 = 2;
/// Least precedence of an operand of `&&` or `||`: anything that binds
/// tighter than the conditional operator.
const LOGICAL: u8 = 3;
const OR: u8 = 4;
const XOR: u8 = 5;
const AND: u8 = 6;
const EQUAL: u8 = 7;
const RELATION: u8 = 8;
const SHIFT: u8 = 9;
const ADD: u8 = 10;
const MULTIPLY: u8 = 11;
const UNARY: u8 = 12;
const PRIMARY: u8 = 13;
/// The precedence of an assignment in [`text_precedence`]: below
/// everything an operand may be.
const ASSIGNMENT: u8 = 1;

/// The precedence the printed expression `text` binds with: that of its
/// loosest operator outside brackets, comments and literals (the printer
/// writes every binary operator with a space on each side), or `UNARY` for
/// a prefix operator or cast, or `PRIMARY`.
fn text_precedence(text: &str) -> u8 {
    const OPERATORS: [(&str, u8); 23] = [
        (" <<= ", ASSIGNMENT),
        (" >>= ", ASSIGNMENT),
        (" += ", ASSIGNMENT),
        (" -= ", ASSIGNMENT),
        (" |= ", ASSIGNMENT),
        (" &= ", ASSIGNMENT),
        (" = ", ASSIGNMENT),
        (" ? ", TERNARY),
        (" || ", LOGICAL),
        (" && ", LOGICAL),
        (" | ", OR),
        (" ^ ", XOR),
        (" & ", AND),
        (" == ", EQUAL),
        (" != ", EQUAL),
        (" <= ", RELATION),
        (" >= ", RELATION),
        (" << ", SHIFT),
        (" >> ", SHIFT),
        (" < ", RELATION),
        (" > ", RELATION),
        (" + ", ADD),
        (" - ", ADD),
    ];
    const PRODUCTS: [&str; 3] = [" * ", " / ", " % "];
    let bytes = text.as_bytes();
    let mut loosest = PRIMARY;
    let mut depth = 0_i32;
    let mut first: Option<usize> = None;
    let mut index = 0;
    while index < bytes.len() {
        let Some(rest) = text.get(index..) else {
            index += 1;
            continue;
        };
        if rest.starts_with("/*") {
            index += rest.find("*/").map_or(rest.len(), |end| end + 2);
            continue;
        }
        let byte = bytes[index];
        if first.is_none() && byte != b' ' {
            first = Some(index);
        }
        match byte {
            b'"' | b'\'' => {
                // A literal: up to its closing quote, past escapes.
                index += 1;
                while index < bytes.len() && bytes[index] != byte {
                    index += if bytes[index] == b'\\' { 2 } else { 1 };
                }
                index += 1;
                continue;
            }
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b' ' if depth == 0 => {
                if let Some(&(_, precedence)) = OPERATORS
                    .iter()
                    .find(|(operator, _)| rest.starts_with(operator))
                {
                    loosest = loosest.min(precedence);
                } else if PRODUCTS.iter().any(|operator| rest.starts_with(operator)) {
                    loosest = loosest.min(MULTIPLY);
                }
            }
            _ => {}
        }
        index += 1;
    }
    if loosest < PRIMARY {
        return loosest;
    }
    let Some(first) = first else {
        return PRIMARY;
    };
    match bytes[first] {
        b'-' | b'+' | b'!' | b'~' | b'*' | b'&' => UNARY,
        // A cast: a bracketed type followed by its operand.
        b'(' => {
            let mut depth = 0_i32;
            for (offset, &byte) in bytes[first..].iter().enumerate() {
                match byte {
                    b'(' => depth += 1,
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            let inside = &text[first + 1..first + offset];
                            let after = text[first + offset + 1..].trim_start();
                            // A type: names and stars only (`uint64_t *`).
                            let cast = !inside.is_empty()
                                && inside.bytes().all(|byte| {
                                    byte.is_ascii_alphanumeric()
                                        || matches!(byte, b'_' | b' ' | b'*')
                                })
                                && inside
                                    .bytes()
                                    .next()
                                    .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_');
                            return if cast && !after.is_empty() {
                                UNARY
                            } else {
                                PRIMARY
                            };
                        }
                    }
                    _ => {}
                }
            }
            PRIMARY
        }
        _ => PRIMARY,
    }
}

/// Put `line`'s text from byte `start` in parentheses, moving the tokens
/// and recorded pieces from `tokens` and `pieces` on that start with it.
fn parenthesize(line: &mut Line, start: usize, tokens: usize, pieces: usize) {
    line.text.insert(start, '(');
    line.text.push(')');
    let start = start as u32;
    for token in &mut line.tokens[tokens..] {
        if token.start >= start {
            token.start += 1;
        }
    }
    for piece in &mut line.pieces[pieces..] {
        match piece {
            Piece::Atom {
                start: from, end, ..
            }
            | Piece::Sel {
                start: from, end, ..
            } => {
                if *from >= start {
                    *from += 1;
                }
                if *end >= start {
                    *end += 1;
                }
            }
            Piece::ForInit { end, .. } if *end >= start => *end += 1,
            _ => {}
        }
    }
}

/// Longest intrinsic name printed.
const MAX_LABEL_BYTES: usize = 72;
/// Registers listed after a `__continue_in_body` or `__continue_in`
/// (`Printer::handed_over`).
const MAX_HANDED_OVER: usize = 16;

/// Stores one chained assignment holds (`store_chain`): a longer run is
/// printed over several lines, and the search for a run stays linear.
const MAX_CHAINED_STORES: usize = 8;

/// Printings with improved declarations before the text gives up lanes: a
/// place that became `float` can make a variable it feeds one as well.
const MAX_RETYPED: usize = 4;

/// The width of the number `id` is, where an SSE operation gives it: a
/// lane or one taken out of a register.
pub(super) fn lane_given(function: &Function, id: ValueId) -> Option<u16> {
    float::lane_bits(function, id).or_else(|| float::taken_lane(function, id))
}

/// The width of the numbers the SSE operation `id` takes: of a scalar
/// operation, a compare or a sign change of what is one.
pub(super) fn lane_taken(function: &Function, id: ValueId) -> Option<u16> {
    use crate::ir::X86FloatOp;
    let Some((op, bits, _)) = float::x86_float_op(function, id) else {
        return float::lane_bits(function, id);
    };
    match op {
        X86FloatOp::FromSigned => None,
        X86FloatOp::Widen => Some(32),
        X86FloatOp::Narrow => Some(64),
        _ if op.is_packed() || op.is_x87() => None,
        _ => Some(bits),
    }
}

/// The `// assumes:` clause of a function whose indexed stores from an
/// address below the saves could reach the return address only by rising
/// above them (`emit::Tree::bounded_stores`).
pub(crate) const BOUNDED_STORES: &str =
    "indexed stores from an address below the saves stay below them";

/// The assumption that a store whose place in the frame is not known stays
/// within the object its address starts in (`emit::Tree::stores_within_objects`).
pub(crate) const STORES_WITHIN_OBJECTS: &str =
    "stores through a frame address stay within the object it starts in";

/// The assumption that a store through an address no frame address is found
/// in, but parts of one may be, stays within the object it points into
/// (`emit::Tree::stores_not_found`).
pub(crate) const STORES_NOT_FOUND: &str =
    "stores through an address no frame address is found in stay within the object it points into";

/// The assumption that a call reaches only the objects it is handed: it
/// keeps the saves of a frame address handed to it, and gives back only
/// what it is handed.
pub(crate) const CALLS_REACH_HANDED: &str =
    "assuming each call reaches only the objects it is handed";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EmitStats {
    pub tree: TreeStats,
    /// Unknown values some printed expression reads.
    pub live_unknowns: u32,
    pub calls: u32,
    /// Calls printed under an import or symbol name.
    pub named_calls: u32,
    pub calls_with_arguments: u32,
    pub low_confidence_arguments: u32,
    pub tokens: u32,
    /// Calls printed as ending their path only because a declared function
    /// starts after them (`Function::assumed_noreturn`).
    pub assumed_noreturn: u32,
    /// Assignments printed inside a test (`rides`).
    pub rides: u32,
    /// Registers an exit into other code of the function hands over that
    /// the text has no expression for (`Printer::handed_over`).
    pub unexpressed_handovers: u32,
    /// Preserved registers a return leaves changed that the text has no
    /// expression for (`Printer::changed_preserved`).
    pub unexpressed_preserved: u32,
}

#[derive(Debug, Clone)]
pub struct Emitted {
    pub decompilation: Decompilation,
    pub tree: Tree,
    /// The number the text gives each variable of the tree (`v<n>`), or 0
    /// for one it does not print.
    pub var_numbers: Vec<u32>,
    /// The register parameters the header shows: variable, name, type.
    pub params_shown: Vec<(VarId, String, String)>,
    /// The type the text declares each variable of the tree with.
    pub var_types: Vec<Option<String>>,
    /// Instructions no token cites, with what became of each.
    pub elided: Vec<(InsnIx, Elimination)>,
    /// Atomic instructions the text prints no operation for
    /// (`x86_atomic::unshown`).
    pub unshown_atomics: Vec<InsnIx>,
    pub stats: EmitStats,
}

struct Line {
    text: String,
    tokens: Vec<Token>,
    call_sites: Vec<CallSiteEvidence>,
    /// What the line's one store is, when only the compiler reads it back.
    frame_store: Option<FrameStore>,
    /// The origins of the accesses of memory it prints ([`Printer::dereference`]).
    accesses: Vec<OriginId>,
    /// What the line runs, kept only when the printer records.
    pieces: Vec<Piece>,
}

/// A part of the `// assumes:` line, with what it rests on when it is
/// about frame names.
type AssumedPart = (String, Option<FrameAssumption>);

/// The clause of the `// assumes:` line that says the direction flag is
/// read as clear at entry (`Function::direction_assumed`).
pub(crate) const DIRECTION_CLEAR: &str = "df is clear at entry, as the convention requires";

/// The clause of the `// assumes:` line of a text that prints what a load
/// of read-only image data reads as a literal (`Function::read_only`,
/// `Tree::constant_loads`).
pub(crate) const READ_ONLY_DATA: &str = "read-only image data is not modified at run time";

/// The names of the stack pointer, which a text reads for addresses in the
/// frame of the function it shows (`settle_assumptions`).
const STACK_POINTERS: [&str; 3] = ["rsp", "esp", "sp"];

/// What a frame part of the `// assumes:` line rests on being printed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FrameAssumption {
    /// Some frame slot or object is printed by name.
    Slots,
    /// Some frame object sized by the layout is printed by name.
    Sized,
}

/// One thing a printed line runs, recorded for the mechanised check of the
/// printed text (`structure_check`). The check parses the text's control
/// structure itself; the pieces only say what each statement, condition
/// and exit on a line stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    /// A statement of the tree. One that prints nothing (a memory join or
    /// a hidden register save) is a `prefix`: it runs where control
    /// reaches the line, before what the line itself does.
    Stmt { stmt: Stmt, prefix: bool },
    /// A statement that prints nothing and runs before each test of the
    /// `while` on this line: the memory joins of the loop's header.
    Head { stmt: Stmt },
    /// One condition of the line, printed as bytes `start .. end`. For a
    /// negated condition, `plain` is the text of the condition itself, so
    /// that the negation can be checked on the text. `integer` says the
    /// condition is an integer comparison, whose negation C's inverse
    /// relational operator states exactly (for floating point only `==`
    /// and `!=` do: both orderings are false on a NaN).
    Atom {
        cond: Cond,
        start: u32,
        end: u32,
        plain: Option<String>,
        integer: bool,
    },
    /// The selector of a `switch`, printed as bytes `start .. end`.
    Sel {
        value: ValueId,
        start: u32,
        end: u32,
    },
    /// The block's own terminator: a return, tail call or other exit.
    Exit { block: BlockId },
    /// The first statement of a `for` line, printed as bytes `.. end`: it
    /// runs once, before the first test.
    ForInit { stmt: Stmt, end: u32 },
    /// The last statement of a `for` line: it runs after the body, before
    /// each test but the first.
    ForStep { stmt: Stmt },
}

/// The printed lines of a function with what each runs.
#[derive(Debug, Clone)]
pub struct Recorded {
    pub lines: Vec<SourceLine>,
    pub runs: Vec<Vec<Piece>>,
    /// Hidden register saves the printer could attach to no line: the
    /// check cannot place the stores they make.
    pub orphans: usize,
    /// Memory joins attached to no line. They are the evaluator's
    /// bookkeeping, not C: a run that needs one cannot be checked.
    pub orphan_joins: usize,
}

/// What a return prints in place of the returned variable, when the
/// statement just before it only puts the returned value there.
#[derive(Debug, Clone, Copy)]
enum Returned {
    /// The source of a copy into the variable, as an operand.
    Operand(VarIx, ValueId),
    /// The value an assignment to the variable computes, as its operation.
    Operation(VarIx, ValueId),
}

impl Returned {
    fn var(self) -> VarIx {
        match self {
            Self::Operand(var, _) | Self::Operation(var, _) => var,
        }
    }
}

impl Line {
    fn new(indent: usize) -> Self {
        Self {
            text: " ".repeat(indent * 4),
            tokens: Vec::new(),
            call_sites: Vec::new(),
            frame_store: None,
            accesses: Vec::new(),
            pieces: Vec::new(),
        }
    }

    fn add_call_site(&mut self, site: CallSiteEvidence) {
        if !self
            .call_sites
            .iter()
            .any(|known| known.source.address == site.source.address)
        {
            self.call_sites.push(site);
        }
    }
}

thread_local! {
    static FORCED_CALL_SITES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run `f` with every line recording the calls it prints, whatever the
/// profile: the protected regions of a function's exception tables are
/// marked by its calls (`try_regions`). The caller removes them again when
/// the profile does not store them; they do not count toward the output
/// limit.
pub(crate) fn with_call_sites<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            FORCED_CALL_SITES.set(self.0);
        }
    }
    let _restore = Restore(FORCED_CALL_SITES.replace(true));
    f()
}

fn call_site_bytes(sites: &[CallSiteEvidence]) -> usize {
    sites.iter().map(CallSiteEvidence::encoded_size_hint).sum()
}

/// The explicit operand of an x86 DIV, IDIV or one-operand MUL, IMUL and
/// its width, when the effect's register reads do not say it by themselves:
/// a memory operand (whose address registers the effect also reads) or a
/// high byte register (bits 15:8 of the register it reads).
fn x86_wide_operand(effect: &Effect) -> Option<(&IrValue, u16)> {
    let (operand, bits) = match effect {
        Effect::X86Divide { divisor, bits, .. } => (divisor, *bits),
        Effect::X86WideMultiply {
            multiplier, bits, ..
        } => (multiplier, *bits),
        _ => return None,
    };
    let IrValue::Read { location } = operand else {
        return None;
    };
    match location.as_ref() {
        Location::Memory { .. } => Some((operand, bits)),
        Location::Register { slice } if slice.low_bit == 8 && slice.bits == 8 => {
            Some((operand, bits))
        }
        // `mul dx`, `mul rax`: the operand is a register the instruction
        // also reads or writes by itself.
        Location::Register { slice }
            if slice.low_bit == 0
                && (slice.root.as_str() == "rax"
                    || (bits != 8 && slice.root.as_str() == "rdx")) =>
        {
            Some((operand, bits))
        }
        Location::Register { .. } => None,
    }
}

fn type_name(bits: u16) -> String {
    match bits {
        1 => "bool".to_owned(),
        bits => format!("uint{bits}_t"),
    }
}

fn is_standard(bits: u16) -> bool {
    matches!(bits, 8 | 16 | 32 | 64)
}

fn mask(bits: u16) -> u128 {
    if bits >= 128 {
        u128::MAX
    } else {
        (1u128 << bits) - 1
    }
}

/// A printable ASCII constant as the C character literal of the same
/// value (`'a'`, `'\''`, `'\\'`).
fn char_literal(constant: u128) -> Option<String> {
    let byte = u8::try_from(constant)
        .ok()
        .filter(|byte| (0x20..=0x7e).contains(byte))?;
    Some(match byte {
        b'\'' => "'\\''".to_owned(),
        b'\\' => "'\\\\'".to_owned(),
        _ => format!("'{}'", byte as char),
    })
}

/// Values followed back to show the direction flag clear before a string
/// instruction.
const MAX_DF_SOURCES: usize = 64;

/// Whether the direction flag a string instruction reads is clear on every
/// path: set to 0 in the function, as the function received it or as a
/// call left it (both x86-64 conventions clear it on entry and on return).
/// A routine entered from code before it (a part of another function, a
/// landing pad's routine, an exception continuation;
/// `Function::entry_registers_declared`) has no such entry: the flag it
/// receives is whatever that code left.
pub(super) fn direction_clear(function: &Function, df: ValueId) -> bool {
    let mut work = vec![df];
    let mut seen = std::collections::HashSet::new();
    while let Some(value) = work.pop() {
        if !seen.insert(value) || seen.len() > MAX_DF_SOURCES {
            return false;
        }
        match &function.value(value).op {
            Op::Const(constant) if constant.get() & 1 == 0 => {}
            Op::LiveIn(var)
                if function.var_name(*var) == "df" && !function.entry_registers_declared => {}
            Op::CallResult {
                loc: RetLoc::Live(var),
                ..
            } if function.var_name(*var) == "df" => {}
            Op::Phi { inputs, .. } => work.extend(inputs.iter().map(|&(_, input)| input)),
            _ => return false,
        }
    }
    true
}

/// The flag results of the `repz cmps` instructions that print as
/// `memcmp(rsi, rdi, n)`, with their instruction: a constant count above
/// zero, the direction flag clear, no other result printed, and every reader
/// a condition that the sign of `memcmp` decides (`e`, `ne`, `a`, `ae`,
/// `b`, `be`: the bytes compare as unsigned, the first that differs
/// decides, and all equal sets ZF). Elements wider than a byte compare as
/// little-endian integers, so for them only `e` and `ne` (all elements
/// equal, which is all bytes equal) are `memcmp`'s. A count of zero would
/// leave the flags as they were.
fn memcmp_compares(
    function: &Function,
    printed: impl Fn(ValueId) -> bool,
) -> std::collections::HashMap<ValueId, ValueId> {
    use crate::ir::{X86Repeat, X86StringOp};
    use std::collections::HashMap;
    let compares = function.intrinsics.iter().any(|definition| {
        matches!(definition, IntrinsicDef::Effect { effect, .. }
            if matches!(effect.as_ref(), Effect::X86String { op: X86StringOp::Compare, .. }))
    });
    if !compares {
        return HashMap::new();
    }
    let mut results: HashMap<ValueId, Vec<ValueId>> = HashMap::new();
    let mut readers: HashMap<ValueId, Vec<ValueId>> = HashMap::new();
    for (index, value) in function.values.iter().enumerate() {
        if let Op::Result { of, .. } = value.op {
            results.entry(of).or_default().push(index as ValueId);
        }
        value.op.for_each_operand(|operand| {
            readers.entry(operand).or_default().push(index as ValueId);
        });
    }
    let mut found = HashMap::new();
    for (&of, bound) in &results {
        let Op::Intrinsic { name, args } = &function.value(of).op else {
            continue;
        };
        let Some(IntrinsicDef::Effect {
            effect,
            reads,
            writes,
            ..
        }) = function.intrinsics.get(*name as usize)
        else {
            continue;
        };
        let Effect::X86String {
            op: X86StringOp::Compare,
            element_bits,
            repeat: X86Repeat::WhileEqual,
        } = effect.as_ref()
        else {
            continue;
        };
        // Wider elements compare as unsigned integers, not as their bytes
        // in memory order: only equality is `memcmp`'s.
        let ordered = *element_bits == 8;
        let read_of = |name: &str| {
            reads
                .iter()
                .zip(args.iter())
                .find_map(|(&var, &arg)| (function.var_name(var) == name).then_some(arg))
        };
        let count = read_of("rcx").and_then(|count| {
            let count = super::address_constants::number(function, count)?;
            Some(count & u128::from(u64::MAX))
        });
        if !count.is_some_and(|count| count > 0)
            || !read_of("df").is_some_and(|df| direction_clear(function, df))
            || read_of("rsi").is_none()
            || read_of("rdi").is_none()
        {
            continue;
        }
        let mut flags = None;
        let mut other = false;
        for &result in bound {
            let value = function.value(result);
            let Op::Result { index, .. } = value.op else {
                continue;
            };
            let register = writes
                .get(usize::from(index))
                .map(|&var| function.var_name(var));
            if register.as_deref() == Some("flags") {
                flags = Some(result);
            } else if printed(result) {
                other = true;
            }
        }
        let Some(flags) = flags else { continue };
        let decided = readers.get(&flags).is_some_and(|readers| {
            readers
                .iter()
                .all(|&reader| match function.value(reader).op {
                    Op::Cond {
                        cc: CondCode::X86(X86Cc::E | X86Cc::Ne),
                        ..
                    } => true,
                    Op::Cond {
                        cc: CondCode::X86(X86Cc::A | X86Cc::Ae | X86Cc::B | X86Cc::Be),
                        ..
                    } => ordered,
                    _ => false,
                })
        });
        if !other && decided {
            found.insert(flags, of);
        }
    }
    found
}

pub(super) fn literal(constant: u128) -> String {
    if constant < 10 {
        format!("{constant}")
    } else if constant <= u128::from(u64::MAX) {
        format!("0x{constant:x}")
    } else {
        format!(
            "__u128(0x{:x}, 0x{:x})",
            (constant >> 64) as u64,
            constant as u64
        )
    }
}

/// A C string literal holding the bytes of `text` (objc-swift track:
/// selector arguments). Printable ASCII other than `"`, `\` and `?` is kept;
/// every other byte (UTF-8 included) is a three-digit octal escape, which
/// cannot run into the next character the way a `\x` escape can.
pub(crate) fn c_string_literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for &byte in text.as_bytes() {
        match byte {
            b'"' | b'\\' | b'?' => {
                out.push('\\');
                out.push(byte as char);
            }
            0x20..=0x7e => out.push(byte as char),
            _ => out.push_str(&format!("\\{byte:03o}")),
        }
    }
    out.push('"');
    out
}

/// A constant of a signed comparison at `bits`, as the signed number it
/// stands for, in a spelling whose C type is signed and holds the value.
///
/// A hexadecimal literal that does not fit `int` is unsigned in C, and so
/// is its negation: `-0x80000000` is the unsigned 2147483648, which would
/// turn the comparison it stands in into a different one. The least value
/// of a width is therefore named, and a magnitude that only fits 32 bits
/// unsigned is negated as a 64-bit signed number.
pub(crate) fn signed_literal(constant: u128, bits: u16) -> String {
    let constant = constant & mask(bits);
    if constant >> (bits - 1) & 1 == 0 {
        return literal(constant);
    }
    let magnitude = (mask(bits) - constant + 1) & mask(bits);
    if magnitude == constant && bits >= 32 {
        format!("INT{bits}_MIN")
    } else if bits == 64 && (0x8000_0000..=0xffff_ffff).contains(&magnitude) {
        format!("-(int64_t){}", literal(magnitude))
    } else {
        format!("-{}", literal(magnitude))
    }
}

/// A short name for an operation from the scalar fields of its serialized
/// form: the variant, then each flag that is set, number and unit choice.
fn label<T: Serialize>(value: &T) -> String {
    let mut text = String::new();
    if let Ok(serde_json::Value::Object(map)) = serde_json::to_value(value) {
        if let Some(serde_json::Value::String(kind)) = map.get("kind") {
            text.push_str(kind);
        }
        let mut fields: Vec<(&String, &serde_json::Value)> =
            map.iter().filter(|(key, _)| *key != "kind").collect();
        fields.sort_by_key(|(key, _)| *key);
        for (key, field) in fields {
            match field {
                serde_json::Value::Bool(true) => {
                    let _ = write!(text, "_{key}");
                }
                serde_json::Value::Number(number) => {
                    let _ = write!(text, "_{key}{number}");
                }
                serde_json::Value::String(choice) => {
                    let _ = write!(text, "_{choice}");
                }
                _ => {}
            }
        }
    }
    let mut text: String = text
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .take(MAX_LABEL_BYTES)
        .collect();
    if text.is_empty() {
        text.push_str("operation");
    }
    text
}

fn snake(text: &str) -> String {
    let mut out = String::new();
    for (index, c) in text.chars().enumerate() {
        if !c.is_ascii_alphanumeric() {
            break;
        }
        if c.is_ascii_uppercase() && index > 0 {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

const ARM_CONDITIONS: [&str; 14] = [
    "eq", "ne", "hs", "lo", "mi", "pl", "vs", "vc", "hi", "ls", "ge", "lt", "gt", "le",
];

fn inverted(pred: Pred) -> Pred {
    match pred {
        Pred::Eq => Pred::Ne,
        Pred::Ne => Pred::Eq,
        Pred::Ult => Pred::Uge,
        Pred::Uge => Pred::Ult,
        Pred::Ule => Pred::Ugt,
        Pred::Ugt => Pred::Ule,
        Pred::Slt => Pred::Sge,
        Pred::Sge => Pred::Slt,
        Pred::Sle => Pred::Sgt,
        Pred::Sgt => Pred::Sle,
    }
}

struct Printer<'a> {
    ir: &'a FunctionIr,
    function: &'a Function,
    calls: &'a CallTable,
    summary: &'a FunctionSummary,
    tree: &'a Tree,
    /// Switches whose dispatch reloads the selector past stores to the
    /// function's own frame (`switch::Switch::frame_reload`).
    frame_reloads: usize,
    lines: Vec<SourceLine>,
    bytes: usize,
    limited: bool,
    /// Whether lines record the calls they print: under a profile with
    /// call-site evidence, or for marking protected regions
    /// ([`with_call_sites`]).
    call_site_evidence: bool,
    /// Whether the recorded calls count toward the output limit: only under
    /// a profile that stores them.
    call_sites_stored: bool,
    explicit_call_arguments: bool,
    precise_noreturn: bool,
    qualified_abi_header: bool,
    /// Printed number of each variable, or zero.
    names: Vec<u32>,
    next_name: u32,
    /// The numbers left out: names of the image the text shows
    /// ([`numbers_of_names`]).
    named_numbers: &'a std::collections::HashSet<u32>,
    /// The register parameters the header shows: variable, name, type.
    params_shown: Vec<(VarId, String, String)>,
    /// The type each variable is declared with, once declared.
    var_types: Vec<Option<String>>,
    declared: Vec<bool>,
    /// Variables declared at the top of the function because some
    /// statement outside the block of their first assignment names them.
    hoisted: Vec<bool>,
    /// For each loop around the statement being printed, the step that
    /// stands before its `continue`s: that of a loop the tree has as a `for`
    /// (`Tree::for_loops`) and the text as a `while`.
    steps: Vec<Option<Stmt>>,
    /// Whether each block opened so far is still open, by the number it
    /// was given, and the numbers of the open ones, innermost last.
    block_open: Vec<bool>,
    open_blocks: Vec<u32>,
    /// The block each variable is declared in.
    declared_in: Vec<u32>,
    /// Variables named outside the block that declares them.
    escaped: Vec<bool>,
    cited: Vec<bool>,
    unknown_seen: Vec<bool>,
    /// The last line that prints an access of memory of each origin, by the
    /// number of lines before it when it was printed.
    accessed: std::collections::HashMap<OriginId, usize>,
    /// A variable printed as the value a dropped statement put into it.
    substitute: Option<Returned>,
    stats: EmitStats,
    /// Record what each line runs, for the check of the printed text.
    record: bool,
    /// Statements that print nothing, waiting for the next line.
    hidden: Vec<Piece>,
    /// Assignments of values an atomic operation computes from its old
    /// value, held back until the operation has printed
    /// (`atomic_operation`).
    after_atomic: Vec<(usize, Stmt)>,
    /// The store of the atomic operation that just printed, while the
    /// assignments held back for it print. (Not all that printed so far: a
    /// copied tail prints the operation, and what waits for it, again.)
    atomic_done: Option<ValueId>,
    /// The stores of the atomic operations printed.
    printed_atomics: Vec<ValueId>,
    /// What each pushed line runs, when recording.
    runs: Vec<Vec<Piece>>,
    /// Hidden stores and memory joins attached to no line.
    orphans: usize,
    orphan_joins: usize,
    /// The condensed forms (`condense`): calls folded into the statement
    /// after them, statements run but not printed.
    condensed: condense::Plan,
    /// Folded calls waiting for the read of their result: the variable, the
    /// effect and its result.
    folded: Vec<(VarIx, ValueId, ValueId)>,
    /// In a shuffle, the variables of `folded` that its operands read so far:
    /// it may name one for each lane.
    fold_read: Option<Vec<VarIx>>,
    /// Variables declared on one line after the function's header, because
    /// they are first named in a nested block or read before assigned.
    top_declared: Vec<bool>,
    /// Index of the first line after the header.
    header_end: usize,
    /// The `// assumes:` line, when printed: its index, its parts, and for
    /// each part the frame names it is about (`FrameAssumption`), settled
    /// once the body shows which of them it printed.
    assumes: Option<(usize, Vec<AssumedPart>)>,
    /// Where the `// assumes:` line is, or goes when only
    /// `settle_assumptions` gives it a clause.
    assumes_at: usize,
    /// A folded call was not printed by its reader.
    fold_failed: bool,
    /// Whether tests print the assignment before them (`rides`), those
    /// waiting to be printed where their variable is read, the variables of
    /// those printed in the current condition, and those not printed
    /// exactly once.
    riding: Vec<(VarIx, Stmt)>,
    rode: Vec<VarIx>,
    ride_failed: Vec<VarIx>,
    /// Variables only a `switch` read, which prints what they hold.
    unassigned: Vec<VarIx>,
    /// The node list being printed is a `while`'s prelude: a call folded
    /// at its end is read by the loop's test.
    test_follows: bool,
    /// Types from known prototypes (`library_types`).
    types: Option<&'a super::library_types::Rendered<'a>>,
    /// The readable-text layer (`readable_text`): implicit conversions,
    /// plain C idioms and stack buffers.
    readable_text: bool,
    /// The inferred-types layer (`inferred_types`): casts C makes
    /// implicit, narrower declarations and typed pointers.
    inferred_types: bool,
    /// The declarations the inferred-types layer gives variables and
    /// parameters (`inferred_types`).
    decls: &'a super::inferred_types::Inferred,
    /// The readable-structure layer (`structure_merge`): an arithmetic
    /// right shift by a constant prints as C's `>>` of the signed type.
    readable_structure: bool,
    /// The exact-casts layer (`PassSet::EXACT_CASTS`): casts C's implicit
    /// conversions make exact are not printed.
    exact_casts: bool,
    /// The readable-declarations layer (`readable_declarations`): why a
    /// function the summary has return a value is declared `void`.
    void_return: Option<super::readable_declarations::VoidReturn>,
    /// The readable-declarations layer and a `void` definition: a tail
    /// call prints as `f(...); return;`, as C allows in a `void` function.
    void_tail_calls: bool,
    /// Why each indirect jump with inferred destinations is not a switch
    /// (`switch::Refusal`), printed beside them; empty when not shown.
    refusals: std::collections::HashMap<BlockId, switch::Refusal>,
    /// What a return statement gives its value to (`Dest`).
    return_dest: Dest,
    /// The XMM0 lane the header returns and, for the whole register, its
    /// vector type (`None`: `uint128_t`); `None` when it returns no lane.
    header_lane: Option<(FloatLane, Option<vector::Domain>)>,
    /// The header marks its XMM0 lane as possibly no result (`/*?*/`).
    header_uncertain: bool,
    /// The returns of `Function::forwarded_returns` whose call the text
    /// does not print in the return (by address): the header cannot be
    /// `auto` there, so each is reported as an unrendered result.
    unforwarded: Vec<u64>,
    /// The XMM registers no call preserves that the body names for a value
    /// the function was entered with: no parameter of the header carries
    /// the `float` the caller passes there.
    undeclared_floats: Vec<String>,
    /// The variables that hold such a call's result for its return alone,
    /// with statements between: declared `auto`, as the function is.
    auto_vars: Vec<VarIx>,
    /// Which named frame slots and globals the text printed.
    named_used: Vec<bool>,
    /// Which arrays at fixed addresses the text printed (array-types).
    arrays_used: Vec<bool>,
    /// The array-types layer: a library field is read only through a
    /// pointer the text holds (a variable or a leaf), never through
    /// address arithmetic printed in place (`(rsp - 0x1d8)->st_dev`).
    array_types: bool,
    /// The cast-types layer (`PassSet::CAST_TYPES`): casts C's own
    /// conversions or an exact type already make are not printed.
    cast_types: bool,
    /// A value about to be printed where a typed pointer is read as a
    /// pointer (`inferred_types`): an address, a call argument, a
    /// comparison with 0, a pointer variable's value.
    pointer_ok: Option<ValueId>,
    /// Inside a 128-bit lane expression printed with integer operators:
    /// a shuffle below it keeps the lane form, so the expression stays one
    /// type.
    lane_form: bool,
    /// The propagated-types layer (`PassSet::PROPAGATED_TYPES`).
    propagated_types: bool,
    /// The readable-text layer prints x86 SSE scalar operations as C
    /// (`float`).
    floats: bool,
    /// The lane type of each variable (`float::float_vars`).
    float_vars: Vec<Option<u16>>,
    /// The part of it the operations give (`float::float_vars`), without
    /// what [`lanes`] adds.
    own_lanes: Vec<Option<u16>>,
    /// How this printing read its variables, as lanes (`lanes`).
    lanes: lanes::LaneLog,
    /// The next operand is read as a lane: a lane prints as itself.
    float_ok: bool,
    /// Some operand printed as the literal a load of read-only image data
    /// reads (`Function::read_only`), which the `// assumes:` line states.
    read_only_literal: bool,
    /// A truncating conversion to a signed integer printed right after a
    /// cast to that same signed type (`signed_operand`): the cast is the
    /// conversion, so it prints its float operand alone.
    bare_signed: Option<ValueId>,
    /// The operands now printed are read as `uint128_t` (C operators,
    /// zword's helpers): a 128-bit value the text shows as a vector is
    /// converted (`(uint128_t)v`). Each operand and operation clears it
    /// for what it prints itself.
    integer128: bool,
    /// The next dereference reads or writes a lane of this width.
    deref_float: Option<u16>,
    /// The vector type of each 128-bit value and variable
    /// (`vector::vectors`).
    vectors: vector::Vectors,
    /// The next dereference reads or writes a vector of this type.
    deref_vector: Option<vector::Domain>,
    /// The variable or entry value about to be printed inside a vector
    /// cast to this type (`vector::Printer::vector_read`).
    vector_read: Option<(ValueId, vector::Domain)>,
    /// A register parameter's entry value about to be printed for its low
    /// lane of these bits ([`Self::low_lane`]).
    lane_read: Option<(ValueId, u16)>,
    /// How this printing read and wrote its variables and register
    /// parameters (`vector::Printer::retyped`).
    reads: vector::ReadLog,
    /// A memory source operand is printed as a vector of this type, and
    /// whether its instruction requires the address to be aligned.
    vector_source: Option<(vector::Domain, bool)>,
    /// A memory source operand is printed as a `float` or `double`.
    lane_source: bool,
    /// The one result of the effect about to be printed is given to a
    /// variable of this vector type: an integer register result is
    /// converted to it.
    effect_vector: Option<vector::Domain>,
    /// A comment the statement being printed ends with, after its `;`.
    trailing: Option<String>,
    /// The flag results of `repz cmpsb` that print as `memcmp`, with their
    /// instruction ([`memcmp_compares`]), and the variables holding them.
    memcmp: std::collections::HashMap<ValueId, ValueId>,
    memcmp_vars: Vec<bool>,
    /// A constant compared with a character: printed as a character
    /// literal.
    char_literal: Option<ValueId>,
}

/// What a value is given to, for the readable-text layer's implicit
/// conversions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dest {
    /// A variable, a store or a return of this unsigned integer width.
    Unsigned(u16),
    /// A pointer-typed variable or a pointer return.
    Pointer,
    /// A variable the inferred-types layer declares `bool`.
    Bool,
    /// A variable the inferred-types layer declares a pointer to elements
    /// of this width, in this group.
    TypedPointer(u16, u16),
    /// A variable the struct-types layer declares a pointer to the
    /// structure of this index.
    StructPointer(u16),
    /// Anything else: the value keeps its form.
    Other,
}

impl Arms for Printer<'_> {
    fn named(&self, label: BlockId) -> bool {
        self.tree.label_used[label as usize]
    }

    fn silent(&self, statement: &Stmt) -> bool {
        self.condensed.silent(statement)
    }

    fn folds(&self, statement: &Stmt) -> bool {
        matches!(statement, Stmt::Effect { value, .. } if self.condensed.folds(*value))
    }

    fn rides(&self, statement: &Stmt, cond: &Cond) -> bool {
        self.tree.riders.allow(statement)
            && super::rides::rides(self.function, &self.tree.var_of, statement, cond)
    }

    fn same_operand(&self, a: ValueId, b: ValueId) -> bool {
        self.same_printed_operand(a, b)
    }
}

impl Printer<'_> {
    fn token(
        &mut self,
        line: &mut Line,
        text: &str,
        kind: TokenKind,
        origin: OriginId,
        basis: Basis,
    ) {
        self.token_with(line, text, kind, origin, basis, None, None);
    }

    #[allow(clippy::too_many_arguments)]
    fn token_with(
        &mut self,
        line: &mut Line,
        text: &str,
        kind: TokenKind,
        origin: OriginId,
        basis: Basis,
        entity: Option<EntityRef>,
        assumption: Option<AssumptionId>,
    ) {
        line.tokens.push(Token {
            start: line.text.len() as u32,
            len: text.len().min(usize::from(u16::MAX)) as u16,
            kind,
            origin,
            basis,
            origin_truncated: self.function.origins.truncated(origin),
            entity,
            assumption,
        });
        line.text.push_str(text);
    }

    /// Mark the parameter printed alone from `start` for `id`, the whole
    /// register it came in, where only the low 32 bits of that matter
    /// (`Function::low_params`) and it is declared `uint32_t`: a value of any
    /// other type with the same low bits may stand there
    /// ([`Token::reads_low_register`]).
    fn whole_register(&self, line: &mut Line, start: usize, id: ValueId) {
        if let Op::LiveIn(var) = self.function.value(id).op
            && self.function.low_params.contains(&var)
            && self.decls.param(var) == Some(super::inferred_types::Decl::Uint(32))
            && let Some(token) = line.tokens.last_mut()
            && token.kind == TokenKind::Param
            && token.start as usize == start
            && start + usize::from(token.len) == line.text.len()
        {
            token.entity = Some(EntityRef::Value { id });
        }
    }

    fn span(&self, instruction: InsnIx) -> Option<SourceSpan> {
        let source = super::original_instruction(self.ir, self.function, instruction)?;
        Some(SourceSpan {
            address: source.address,
            size: source.size,
            bytes: source.bytes.as_str().to_owned(),
        })
    }

    fn record_call_site(&self, line: &mut Line, instruction: InsnIx, target: Target, tail: bool) {
        if self.call_site_evidence
            && let Some(site) =
                super::call_site_evidence(self.ir, self.function, instruction, target, tail)
        {
            line.add_call_site(site);
        }
    }

    fn record_unrecovered_call_site(
        &self,
        line: &mut Line,
        origin: OriginId,
        target: Target,
        tail: bool,
    ) {
        if let Some(&instruction) = self.function.origins.members(origin).first() {
            self.record_call_site(line, instruction, target, tail);
        }
    }

    /// Append a finished line. Nothing is appended once the output limit
    /// is reached.
    fn push(&mut self, line: Line) {
        if self.limited {
            return;
        }
        self.bytes += line.text.len()
            + 1
            + line.tokens.len() * 16
            + if self.call_sites_stored {
                call_site_bytes(&line.call_sites)
            } else {
                0
            };
        if self.bytes > MAX_TEXT_BYTES - 64 || self.lines.len() >= MAX_LINES - 1 {
            self.limited = true;
            return;
        }
        // The line's source is its lowest-address instruction.
        let mut lowest: Option<(u64, InsnIx)> = None;
        for token in &line.tokens {
            for &instruction in self.function.origins.members(token.origin) {
                if let Some(cited) = self.cited.get_mut(instruction as usize) {
                    *cited = true;
                }
                if let Some(insn) = self.function.insns.get(instruction as usize)
                    && lowest.is_none_or(|(address, _)| insn.address < address)
                {
                    lowest = Some((insn.address, instruction));
                }
            }
        }
        self.stats.tokens += line.tokens.len() as u32;
        if self.record {
            let mut pieces = std::mem::take(&mut self.hidden);
            pieces.extend(line.pieces);
            self.runs.push(pieces);
        }
        for &origin in &line.accesses {
            self.accessed.insert(origin, self.lines.len());
        }
        let source = lowest.and_then(|(_, instruction)| self.span(instruction));
        self.lines.push(SourceLine {
            frame_store: line.frame_store,
            text: line.text,
            source,
            call_sites: line.call_sites,
            stack_accesses: Vec::new(),
            tokens: line.tokens,
        });
    }

    fn plain(&mut self, indent: usize, text: &str) {
        let mut line = Line::new(indent);
        line.text.push_str(text);
        self.push(line);
    }

    fn number(&mut self, var: VarIx) -> u32 {
        let slot = var as usize;
        if self.names[slot] == 0 {
            self.next_name += 1;
            while self.named_numbers.contains(&self.next_name) {
                self.next_name += 1;
            }
            self.names[slot] = self.next_name;
        }
        self.names[slot]
    }

    fn var_name(&mut self, var: VarIx) -> String {
        format!("v{}", self.number(var))
    }

    /// Note that a statement here names a variable: one declared in a
    /// block that has ended is out of scope where C is concerned.
    fn named(&mut self, var: VarIx) {
        let slot = var as usize;
        if self.declared[slot] && !self.block_open[self.declared_in[slot] as usize] {
            self.escaped[slot] = true;
        }
    }

    /// Have the variables a jump comes past (`crossed`) declared at the top
    /// too: C++ has no jump past an initialiser into the scope behind it.
    fn note_crossed(&mut self) {
        // The last line is the brace that ends the function.
        let end = self.lines.len().saturating_sub(1);
        let body: Vec<&str> = (self.lines.get(self.header_end..end).into_iter().flatten())
            .map(|line| line.text.as_str())
            .collect();
        let numbers: std::collections::HashSet<u32> = super::crossed::names(&body)
            .iter()
            .filter_map(|name| name.strip_prefix('v')?.parse().ok())
            .collect();
        for (slot, number) in self.names.iter().enumerate() {
            if *number != 0 && numbers.contains(number) {
                self.escaped[slot] = true;
            }
        }
    }

    /// Declare a join or hoisted variable after the header, unless the
    /// text already declared it.
    fn declare_at_top(&mut self, var: VarIx) {
        let slot = var as usize;
        let shared = self.tree.vars.get(slot).is_some_and(|info| info.web)
            || self.hoisted.get(slot).copied().unwrap_or(false);
        if shared && !self.declared[slot] {
            self.declared[slot] = true;
            self.top_declared[slot] = true;
            self.declared_in[slot] = 0;
        }
    }

    /// The statements of a nested block: declarations made in it end
    /// with it.
    fn block(&mut self, nodes: &[Node], indent: usize) {
        let number = self.block_open.len() as u32;
        self.block_open.push(true);
        self.open_blocks.push(number);
        self.nodes(nodes, indent);
        self.open_blocks.pop();
        self.block_open[number as usize] = false;
    }

    /// A read of a variable, citing the value read through it.
    fn var_read(&mut self, line: &mut Line, var: VarIx, value: ValueId) {
        if let Some(position) = self.folded.iter().position(|&(folded, ..)| folded == var) {
            // The call that put the value there, printed in its place.
            self.note_other_read(var);
            self.note_lane_other(var);
            let (_, effect, bind) = self.folded.remove(position);
            if let Some(read) = &mut self.fold_read {
                read.push(var);
            }
            self.effect_expression(line, effect, bind);
            return;
        }
        if let Some(position) = self.riding.iter().position(|(rider, _)| *rider == var) {
            // `(v = x)`, the assignment before the test in its place.
            let (_, statement) = self.riding.remove(position);
            self.rode.push(var);
            self.stats.rides += 1;
            self.ride(line, var, &statement);
            return;
        }
        if self.rode.contains(&var) {
            self.ride_failed.push(var);
        }
        // The call is printed where it was read first, and nothing writes
        // the variable.
        self.fold_failed |= (self.fold_read.as_ref()).is_some_and(|read| read.contains(&var));
        if let Some(returned) = self.substitute
            && returned.var() == var
        {
            // The value just put into the variable, printed in its place.
            self.note_other_read(var);
            self.note_lane_other(var);
            self.substitute = None;
            let (Returned::Operand(_, source) | Returned::Operation(_, source)) = returned;
            let operation = matches!(returned, Returned::Operation(..));
            // A variable that is a number: the value as that number.
            if self.floats
                && let Some(bits) = self.float_vars.get(var as usize).copied().flatten()
                && (!operation
                    || bits < 80 && float::lane_bits(self.function, source) != Some(bits))
            {
                let parens = operation || self.is_inline(source);
                if parens {
                    line.text.push('(');
                }
                if self.bits(source) == 128 {
                    self.low_lane_in(line, source, bits, TOP, operation);
                } else {
                    self.lane_operand_in(line, source, bits, TOP, operation);
                }
                if parens {
                    line.text.push(')');
                }
                return;
            }
            if (operation || (self.is_inline(source) && !self.pointer_expression(source)))
                && self.prints_pointer(source)
            {
                // The reader takes the variable as an integer, and its
                // offsets are bytes: `(uint64_t)p + 8` for a value that
                // prints as a pointer.
                self.cast(line, source, "uint64_t");
            }
            match returned {
                // A name or a constant needs no brackets.
                Returned::Operand(_, source) if !self.is_inline(source) => {
                    self.operand(line, source, TOP);
                }
                Returned::Operand(_, source) => {
                    line.text.push('(');
                    self.operand(line, source, TOP);
                    line.text.push(')');
                }
                // The variable holds the bits of the number.
                Returned::Operation(_, source)
                    if self.floats
                        && float::lane_bits(self.function, source) == Some(self.bits(source))
                        && self
                            .float_vars
                            .get(var as usize)
                            .copied()
                            .flatten()
                            .is_none() =>
                {
                    self.float_as_bits(line, source, self.bits(source), true);
                }
                Returned::Operation(_, source) => {
                    line.text.push('(');
                    self.operation(line, source, TOP);
                    line.text.push(')');
                }
            }
            return;
        }
        self.declare_at_top(var);
        self.named(var);
        // A read the text places before the variable's declaration (a
        // label reached by a jump, printed ahead of the block that assigns
        // the variable) names it out of scope as well: it is hoisted.
        if !self.declared[var as usize] {
            self.escaped[var as usize] = true;
        }
        self.note_var_read(var, value);
        self.note_lane_read(var, value);
        let name = self.var_name(var);
        let source = self.function.value(value);
        let number = self.names[var as usize];
        self.token_with(
            line,
            &name,
            TokenKind::Local,
            source.origin,
            source.basis,
            Some(EntityRef::Variable { id: number }),
            None,
        );
    }

    /// An assignment as an operand. The variable is declared at the top.
    fn ride(&mut self, line: &mut Line, var: VarIx, statement: &Stmt) {
        let slot = var as usize;
        self.declare_at_top(var);
        if !std::mem::replace(&mut self.declared[slot], true) {
            self.escaped[slot] = true;
        }
        let pointer = self.pointer_ok.take();
        let wide = std::mem::take(&mut self.integer128);
        line.text.push('(');
        self.assignment(line, statement);
        line.text.push(')');
        (self.pointer_ok, self.integer128) = (pointer, wide);
        if self.auto_vars.contains(&var) || self.float_vars.get(slot).copied().flatten().is_some() {
            self.ride_failed.push(var);
        }
    }

    /// A write of a variable, with its type the first time a variable
    /// that is not declared at the top is written.
    fn var_write(&mut self, line: &mut Line, var: VarIx, origin: OriginId, basis: Basis) {
        self.note_untyped_write(var);
        let info = self.tree.vars[var as usize];
        // A variable declared once for the whole function is declared at
        // its first assignment when that is the first time the text names
        // it and stands in the function's own block; anywhere else, and
        // where a jump comes past it, it is declared after the header.
        if self.open_blocks.len() > 1 || self.hoisted.get(var as usize) == Some(&true) {
            self.declare_at_top(var);
        }
        self.named(var);
        if !std::mem::replace(&mut self.declared[var as usize], true) {
            self.declared_in[var as usize] = self.open_blocks.last().copied().unwrap_or(0);
            let float = self.float_var_type(var);
            let typed = float.or_else(|| self.types.and_then(|types| types.var_type(var)));
            let inferred = self.decls.var(var).map(|decl| self.decl_spelling(decl));
            let inferred = if float.is_some() { None } else { inferred };
            let name = if self.auto_vars.contains(&var) {
                "auto".to_owned()
            } else {
                typed
                    .map(str::to_owned)
                    .or(inferred.clone())
                    .unwrap_or_else(|| self.type_of(info.bits, info.class))
            };
            self.var_types[var as usize] = Some(name.clone());
            let basis = if typed.is_some() || inferred.is_some() {
                Basis::Assumed
            } else {
                Basis::Derived
            };
            self.token(line, &name, TokenKind::Type, origin, basis);
            if !name.ends_with('*') {
                line.text.push(' ');
            }
        }
        let name = self.var_name(var);
        let number = self.names[var as usize];
        self.token_with(
            line,
            &name,
            TokenKind::Local,
            origin,
            basis,
            Some(EntityRef::Variable { id: number }),
            None,
        );
    }

    fn type_of(&self, bits: u16, class: Class) -> String {
        match class {
            Class::Flags => "flags_t".to_owned(),
            _ => type_name(bits),
        }
    }

    fn label_name(&self, block: BlockId) -> String {
        label_name(self.function, block)
    }

    fn landing_name(&self, block: BlockId, target: BlockId) -> String {
        landing_name(self.function, block, target)
    }

    /// The origin of the instruction that ends a block.
    fn end_origin(&self, block: BlockId) -> OriginId {
        match self.function.blocks.get(block as usize) {
            Some(source) if source.insn_count > 0 => self
                .function
                .origins
                .find_single(source.first_insn + source.insn_count - 1),
            _ => EMPTY_ORIGIN,
        }
    }

    /// A recovered call can end a block without a recorded continuation.
    /// Its transfer bytes are evidence for the call, not a trap instruction.
    /// The registers a routine hands over where it goes on in other code of
    /// the function (`__continue_in_body`, `__continue_in`), as
    /// `// rbx = rax, rax = v2`: each the routine changed, apart from the
    /// stack pointer (`emit::handed_over`). The code there may read any of
    /// them: none is left out, up to [`MAX_HANDED_OVER`]. The list is one
    /// parallel assignment written so that reading it in order gives the
    /// same: a register is assigned only after every entry that reads what
    /// it held at the exit. Entries that read each other's registers in a
    /// cycle have no such order and count with those the text cannot
    /// express.
    fn handed_over(&mut self, line: &mut Line, target: u64, values: &[(RetLoc, ValueId)]) {
        let registers: Vec<(&str, ValueId)> =
            super::emit::handed_over(self.function, target, values).collect();
        let unnamed = self.register_list(line, &registers);
        // Registers left out of the text count as unexpressed as well.
        self.stats.unexpressed_handovers += unnamed;
    }

    /// The preserved registers a return leaves changed
    /// (`emit::changed_preserved`), listed after it as a routine's
    /// handed-over registers are: `return rdi; // rbp = rdi`.
    fn changed_preserved(&mut self, line: &mut Line, values: &[(RetLoc, ValueId)]) {
        let registers = super::emit::changed_preserved(self.function, values);
        let unnamed = self.register_list(line, &registers);
        self.stats.unexpressed_preserved += unnamed;
    }

    /// `registers` as one parallel assignment in a comment after the
    /// statement (`// rbx = rax, rax = v1`), in an order that reading it
    /// from left to right gives the same; the number of registers left out
    /// (no expression, a cycle, past the limit).
    fn register_list(&mut self, line: &mut Line, registers: &[(&str, ValueId)]) -> u32 {
        let mut unnamed = 0usize;
        let mut pending: Vec<(&str, ValueId, Vec<String>)> = Vec::new();
        for &(root, value) in registers {
            if !self.expressible(value) {
                // The code there may read a value the text cannot show:
                // the function's text is partial (`unexpressed_handovers`).
                unnamed += 1;
                continue;
            }
            pending.push((root, value, self.entry_reads(value)));
        }
        let mut ordered = Vec::with_capacity(pending.len());
        while !pending.is_empty() {
            let free = (0..pending.len()).find(|&index| {
                let root = pending[index].0;
                !pending.iter().enumerate().any(|(other, (_, _, reads))| {
                    other != index && reads.iter().any(|read| read == root)
                })
            });
            let Some(index) = free else {
                unnamed += pending.len();
                break;
            };
            ordered.push(pending.remove(index));
        }
        let mut shown = 0usize;
        let more = ordered.len().saturating_sub(MAX_HANDED_OVER);
        for (root, value, _) in ordered.into_iter().take(MAX_HANDED_OVER) {
            line.text.push_str(if shown == 0 { " // " } else { ", " });
            line.text.push_str(root);
            line.text.push_str(" = ");
            self.operand(line, value, TOP);
            shown += 1;
        }
        if more > 0 {
            let _ = write!(line.text, " and {more} more registers");
        }
        if unnamed > 0 {
            line.text.push_str(if shown == 0 { " // " } else { "; " });
            let _ = write!(
                line.text,
                "{unnamed} more register{} the text has no expression for",
                if unnamed == 1 { "" } else { "s" }
            );
        }
        (unnamed + more) as u32
    }

    /// The registers whose entry values `value` prints with: the leaves of
    /// its expression down to the variables that hold values (a load's
    /// operand is its address), as `expressible` walks it.
    fn entry_reads(&self, value: ValueId) -> Vec<String> {
        const MAX_VALUES: usize = 64;
        let mut pending = vec![value];
        let mut seen = 0usize;
        let mut reads: Vec<String> = Vec::new();
        while let Some(id) = pending.pop() {
            if self.tree.var(id).is_some() {
                continue;
            }
            seen += 1;
            if seen > MAX_VALUES {
                break;
            }
            let op = &self.function.value(id).op;
            match op {
                Op::LiveIn(var) => {
                    if let Some(Variable::Register { root }) = self
                        .function
                        .vars
                        .get(usize::from(*var))
                        .map(|var| &var.variable)
                        && !reads.contains(root)
                    {
                        reads.push(root.clone());
                    }
                }
                Op::Load { addr, .. } => pending.push(*addr),
                _ => op.for_each_operand(|operand| pending.push(operand)),
            }
        }
        reads
    }

    /// Whether `value` prints as an expression: a variable, or an
    /// operation whose operands do, down to leaves (a load's are its
    /// address). Results of statements (calls, merges, stores) print only
    /// as the variable that holds them.
    fn expressible(&self, value: ValueId) -> bool {
        const MAX_VALUES: usize = 64;
        let mut pending = vec![value];
        let mut seen = 0usize;
        while let Some(id) = pending.pop() {
            if self.tree.var(id).is_some() {
                continue;
            }
            seen += 1;
            if seen > MAX_VALUES {
                return false;
            }
            let op = &self.function.value(id).op;
            if matches!(
                op,
                Op::Phi { .. }
                    | Op::Store { .. }
                    | Op::Aarch64DitWrite { .. }
                    | Op::Call(_)
                    | Op::CallResult { .. }
                    | Op::Result { .. }
                    | Op::OpaqueEffect { .. }
            ) {
                return false;
            }
            // A load prints as its address: the memory state it reads is
            // no operand of the text (the tree places the load where that
            // state holds).
            if let Op::Load { addr, .. } = op {
                pending.push(*addr);
                continue;
            }
            op.for_each_operand(|operand| pending.push(operand));
        }
        true
    }

    /// Whether `block` ends in a call that ends its path only because a
    /// function the image declares starts right after it.
    fn assumed_noreturn(&self, block: BlockId) -> bool {
        let block = &self.function.blocks[block as usize];
        (block.first_insn + block.insn_count)
            .checked_sub(1)
            .and_then(|last| self.function.insns.get(last as usize))
            .is_some_and(|insn| self.function.assumed_noreturn.contains(&insn.address))
    }

    fn ends_in_call(&self, block: BlockId) -> bool {
        let block = &self.function.blocks[block as usize];
        block.insn_count > 0
            && super::original_instruction(
                self.ir,
                self.function,
                block.first_insn + block.insn_count - 1,
            )
            .is_some_and(|instruction| {
                instruction
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::Call { .. } | Effect::AbiCall { .. }))
            })
    }

    fn bits(&self, id: ValueId) -> u16 {
        self.function.value(id).bits
    }

    /// The number a constant is, for text computed from it: an address of an
    /// image the loader moves is none (`constant_address`).
    fn constant(&self, id: ValueId) -> Option<u128> {
        (!super::address_constants::moves(self.function, id)).then_some(())?;
        self.constant_address(id)
    }

    /// A constant, or the address one is in the image as linked.
    fn constant_address(&self, id: ValueId) -> Option<u128> {
        match self.function.value(id).op {
            Op::Const(constant) => Some(constant & mask(self.bits(id))),
            _ => None,
        }
    }

    fn is_inline(&self, id: ValueId) -> bool {
        self.tree.var(id).is_none()
            && !matches!(self.tree.kind.get(id as usize), Some(Kind::Leaf) | None)
    }

    /// A leaf where an operand of precedence `min` is: one printed with a
    /// conversion (`pad_entry`) is parenthesised where that binds too
    /// loosely.
    fn converted_leaf(&mut self, line: &mut Line, id: ValueId, min: u8) {
        let parens = min > UNARY
            && matches!(self.function.value(id).op, Op::LiveIn(var)
                if self.function.entry_names.iter().any(|(named, _, converted, pointee)| *named == var && *converted && pointee.is_none()));
        if parens {
            line.text.push('(');
        }
        self.leaf(line, id);
        if parens {
            line.text.push(')');
        }
    }

    fn leaf(&mut self, line: &mut Line, id: ValueId) {
        let function = self.function;
        let calls = self.calls;
        let value = function.value(id);
        match &value.op {
            Op::Const(constant) => {
                // A constant address printed as what it points at (`literals`).
                if let Some(shown) = calls.constants.get(id) {
                    let (kind, entity) = super::literals::token_of(shown);
                    self.token_with(
                        line,
                        &shown.text,
                        kind,
                        value.origin,
                        value.basis.weakest(Basis::Assumed),
                        entity,
                        None,
                    );
                    line.text.push_str(&shown.comment);
                    return;
                }
                let text = match self.char_literal {
                    Some(shown) if shown == id => char_literal(*constant & mask(value.bits))
                        .unwrap_or_else(|| literal(*constant & mask(value.bits))),
                    _ => literal(*constant & mask(value.bits)),
                };
                self.token(line, &text, TokenKind::Literal, value.origin, value.basis);
                if let Some(note) = calls.constants.note(id) {
                    line.text.push_str(note);
                }
            }
            Op::LiveIn(var)
                if let Some((_, name, converted, pointee)) =
                    function.entry_names.iter().find(|(named, ..)| named == var) =>
            {
                // A pointer to an integer type is read as one, and where
                // it is read as an integer the reader converts it.
                if *converted && pointee.is_none() {
                    self.cast(line, id, "uint64_t");
                }
                // A value of the function this routine is part of, by the
                // name that function's text gives it (`pad_entry`).
                let number = name
                    .strip_prefix('v')
                    .and_then(|number| number.parse::<u32>().ok());
                let kind = if number.is_some() {
                    TokenKind::Local
                } else {
                    TokenKind::Param
                };
                self.token_with(
                    line,
                    name,
                    kind,
                    value.origin,
                    value.basis,
                    number.map(|id| EntityRef::Variable { id }),
                    None,
                );
            }
            Op::LiveIn(var) => {
                let name = self
                    .types
                    .and_then(|types| types.param_name(*var))
                    .map_or_else(|| function.var_name(*var), str::to_owned);
                let parameter = self
                    .summary
                    .params
                    .iter()
                    .any(|param| param.place == ParamPlace::Register(*var));
                let kind = if parameter {
                    self.note_param_read(*var, id);
                    TokenKind::Param
                } else {
                    TokenKind::Global
                };
                self.token(line, &name, kind, value.origin, value.basis);
            }
            Op::Unknown { var, cause } => {
                let address = function
                    .insns
                    .get(*cause as usize)
                    .map_or(0, |insn| insn.address);
                let name = function.var_name(*var);
                let whole = function
                    .vars
                    .get(usize::from(*var))
                    .is_none_or(|var| var.class == value.class);
                let text = if whole {
                    format!("unknown_{name}_{address:x}")
                } else {
                    format!("undefined_{name}_bit_{address:x}_{id}")
                };
                if !std::mem::replace(&mut self.unknown_seen[id as usize], true) {
                    self.stats.live_unknowns += 1;
                }
                self.token(
                    line,
                    &text,
                    TokenKind::Unknown,
                    value.origin,
                    Basis::Unknown,
                );
            }
            _ => self.token(
                line,
                "__invalid_leaf",
                TokenKind::Unknown,
                value.origin,
                Basis::Unknown,
            ),
        }
    }

    /// A value as an operand: its variable, its name, or its expression.
    fn operand(&mut self, line: &mut Line, id: ValueId, min: u8) {
        let integer = std::mem::replace(&mut self.integer128, false);
        if integer
            && self.bits(id) == 128
            && matches!(self.shown_vector(id, false), vector::Shown::Vector(_))
        {
            // A vector read as the 128-bit integer: its bits.
            let parens = UNARY < min;
            if parens {
                line.text.push('(');
            }
            self.cast(line, id, "uint128_t");
            self.operand_in(line, id, UNARY);
            if parens {
                line.text.push(')');
            }
        } else {
            self.operand_in(line, id, min);
        }
        self.integer128 = integer;
    }

    /// An operand read as an unsigned integer of its width: a 128-bit
    /// value the text shows as a vector is converted to `uint128_t`.
    fn integer_operand(&mut self, line: &mut Line, id: ValueId, min: u8) {
        let outer = std::mem::replace(&mut self.integer128, true);
        self.operand(line, id, min);
        self.integer128 = outer;
    }

    fn operand_in(&mut self, line: &mut Line, id: ValueId, min: u8) {
        // A lane read where an integer is: its bits.
        if !std::mem::take(&mut self.float_ok)
            && let Some(bits) = self.float_bits(id)
        {
            self.float_as_bits(line, id, bits, false);
            return;
        }
        // The low lane of a register that prints as that lane.
        if self.tree.var(id).is_none()
            && let Some((register, bits)) = self.narrowed_lane(id)
        {
            self.cite(line, id);
            match self.tree.var(register) {
                Some(var) => {
                    let mark = self.lane_read_as(register, lanes::LaneRead::Lane(bits));
                    self.var_read(line, var, register);
                    self.lane_read_done(mark);
                }
                None => self.low_lane(line, register, bits, min),
            }
            return;
        }
        // The low lane of an XMM register the function received: a read of
        // the parameter for that lane.
        if self.floats
            && self.tree.var(id).is_none()
            && let Op::Extract { lo: 0, v } = self.function.value(id).op
            && matches!(self.bits(id), 32 | 64)
            && self.bits(v) == 128
            && self.tree.var(v).is_none()
            && matches!(self.function.value(v).op, Op::LiveIn(_))
        {
            self.lane_read = Some((v, self.bits(id)));
        }
        // The inferred-types layer: a typed pointer read as an integer is
        // converted to one (`(uint64_t)p`), as C requires; where a pointer
        // is read as a pointer the reader says so first (`pointer_ok`).
        if self.inferred_types {
            let pointer_ok = self.pointer_ok.take() == Some(id);
            if pointer_ok && self.exact_casts && self.structure_bytes(line, id) {
                return;
            }
            if !pointer_ok && self.pointer_expression(id) {
                self.cast(line, id, "uint64_t");
                self.pointer_ok = Some(id);
                self.operand(line, id, UNARY);
                return;
            }
        }
        if let Some(var) = self.tree.var(id) {
            self.var_read(line, var, id);
        } else if self.function.value(id).op.is_leaf() {
            if !(self.bits(id) == 128 && self.vector_operation(line, id)) {
                self.converted_leaf(line, id, min);
            }
        } else {
            self.operation(line, id, min);
        }
    }

    fn call_like(&mut self, line: &mut Line, id: ValueId, name: &str, args: &[ValueId]) {
        let value = self.function.value(id);
        self.token(line, name, TokenKind::Intrinsic, value.origin, value.basis);
        line.text.push('(');
        for (index, &arg) in args.iter().enumerate() {
            if index > 0 {
                line.text.push_str(", ");
            }
            // zword's helpers take their operands as unsigned integers.
            self.integer_operand(line, arg, TERNARY + 1);
        }
        line.text.push(')');
    }

    /// `__handed_rbx(0x12bf, v1)`: what a landing pad's routine that goes on
    /// at `at` left in the register `var`, or the value the body has there.
    fn handed_over_or(&mut self, line: &mut Line, id: ValueId, at: u64, var: VarId) {
        let value = self.function.value(id);
        let register = match &self.function.vars[usize::from(var)].variable {
            Variable::Register { root } => root.as_str(),
            _ => "register",
        };
        let name = format!("__handed_{register}");
        self.token(line, &name, TokenKind::Intrinsic, value.origin, value.basis);
        line.text.push_str(&format!("(0x{at:x}, "));
        if let Op::Intrinsic { args, .. } = &value.op
            && let Some(&held) = args.first()
        {
            self.integer_operand(line, held, TERNARY + 1);
        }
        line.text.push(')');
    }

    fn infix(
        &mut self,
        line: &mut Line,
        id: ValueId,
        symbol: &str,
        left: (ValueId, u8),
        right: (ValueId, u8),
    ) {
        let value = self.function.value(id);
        let casts = self.infix_casts(id, left.0, right.0);
        let suffix = casts == (true, false) && self.unsigned_right(id, left.0, right.0);
        self.operand_as(line, left.0, value.bits, casts.0 && !suffix, left.1);
        line.text.push(' ');
        self.token(line, symbol, TokenKind::Operator, value.origin, value.basis);
        line.text.push(' ');
        self.operand_as(line, right.0, value.bits, casts.1, right.1);
        if suffix {
            line.text.push('u');
        }
    }

    /// [`Printer::operand`], under a cast to `uintN_t` of `bits` where
    /// `cast` says that C would otherwise read it in another type.
    fn operand_as(&mut self, line: &mut Line, id: ValueId, bits: u16, cast: bool, min: u8) {
        if cast {
            self.cast(line, id, &type_name(bits));
            self.pointer_ok = None;
            self.operand(line, id, UNARY);
        } else {
            self.operand(line, id, min);
        }
    }

    /// `(type)` as a token of the value that needs the conversion.
    /// Whether `operand` prints `id` as a cast to the `bits`-wide integer
    /// type: an unsigned extension or a low-bits extract printed in place.
    fn prints_cast_to(&self, id: ValueId, bits: u16) -> bool {
        let value = self.function.value(id);
        if self.tree.var(id).is_some() || value.op.is_leaf() || value.bits != bits {
            return false;
        }
        if !is_standard(bits) {
            return false;
        }
        match value.op {
            Op::Ext { signed: false, v } => {
                let from = self.bits(v);
                is_standard(from) || from == 1
            }
            Op::Extract { lo: 0, v } => {
                let from = self.bits(v);
                is_standard(from) || from == 128
            }
            _ => false,
        }
    }

    /// `/*float*/ ` or `/*double*/ ` before a value an XMM register passes
    /// or returns, by the width of the instruction that wrote its low
    /// lane; the register's name where no scalar instruction did. That the
    /// register passes a floating-point value at all is the convention's,
    /// an assumption.
    fn float_label(
        &mut self,
        line: &mut Line,
        lane: FloatLane,
        register: &str,
        origin: OriginId,
        assumption: Option<AssumptionId>,
    ) {
        line.text.push_str("/*");
        let name = match lane {
            FloatLane::Float => "float",
            FloatLane::Double => "double",
            FloatLane::Register => register,
        };
        self.token_with(
            line,
            name,
            TokenKind::Type,
            origin,
            Basis::Assumed,
            None,
            assumption,
        );
        line.text.push_str("*/ ");
    }

    /// The lane of a floating-point value: `id` itself when it is the
    /// lane or the lane is not known, its low bits otherwise.
    fn float_operand(&mut self, line: &mut Line, id: ValueId, lane: FloatLane, min: u8) {
        let mark = match lane {
            FloatLane::Register => None,
            _ => Some(self.lane_read_as(id, lanes::LaneRead::Lane(lane.bits()))),
        };
        self.float_operand_in(line, id, lane, min);
        if let Some(mark) = mark {
            self.lane_read_done(mark);
        }
    }

    /// The lane of a floating-point value as the number it is: what a
    /// `float` or `double` parameter, or the result of a function declared
    /// one, is given. A register no scalar instruction wrote is printed
    /// whole, as the integer it is ([`Self::float_operand`]).
    fn number_operand(&mut self, line: &mut Line, id: ValueId, lane: FloatLane, min: u8) {
        let bits = lane.bits();
        if !self.floats || lane == FloatLane::Register {
            self.float_operand(line, id, lane, min);
        } else if self.bits(id) == bits {
            self.lane_operand(line, id, bits, min);
        } else if self.bits(id) == 128 {
            self.low_lane(line, id, bits, min);
        } else if self.float_bits(id) == Some(bits) {
            self.float_operand(line, id, lane, min);
        } else {
            let value = self.function.value(id);
            let name = if lane == FloatLane::Float {
                "__float_from_bits"
            } else {
                "__double_from_bits"
            };
            self.token(line, name, TokenKind::Intrinsic, value.origin, value.basis);
            line.text.push('(');
            self.float_operand(line, id, lane, TOP);
            line.text.push(')');
        }
    }

    /// The 128-bit register the 64-bit `id` is the low half of, where the
    /// text of `id` would be that of the whole register, which C cuts only
    /// where it knows the type it is given to.
    fn cut_register(&self, id: ValueId) -> Option<ValueId> {
        use inferred::Low;
        if self.bits(id) != 64 || self.function.value(id).class != Class::Int {
            return None;
        }
        let mut at = id;
        loop {
            match self.low(at, 64, false).0 {
                Low::Trunc(v) => at = v,
                Low::Plain | Low::Op => break,
                Low::Literal(_) | Low::Zext(_) | Low::Unsigned(_) => return None,
            }
        }
        (self.bits(at) == 128).then_some(at)
    }

    fn float_operand_in(&mut self, line: &mut Line, id: ValueId, lane: FloatLane, min: u8) {
        // A sign idiom or a packed conversion on a register: the bits of
        // `-x`, `fabsf(x)` or `(float)(int32_t)x`.
        if self.floats
            && lane != FloatLane::Register
            && self.tree.var(id).is_none()
            && (crate::decompile::calls::sign_idiom(self.function, id)
                .is_some_and(|(_, _, idiom)| idiom == lane)
                || crate::decompile::calls::packed_conversion(self.function, id)
                    .is_some_and(|(_, _, bits)| bits == lane.bits()))
        {
            let value = self.function.value(id);
            let name = if lane == FloatLane::Float {
                "__float_bits"
            } else {
                "__double_bits"
            };
            self.token(line, name, TokenKind::Intrinsic, value.origin, value.basis);
            line.text.push('(');
            self.low_lane(line, id, lane.bits(), TOP);
            line.text.push(')');
            return;
        }
        // A lane inserted into the register's other bits is the lane.
        if lane != FloatLane::Register
            && self.tree.var(id).is_none()
            && let Op::Insert { lo: 0, into, v } = self.function.value(id).op
            && self.bits(v) == lane.bits()
            && self.float_bits(v).is_some()
        {
            self.cite(line, id);
            self.cite(line, into);
            self.operand(line, v, min);
            return;
        }
        // A lane loaded from read-only data: its value, with its address,
        // as where a lane is read (`lane_operand`).
        if self.floats
            && lane != FloatLane::Register
            && self.tree.var(id).is_none()
            && let Some(load) = self.read_only_lane(id, lane.bits())
            && let Some(constant) = self.function.read_only.get(&load).copied()
            && let Some(text) = float::exact_float_literal(constant, lane.bits())
            && let Op::Load { addr, .. } = self.function.value(load).op
        {
            if load != id {
                self.cite(line, id);
            }
            self.read_only_literal = true;
            self.cite(line, addr);
            let value = self.function.value(load);
            self.token(line, &text, TokenKind::Literal, value.origin, value.basis);
            if let Some(address) = self.constant_address(addr) {
                line.text.push_str(&format!(" /* {address:#x} */"));
            }
            return;
        }
        if lane != FloatLane::Register
            && self.bits(id) == 128
            && (self.vector_domain(id).is_some()
                || matches!(self.shown_vector(id, false), vector::Shown::Vector(_)))
        {
            // The low lane of a vector: `__float_bits(_mm_cvtss_f32(v))`.
            let value = self.function.value(id);
            let name = if lane == FloatLane::Float {
                "__float_bits"
            } else {
                "__double_bits"
            };
            self.token(line, name, TokenKind::Intrinsic, value.origin, value.basis);
            line.text.push('(');
            self.low_lane(line, id, lane.bits(), TOP);
            line.text.push(')');
        } else if lane != FloatLane::Register
            && self.bits(id) > lane.bits()
            && self.float_bits(id) != Some(lane.bits())
        {
            self.cast(line, id, &type_name(lane.bits()));
            self.operand(line, id, UNARY);
        } else {
            self.operand(line, id, min);
        }
    }

    /// The bits of the lane of `id` where an integer is taken (a member of a
    /// pair of registers, a result the header declares as the whole
    /// register), also of a number read-only data gives.
    fn bits_operand(&mut self, line: &mut Line, id: ValueId, lane: FloatLane, origin: OriginId) {
        let number = self.read_only_number(id, lane);
        if number {
            let name = float::bits_helper(lane.bits());
            self.token(line, name, TokenKind::Intrinsic, origin, Basis::Derived);
            line.text.push('(');
        }
        self.float_operand(line, id, lane, TOP);
        if number {
            line.text.push(')');
        }
    }

    /// Whether [`Self::float_operand`] prints the lane of `id` as the number
    /// read-only data holds, not as its bits.
    fn read_only_number(&self, id: ValueId, lane: FloatLane) -> bool {
        self.floats
            && lane != FloatLane::Register
            && self.tree.var(id).is_none()
            && self
                .read_only_lane(id, lane.bits())
                .and_then(|load| self.function.read_only.get(&load))
                .is_some_and(|&constant| {
                    float::exact_float_literal(constant, lane.bits()).is_some()
                })
    }

    /// The load of `bits` a floating-point value is: `id` itself, or the
    /// load an unsigned extension of `id` widens (a scalar load clears the
    /// register's other bits).
    fn read_only_lane(&self, id: ValueId, bits: u16) -> Option<ValueId> {
        let load = match self.function.value(id).op {
            Op::Load { .. } => id,
            Op::Ext { signed: false, v }
                if self.tree.var(v).is_none()
                    && matches!(self.function.value(v).op, Op::Load { .. }) =>
            {
                v
            }
            _ => return None,
        };
        (self.bits(load) == bits).then_some(load)
    }

    fn cast(&mut self, line: &mut Line, id: ValueId, name: &str) {
        let value = self.function.value(id);
        let text = format!("({name})");
        self.token(line, &text, TokenKind::Type, value.origin, value.basis);
    }

    /// An empty token citing what `id` computes where the readable-text
    /// layer prints it implicitly (a conversion C makes by itself, an idiom
    /// shown as the operation it is): the instructions stay cited.
    fn cite(&mut self, line: &mut Line, id: ValueId) {
        let value = self.function.value(id);
        self.token(line, "", TokenKind::Type, value.origin, value.basis);
    }

    /// Print `id` right after a cast to `intN_t` (N = `bits`) when it is
    /// a truncating conversion to that type: `(int32_t)(uint32_t)(int32_t)f`
    /// is `(int32_t)f`, as the cast just printed is the conversion itself.
    /// False, printing nothing, otherwise. (A caller that leaves its cast
    /// out for an operand already of the type prints the conversion whole.)
    fn signed_truncation(&mut self, line: &mut Line, id: ValueId, bits: u16) -> bool {
        if !(self.floats
            && line.text.ends_with(&format!("(int{bits}_t)"))
            && self.tree.var(id).is_none()
            && self.bits(id) == bits
            && matches!(
                float::x86_float_op(self.function, id),
                Some((crate::ir::X86FloatOp::ToSignedTruncate, _, Some(width))) if width == bits
            ))
        {
            return false;
        }
        self.bare_signed = Some(id);
        self.operand(line, id, UNARY);
        self.bare_signed = None;
        true
    }

    /// Whether `id` prints as a variable or parameter the text declares
    /// `int32_t` (`inferred_types::signed`).
    fn declared_signed(&self, id: ValueId) -> bool {
        self.casts() && self.inferred() && {
            let shown = match self.function.value(id).op {
                Op::Extract { lo: 0, v } if self.tree.var(id).is_none() => v,
                _ => id,
            };
            let declared = match (self.tree.var(shown), &self.function.value(shown).op) {
                (Some(var), _) => self.decls.var(var),
                (None, &Op::LiveIn(register)) => self.decls.param(register),
                _ => None,
            };
            declared == Some(super::inferred_types::Decl::Int32) && self.signed_already(id, 32)
        }
    }

    /// An operand of `id`, an operation on signed numbers of `bits`: under
    /// an `(intN_t)` cast unless it is a variable of that type.
    fn signed_side(&mut self, line: &mut Line, id: ValueId, side: ValueId, bits: u16) {
        if bits == 32 && self.declared_signed(side) {
            self.cite(line, id);
        } else {
            self.cast(line, id, &format!("int{bits}_t"));
        }
        self.signed_operand(line, side, bits);
    }

    /// The operand of a signed comparison at `bits`, after its `(intN_t)`
    /// cast. Under the readable-text layer the low bits of a wider value
    /// are the value itself there: `(int32_t)(uint32_t)v` is `(int32_t)v`.
    fn signed_operand(&mut self, line: &mut Line, id: ValueId, bits: u16) {
        if self.signed_truncation(line, id, bits) {
            return;
        }
        if self.inferred() {
            // `(intN_t)` reads the low bits itself.
            self.print_low(line, id, bits, UNARY, false);
            return;
        }
        let shown = match self.function.value(id).op {
            Op::Extract { lo: 0, v }
                if self.readable_text
                    && self.tree.var(id).is_none()
                    && is_standard(self.bits(v))
                    && self.bits(v) > bits =>
            {
                self.cite(line, id);
                v
            }
            _ => id,
        };
        self.operand(line, shown, UNARY);
    }

    /// The exact-casts layer: the constant a return prints for `value`, an
    /// unsigned extension of the variable a copy just before the return
    /// put a constant into (`returned`), when the return type is unsigned
    /// and at least as wide: C converts the literal to it by the same
    /// value. None otherwise.
    fn returned_constant(&self, value: ValueId, returned: Returned) -> Option<u128> {
        let Dest::Unsigned(bits) = self.return_dest else {
            return None;
        };
        if self.tree.var(value).is_some() || self.bits(value) != bits {
            return None;
        }
        let Op::Ext { signed: false, v } = self.function.value(value).op else {
            return None;
        };
        // The variable, or a cut of it printed in place.
        let held = match self.function.value(v).op {
            Op::Extract { lo: 0, v: whole } if self.tree.var(v).is_none() => whole,
            _ => v,
        };
        if self.tree.var(held) != Some(returned.var()) {
            return None;
        }
        let from = self.bits(v);
        if !is_standard(from) || from > bits {
            return None;
        }
        let source = match returned {
            Returned::Operand(_, source) | Returned::Operation(_, source) => source,
        };
        if self.tree.var(source).is_some() || self.calls.constants.get(source).is_some() {
            return None;
        }
        match self.function.value(source).op {
            Op::Const(_) => self.constant(source).map(|constant| constant & mask(from)),
            Op::Extract { lo: 0, v: inner }
                if self.tree.var(inner).is_none() && self.calls.constants.get(inner).is_none() =>
            {
                self.constant(inner)
                    .map(|constant| constant & mask(self.bits(source)) & mask(from))
            }
            _ => None,
        }
    }

    /// The readable-text layer's destination of an assignment to `var`.
    fn var_dest(&self, var: VarIx) -> Dest {
        if !self.readable_text {
            return Dest::Other;
        }
        match self.decls.var(var) {
            Some(super::inferred_types::Decl::Uint(bits)) => return Dest::Unsigned(bits),
            // C converts to `int32_t` by the same 32 bits.
            Some(super::inferred_types::Decl::Int32) => return Dest::Unsigned(32),
            Some(super::inferred_types::Decl::Int64) => return Dest::Unsigned(64),
            Some(super::inferred_types::Decl::Bool) => return Dest::Bool,
            Some(super::inferred_types::Decl::Pointer(bits, group)) => {
                return Dest::TypedPointer(bits, group);
            }
            Some(super::inferred_types::Decl::Struct(index)) => return Dest::StructPointer(index),
            // The propagated-types layer: `const char *`.
            Some(super::inferred_types::Decl::String) => return Dest::Pointer,
            None => {}
        }
        // A signed library type (named-types layer): C converts to it by
        // the same bits, as to `int32_t`.
        if let Some(bits) = self.types.and_then(|types| types.var_signed(var)) {
            return Dest::Unsigned(bits);
        }
        // The exact-casts layer: an unsigned library type (`DWORD`) is
        // assigned as the `uintN_t` of its width is.
        if self.exact_casts
            && let Some(bits) = self.types.and_then(|types| types.var_unsigned(var))
            && bits == self.tree.vars[var as usize].bits
        {
            return Dest::Unsigned(bits);
        }
        match self.types.and_then(|types| types.var_type(var)) {
            Some(ty) if ty.ends_with('*') => Dest::Pointer,
            Some(_) => Dest::Other,
            None => {
                let info = self.tree.vars[var as usize];
                let narrow = self.inferred_types && matches!(info.bits, 8 | 16);
                if info.class == Class::Int && (matches!(info.bits, 32 | 64) || narrow) {
                    Dest::Unsigned(info.bits)
                } else {
                    Dest::Other
                }
            }
        }
    }

    /// A value given to `dest`, as `operation` (the value's own operation)
    /// or `operand` prints it. Under the readable-text layer, an unsigned
    /// extension to the destination's width loses its cast, since C
    /// converts an unsigned value (or a non-negative `int`) to a wider
    /// unsigned type by the same zero extension; and a string or data name
    /// given to a pointer loses its integer cast.
    /// `id` given to the variable `var`: a 128-bit value of another type
    /// than the variable's is converted to it, `(uint128_t)v`, `(__m128)x`
    /// or `_mm_castps_si128(v)`, which keep every bit.
    fn give_var(&mut self, line: &mut Line, var: VarIx, id: ValueId, dest: Dest, operation: bool) {
        // A variable the library types declare a pointer, given a value
        // that shows as an integer: the conversion C needs, spelled out.
        if matches!(dest, Dest::Pointer | Dest::Other)
            && let Some(ty) = self
                .types
                .and_then(|types| types.var_type(var))
                .filter(|ty| ty.ends_with('*'))
                .map(str::to_owned)
            && self.shows_integer(id, operation)
        {
            self.cast(line, id, &ty);
            self.give(line, id, Dest::Other, UNARY, operation);
            return;
        }
        let have = self.shown_vector(id, operation);
        let want = match self.vectors.vars.get(var as usize).copied().flatten() {
            Some(domain) => vector::Shown::Vector(domain),
            None => vector::Shown::Integer,
        };
        let value = self.function.value(id);
        match (want, have) {
            (vector::Shown::Integer, vector::Shown::Vector(_)) => {
                self.cast(line, id, "uint128_t");
                self.give(line, id, dest, UNARY, operation);
            }
            (vector::Shown::Vector(domain), vector::Shown::Integer)
                if self.vector_literal(line, id, domain) => {}
            (vector::Shown::Vector(domain), vector::Shown::Integer)
                if operation && self.vector_load(line, id, domain) => {}
            (vector::Shown::Vector(domain), vector::Shown::Integer) => {
                self.cast(line, id, domain.type_name());
                if !operation {
                    self.vector_read = self.tree.var(id).map(|_| (id, domain));
                }
                self.give(line, id, dest, UNARY, operation);
                self.vector_read = None;
            }
            (vector::Shown::Vector(domain), vector::Shown::Vector(own)) if domain != own => {
                let name = format!("_mm_cast{}_{}", own.suffix(), domain.suffix());
                self.token(line, &name, TokenKind::Intrinsic, value.origin, value.basis);
                line.text.push('(');
                self.give(line, id, dest, TOP, operation);
                line.text.push(')');
            }
            _ => self.give(line, id, dest, TERNARY, operation),
        }
    }

    fn give(&mut self, line: &mut Line, id: ValueId, dest: Dest, min: u8, operation: bool) {
        // A lane given where an integer is: its bits.
        let lane = if operation {
            float::lane_bits(self.function, id).filter(|_| self.floats)
        } else {
            self.float_bits(id)
        };
        if let Some(bits) = lane {
            self.float_as_bits(line, id, bits, operation);
            return;
        }
        if (operation || self.tree.var(id).is_none())
            && let Some((param, bits)) = self.scalar_param_lane(id)
        {
            let value = self.function.value(id);
            let name = float::bits_helper(bits);
            self.token(line, name, TokenKind::Intrinsic, value.origin, value.basis);
            line.text.push('(');
            self.low_lane(line, param, bits, TOP);
            line.text.push(')');
            return;
        }
        // The inferred-types layer: a destination of M bits reads the low
        // M bits of what it is given.
        if let Dest::Unsigned(bits) = dest
            && self.inferred()
            && self.bits(id) >= bits
        {
            // A named slot or global declared a pointer, which C gives no
            // integer without a cast.
            if operation
                && bits == 64
                && self.named_slot_load(id).is_some_and(|decl| {
                    use super::inferred_types::Decl;
                    matches!(decl, Decl::Pointer(..) | Decl::Struct(_) | Decl::String)
                })
            {
                self.cast(line, id, "uint64_t");
                self.operation(line, id, UNARY);
                return;
            }
            if self.exact_casts && self.sign_extended(line, id, bits, operation) {
                return;
            }
            // The cast-types layer: the readable sign-extension idiom is
            // the narrower signed value.
            if self.given_sign_extension(line, id, bits, operation)
                || self.pointer_difference(line, id, bits, min, operation)
            {
                return;
            }
            self.print_low(line, id, bits, min, operation);
            return;
        }
        if dest == Dest::Bool {
            self.print_bool(line, id, min, operation);
            return;
        }
        // The struct-types layer: a join of the pointer's group or 0 is a
        // pointer to the structure; anything else is converted to one.
        if let Dest::StructPointer(index) = dest {
            // A load of a field that points to the structure is one too.
            if operation
                && (self.pointer_field_load(id) == Some(index)
                    || self.named_slot_load(id) == Some(super::inferred_types::Decl::Struct(index)))
            {
                self.operation(line, id, min);
                return;
            }
            let pointer = !operation
                && (self.struct_pointer(id) == Some(index)
                    || (self.tree.var(id).is_none()
                        && matches!(self.function.value(id).op, Op::Const(c) if c.get() == 0)));
            if pointer {
                self.pointer_ok = Some(id);
                self.operand(line, id, min);
                self.pointer_ok = None;
            } else {
                let spelling = self.decl_spelling(super::inferred_types::Decl::Struct(index));
                self.cast(line, id, &spelling);
                if operation {
                    self.operation(line, id, UNARY);
                } else {
                    self.operand(line, id, UNARY);
                }
            }
            return;
        }
        if let Dest::TypedPointer(bits, group) = dest {
            // A join or step of the pointer's group, a load of it, or 0 is
            // a pointer; anything else is converted to one.
            let pointer = if operation {
                self.decls.pointer_loads.contains_key(&id) || self.pointer_step_of(id)
            } else {
                (self.pointer_expression(id) && self.decls.taken_slot(id).is_none())
                    || (self.tree.var(id).is_none()
                        && matches!(self.function.value(id).op, Op::Const(c) if c.get() == 0))
            };
            if pointer {
                if !operation {
                    self.pointer_ok = Some(id);
                }
                if operation {
                    self.operation(line, id, min);
                } else {
                    self.operand(line, id, min);
                }
                self.pointer_ok = None;
            } else {
                let spelling = self.element_pointer(bits, group);
                self.cast(line, id, &spelling);
                if operation {
                    self.operation(line, id, UNARY);
                } else {
                    self.operand(line, id, UNARY);
                }
            }
            return;
        }
        let inline = operation || self.tree.var(id).is_none();
        if dest == Dest::Pointer {
            // The propagated-types layer: a choice between two strings is
            // the strings, and a string variable is a pointer as it is.
            if inline && self.string_choice(line, id, min, operation) {
                return;
            }
            if self.propagated_types && !operation && self.string_var(id) {
                self.pointer_ok = Some(id);
                self.operand(line, id, min);
                self.pointer_ok = None;
                return;
            }
        }
        if self.readable_text && inline {
            let value = self.function.value(id);
            match (dest, &value.op) {
                (Dest::Pointer, Op::Const(_)) => {
                    if let Some(shown) = self.calls.constants.get(id)
                        && let Some(bare) = without_integer_cast(&shown.text, value.bits)
                    {
                        let (kind, entity) = super::literals::token_of(shown);
                        let comment = shown.comment.clone();
                        self.token_with(
                            line,
                            bare,
                            kind,
                            value.origin,
                            value.basis.weakest(Basis::Assumed),
                            entity,
                            None,
                        );
                        line.text.push_str(&comment);
                        return;
                    }
                }
                (Dest::Unsigned(bits), &Op::Ext { signed: false, v })
                    if value.bits == bits && is_standard(bits) && bits >= 32 =>
                {
                    let from = self.bits(v);
                    // A field of a laid-out structure may be signed: its
                    // load keeps the cast that says how it is widened.
                    let field = match self.function.value(v).op {
                        Op::Load { addr, .. } => self
                            .types
                            .and_then(|types| types.field(addr, from))
                            .is_some(),
                        _ => false,
                    };
                    if (is_standard(from) || from == 1) && from < bits && !field {
                        self.cite(line, id);
                        // A constant cut to the width it already fits.
                        if self.tree.var(v).is_none()
                            && let Op::Extract { lo: 0, v: source } = self.function.value(v).op
                            && let Some(constant) = self.constant(source)
                            && constant <= mask(from)
                        {
                            self.cite(line, v);
                            let shown = self.function.value(source);
                            self.token(
                                line,
                                &literal(constant),
                                TokenKind::Literal,
                                shown.origin,
                                shown.basis,
                            );
                            return;
                        }
                        self.operand(line, v, min);
                        return;
                    }
                }
                _ => {}
            }
        }
        if operation {
            self.operation(line, id, min);
        } else {
            self.operand(line, id, min);
        }
    }

    /// A frame address inside a stack buffer of the readable-text layer:
    /// `buf_418` or `buf_418 + 2`.
    fn buffer_address(&mut self, line: &mut Line, id: ValueId, name: &str, offset: i64, min: u8) {
        let value = self.function.value(id);
        let parens = offset != 0 && ADD < min;
        if parens {
            line.text.push('(');
        }
        self.token_with(
            line,
            name,
            TokenKind::Local,
            value.origin,
            Basis::Assumed,
            None,
            None,
        );
        if offset != 0 {
            line.text.push_str(" + ");
            self.token(
                line,
                &literal(offset as u128),
                TokenKind::Literal,
                value.origin,
                value.basis,
            );
        }
        if parens {
            line.text.push(')');
        }
    }

    /// The readable-text layer's forms of an operation, when one applies:
    /// a frame address inside a stack buffer, an exact sign-extension idiom
    /// as the cast it is, an insertion into zero as the inserted field.
    fn readable_operation(&mut self, line: &mut Line, id: ValueId, min: u8) -> bool {
        let function = self.function;
        let value = function.value(id);
        if let Some((name, offset)) = self.types.and_then(|types| types.buffer(id)) {
            self.buffer_address(line, id, &name, offset, min);
            return true;
        }
        let tree = self.tree;
        if let Some((extended, from)) =
            super::readable_text::sign_extension(function, id, |v| tree.var(v).is_some())
        {
            self.sign_extension_text(line, id, extended, from, true);
            return true;
        }
        if let Op::Insert { lo, into, v } = value.op
            && matches!(value.bits, 32 | 64)
            && let Some(base) = self.constant(into)
            && self.tree.var(into).is_none()
        {
            let width = self.bits(v);
            if (is_standard(width) || width == 1) && width < value.bits {
                let keep = mask(value.bits) & !(mask(width) << lo);
                if base & keep == 0 {
                    // `(0 & m) | field` is the field.
                    self.cite(line, into);
                    match self.constant(v) {
                        Some(constant) => {
                            let field = function.value(v);
                            self.token(
                                line,
                                &literal((constant << lo) & mask(value.bits)),
                                TokenKind::Literal,
                                field.origin,
                                field.basis,
                            );
                        }
                        None => {
                            let parens = lo > 0 && SHIFT < min;
                            if parens {
                                line.text.push('(');
                            }
                            self.cast(line, id, &type_name(value.bits));
                            self.operand(line, v, UNARY);
                            if lo > 0 {
                                let _ = write!(line.text, " << {lo}");
                            }
                            if parens {
                                line.text.push(')');
                            }
                        }
                    }
                    return true;
                }
            }
        }
        false
    }

    /// The least precedence of the left operand of a bitwise operator:
    /// its own when the operand continues the chain, unary otherwise.
    fn chain(&self, op: BinaryOp, left: ValueId, precedence: u8) -> u8 {
        let continues = self.is_inline(left)
            && self.bits(left) >= 32
            && matches!(self.function.value(left).op, Op::Bin(inner, ..) if inner == op);
        if continues { precedence } else { UNARY }
    }

    fn binary(
        &mut self,
        line: &mut Line,
        id: ValueId,
        op: BinaryOp,
        a: ValueId,
        b: ValueId,
        min: u8,
    ) {
        let bits = self.bits(id);
        let count = self.constant(b);
        let x86_count = count.map(|count| count & if bits == 64 { 63 } else { 31 });
        // The operator C gives the exact result for, with its precedence
        // and the least precedence of each operand.
        let form: Option<(&str, u8, u8, u8)> = match op {
            BinaryOp::Add => Some(("+", ADD, ADD, MULTIPLY)),
            BinaryOp::Subtract => Some(("-", ADD, ADD, MULTIPLY)),
            BinaryOp::Multiply if bits >= 32 => Some(("*", MULTIPLY, MULTIPLY, UNARY)),
            // C ranks these below comparison, which invites misreading: an
            // operand is bracketed unless it is a chain of the same operator.
            BinaryOp::And => Some(("&", AND, self.chain(op, a, AND), UNARY)),
            BinaryOp::Or => Some(("|", OR, self.chain(op, a, OR), UNARY)),
            BinaryOp::Xor => Some(("^", XOR, self.chain(op, a, XOR), UNARY)),
            BinaryOp::ShiftLeft if count.is_some_and(|count| count < u128::from(bits)) => {
                Some(("<<", SHIFT, UNARY, UNARY))
            }
            BinaryOp::ShiftRight if count.is_some_and(|count| count < u128::from(bits)) => {
                Some((">>", SHIFT, UNARY, UNARY))
            }
            BinaryOp::X86ShiftLeft if x86_count.is_some_and(|count| count < u128::from(bits)) => {
                Some(("<<", SHIFT, UNARY, UNARY))
            }
            BinaryOp::X86ShiftRight if x86_count.is_some_and(|count| count < u128::from(bits)) => {
                Some((">>", SHIFT, UNARY, UNARY))
            }
            _ => None,
        };
        // An arithmetic right shift by a constant below the width is C's
        // `>>` of the signed type, read back as the unsigned value of the
        // same bits: `(uint32_t)((int32_t)x >> 1)` (the shift of a negative
        // value is arithmetic on every target zword decompiles).
        let arithmetic = match op {
            BinaryOp::ShiftArithmeticRight => count,
            BinaryOp::X86ShiftArithmeticRight => x86_count,
            _ => None,
        };
        if self.readable_structure
            && matches!(bits, 32 | 64)
            && let Some(count) = arithmetic.filter(|&count| count < u128::from(bits))
        {
            let parens = UNARY < min;
            if parens {
                line.text.push('(');
            }
            self.cast(line, id, &type_name(bits));
            line.text.push('(');
            self.signed_side(line, id, a, bits);
            let _ = write!(line.text, " >> {count})");
            if parens {
                line.text.push(')');
            }
            return;
        }
        // An x86 shift by a variable count shifts by the count modulo the
        // width: `x << (n & 0x3f)`, which C computes exactly for an
        // unsigned operand of the width. A count that is masked below the
        // width already prints as it is.
        let masked = matches!(self.function.value(b).op, Op::Bin(BinaryOp::And, _, mask)
            if self.constant(mask).is_some_and(|mask| mask < u128::from(bits)));
        if self.readable_structure
            && matches!(bits, 32 | 64)
            && count.is_none()
            && (matches!(
                op,
                BinaryOp::X86ShiftLeft
                    | BinaryOp::X86ShiftRight
                    | BinaryOp::X86ShiftArithmeticRight
            ) || masked
                && matches!(
                    op,
                    BinaryOp::ShiftLeft | BinaryOp::ShiftRight | BinaryOp::ShiftArithmeticRight
                ))
            && self.bits(a) == bits
            && self.bits(b) == bits
        {
            // The arithmetic shift is C's `>>` of the signed type, as above.
            let signed = matches!(
                op,
                BinaryOp::ShiftArithmeticRight | BinaryOp::X86ShiftArithmeticRight
            );
            let symbol = if matches!(op, BinaryOp::ShiftLeft | BinaryOp::X86ShiftLeft) {
                "<<"
            } else {
                ">>"
            };
            let parens = !signed && SHIFT < min || signed && UNARY < min;
            if parens {
                line.text.push('(');
            }
            // The cast makes the shifted operand unsigned of the width,
            // whatever type the text gives it.
            self.cast(line, id, &type_name(bits));
            if signed {
                line.text.push('(');
                self.cast(line, id, &format!("int{bits}_t"));
                self.signed_operand(line, a, bits);
            } else {
                self.operand(line, a, UNARY);
            }
            let _ = write!(line.text, " {symbol} ");
            if masked {
                self.operand(line, b, SHIFT + 1);
            } else {
                line.text.push('(');
                self.operand(line, b, AND + 1);
                let _ = write!(line.text, " & {:#x})", bits - 1);
            }
            if signed {
                line.text.push(')');
            }
            if parens {
                line.text.push(')');
            }
            return;
        }
        let one_bit_logic = bits == 1 && matches!(op, BinaryOp::And | BinaryOp::Or | BinaryOp::Xor);
        let exact = is_standard(bits) || bits == 128 || one_bit_logic;
        let Some((symbol, precedence, left, right)) = form.filter(|_| exact) else {
            let name = format!("__{}{bits}", snake(&format!("{op:?}")));
            self.call_like(line, id, &name, &[a, b]);
            return;
        };
        // C computes narrower operands as `int`: the cast restores the width.
        let narrow = bits == 8 || bits == 16;
        let parens = narrow || precedence < min;
        if narrow {
            self.cast(line, id, &type_name(bits));
        }
        if parens {
            line.text.push('(');
        }
        // The inferred-types layer: the cast of an 8- or 16-bit operation
        // whose low bits depend only on the low bits of its operands reads
        // those bits itself.
        let low = narrow
            && self.inferred()
            && matches!(
                op,
                BinaryOp::Add
                    | BinaryOp::Subtract
                    | BinaryOp::And
                    | BinaryOp::Or
                    | BinaryOp::Xor
                    | BinaryOp::ShiftLeft
                    | BinaryOp::X86ShiftLeft
            );
        // `x + 0xff..f8` reads better as `x - 8`, and is the same value.
        let half = 1u128 << (bits - 1);
        match (op, count) {
            (BinaryOp::Add, Some(constant)) if bits >= 8 && constant >= half => {
                let value = self.function.value(id);
                let negated = (mask(bits) - constant + 1) & mask(bits);
                let mut suffix = false;
                if low {
                    self.print_low(line, a, bits, left, false);
                } else {
                    let cast = !self.int_result(id) && self.negated_cast(bits, a, negated);
                    suffix = cast && self.unsigned_literal(op, bits, a, negated);
                    self.operand_as(line, a, bits, cast && !suffix, left);
                }
                line.text.push(' ');
                self.token(line, "-", TokenKind::Operator, value.origin, value.basis);
                line.text.push(' ');
                let constant_value = self.function.value(b);
                self.token(
                    line,
                    &literal(negated),
                    TokenKind::Literal,
                    constant_value.origin,
                    constant_value.basis,
                );
                if suffix {
                    line.text.push('u');
                }
            }
            (BinaryOp::X86ShiftLeft | BinaryOp::X86ShiftRight, _) => {
                let value = self.function.value(id);
                if low {
                    self.print_low(line, a, bits, left, false);
                } else {
                    let cast = self.single_cast(bits, a);
                    self.operand_as(line, a, bits, cast, left);
                }
                line.text.push(' ');
                self.token(line, symbol, TokenKind::Operator, value.origin, value.basis);
                line.text.push(' ');
                let constant_value = self.function.value(b);
                self.token(
                    line,
                    &literal(x86_count.unwrap_or(0)),
                    TokenKind::Literal,
                    constant_value.origin,
                    constant_value.basis,
                );
            }
            _ if !narrow
                && self.inferred()
                && self.widening(line, id, symbol, (a, left), (b, right)) => {}
            _ if low => {
                let value = self.function.value(id);
                self.print_low(line, a, bits, left, false);
                line.text.push(' ');
                self.token(line, symbol, TokenKind::Operator, value.origin, value.basis);
                line.text.push(' ');
                self.print_low(line, b, bits, right, false);
            }
            _ => self.infix(line, id, symbol, (a, left), (b, right)),
        }
        if parens {
            line.text.push(')');
        }
    }

    fn compare(
        &mut self,
        line: &mut Line,
        id: ValueId,
        pred: Pred,
        a: ValueId,
        b: ValueId,
        min: u8,
    ) {
        let bits = self.bits(a);
        let value = self.function.value(id);
        let signed = matches!(pred, Pred::Slt | Pred::Sle | Pred::Sgt | Pred::Sge);
        let equality = matches!(pred, Pred::Eq | Pred::Ne);
        let exact = if signed {
            is_standard(bits)
        } else {
            equality || is_standard(bits) || bits == 128
        };
        if !exact {
            let name = format!("__{}{bits}", snake(&format!("{pred:?}")));
            self.call_like(line, id, &name, &[a, b]);
            return;
        }
        let (symbol, precedence) = match pred {
            Pred::Eq => ("==", EQUAL),
            Pred::Ne => ("!=", EQUAL),
            Pred::Ult | Pred::Slt => ("<", RELATION),
            Pred::Ule | Pred::Sle => ("<=", RELATION),
            Pred::Ugt | Pred::Sgt => (">", RELATION),
            Pred::Uge | Pred::Sge => (">=", RELATION),
        };
        if self.sign_compare(line, id, pred, a, b, min) {
            return;
        }
        let parens = precedence < min;
        if parens {
            line.text.push('(');
        }
        // A character read through a `char *` compared with a printable
        // constant: the constant is the character.
        let saved_char = self.char_literal;
        if self
            .constant(b)
            .is_some_and(|constant| char_literal(constant).is_some())
            && self.tree.var(b).is_none()
            && self.is_character(a)
        {
            self.char_literal = Some(b);
        }
        if signed {
            let name = format!("int{bits}_t");
            if self.inferred()
                && (self.signed_already(a, bits) || self.promoted_nonnegative(a, bits))
            {
                self.cite(line, id);
            } else {
                self.cast(line, id, &name);
            }
            self.signed_operand(line, a, bits);
            line.text.push(' ');
            self.token(line, symbol, TokenKind::Operator, value.origin, value.basis);
            line.text.push(' ');
            match self.constant(b) {
                // A constant is printed as the signed number it stands for.
                Some(constant) => {
                    let text = match self.char_literal {
                        Some(shown) if shown == b => {
                            char_literal(constant).unwrap_or_else(|| signed_literal(constant, bits))
                        }
                        _ => signed_literal(constant, bits),
                    };
                    let constant_value = self.function.value(b);
                    self.token(
                        line,
                        &text,
                        TokenKind::Literal,
                        constant_value.origin,
                        constant_value.basis,
                    );
                }
                None => {
                    if self.inferred()
                        && (self.signed_already(b, bits) || self.promoted_nonnegative(b, bits))
                    {
                        self.cite(line, id);
                    } else {
                        self.cast(line, id, &name);
                    }
                    self.signed_operand(line, b, bits);
                }
            }
        } else if self.inferred() {
            // A typed pointer compared with 0 is compared as a pointer.
            let null = |side: ValueId| {
                self.tree.var(side).is_none()
                    && matches!(self.function.value(side).op, Op::Const(c) if c.get() == 0)
            };
            if equality && null(b) {
                self.pointer_ok = Some(a);
            }
            // `<` of a signed number compares it as one.
            if !equality && self.prints_signed(a) {
                self.operand_as(line, a, bits, true, ADD);
            } else if equality && self.equal_signed(a) {
                self.print_low(line, a, bits, ADD, false);
            } else {
                self.compared(line, a, ADD);
            }
            self.pointer_ok = None;
            line.text.push(' ');
            self.token(line, symbol, TokenKind::Operator, value.origin, value.basis);
            line.text.push(' ');
            if equality && null(a) {
                self.pointer_ok = Some(b);
            }
            // `<` of a signed number compares it as one.
            if !equality && self.prints_signed(b) {
                self.operand_as(line, b, bits, true, ADD);
            } else if equality && self.equal_signed(b) {
                self.print_low(line, b, bits, ADD, false);
            } else {
                self.compared(line, b, ADD);
            }
            self.pointer_ok = None;
        } else {
            self.infix(line, id, symbol, (a, ADD), (b, ADD));
        }
        self.char_literal = saved_char;
        if parens {
            line.text.push(')');
        }
    }

    /// Whether `id` is a character: a byte loaded (into a variable or not)
    /// through a pointer the library-types layer types `char *` or `const
    /// char *` (from a prototype the pointer is passed to or received
    /// from, whether or not the text declares it so), plus integers, or
    /// the zero or sign extension of one.
    fn is_character(&self, id: ValueId) -> bool {
        let function = self.function;
        let Some(types) = self.types else {
            return false;
        };
        // A variable holds the value it is named for: its operation still
        // says what that is.
        let mut id = id;
        while let Op::Ext { v, .. } = function.value(id).op {
            id = v;
        }
        if self.bits(id) != 8 {
            return false;
        }
        let Op::Load { addr, .. } = function.value(id).op else {
            return false;
        };
        let char_pointer = |pointer: ValueId| {
            types.value_type(pointer).is_some_and(|ty| {
                matches!(
                    ty.trim().trim_start_matches("const ").trim_end(),
                    "char *" | "char*"
                )
            })
        };
        // The pointer plus integers (C has no pointer + pointer).
        let mut work = vec![addr];
        let mut seen = 0;
        while let Some(pointer) = work.pop() {
            if char_pointer(pointer) {
                return true;
            }
            seen += 1;
            if seen < 8
                && let Op::Bin(BinaryOp::Add, x, y) = function.value(pointer).op
            {
                work.extend([x, y]);
            }
        }
        false
    }

    /// The operation of a value, parenthesised when it binds looser than
    /// `min`.
    fn operation(&mut self, line: &mut Line, id: ValueId, min: u8) {
        let integer = std::mem::replace(&mut self.integer128, false);
        let (start, tokens, pieces) = (line.text.len(), line.tokens.len(), line.pieces.len());
        self.operation_in(line, id, min);
        self.integer128 = integer;
        // Whatever form printed it, the operation binds as tightly as its
        // reader needs: a form that composed operators of its own without
        // asking for `min` (`(x >> 7) & 1` read as the left operand of
        // `<< 1`) is put in parentheses here.
        if min > TOP && text_precedence(&line.text[start..]) < min {
            parenthesize(line, start, tokens, pieces);
        }
    }

    fn operation_in(&mut self, line: &mut Line, id: ValueId, min: u8) {
        let function = self.function;
        let value = function.value(id);
        let bits = value.bits;
        // A load of a parameter's home slot reads its entry value.
        if let Some(&entry) = self.tree.homes.loads.get(&id)
            && let Op::Load { addr, .. } = value.op
        {
            self.cite(line, id);
            self.cite(line, addr);
            self.operand(line, entry, min);
            return;
        }
        if self.inferred() && self.pointer_step(line, id, min) {
            return;
        }
        // The address of a named frame slot passed to a call.
        if self.inferred()
            && let Some((index, named)) = self.decls.taken_slot(id)
        {
            // An array is passed as itself.
            let name = if named.array > 0 && named.structure.is_none() {
                named.name()
            } else {
                format!("&{}", named.name())
            };
            self.token(line, &name, TokenKind::Local, value.origin, value.basis);
            self.named_used[index] = true;
            return;
        }
        if self.floats
            && matches!(value.op, Op::Bin(..) | Op::Select { .. })
            && float::lane_bits(function, id).is_some()
            && self.lane_form_text(line, id, min)
        {
            return;
        }
        if self.readable_text && self.readable_operation(line, id, min) {
            return;
        }
        if bits == 128 && self.vector_operation(line, id) {
            return;
        }
        if bits == 128
            && matches!(
                value.op,
                Op::Bin(
                    BinaryOp::Or | BinaryOp::ShiftLeft | BinaryOp::ShiftRight,
                    ..
                ) | Op::Ext { .. }
                    | Op::Insert { .. }
            )
        {
            let outer = std::mem::replace(&mut self.lane_form, true);
            self.integer_operation(line, id, min);
            self.lane_form = outer;
            return;
        }
        self.integer_operation(line, id, min);
    }

    /// The operation of a value printed with C operators.
    fn integer_operation(&mut self, line: &mut Line, id: ValueId, min: u8) {
        let function = self.function;
        let value = function.value(id);
        let bits = value.bits;
        match &value.op {
            Op::Const(_) | Op::LiveIn(_) | Op::Unknown { .. } => {
                self.converted_leaf(line, id, min);
            }
            Op::Bin(op, a, b) => {
                // C's operators read a 128-bit value as `uint128_t`.
                let outer = std::mem::replace(&mut self.integer128, bits == 128);
                self.binary(line, id, *op, *a, *b, min);
                self.integer128 = outer;
            }
            Op::Cmp { pred, a, b } => {
                let wide = self.bits(*a) == 128;
                let outer = std::mem::replace(&mut self.integer128, wide);
                self.compare(line, id, *pred, *a, *b, min);
                self.integer128 = outer;
            }
            Op::Not(_) | Op::Extract { .. }
                if bits == 1 && self.sign_test(line, id, false, min) => {}
            Op::Not(v) | Op::Neg(v) => {
                let not = matches!(value.op, Op::Not(_));
                if bits == 1 && not {
                    self.token(line, "!", TokenKind::Operator, value.origin, value.basis);
                    self.integer_operand(line, *v, UNARY);
                } else if is_standard(bits) || bits == 128 {
                    let narrow = bits < 32;
                    if narrow {
                        self.cast(line, id, &type_name(bits));
                    }
                    let symbol = if not { "~" } else { "-" };
                    self.token(line, symbol, TokenKind::Operator, value.origin, value.basis);
                    if self.single_cast(bits, *v) {
                        self.cast(line, id, &type_name(bits));
                    }
                    self.integer_operand(line, *v, UNARY);
                } else {
                    let name = format!("__{}{bits}", if not { "not" } else { "neg" });
                    self.call_like(line, id, &name, &[*v]);
                }
            }
            Op::Ext { signed, v } => {
                let from = self.bits(*v);
                let wide = is_standard(bits) || bits == 128;
                // The inferred-types layer: an unsigned extension of an
                // unsigned extension is one extension.
                let chained = match function.value(*v).op {
                    Op::Ext {
                        signed: false,
                        v: inner,
                    } if !*signed
                        && self.inferred()
                        && self.tree.var(*v).is_none()
                        && (is_standard(self.bits(inner)) || self.bits(inner) == 1)
                        && is_standard(from) =>
                    {
                        Some(inner)
                    }
                    _ => None,
                };
                if let Some(inner) = chained.filter(|_| wide) {
                    self.cast(line, id, &type_name(bits));
                    self.cite(line, *v);
                    self.operand(line, inner, UNARY);
                } else if !*signed && wide && (is_standard(from) || from == 1) {
                    self.cast(line, id, &type_name(bits));
                    // `(uint64_t)` of a signed number extends its sign.
                    if from >= 32 && self.inferred() && self.prints_signed(*v) {
                        self.cast(line, id, &type_name(from));
                    }
                    self.operand(line, *v, UNARY);
                } else if *signed && wide && is_standard(from) {
                    self.cast(line, id, &type_name(bits));
                    if self.inferred() && self.signed_already(*v, from) {
                        self.cite(line, id);
                        self.signed_operand(line, *v, from);
                    } else {
                        self.cast(line, id, &format!("int{from}_t"));
                        self.operand(line, *v, UNARY);
                    }
                } else {
                    let name = format!("__{}{from}_{bits}", if *signed { "sext" } else { "zext" });
                    self.call_like(line, id, &name, &[*v]);
                }
            }
            Op::Extract { .. } if self.vector_low_integer(line, id) => {}
            Op::Extract { lo: 0, .. } if self.inferred() && self.inferred_cut(line, id, min) => {}
            Op::Extract { lo, v } => {
                let from = self.bits(*v);
                let source = is_standard(from) || from == 128;
                if is_standard(bits) && source && *lo == 0 {
                    self.cast(line, id, &type_name(bits));
                    self.integer_operand(line, *v, UNARY);
                } else if is_standard(bits) && source && from >= 32 {
                    self.cast(line, id, &type_name(bits));
                    line.text.push('(');
                    if self.single_cast(from, *v) {
                        self.cast(line, id, &type_name(from));
                    }
                    self.integer_operand(line, *v, UNARY);
                    line.text.push(' ');
                    self.token(line, ">>", TokenKind::Operator, value.origin, value.basis);
                    let _ = write!(line.text, " {lo})");
                } else if bits == 1 && source && from >= 32 {
                    let parens = AND < min;
                    if parens {
                        line.text.push('(');
                    }
                    if *lo == 0 {
                        self.integer_operand(line, *v, UNARY);
                    } else {
                        line.text.push('(');
                        if self.single_cast(from, *v) {
                            self.cast(line, id, &type_name(from));
                        }
                        self.integer_operand(line, *v, UNARY);
                        line.text.push(' ');
                        self.token(line, ">>", TokenKind::Operator, value.origin, value.basis);
                        let _ = write!(line.text, " {lo})");
                    }
                    line.text.push(' ');
                    self.token(line, "&", TokenKind::Operator, value.origin, value.basis);
                    line.text.push_str(" 1");
                    if parens {
                        line.text.push(')');
                    }
                } else {
                    let name = format!("__extract{from}_{bits}_at{lo}");
                    self.call_like(line, id, &name, &[*v]);
                }
            }
            Op::Insert { lo, into, v } => {
                let width = self.bits(*v);
                if matches!(bits, 32 | 64) && (is_standard(width) || width == 1) && width < bits {
                    let parens = OR < min;
                    if parens {
                        line.text.push('(');
                    }
                    let keep = mask(bits) & !(mask(width) << lo);
                    line.text.push('(');
                    self.operand(line, *into, UNARY);
                    line.text.push(' ');
                    self.token(line, "&", TokenKind::Operator, value.origin, value.basis);
                    let _ = write!(line.text, " {}) ", literal(keep));
                    self.token(line, "|", TokenKind::Operator, value.origin, value.basis);
                    line.text.push(' ');
                    if let Some(constant) = self.constant(*v) {
                        // A constant field is printed in place.
                        let field = self.function.value(*v);
                        self.token(
                            line,
                            &literal(constant << lo),
                            TokenKind::Literal,
                            field.origin,
                            field.basis,
                        );
                    } else if *lo == 0
                        && let Some(root) = self.field_root(*v)
                    {
                        // The cast-types layer: C converts a field printed
                        // as an unsigned or non-negative value to the
                        // operation's unsigned type by zero extension.
                        self.cite(line, id);
                        self.print_zext_chain(line, *v, root, UNARY);
                    } else {
                        if *lo > 0 {
                            line.text.push('(');
                        }
                        self.cast(line, id, &type_name(bits));
                        self.operand(line, *v, UNARY);
                        if *lo > 0 {
                            let _ = write!(line.text, " << {lo})");
                        }
                    }
                    if parens {
                        line.text.push(')');
                    }
                } else {
                    let name = format!("__insert{width}_into{bits}_at{lo}");
                    let mark = if *lo == 0 {
                        Some(self.lane_insert(id, *into, *v))
                    } else {
                        None
                    };
                    self.call_like(line, id, &name, &[*into, *v]);
                    if let Some(mark) = mark {
                        self.lane_read_done(mark);
                    }
                }
            }
            Op::Flags {
                rule,
                op,
                a,
                b,
                prev,
            } => {
                let name = format!(
                    "__flags_{}_{}{bits}",
                    snake(&format!("{rule:?}")),
                    snake(&format!("{op:?}"))
                );
                let mut args = vec![*a, *b];
                args.extend(*prev);
                self.call_like(line, id, &name, &args);
            }
            Op::FlagBit { which, flags } => {
                let name = format!("__flag_{}", snake(&format!("{which:?}")));
                self.call_like(line, id, &name, &[*flags]);
            }
            Op::Cond {
                cc: CondCode::X86(code),
                flags,
            } if self.memcmp.contains_key(flags) => {
                let (symbol, precedence) = match code {
                    X86Cc::E => ("==", EQUAL),
                    X86Cc::Ne => ("!=", EQUAL),
                    X86Cc::A => (">", RELATION),
                    X86Cc::Ae => (">=", RELATION),
                    X86Cc::B => ("<", RELATION),
                    _ => ("<=", RELATION),
                };
                if precedence < min {
                    line.text.push('(');
                }
                self.operand(line, *flags, precedence + 1);
                let _ = write!(line.text, " {symbol} ");
                self.token(line, "0", TokenKind::Literal, value.origin, value.basis);
                if precedence < min {
                    line.text.push(')');
                }
            }
            Op::Cond { cc, flags } => {
                let name = match cc {
                    CondCode::X86(code) => format!("__x86_cond_{}", code.name()),
                    CondCode::Aarch64(code) => format!(
                        "__a64_cond_{}",
                        ARM_CONDITIONS.get(usize::from(*code)).unwrap_or(&"invalid")
                    ),
                    CondCode::Arm32(code) => format!(
                        "__arm_cond_{}",
                        ARM_CONDITIONS.get(usize::from(*code)).unwrap_or(&"invalid")
                    ),
                };
                self.call_like(line, id, &name, &[*flags]);
            }
            Op::FloatCmp { pred, .. } if self.float_relation(line, id, *pred, min) => {}
            Op::FloatCmp { pred, .. } => {
                let mut args = Vec::new();
                emit::printed_operands(function, self.calls, id, &mut args);
                let name = format!("__float_{}", snake(&format!("{pred:?}")));
                self.call_like(line, id, &name, &args);
            }
            Op::Select { c, t, f } => {
                // Two literal arms would give the expression the type C
                // gives the literals, `int` for small ones, and an
                // operator applied to it would compute at that type. The
                // cast states the width.
                let literal_arm = |id: ValueId| {
                    self.tree.var(id).is_none() && matches!(function.value(id).op, Op::Const(_))
                };
                let untyped =
                    (bits >= 32 && is_standard(bits) && literal_arm(*t) && literal_arm(*f))
                        || self.narrow_arms(bits, *t, *f);
                if untyped {
                    self.cast(line, id, &type_name(bits));
                }
                let parens = untyped || TERNARY < min;
                if parens {
                    line.text.push('(');
                }
                self.operand(line, *c, TERNARY + 1);
                line.text.push(' ');
                self.token(line, "?", TokenKind::Operator, value.origin, value.basis);
                line.text.push(' ');
                self.operand(line, *t, TERNARY + 1);
                line.text.push_str(" : ");
                self.operand(line, *f, TERNARY + 1);
                if parens {
                    line.text.push(')');
                }
            }
            Op::Load { addr, .. } => {
                // In big-endian code `*(T*)p` reads in the target's byte
                // order; a load the IR keeps in little-endian order (one
                // whose value is not swapped where it is printed) says so.
                if bits > 8 && is_standard(bits) && emit::big_endian_memory(self.summary.convention)
                {
                    let name = format!("__load_le{bits}");
                    line.accesses.push(function.value(id).origin);
                    self.call_like(line, id, &name, &[*addr]);
                } else if is_standard(bits) || bits == 128 {
                    self.dereference(line, id, bits, *addr);
                } else {
                    let name = format!("__load{bits}");
                    line.accesses.push(function.value(id).origin);
                    self.call_like(line, id, &name, &[*addr]);
                }
            }
            Op::Intrinsic { .. } if self.float_operation(line, id, min) => {}
            Op::Intrinsic { .. } if self.vector_move_mask(line, id) => {}
            Op::Intrinsic { name, .. } => {
                // Big-endian code: a swapped little-endian load printed in
                // place is a load in the target's byte order.
                let target_order_load = emit::big_endian_memory(self.summary.convention)
                    .then(|| emit::whole_byte_swap(function, id))
                    .flatten()
                    .filter(|&inner| self.tree.var(inner).is_none())
                    .and_then(|inner| match function.value(inner).op {
                        Op::Load { addr, .. } if function.value(inner).bits == bits => {
                            Some((inner, addr))
                        }
                        _ => None,
                    });
                if let Some((inner, addr)) = target_order_load {
                    self.dereference(line, inner, bits, addr);
                } else if let Some((signed, remainder, a, b)) = emit::x86_division(function, id)
                    && is_standard(bits)
                    && bits >= 32
                {
                    self.x86_division(line, id, signed, remainder, a, b, min);
                } else if let Some(divide) = emit::mips_division(function, id) {
                    self.mips_division(line, id, &divide);
                } else if let Some(&IntrinsicDef::Handed { at, var }) =
                    function.intrinsics.get(*name as usize)
                {
                    self.handed_over_or(line, id, at, var);
                } else {
                    let text = match function.intrinsics.get(*name as usize) {
                        Some(IntrinsicDef::Value {
                            op: super::hir::ValueOp::Aarch64Aes { op },
                        }) => format!("__aarch64_{}", op.mnemonic()),
                        Some(IntrinsicDef::Value {
                            op: super::hir::ValueOp::Aarch64Intrinsic { op },
                        }) => format!("__aarch64_{}", op.name()),
                        Some(IntrinsicDef::Value { op }) => format!("__{}_{bits}", label(op)),
                        _ => "__invalid_intrinsic".to_owned(),
                    };
                    let mut args = Vec::new();
                    emit::printed_operands(function, self.calls, id, &mut args);
                    self.call_like(line, id, &text, &args);
                }
            }
            Op::SlotAddr(slot) => {
                let text = format!("__slot_address({slot})");
                self.token(line, &text, TokenKind::Intrinsic, value.origin, value.basis);
            }
            // These are statements or results of statements, and have a
            // variable wherever something reads them.
            Op::Phi { .. }
            | Op::Store { .. }
            | Op::Aarch64DitWrite { .. }
            | Op::Call(_)
            | Op::CallResult { .. }
            | Op::Result { .. }
            | Op::OpaqueEffect { .. } => self.token(
                line,
                "__invalid_operand",
                TokenKind::Unknown,
                value.origin,
                Basis::Unknown,
            ),
        }
    }

    /// `a / b` or `a % b` of unsigned operands, and
    /// `(uint32_t)((int32_t)a / (int32_t)b)` of signed ones, as the
    /// arithmetic right shift prints.
    #[allow(clippy::too_many_arguments)]
    fn x86_division(
        &mut self,
        line: &mut Line,
        id: ValueId,
        signed: bool,
        remainder: bool,
        a: ValueId,
        b: ValueId,
        min: u8,
    ) {
        let value = self.function.value(id);
        let (origin, basis) = (value.origin, value.basis);
        let bits = self.bits(id);
        let symbol = if remainder { "%" } else { "/" };
        if signed {
            let parens = UNARY < min;
            if parens {
                line.text.push('(');
            }
            self.cast(line, id, &type_name(bits));
            line.text.push('(');
            self.signed_side(line, id, a, bits);
            line.text.push(' ');
            self.token(line, symbol, TokenKind::Operator, origin, basis);
            line.text.push(' ');
            // A positive constant divisor is the same `int` literal.
            if self
                .constant(b)
                .is_some_and(|divisor| divisor >> (bits - 1) == 0)
            {
                self.operand(line, b, UNARY);
            } else {
                self.signed_side(line, id, b, bits);
            }
            line.text.push(')');
            if parens {
                line.text.push(')');
            }
            return;
        }
        let parens = MULTIPLY < min;
        if parens {
            line.text.push('(');
        }
        // C divides two `int`s, and an `int` by a literal, as signed numbers.
        let (left, right) = self.unsigned_casts(bits, a, b);
        self.operand_as(line, a, bits, left, MULTIPLY);
        line.text.push(' ');
        self.token(line, symbol, TokenKind::Operator, origin, basis);
        line.text.push(' ');
        self.operand_as(line, b, bits, right, UNARY);
        if parens {
            line.text.push(')');
        }
    }

    fn mips_division(&mut self, line: &mut Line, id: ValueId, divide: &emit::RenderedMipsDivision) {
        let value = self.function.value(id);
        if divide.guarded() {
            line.text.push('(');
        }
        if divide.check_zero {
            self.operand(line, divide.right, RELATION);
            line.text.push_str(" == 0");
            if divide.check_overflow {
                line.text.push_str(" || ");
            }
        }
        if divide.check_overflow {
            line.text.push('(');
            self.operand(line, divide.left, RELATION);
            line.text.push_str(" == 0x80000000 && ");
            self.operand(line, divide.right, RELATION);
            line.text.push_str(" == 0xffffffff)");
        }
        if divide.guarded() {
            line.text.push_str(" ? ");
        }
        if divide.guarded() || divide.undefined {
            if !std::mem::replace(&mut self.unknown_seen[id as usize], true) {
                self.stats.live_unknowns += 1;
            }
            let name = if divide.remainder {
                "__unmodeled_mips_remainder"
            } else {
                "__unmodeled_mips_quotient"
            };
            self.token(line, name, TokenKind::Unknown, value.origin, Basis::Unknown);
            line.text.push('(');
            self.operand(line, divide.left, TERNARY + 1);
            line.text.push_str(", ");
            self.operand(line, divide.right, TERNARY + 1);
            line.text.push(')');
            if divide.undefined {
                return;
            }
            line.text.push_str(" : ");
        }
        // Cast to the target's operand type before the operator, then return
        // its 32-bit pattern. The enclosing conditional guards C's exceptional
        // division inputs even if this expression is assigned to a temporary.
        let operand_type = if divide.signed { "int32_t" } else { "uint32_t" };
        self.cast(line, id, "uint32_t");
        line.text.push('(');
        self.cast(line, id, operand_type);
        self.operand(line, divide.left, UNARY);
        line.text.push(' ');
        self.token(
            line,
            if divide.remainder { "%" } else { "/" },
            TokenKind::Operator,
            value.origin,
            value.basis,
        );
        line.text.push(' ');
        self.cast(line, id, operand_type);
        self.operand(line, divide.right, UNARY);
        line.text.push(')');
        if divide.guarded() {
            line.text.push(')');
        }
    }

    /// `*(type*)address` as a token of the load or store `id`.
    fn dereference(&mut self, line: &mut Line, id: ValueId, bits: u16, address: ValueId) {
        let value = self.function.value(id);
        // A load of a parameter's home slot, whose store is not shown, is
        // the parameter: `__double_from_bits(rdx)` where a lane is read.
        if let Some(&entry) = self.tree.homes.loads.get(&id) {
            self.cite(line, address);
            match self.deref_float.take() {
                Some(lane) => {
                    let name = float::from_bits_helper(lane);
                    self.token(line, name, TokenKind::Intrinsic, value.origin, value.basis);
                    line.text.push('(');
                    self.operand(line, entry, TOP);
                    line.text.push(')');
                }
                None => {
                    self.cite(line, id);
                    self.operand(line, entry, UNARY);
                }
            }
            return;
        }
        line.accesses.push(value.origin);
        // A lane read or written through a named object is that object's
        // bits read as the lane type (`*(float*)&local_18`); a lane
        // through any other address is a `float *` dereference.
        // A vector is accessed as its type where the instruction requires
        // an aligned address (MOVAPS, an SSE operand: `*(__m128*)rcx`), as
        // the unaligned form of its type otherwise (MOVUPS, MOVDQU:
        // `*(__m128_u*)rcx`).
        let lane = self.deref_float.take();
        // A vector of read-only data: its value, with its address.
        if lane.is_none()
            && bits == 128
            && matches!(value.op, Op::Load { .. })
            && let Some(constant) = self.function.read_only.get(&id).copied()
            && let domain = self.deref_vector
            && (domain.is_some() || self.floats)
        {
            self.deref_vector = None;
            self.read_only_literal = true;
            self.cite(line, address);
            let text = match domain {
                Some(domain) => vector::vector_constant(constant, domain),
                None if constant == 0 => "0".to_owned(),
                None => format!("(uint128_t){}", vector::copied_constant(constant)),
            };
            self.token(line, &text, TokenKind::Literal, value.origin, value.basis);
            if let Some(address) = self.constant_address(address) {
                let _ = write!(line.text, " /* {address:#x} */");
            }
            return;
        }
        let place = self.lane_place(id, bits, address);
        let declared = place.and_then(|place| self.declared_lane(place));
        if let Some(place) = place {
            self.note_lane_place(place, id, lane);
        }
        // Half of one, or a scalar loaded into a register of them, that is
        // only moved: its bits, with its address.
        if lane.is_none()
            && self.deref_vector.is_none()
            && self.floats
            && matches!(bits, 32 | 64)
            && matches!(value.op, Op::Load { .. })
            && let Some(constant) = self.function.read_only.get(&id).copied()
            && let Some(from) = self.constant_address(address)
            && let Some(scalar) = self.vector_register_load(value.origin)
        {
            self.read_only_literal = true;
            self.cite(line, address);
            let number = scalar
                .filter(|&size| size == bits && vector::ordinary_number(constant, bits))
                .and_then(|_| float::float_literal(constant, bits));
            let helper = number.is_some().then(|| float::bits_helper(bits));
            if let Some(helper) = helper {
                self.token(
                    line,
                    helper,
                    TokenKind::Intrinsic,
                    value.origin,
                    value.basis,
                );
                line.text.push('(');
            }
            let text = number.unwrap_or_else(|| literal(constant));
            self.token(line, &text, TokenKind::Literal, value.origin, value.basis);
            let _ = write!(line.text, " /* {from:#x} */");
            if helper.is_some() {
                line.text.push(')');
            }
            return;
        }
        let float = lane.map(float::float_type).or_else(|| {
            self.deref_vector.take().map(|domain| {
                if self.vector_access_aligned(value.origin) {
                    domain.type_name()
                } else {
                    domain.unaligned_name()
                }
            })
        });
        // A place declared `float` is read and written as its bits through
        // a pointer to the integer (`*(uint32_t*)&local_18`).
        let float_prefix = |printer: &mut Self, line: &mut Line| {
            let text = match (float, declared) {
                (Some(_), Some(_)) if lane == declared => return,
                (Some(float), _) => format!("*({float}*)&"),
                (None, Some(_)) => format!("*({}*)&", type_name(bits)),
                (None, None) => return,
            };
            printer.token(line, &text, TokenKind::Operator, value.origin, value.basis);
        };
        // An access that needs no conversion, or one to the place's bits.
        let named = !matches!(place, Some(lanes::LanePlace::Frame(..)));
        let direct = float.is_none() || (named && lane.is_some() && lane == declared);
        // The struct-types layer: a field of a frame object laid out as a
        // structure.
        if self.inferred()
            && let Some(&(index, offset)) = self.decls.frame_fields.get(&address)
            && let Some(named) = self.decls.named.get(index)
            && let Some(structure) = named
                .structure
                .and_then(|structure| self.decls.structs.get(usize::from(structure)))
            && structure
                .fields
                .iter()
                .any(|field| field.offset == offset && field.bits == bits)
        {
            let name = named.name();
            let field = format!("field_{offset:x}");
            // A load the layer types as a pointer's value is that pointer.
            if float.is_none()
                && let Some(spelling) = self.pointer_load_type(id)
            {
                self.cast(line, id, &spelling);
            }
            float_prefix(self, line);
            self.cite(line, address);
            self.token(line, &name, TokenKind::Local, value.origin, value.basis);
            self.token(line, ".", TokenKind::Operator, value.origin, value.basis);
            self.token(line, &field, TokenKind::Field, value.origin, Basis::Assumed);
            self.named_used[index] = true;
            return;
        }
        // An incoming stack argument the header declares: a load narrower
        // than the parameter reads its low bits.
        if self.inferred()
            && let Some(param) = self.decls.stack_params.access(id)
        {
            let name = param.name.clone();
            // A load the layer types as a pointer's value is that pointer.
            if float.is_some() || declared.is_some() {
                if float.is_none()
                    && let Some(spelling) = self.pointer_load_type(id)
                {
                    self.cast(line, id, &spelling);
                }
                float_prefix(self, line);
            } else if let Some(spelling) = self.pointer_load_type(id) {
                self.cast(line, id, &spelling);
            } else if bits < param.bits {
                self.cast(line, id, &type_name(bits));
            }
            self.cite(line, address);
            self.token(line, &name, TokenKind::Param, value.origin, value.basis);
            return;
        }
        if float.is_none()
            && let Some((base, field)) = self.types.and_then(|types| types.field(address, bits))
            && !(self.array_types
                && self.tree.var(base).is_none()
                && matches!(self.function.value(base).op, Op::Bin(..)))
        {
            // `->` cites the address computation the field name replaces, or
            // the load where the pointer itself is the address.
            let computed = if self.function.value(address).op.is_leaf() {
                value
            } else {
                self.function.value(address)
            };
            self.operand(line, base, PRIMARY);
            self.token(
                line,
                "->",
                TokenKind::Operator,
                computed.origin,
                computed.basis,
            );
            self.token(
                line,
                &field[2..],
                TokenKind::Field,
                value.origin,
                Basis::Assumed,
            );
            return;
        }
        // A field of a structure the struct-types layer recovered.
        if self.inferred()
            && direct
            && let Some((base, index, field)) = self.decls.struct_field(address, bits)
            && self.struct_pointer(base) == Some(index as u16)
        {
            let computed = if self.function.value(address).op.is_leaf() {
                value
            } else {
                self.function.value(address)
            };
            // One of an array of lanes: `p[3]`; as its bits,
            // `*(uint32_t*)&p[3]`.
            if let Some(own) = self.declared_lane(lanes::LanePlace::Elements(index)) {
                float_prefix(self, line);
                self.cite(line, address);
                self.pointer_ok = Some(base);
                self.operand(line, base, PRIMARY);
                self.pointer_ok = None;
                line.text.push('[');
                let text = literal(u128::from(field.offset / u64::from(own / 8)));
                self.token(
                    line,
                    &text,
                    TokenKind::Literal,
                    computed.origin,
                    computed.basis,
                );
                self.token(line, "]", TokenKind::Operator, value.origin, value.basis);
                return;
            }
            float_prefix(self, line);
            self.pointer_ok = Some(base);
            self.operand(line, base, PRIMARY);
            self.pointer_ok = None;
            self.token(
                line,
                "->",
                TokenKind::Operator,
                computed.origin,
                computed.basis,
            );
            self.token(
                line,
                &field.name(),
                TokenKind::Field,
                value.origin,
                Basis::Assumed,
            );
            return;
        }
        // An element of an array at a fixed address (array-types layer).
        if self.inferred()
            && direct
            && let Some(&(array, element)) = self.decls.array_at.get(&address)
        {
            float_prefix(self, line);
            let computed = self.function.value(address);
            let base = self.decls.global_arrays[array].0;
            self.token(
                line,
                &format!("g_{base:x}"),
                TokenKind::Global,
                computed.origin,
                computed.basis,
            );
            if let Op::Bin(_, a, b) = computed.op {
                // The constant and the scaling C makes by itself.
                self.cite(line, a);
                self.cite(line, b);
            }
            line.text.push('[');
            self.operand(line, element, TOP);
            self.token(line, "]", TokenKind::Operator, value.origin, value.basis);
            self.arrays_used[array] = true;
            return;
        }
        // A frame slot or a global the inferred-types layer names. Every
        // access of a named slot prints its name, or the text would read
        // memory its own variable stands for: a load the layer types as a
        // pointer's value converts the name to that pointer.
        if self.inferred()
            && let Some((index, named)) = self.decls.named_access(address, bits)
        {
            let name = named.name();
            let kind = match named.place {
                super::inferred_types::Place::Frame(_) => TokenKind::Local,
                super::inferred_types::Place::Global(_) => TokenKind::Global,
            };
            if float.is_none()
                && !self.decls.named_pointers.contains(&id)
                && let Some(spelling) = self.pointer_load_type(id)
            {
                self.cast(line, id, &spelling);
            }
            float_prefix(self, line);
            self.cite(line, address);
            self.token(line, &name, kind, value.origin, value.basis);
            self.named_used[index] = true;
            return;
        }
        // An element of lanes read or written as its bits is one through a
        // pointer to the integer (`*(uint32_t*)(p + 3)`).
        if self.inferred()
            && direct
            && lane == declared
            && !self.decls.pointer_loads.contains_key(&id)
            && self.typed_dereference(line, id, bits, address)
        {
            return;
        }
        if self.exact_casts
            && float.is_none()
            && !self.decls.pointer_loads.contains_key(&id)
            && self.library_dereference(line, id, bits, address)
        {
            return;
        }
        let text = match self.pointer_load_type(id) {
            _ if float.is_some() => format!("*({}*)", float.unwrap_or_default()),
            // The value of a pointer the inferred-types layer types.
            Some(spelling) if self.inferred() => format!("*({spelling}*)"),
            _ => format!("*({}*)", type_name(bits)),
        };
        self.token(line, &text, TokenKind::Operator, value.origin, value.basis);
        // The start of a stack buffer is a name (`readable_text`).
        let buffer_start = self.readable_text
            && self.tree.var(address).is_none()
            && self
                .types
                .and_then(|types| types.buffer(address))
                .is_some_and(|(_, offset)| offset == 0);
        // Bytes of a recovered structure that are no field of this access.
        if direct && self.exact_casts && self.structure_bytes(line, address) {
            return;
        }
        let simple = self.tree.var(address).is_some()
            || self.function.value(address).op.is_leaf()
            || buffer_start;
        // A typed pointer is an address as it is (`inferred_types`).
        self.pointer_ok = Some(address);
        if let Some(shown) = self.calls.constants.place(address) {
            // A data address the names layer names (`names::resolve`).
            let value = self.function.value(address);
            let (kind, entity) = super::literals::token_of(shown);
            let text = shown.text.clone();
            self.token_with(
                line,
                &text,
                kind,
                value.origin,
                value.basis.weakest(Basis::Assumed),
                entity,
                None,
            );
        } else if simple {
            self.operand(line, address, PRIMARY);
        } else {
            line.text.push('(');
            self.operand(line, address, TOP);
            line.text.push(')');
        }
        self.pointer_ok = None;
    }

    fn condition(&mut self, line: &mut Line, cond: Cond) {
        self.atom(line, cond, TOP);
    }

    /// A condition of a control line, recorded as one atom.
    fn atom(&mut self, line: &mut Line, cond: Cond, min: u8) {
        let start = line.text.len() as u32;
        // The second printing below substitutes what the first did.
        let before = self.record.then(|| {
            let riding = (self.riding.clone(), self.rode.clone());
            (self.folded.clone(), self.substitute, riding)
        });
        self.condition_at(line, cond, min);
        if let Some((folded, substitute, riding)) = before {
            let stats = self.stats;
            let end = line.text.len() as u32;
            let after = (
                std::mem::replace(&mut self.folded, folded),
                std::mem::replace(&mut self.substitute, substitute),
                std::mem::replace(&mut self.riding, riding.0),
                std::mem::replace(&mut self.rode, riding.1),
            );
            let plain = cond.negate.then(|| {
                let mut scratch = Line::new(0);
                let read = std::mem::take(&mut self.fold_read);
                self.condition_at(
                    &mut scratch,
                    Cond {
                        value: cond.value,
                        negate: false,
                    },
                    min,
                );
                self.fold_read = read;
                scratch.text
            });
            (self.folded, self.substitute, self.riding, self.rode) = after;
            self.stats = stats;
            let integer = matches!(self.function.value(cond.value).op, Op::Cmp { .. });
            line.pieces.push(Piece::Atom {
                cond,
                start,
                end,
                plain,
                integer,
            });
        }
    }

    /// A condition as an operand that binds at least as tightly as `min`.
    fn condition_at(&mut self, line: &mut Line, cond: Cond, min: u8) {
        if !cond.negate {
            self.operand(line, cond.value, min);
            return;
        }
        let value = self.function.value(cond.value);
        if self.is_inline(cond.value)
            && let Op::Cmp { pred, a, b } = value.op
        {
            let wide = self.bits(a) == 128;
            let outer = std::mem::replace(&mut self.integer128, wide);
            self.compare(line, cond.value, inverted(pred), a, b, min);
            self.integer128 = outer;
            return;
        }
        // The negation of a floating-point relation is the relation of the
        // other outcomes.
        if self.is_inline(cond.value)
            && let Op::FloatCmp { pred, .. } = value.op
            && self.float_relation(line, cond.value, pred.inverse(), min)
        {
            return;
        }
        if self.is_inline(cond.value)
            && self.bits(cond.value) == 1
            && self.sign_test(line, cond.value, true, min)
        {
            return;
        }
        self.token(line, "!", TokenKind::Operator, value.origin, value.basis);
        self.operand(line, cond.value, UNARY);
    }

    /// Conditions joined by `&&` and `||`, each citing its own branch.
    fn conditions(&mut self, line: &mut Line, test: &Test) {
        self.joined_conditions(line, test, TOP);
    }

    fn joined_conditions(&mut self, line: &mut Line, test: &Test, min: u8) {
        match test {
            Test::One { cond, pre, .. } => {
                let mut called = Vec::new();
                for statement in pre {
                    // A call printed in the condition runs when the test
                    // is reached, before it.
                    if let Stmt::Effect { value, binds } = statement
                        && self.condensed.folds(*value)
                    {
                        let bound = binds
                            .iter()
                            .find_map(|&bind| self.tree.var(bind).map(|var| (bind, var)));
                        match bound {
                            Some((bind, var)) => {
                                self.folded.push((var, *value, bind));
                                called.push(*value);
                            }
                            None => self.fold_failed = true,
                        }
                    } else if let Stmt::Assign { var, .. } = statement
                        && !self.silent(statement)
                    {
                        self.riding.push((*var, statement.clone()));
                    }
                    if self.record {
                        line.pieces.push(Piece::Stmt {
                            stmt: statement.clone(),
                            prefix: false,
                        });
                    }
                }
                self.atom(line, *cond, min);
                self.rode.clear();
                let missed = std::mem::take(&mut self.riding);
                self.ride_failed.extend(missed.iter().map(|&(var, _)| var));
                // One the condition did not print fails the fold.
                let before = self.folded.len();
                self.folded
                    .retain(|&(_, effect, _)| !called.contains(&effect));
                self.fold_failed |= self.folded.len() != before;
            }
            Test::Many { any, parts } => {
                for (index, part) in parts.iter().enumerate() {
                    if index > 0 {
                        line.text.push(' ');
                        let origin = self.end_origin(part.first_block());
                        let joiner = if *any { "||" } else { "&&" };
                        self.token(line, joiner, TokenKind::Operator, origin, Basis::Derived);
                        line.text.push(' ');
                    }
                    let nested = !matches!(part, Test::One { .. });
                    if nested {
                        line.text.push('(');
                    }
                    self.joined_conditions(line, part, LOGICAL);
                    if nested {
                        line.text.push(')');
                    }
                }
            }
            Test::Choice { cond, yes, no } => {
                for (part, joiner) in [(cond, None), (yes, Some("?")), (no, Some(":"))] {
                    if let Some(joiner) = joiner {
                        line.text.push(' ');
                        let origin = self.end_origin(cond.first_block());
                        self.token(line, joiner, TokenKind::Operator, origin, Basis::Derived);
                        line.text.push(' ');
                    }
                    let nested = !matches!(**part, Test::One { .. });
                    if nested {
                        line.text.push('(');
                    }
                    self.joined_conditions(line, part, LOGICAL);
                    if nested {
                        line.text.push(')');
                    }
                }
            }
        }
    }

    /// `name(args)` of a recovered call, or `(*target)(args)`.
    /// Whether the result `bind` of the call `id`, which the `float` or
    /// `double` variable `var` takes, is the callee's value of that type:
    /// a prototype declares the callee to return it
    /// (`RecoveredCall::scalar_result`), or a direct callee's own code leaves
    /// its value in XMM0 and no caller reads more than that lane
    /// (`Function::scalar_results`). That code does not say how wide the value
    /// is, and a caller may take the low half of a `double`: where the callee
    /// is stated to return the other type, the lane is not its value.
    fn scalar_result(
        &self,
        site: &super::hir::CallSite,
        id: ValueId,
        bind: ValueId,
        var: VarIx,
    ) -> bool {
        let Op::CallResult {
            loc: RetLoc::Live(register),
            ..
        } = self.function.value(bind).op
        else {
            return false;
        };
        let Some(call) = self.calls.of_value(id) else {
            return false;
        };
        self.floats
            && self.function.var_name(register) == "xmm0"
            && self
                .float_vars
                .get(var as usize)
                .copied()
                .flatten()
                .is_some_and(|bits| {
                    call.scalar_result == Some(bits)
                        || matches!(site.target, Target::Direct { address }
                            if self.function.scalar_results.contains(&(address, bits))
                                && call.stated_scalar().is_none_or(|stated| stated == bits))
                })
    }

    fn call(
        &mut self,
        line: &mut Line,
        call: &RecoveredCall,
        site_origin: OriginId,
        target: Target,
    ) {
        self.call_with(line, call, site_origin, target, &[]);
    }

    /// The mark for arguments a call is not known to take or not:
    /// `?`, or `...` where the count is not known at all.
    fn unknown_arguments(&mut self, line: &mut Line, call: &RecoveredCall, site_origin: OriginId) {
        if call.hide_arguments {
            self.token(line, "...", TokenKind::Unknown, site_origin, Basis::Unknown);
            line.text.push_str(" /* argument count unknown */");
        } else {
            self.token(line, "?", TokenKind::Unknown, site_origin, Basis::Unknown);
        }
    }

    /// Whether `call` was given an argument the text does not show
    /// ([`RecoveredCall::unshown_floats`], [`RecoveredCall::unshown_stack`]),
    /// and whether it stands past the shown `args`: under Microsoft x64 the
    /// XMM register of a position the list fills with the integer register
    /// is that argument or none, not a further one.
    fn unshown_arguments(
        &self,
        call: &RecoveredCall,
        args: &[super::calls::RecoveredArg],
    ) -> Option<bool> {
        if call.unshown_floats == 0 && !call.unshown_stack {
            return None;
        }
        let past = call.convention != Some(crate::ir::CallConvention::MicrosoftX64)
            || (args.len()..8).any(|register| call.unshown_floats & (1 << register) != 0);
        Some(call.unshown_stack || past)
    }

    /// Whether the header has every parameter the function's own symbols
    /// say it may take: no call hides another one.
    fn lists_own_parameters(&self) -> bool {
        let Some(own) = self.calls.own_arguments else {
            return false;
        };
        let (Some(most), Some(numbers), false) = (own.most, own.floats_most, own.by_value) else {
            return false;
        };
        let count = |integer: bool| {
            let registers = argument_registers(crate::ir::CallConvention::SysvAmd64);
            self.summary
                .params
                .iter()
                .filter(|param| match param.place {
                    ParamPlace::Register(_) => registers.contains(&param.name.as_str()) == integer,
                    ParamPlace::Stack { .. } => integer,
                })
                .count()
        };
        count(true) >= usize::from(most) && count(false) >= usize::from(numbers)
    }

    /// The positions of `call`'s arguments that are only possible
    /// (`RecoveredCall::possible`) and stand in a note after the list
    /// ([`Printer::possible_arguments`]): from the last one back, those the
    /// note can say with a name or a number. A value printed nowhere else
    /// (an expression, a call in the variable's place) keeps its place.
    fn noted_arguments(&self, call: &RecoveredCall, integer_args: usize) -> Vec<usize> {
        let args = call.displayed_arguments();
        let mut noted = Vec::new();
        if args.len() != call.args.len() {
            return noted;
        }
        for (end, count) in [integer_args, args.len()].into_iter().zip(call.possible) {
            let simple = |&index: &usize| {
                let id = args[index].value;
                match self.tree.var(id) {
                    Some(var) => {
                        !self.folded.iter().any(|&(folded, ..)| folded == var)
                            && self.substitute.is_none_or(|returned| returned.var() != var)
                    }
                    None => matches!(self.function.value(id).op, Op::LiveIn(_) | Op::Const(_)),
                }
            };
            noted.extend(
                (end.saturating_sub(count.into())..end)
                    .rev()
                    .take_while(simple),
            );
        }
        noted.sort_unstable();
        noted
    }

    /// The note `/* rsi, rdx=v4? */` after a call's arguments: the
    /// registers that may pass more of them, each with what it holds unless
    /// that is what the function received in it.
    fn possible_arguments(
        &mut self,
        line: &mut Line,
        args: &[super::calls::RecoveredArg],
        noted: &[usize],
        listed: bool,
        kept: &[std::ops::Range<usize>; 2],
        more: Option<&str>,
    ) {
        if noted.is_empty() && more.is_none() {
            return;
        }
        line.text.push_str(if listed { " /* " } else { "/* " });
        for (position, &index) in noted.iter().enumerate() {
            if position > 0 {
                line.text.push_str(", ");
            }
            self.stats.low_confidence_arguments += 1;
            let ArgPlace::Register(register) = args[index].place else {
                continue;
            };
            line.text.push_str(&self.function.var_name(register));
            let id = args[index].value;
            let value = self.function.value(id);
            // A number kept over the call is shown, and read, as the list
            // would show it.
            let waits = kept.iter().any(|range| range.contains(&index));
            if waits
                && let Some(lane) = args[index].float
                && lane != FloatLane::Register
                && !matches!(value.op, Op::LiveIn(var) if var == register)
            {
                line.text.push('=');
                self.number_operand(line, id, lane, TERNARY + 1);
                continue;
            }
            if let Some(var) = self.tree.var(id) {
                line.text.push('=');
                // The name of a vector register's variable in a comment
                // reads nothing: no type follows from it.
                let mark = self
                    .function
                    .var_name(register)
                    .starts_with("xmm")
                    .then(|| self.lane_read_as(id, lanes::LaneRead::Named));
                self.var_read(line, var, id);
                if let Some(mark) = mark {
                    self.lane_read_done(mark);
                }
                continue;
            }
            match value.op {
                Op::Const(constant) => {
                    line.text.push('=');
                    line.text.push_str(&literal(constant & mask(value.bits)));
                }
                Op::LiveIn(var) if var != register => {
                    line.text.push('=');
                    // The name alone: nothing of the register is read here.
                    let read = self.reads.params.get(&var).cloned();
                    self.leaf(line, id);
                    if waits && args[index].float.is_some() {
                        match read {
                            Some(read) => self.reads.params.insert(var, read),
                            None => self.reads.params.remove(&var),
                        };
                    }
                }
                _ => {}
            }
        }
        // Nothing but a stored value speaks for these
        // (`RecoveredCall::maybe_more`).
        if let Some(more) = more {
            if !noted.is_empty() {
                line.text.push_str(", ");
            }
            line.text.push_str(more);
        }
        line.text.push_str("? */");
    }

    /// The note `/* or xmm1=v4 */` after the argument at `index`, where the
    /// XMM register of its position may be the argument instead
    /// ([`RecoveredCall::rivals`]).
    fn rival_number(&mut self, line: &mut Line, call: &RecoveredCall, index: usize) {
        let Some((name, rival, lane)) = call.rivals.iter().find_map(|rival| {
            let ArgPlace::Register(var) = rival.place else {
                return None;
            };
            let name = self.function.var_name(var);
            let number = super::xmm_results::argument_register(&name)?;
            (usize::from(number) == index).then_some((name, rival.value, rival.float))
        }) else {
            return;
        };
        line.text.push_str(" /* or ");
        line.text.push_str(&name);
        let Some(lane) = lane else {
            line.text.push_str(" */");
            return;
        };
        let end = line.text.len();
        line.text.push('=');
        let start = line.text.len();
        self.number_operand(line, rival, lane, TERNARY + 1);
        // No comment stands in a comment: a constant's address goes, and
        // where more than that would, the register is named alone.
        if let Some(at) = line.text[start..].find("/*") {
            let whole = line.text.ends_with("*/") && line.text[start..].matches("/*").count() == 1;
            let keep = if whole { start + at } else { end };
            line.text.truncate(keep);
            line.text.truncate(line.text.trim_end().len());
            let length = line.text.len();
            line.tokens
                .retain(|token| token.start as usize + usize::from(token.len) <= length);
        }
        line.text.push_str(" */");
    }

    /// A call with `further` results, each written as `&register=var`
    /// after the arguments.
    fn call_with(
        &mut self,
        line: &mut Line,
        call: &RecoveredCall,
        site_origin: OriginId,
        target: Target,
        further: &[(ValueId, VarIx)],
    ) {
        self.record_call_site(line, call.instruction, target, call.tail);
        self.stats.calls += 1;
        if matches!(call.kind, CalleeKind::Import | CalleeKind::Symbol) {
            self.stats.named_calls += 1;
        }
        let args = call.displayed_arguments();
        if !args.is_empty() {
            self.stats.calls_with_arguments += 1;
        }
        let function = self.function;
        // The callee's name is read from the image for an import or a
        // symbol; `sub_<address>` restates the decoded target.
        let (kind, basis) = match call.kind {
            CalleeKind::Import => (TokenKind::Import, Basis::Observed),
            CalleeKind::Symbol => (TokenKind::Function, Basis::Observed),
            CalleeKind::Address | CalleeKind::Indirect => (TokenKind::Function, Basis::Derived),
        };
        let entity = match (call.kind, call.import, call.target) {
            (CalleeKind::Import, Some(import), _) => {
                function
                    .imports
                    .get(import as usize)
                    .map(|import| EntityRef::Address {
                        address: import.target.slot_address,
                    })
            }
            (_, _, Some(address)) => Some(EntityRef::Address { address }),
            _ => None,
        };
        // The convention is an assumption about the callee: the brackets
        // that hold the argument list carry it.
        let assumed = if call.convention.is_some() {
            Basis::Assumed
        } else {
            Basis::Derived
        };
        // A Control Flow Guard dispatch nothing names (row 81): a call
        // through the target the dispatcher is handed, not of the
        // dispatcher; the dispatcher is named in a note after the call.
        let dispatched = call.carried.filter(|_| call.cfg_dispatch);
        let carried = call.carried.filter(|_| !call.cfg_dispatch);
        match (&call.name, target) {
            (Some(_), _) if dispatched.is_some() => {
                let Some(target) = dispatched else {
                    unreachable!("checked by the guard")
                };
                line.text.push_str("(*");
                self.operand(line, target.value, UNARY);
                line.text.push(')');
                self.token_with(
                    line,
                    "(",
                    TokenKind::Punct,
                    site_origin,
                    assumed,
                    None,
                    call.assumption,
                );
            }
            (Some(name), _) => {
                self.token_with(line, name, kind, site_origin, basis, entity, None);
                // The instructions that computed a target the name
                // replaces are cited by the opening bracket.
                let origin = match target {
                    Target::Indirect { value } => function.value(value).origin,
                    Target::Direct { .. } => site_origin,
                };
                self.token_with(
                    line,
                    "(",
                    TokenKind::Punct,
                    origin,
                    assumed,
                    None,
                    call.assumption,
                );
            }
            (None, Target::Indirect { value }) => {
                line.text.push_str("(*");
                self.operand(line, value, UNARY);
                line.text.push(')');
                self.token_with(
                    line,
                    "(",
                    TokenKind::Punct,
                    site_origin,
                    assumed,
                    None,
                    call.assumption,
                );
            }
            (None, Target::Direct { address }) => {
                let name = format!("sub_{address:x}");
                self.token_with(line, &name, kind, site_origin, basis, entity, None);
                line.text.push('(');
            }
        }
        // System V floating-point arguments follow the others
        // (`calls::sysv_float_arguments`): integer arguments that are not
        // known are marked before them.
        let floats_last = call.convention == Some(crate::ir::CallConvention::SysvAmd64);
        let integer_args = if floats_last {
            args.iter()
                .position(|arg| arg.float.is_some())
                .unwrap_or(args.len())
        } else {
            args.len()
        };
        let unknown_arguments = self.explicit_call_arguments
            && (call.hide_arguments
                || call.incomplete_arguments
                || call.stale_stack
                || matches!(call.arity, Source::Unknown | Source::AbiDefault)
                || (call.arity == Source::Heuristic && integer_args == 0 && !call.takes_nothing));
        let noted = self.noted_arguments(call, integer_args);
        let shown = |index: usize| !noted.contains(&index);
        let mut listed = false;
        for (index, arg) in args.iter().enumerate() {
            if (index == integer_args && unknown_arguments || shown(index))
                && std::mem::replace(&mut listed, true)
            {
                line.text.push_str(", ");
            }
            if unknown_arguments && index == integer_args {
                self.unknown_arguments(line, call, site_origin);
                if shown(index) {
                    line.text.push_str(", ");
                }
            }
            if !shown(index) {
                continue;
            }
            // A Microsoft x64 position that may pass its XMM register
            // instead of the integer one the list holds: which one the
            // callee reads is not known (`RecoveredCall::undecided_positions`).
            if arg.float.is_none() && index < 4 && call.undecided_positions & (1 << index) != 0 {
                self.unknown_arguments(line, call, site_origin);
                continue;
            }
            if arg.confidence == Confidence::Low {
                self.stats.low_confidence_arguments += 1;
                line.text.push_str("/*?*/ ");
            }
            // A stack argument the caller wrote the low 32 bits of
            // (`RecoveredCall::low_stack`): the callee reads no more.
            if let Some(&(_, bits)) = call.low_stack.iter().find(|(at, _)| *at == index) {
                line.text.push_str(&format!("/*low {bits}*/ "));
            }
            // A floating-point argument: its lane, under the type the
            // width of the instruction that wrote it gives.
            if let Some(lane) = arg.float {
                let register = match arg.place {
                    ArgPlace::Register(var) => function.var_name(var),
                    ArgPlace::Stack { .. } => String::new(),
                };
                let origin = function.value(arg.value).origin;
                self.float_label(line, lane, &register, origin, call.assumption);
                self.number_operand(line, arg.value, lane, TERNARY + 1);
                continue;
            }
            // An Objective-C send prints its selector argument as the
            // selector's string literal (docs/pseudocode-semantics.md).
            if index == 1
                && let Some(selector) = &call.selector
            {
                let origin = function.value(arg.value).origin;
                let text = c_string_literal(selector);
                self.token_with(
                    line,
                    &text,
                    TokenKind::Literal,
                    origin,
                    Basis::Observed,
                    None,
                    None,
                );
                continue;
            }
            // A pointer to a string of a read-only string section prints
            // as the string, with the address it stands for after it.
            if let Some((_, string, wide)) = call
                .arg_strings
                .iter()
                .find(|(position, ..)| *position as usize == index)
                .filter(|_| !self.calls.constants.contains(arg.value))
            {
                let origin = function.value(arg.value).origin;
                let mut text = c_string_literal(string);
                if *wide {
                    text.insert(0, 'L');
                }
                self.token_with(
                    line,
                    &text,
                    TokenKind::Literal,
                    origin,
                    Basis::Observed,
                    None,
                    None,
                );
                if let Op::Const(address) = function.value(arg.value).op {
                    let _ = write!(line.text, " /* {address:#x} */");
                }
                continue;
            }
            // A typed pointer is passed as it is (`inferred_types`).
            self.pointer_ok = Some(arg.value);
            let start = line.text.len();
            let value = function.value(arg.value);
            let converts = self
                .types
                .is_none_or(|types| types.argument_converts(call.instruction, arg.value));
            let integer = self
                .types
                .is_some_and(|types| types.integer_argument(arg.value));
            let boolean = self
                .types
                .is_some_and(|types| types.bool_argument(call.instruction, arg.value));
            let string = (self.calls.constants.get(arg.value))
                .filter(|shown| !integer && shown.shape == super::literals::Shape::String)
                .and_then(|shown| {
                    let bare = without_integer_cast(&shown.text, value.bits)?;
                    Some((bare, shown))
                });
            if let Some((bare, shown)) = string {
                // Other uses of the constant take it as a number; a call
                // takes the string.
                let (kind, entity) = super::literals::token_of(shown);
                let comment = shown.comment.clone();
                self.token_with(
                    line,
                    bare,
                    kind,
                    value.origin,
                    value.basis.weakest(Basis::Assumed),
                    entity,
                    None,
                );
                line.text.push_str(&comment);
            } else if !integer && self.string_choice(line, arg.value, TERNARY, false) {
                // The propagated-types layer: a choice between two strings
                // passed where no prototype wants an integer.
            } else if boolean && value.class == Class::Int && value.bits > 8 {
                // A `bool` parameter: C converts the argument with `!= 0`,
                // the callee reads the low byte. The byte is passed.
                self.cast(line, arg.value, "uint8_t");
                self.give(line, arg.value, Dest::Other, UNARY, false);
            } else if self.exact_casts
                && self.narrowed_lane(arg.value).is_none()
                && !self
                    .types
                    .is_some_and(|types| types.named_argument(call.instruction, index))
                && let Some(register) = self.cut_register(arg.value)
            {
                // The low half of an XMM register: named alone, the register
                // would be an argument of sixteen bytes.
                let mark = self.lane_read_as(register, lanes::LaneRead::Moved(64));
                self.cast(line, arg.value, "uint64_t");
                self.operand(line, register, UNARY);
                self.lane_read_done(mark);
            } else if self.exact_casts && converts && value.class == Class::Int && value.bits == 64
            {
                // The exact-casts layer: an argument is its 64-bit register
                // as C converts the printed value to `uint64_t`.
                self.give(line, arg.value, Dest::Unsigned(64), TERNARY + 1, false);
            } else {
                self.operand(line, arg.value, TERNARY + 1);
            }
            self.pointer_ok = None;
            self.whole_register(line, start, arg.value);
            self.rival_number(line, call, index);
            if index == 0 && call.show_objc_receiver {
                line.text.push_str(" /* inferred receiver */");
            }
            // The data object a symbol table names at a constant argument.
            if let Some((_, name)) = call
                .arg_symbols
                .iter()
                .find(|(position, _)| *position as usize == index)
                .filter(|_| !self.calls.constants.contains(arg.value))
            {
                let _ = write!(line.text, " /* &{name} */");
            }
            // The class an argument's class reference names.
            if let Some((_, class)) = call
                .arg_classes
                .iter()
                .find(|(position, _)| *position as usize == index)
            {
                let _ = write!(line.text, " /* {} */", super::callees::c_identifier(class));
            }
        }
        if unknown_arguments && integer_args == args.len() {
            if listed {
                line.text.push_str(", ");
            }
            self.unknown_arguments(line, call, site_origin);
            listed = true;
        }
        // What the call was given and the text does not show: `?` after the
        // list, unless one stands there, and a note that names it.
        let unshown = self.unshown_arguments(call, args);
        if unshown.is_some_and(|further| further)
            && !(unknown_arguments && integer_args == args.len())
        {
            if listed {
                line.text.push_str(", ");
            }
            self.token(line, "?", TokenKind::Unknown, site_origin, Basis::Unknown);
            listed = true;
        }
        let kept = [(integer_args, call.kept[0]), (args.len(), call.kept[1])]
            .map(|(end, count)| end.saturating_sub(count.into())..end);
        self.possible_arguments(
            line,
            args,
            &noted,
            listed,
            &kept,
            call.maybe_more.as_deref(),
        );
        if unshown.is_some() {
            let mut places: Vec<String> = (0..8)
                .filter(|register| call.unshown_floats & (1 << register) != 0)
                .map(|register| format!("xmm{register}"))
                .collect();
            // The word in doubt is in the list where there is one.
            let listed_in_doubt = call.stack_count_in_doubt
                && (args.iter()).any(|arg| matches!(arg.place, ArgPlace::Stack { .. }));
            if call.unshown_stack && !unknown_arguments && !listed_in_doubt {
                places.push("stack argument".to_owned());
            }
            if !places.is_empty() {
                let _ = write!(line.text, " /* {} not shown */", places.join(", "));
            }
        }
        let has_arguments =
            !args.is_empty() || unknown_arguments || unshown.is_some_and(|further| further);
        // The return register is no argument of the convention: it is
        // shown under its name, after the arguments.
        if let Some(carried) = carried {
            if has_arguments {
                line.text.push_str(", ");
            }
            if let ArgPlace::Register(var) = carried.place {
                let _ = write!(line.text, "{}=", function.var_name(var));
            }
            self.operand(line, carried.value, TERNARY + 1);
        }
        let mut first = !has_arguments && carried.is_none();
        for &(bind, var) in further {
            let Op::CallResult {
                loc: RetLoc::Live(register),
                ..
            } = function.value(bind).op
            else {
                continue;
            };
            if !std::mem::replace(&mut first, false) {
                line.text.push_str(", ");
            }
            let _ = write!(line.text, "&{}=", function.var_name(register));
            self.var_read(line, var, bind);
        }
        if call.tail && !has_arguments && carried.is_none() {
            line.text.push_str("/* forwarded */");
        }
        self.token_with(
            line,
            ")",
            TokenKind::Punct,
            site_origin,
            assumed,
            None,
            call.assumption,
        );
        if self.explicit_call_arguments && call.arity == Source::Heuristic && !args.is_empty() {
            line.text.push_str(" /* arguments inferred */");
        }
        // The routine the instruction calls when the name is the target it
        // forwards to (a CFG dispatch).
        if dispatched.is_some()
            && let Some(name) = &call.name
        {
            let _ = write!(
                line.text,
                " /* via {}, the Control Flow Guard dispatch */",
                super::callees::c_identifier(name)
            );
        } else if let Some(via) = &call.via {
            let _ = write!(
                line.text,
                " /* via {} */",
                super::callees::c_identifier(via)
            );
        }
    }

    /// `__effect(reg=value, ...)` of an effect intrinsic: with `.reg` for
    /// one result, or `&reg=var` arguments for several.
    /// `folded`: printed in an operand's place, not as a statement.
    fn intrinsic_effect(
        &mut self,
        line: &mut Line,
        id: ValueId,
        results: &[(ValueId, VarIx)],
        folded: bool,
    ) {
        let function = self.function;
        let value = function.value(id);
        let Op::Intrinsic { name, args } = &value.op else {
            line.text.push_str("__invalid_intrinsic()");
            return;
        };
        let Some(IntrinsicDef::Effect {
            effect,
            reads,
            writes,
            ..
        }) = function.intrinsics.get(*name as usize)
        else {
            line.text.push_str("__invalid_intrinsic()");
            return;
        };
        let written = |bind: ValueId| {
            match function.value(bind).op {
                Op::Result { index, .. } => writes
                    .get(usize::from(index))
                    .map(|&var| function.var_name(var)),
                _ => None,
            }
            .unwrap_or_else(|| "result".to_owned())
        };
        // A cumulative floating-point status register (AArch64 FPSR, the
        // x86 MXCSR exception flags) that the effect reads only to add its
        // own exception flags to: when nothing reads the updated flags, the
        // old ones reach nothing the text shows, and they are not printed.
        let status_only = |var: super::hir::VarId| {
            matches!(function.var_name(var).as_str(), "fpsr" | "mxcsr_status")
                && writes.contains(&var)
                && !results.iter().any(|&(bind, _)| {
                    matches!(function.value(bind).op,
                        Op::Result { index, .. } if writes.get(usize::from(index)) == Some(&var))
                })
        };
        let vector_result = self.effect_vector.take();
        // A register's bits given to a variable of a vector type
        // (`__m128d v7 = (__m128d)__x86_...(...).xmm1;`).
        let vector_cast = |printer: &mut Self, line: &mut Line| {
            if let (Some(domain), [(bind, _)]) = (vector_result, results) {
                printer.cast(line, *bind, domain.type_name());
            }
        };
        // A fence as the builtin the image's compiler compiles to it: for
        // MFENCE the sequentially consistent thread fence of GCC and clang
        // (which a locked `or` of the stack also prints as) or MSVC's
        // `_mm_mfence`; LFENCE and SFENCE come only from their SSE
        // intrinsics.
        if let Effect::X86System { op } = effect.as_ref() {
            let msvc = self.summary.convention == Some(crate::ir::CallConvention::MicrosoftX64);
            let fence = match op {
                crate::ir::X86SystemOp::MemoryFence if !msvc => {
                    Some(("__atomic_thread_fence", "__ATOMIC_SEQ_CST"))
                }
                crate::ir::X86SystemOp::MemoryFence => Some(("_mm_mfence", "")),
                crate::ir::X86SystemOp::LoadFence => Some(("_mm_lfence", "")),
                crate::ir::X86SystemOp::StoreFence => Some(("_mm_sfence", "")),
                _ => None,
            };
            if let Some((fence, order)) = fence {
                self.token(line, fence, TokenKind::Intrinsic, value.origin, value.basis);
                line.text.push('(');
                line.text.push_str(order);
                line.text.push(')');
                return;
            }
        }
        if results.is_empty() && self.inline_memory(line, id, effect, reads, args) {
            return;
        }
        let mut first = true;
        if let Effect::X86BitCount {
            op,
            destination,
            source,
        } = effect.as_ref()
        {
            first = self.x86_bit_count(line, id, *op, destination, source, reads, args);
        } else if let Effect::SpuLocalStoreQuadword {
            address,
            lanes,
            store,
        } = effect.as_ref()
        {
            let name = if *store {
                "__spu_store_quadword"
            } else {
                "__spu_load_quadword"
            };
            self.token(line, name, TokenKind::Intrinsic, value.origin, value.basis);
            line.text.push('(');
            let read_of = |root: &str| {
                reads.iter().zip(args.iter()).find_map(|(&variable, &arg)| {
                    match &function.vars.get(usize::from(variable))?.variable {
                        Variable::Register { root: input } if input == root => Some(arg),
                        _ => None,
                    }
                })
            };
            self.spu_quadword_address(line, id, address, &read_of, 0);
            if *store {
                for lane in lanes.iter() {
                    line.text.push_str(", ");
                    if let Some(word) = read_of(&lane.root) {
                        self.operand(line, word, TERNARY + 1);
                    } else {
                        line.text.push_str("__invalid_intrinsic()");
                    }
                }
            }
            first = false;
        } else if let Effect::X86Float {
            op,
            bits,
            integer_bits,
            register,
            source,
            first: first_source,
        } = effect.as_ref()
        {
            if self.packed_conversion(line, id, effect.as_ref(), results)
                || self.rounding_conversion(line, id, effect.as_ref(), results, folded)
            {
                return;
            }
            vector_cast(self, line);
            let text = format!("__{}", label(effect.as_ref()));
            self.token(line, &text, TokenKind::Intrinsic, value.origin, value.basis);
            line.text.push('(');
            // The XMM register whose low lane is the left operand and keeps
            // its other lanes, and the MXCSR state; the source as `src=`.
            for (&var, &arg) in reads.iter().zip(args.iter()) {
                if function.value(arg).class == Class::Mem || status_only(var) {
                    continue;
                }
                let name = function.var_name(var);
                let shown = op
                    .read_root(register, first_source.as_deref())
                    .is_some_and(|read| name == *read)
                    || matches!(name.as_str(), "mxcsr" | "mxcsr_status");
                if !shown {
                    continue;
                }
                if !std::mem::replace(&mut first, false) {
                    line.text.push_str(", ");
                }
                let _ = write!(line.text, "{name}=");
                self.integer_operand(line, arg, TERNARY + 1);
            }
            let source_bits = op.source_bits(*bits, *integer_bits).unwrap_or(*bits);
            if self.source_operand(line, source, source_bits, reads, args, !first) {
                first = false;
            }
        } else if let Some((operand, bits)) = x86_wide_operand(effect.as_ref()) {
            // DIV, IDIV and one-operand MUL, IMUL whose operand is memory, a
            // high byte register or one of the accumulator registers: the
            // accumulator registers by name and the operand's value as
            // `src=`; the registers of its address are not operands.
            vector_cast(self, line);
            let text = format!("__{}", label(effect.as_ref()));
            self.token(line, &text, TokenKind::Intrinsic, value.origin, value.basis);
            line.text.push('(');
            for (&var, &arg) in reads.iter().zip(args.iter()) {
                let name = function.var_name(var);
                if function.value(arg).class == Class::Mem
                    || !(name == "rax" || (name == "rdx" && bits != 8))
                {
                    continue;
                }
                if !std::mem::replace(&mut first, false) {
                    line.text.push_str(", ");
                }
                let _ = write!(line.text, "{name}=");
                self.integer_operand(line, arg, TERNARY + 1);
            }
            if let IrValue::Read { location } = operand
                && let Location::Register { slice } = location.as_ref()
            {
                // AH, CH, DH or BH: bits 15:8 of the register; AX, DX: the
                // low bits.
                let root = Variable::Register {
                    root: slice.root.as_str().to_owned(),
                };
                if let Some(arg) = reads.iter().zip(args.iter()).find_map(|(&var, &arg)| {
                    (function.vars.get(usize::from(var)).map(|v| &v.variable) == Some(&root))
                        .then_some(arg)
                }) {
                    if !std::mem::replace(&mut first, false) {
                        line.text.push_str(", ");
                    }
                    if slice.low_bit == 8 {
                        line.text.push_str("src=(uint8_t)(");
                        self.integer_operand(line, arg, SHIFT);
                        line.text.push_str(" >> 8)");
                    } else if bits < 64 {
                        let _ = write!(line.text, "src=(uint{bits}_t)");
                        self.integer_operand(line, arg, UNARY);
                    } else {
                        line.text.push_str("src=");
                        self.integer_operand(line, arg, TERNARY + 1);
                    }
                }
            } else if self.source_operand(line, operand, bits, reads, args, !first) {
                first = false;
            }
        } else {
            vector_cast(self, line);
            let text = match effect.as_ref() {
                Effect::Aarch64System {
                    op,
                    name,
                    immediate,
                    ..
                } => op.intrinsic(name, *immediate),
                other => format!("__{}", label(other)),
            };
            self.token(line, &text, TokenKind::Intrinsic, value.origin, value.basis);
            line.text.push('(');
            for (&var, &arg) in reads.iter().zip(args.iter()) {
                if function.value(arg).class == Class::Mem || status_only(var) {
                    continue;
                }
                if !std::mem::replace(&mut first, false) {
                    line.text.push_str(", ");
                }
                let _ = write!(line.text, "{}=", function.var_name(var));
                self.integer_operand(line, arg, TERNARY + 1);
            }
        }
        if let Effect::Aarch64PointerAuth {
            modifier2: Some(second),
            ..
        } = effect.as_ref()
            && let IrValue::Constant {
                value: pc,
                bits: 64,
            } = second.as_ref()
        {
            if !std::mem::replace(&mut first, false) {
                line.text.push_str(", ");
            }
            line.text.push_str("pc_modifier=");
            self.token(
                line,
                &format!("{pc:#x}"),
                TokenKind::Literal,
                value.origin,
                value.basis,
            );
        }
        if results.len() > 1 {
            for &(bind, var) in results {
                if !std::mem::replace(&mut first, false) {
                    line.text.push_str(", ");
                }
                let _ = write!(line.text, "&{}=", written(bind));
                self.var_read(line, var, bind);
            }
            line.text.push(')');
        } else {
            line.text.push(')');
            if let Some(&(bind, _)) = results.first() {
                let _ = write!(line.text, ".{}", written(bind));
            }
        }
    }

    /// `memcmp(rsi, rdi, n)` for a `repz cmpsb` whose flags alone are read
    /// and only as the sign of that call ([`memcmp_compares`]).
    fn memcmp_call(&mut self, line: &mut Line, id: ValueId) {
        let function = self.function;
        let value = function.value(id);
        let Op::Intrinsic { name, args } = &value.op else {
            return;
        };
        let Some(IntrinsicDef::Effect { effect, reads, .. }) =
            function.intrinsics.get(*name as usize)
        else {
            return;
        };
        let bytes = match effect.as_ref() {
            Effect::X86String { element_bits, .. } => u128::from(element_bits / 8),
            _ => 1,
        };
        let read_of = |name: &str| {
            reads
                .iter()
                .zip(args.iter())
                .find_map(|(&var, &arg)| (function.var_name(var) == name).then_some(arg))
        };
        let (Some(first), Some(second), Some(count)) =
            (read_of("rsi"), read_of("rdi"), read_of("rcx"))
        else {
            return;
        };
        self.token(
            line,
            "memcmp",
            TokenKind::Intrinsic,
            value.origin,
            value.basis,
        );
        line.text.push('(');
        self.operand(line, first, TERNARY + 1);
        line.text.push_str(", ");
        self.operand(line, second, TERNARY + 1);
        line.text.push_str(", ");
        let count = (self.constant(count).unwrap_or(0) & mask(64)).wrapping_mul(bytes) & mask(64);
        self.token(
            line,
            &literal(count),
            TokenKind::Literal,
            value.origin,
            value.basis,
        );
        line.text.push(')');
        let suffix = match bytes {
            1 => "b",
            2 => "w",
            4 => "d",
            _ => "q",
        };
        self.trailing = Some(format!(" /* inline: repz cmps{suffix} */"));
    }

    /// The lines that give the registers a `rep stos` / `rep movs` leaves
    /// their values after the statement [`Self::inline_memory`] prints for
    /// it: RCX is 0 when the count runs out, RDI (and RSI) the address
    /// past the bytes written (read) when it and the count are a variable
    /// or a leaf. `None` when another result is read or the effect is no
    /// such instruction.
    fn inline_memory_results(
        &mut self,
        indent: usize,
        id: ValueId,
        results: &[(ValueId, VarIx)],
    ) -> Option<Vec<Line>> {
        use crate::ir::{X86Repeat, X86StringOp};
        let function = self.function;
        let value = function.value(id);
        let Op::Intrinsic { name, args } = &value.op else {
            return None;
        };
        let Some(IntrinsicDef::Effect {
            effect,
            reads,
            writes,
            ..
        }) = function.intrinsics.get(*name as usize)
        else {
            return None;
        };
        let Effect::X86String {
            op: op @ (X86StringOp::Store | X86StringOp::Move),
            element_bits,
            repeat: X86Repeat::Count,
        } = effect.as_ref()
        else {
            return None;
        };
        let read_of = |name: &str| {
            reads
                .iter()
                .zip(args.iter())
                .find_map(|(&var, &arg)| (function.var_name(var) == name).then_some(arg))
        };
        let simple = |v: ValueId| self.tree.var(v).is_some() || function.value(v).op.is_leaf();
        let count = read_of("rcx")?;
        let bytes = element_bits / 8;
        let mut lines = Vec::new();
        for &(bind, var) in results {
            let Op::Result { index, .. } = function.value(bind).op else {
                return None;
            };
            let register = function.var_name(*writes.get(usize::from(index))?);
            let start = match register.as_str() {
                "rcx" => None,
                "rdi" => Some(read_of("rdi")?),
                "rsi" if *op == X86StringOp::Move => Some(read_of("rsi")?),
                _ => return None,
            };
            // RCX is 0 whatever the count was; the address after the bytes
            // repeats the start and the count where it is read.
            if start.is_some_and(|start| !simple(start) || !simple(count)) {
                return None;
            }
            let mut line = Line::new(indent);
            if self.open_blocks.len() > 1 {
                self.declare_at_top(var);
            }
            let source = function.value(bind);
            self.var_write(&mut line, var, source.origin, source.basis);
            line.text.push_str(" = ");
            match start {
                None => self.token(
                    &mut line,
                    "0",
                    TokenKind::Literal,
                    source.origin,
                    source.basis,
                ),
                Some(start) => {
                    self.operand(&mut line, start, ADD);
                    line.text.push_str(" + ");
                    match self.constant(count) {
                        Some(elements) => self.token(
                            &mut line,
                            &literal(elements.wrapping_mul(u128::from(bytes)) & mask(64)),
                            TokenKind::Literal,
                            source.origin,
                            source.basis,
                        ),
                        None if bytes == 1 => self.operand(&mut line, count, ADD + 1),
                        None => {
                            self.operand(&mut line, count, MULTIPLY);
                            let _ = write!(line.text, " * {bytes}");
                        }
                    }
                }
            }
            line.text.push(';');
            lines.push(line);
        }
        Some(lines)
    }

    /// `rep stos` and `rep movs` with the direction flag clear (as the
    /// function received it, or cleared), whose
    /// updated registers nothing reads, as the `memset` / `memcpy` call
    /// with the same effect: `memset(dst, 0, 0x100) /* inline: rep stosq
    /// */`. `rep stos` of a wider element is a `memset` only when the
    /// element's bytes are one constant byte; a byte element stores the
    /// low byte of RAX. A forward `rep movs` copies element by element:
    /// where its ranges may overlap it is `memmove` or the intrinsic
    /// `__movsq(dst, src, count)` ([`super::inline_copy`]). Anything else
    /// keeps the effect form.
    fn inline_memory(
        &mut self,
        line: &mut Line,
        id: ValueId,
        effect: &Effect,
        reads: &[super::hir::VarId],
        args: &[ValueId],
    ) -> bool {
        use crate::ir::{X86Repeat, X86StringOp};
        let Effect::X86String {
            op,
            element_bits,
            repeat: X86Repeat::Count,
        } = effect
        else {
            return false;
        };
        if !matches!(op, X86StringOp::Store | X86StringOp::Move) {
            return false;
        }
        let function = self.function;
        let read_of = |name: &str| {
            reads
                .iter()
                .zip(args.iter())
                .find_map(|(&var, &arg)| (function.var_name(var) == name).then_some(arg))
        };
        // Clear on every path: set to 0 in the function, as the function
        // received it or as a call left it (both conventions clear it on
        // entry and on return).
        let clear = read_of("df").is_some_and(|df| direction_clear(function, df));
        if !clear {
            return false;
        }
        let (Some(count), Some(destination)) = (read_of("rcx"), read_of("rdi")) else {
            return false;
        };
        let bytes = u128::from(element_bits / 8);
        let value = function.value(id);
        let suffix = match element_bits {
            8 => "b",
            16 => "w",
            32 => "d",
            _ => "q",
        };
        let mut elements_of = false;
        let mut note = String::new();
        let name = match op {
            X86StringOp::Store => {
                let Some(fill) = read_of("rax") else {
                    return false;
                };
                let byte = match self.constant(fill) {
                    Some(constant) => {
                        let low = constant & 0xff;
                        let repeated = (0..bytes).fold(0u128, |all, _| (all << 8) | low);
                        if constant & mask(*element_bits) != repeated {
                            return false;
                        }
                        Some(low)
                    }
                    None if *element_bits == 8 => None,
                    None => return false,
                };
                self.token(
                    line,
                    "memset",
                    TokenKind::Intrinsic,
                    value.origin,
                    value.basis,
                );
                line.text.push('(');
                self.operand(line, destination, TERNARY + 1);
                line.text.push_str(", ");
                match byte {
                    Some(byte) => self.token(
                        line,
                        &literal(byte),
                        TokenKind::Literal,
                        value.origin,
                        value.basis,
                    ),
                    None => {
                        // An extension leaves the low byte as it was.
                        let mut fill = fill;
                        while self.tree.var(fill).is_none()
                            && let Op::Ext { v, .. } = function.value(fill).op
                            && self.bits(v) >= 8
                        {
                            fill = v;
                        }
                        if self.bits(fill) != 8 {
                            line.text.push_str("(uint8_t)");
                        }
                        self.operand(line, fill, UNARY);
                    }
                }
                "stos"
            }
            _ => {
                let Some(source) = read_of("rsi") else {
                    return false;
                };
                let copy = super::inline_copy::copy(
                    function,
                    destination,
                    source,
                    count,
                    u64::from(element_bits / 8),
                );
                let called = match copy {
                    Overlap::Apart => "memcpy".to_owned(),
                    Overlap::Down => "memmove".to_owned(),
                    Overlap::Repeats(_) | Overlap::Unknown => format!("__movs{suffix}"),
                };
                match copy {
                    Overlap::Apart | Overlap::Down => {}
                    Overlap::Repeats(distance) => {
                        elements_of = true;
                        note = format!(
                            ", element by element: the ranges overlap past {} bytes",
                            literal(u128::from(distance))
                        );
                    }
                    Overlap::Unknown => {
                        elements_of = true;
                        note = ", element by element: the ranges may overlap".to_owned();
                    }
                }
                self.token(
                    line,
                    &called,
                    TokenKind::Intrinsic,
                    value.origin,
                    value.basis,
                );
                line.text.push('(');
                self.operand(line, destination, TERNARY + 1);
                line.text.push_str(", ");
                self.operand(line, source, TERNARY + 1);
                "movs"
            }
        };
        line.text.push_str(", ");
        // The intrinsic counts elements, the C functions bytes.
        let bytes = if elements_of { 1 } else { bytes };
        match self.constant(count) {
            Some(elements) => self.token(
                line,
                &literal(elements.wrapping_mul(bytes) & mask(64)),
                TokenKind::Literal,
                value.origin,
                value.basis,
            ),
            None if bytes == 1 => self.operand(line, count, TERNARY + 1),
            None => {
                self.operand(line, count, MULTIPLY);
                let _ = write!(line.text, " * {bytes}");
            }
        }
        line.text.push(')');
        self.trailing = Some(format!(" /* inline: rep {name}{suffix}{note} */"));
        true
    }

    /// A packed conversion of an XMM register whose register result alone
    /// is read, under the MXCSR the function received, as the
    /// `<immintrin.h>` intrinsic of the instruction on the source register:
    /// `_mm_cvtepi32_ps(xmm1)`. A memory source keeps the effect form.
    fn packed_conversion(
        &mut self,
        line: &mut Line,
        id: ValueId,
        effect: &Effect,
        results: &[(ValueId, VarIx)],
    ) -> bool {
        use crate::ir::X86FloatOp;
        let Effect::X86Float {
            op,
            bits,
            register,
            source,
            ..
        } = effect
        else {
            return false;
        };
        let name = match (op, bits) {
            (X86FloatOp::PackedFromSigned, 32) => "_mm_cvtepi32_ps",
            (X86FloatOp::PackedFromSigned, 64) => "_mm_cvtepi32_pd",
            (X86FloatOp::PackedWiden, 64) => "_mm_cvtps_pd",
            (X86FloatOp::PackedNarrow, 32) => "_mm_cvtpd_ps",
            (X86FloatOp::PackedToSigned, 32) => "_mm_cvtps_epi32",
            (X86FloatOp::PackedToSigned, 64) => "_mm_cvtpd_epi32",
            (X86FloatOp::PackedToSignedTruncate, 32) => "_mm_cvttps_epi32",
            (X86FloatOp::PackedToSignedTruncate, 64) => "_mm_cvttpd_epi32",
            _ => return false,
        };
        let function = self.function;
        let value = function.value(id);
        let (
            Op::Intrinsic {
                name: intrinsic,
                args,
            },
            true,
        ) = (&value.op, self.floats)
        else {
            return false;
        };
        let Some(IntrinsicDef::Effect { reads, writes, .. }) =
            function.intrinsics.get(*intrinsic as usize)
        else {
            return false;
        };
        // One result, the register; the MXCSR the function received.
        let [(bind, var)] = results else {
            return false;
        };
        // The vector type of the result, and the conversion to the
        // variable's type where that differs.
        let made = match op {
            X86FloatOp::PackedFromSigned => vector::Domain::of_float(*bits),
            X86FloatOp::PackedWiden => Some(vector::Domain::Pd),
            X86FloatOp::PackedNarrow => Some(vector::Domain::Ps),
            _ => Some(vector::Domain::Si),
        };
        let held = self.tree.var(*bind) == Some(*var);
        let (before, after) = match (
            made,
            self.vectors.vars.get(*var as usize).copied().flatten(),
        ) {
            _ if !held => (None, ""),
            (Some(own), Some(domain)) if own != domain => (
                Some(format!("_mm_cast{}_{}", own.suffix(), domain.suffix())),
                ")",
            ),
            (Some(_), None) if self.floats => (Some("(uint128_t)".to_owned()), ""),
            _ => (None, ""),
        };
        let open = |printer: &mut Self, line: &mut Line| {
            if let Some(text) = &before {
                let value = printer.function.value(id);
                let kind = if after.is_empty() {
                    TokenKind::Type
                } else {
                    TokenKind::Intrinsic
                };
                printer.token(line, text, kind, value.origin, value.basis);
                if !after.is_empty() {
                    line.text.push('(');
                }
            }
        };
        let written = match function.value(*bind).op {
            Op::Result { index, .. } => writes.get(usize::from(index)).copied(),
            _ => None,
        };
        if written.map(|var| function.var_name(var)).as_deref() != Some(register.root.as_str()) {
            return false;
        }
        let read_of = |root: &str| {
            reads
                .iter()
                .zip(args.iter())
                .find(|&(&var, _)| function.var_name(var) == root)
                .map(|(_, &arg)| arg)
        };
        let entry_mxcsr = read_of("mxcsr").is_some_and(|arg| {
            matches!(function.value(arg).op, Op::LiveIn(var) if function.var_name(var) == "mxcsr")
        });
        let IrValue::Read { location } = source else {
            return false;
        };
        if !entry_mxcsr {
            return false;
        }
        let Location::Register { slice } = location.as_ref() else {
            // A memory source: the vector there, of the type the
            // conversion reads.
            let (Location::Memory { .. }, Some(domain)) =
                (location.as_ref(), vector::conversion_source(*op, *bits))
            else {
                return false;
            };
            let at = line.text.len();
            let tokens = line.tokens.len();
            open(self, line);
            self.token(line, name, TokenKind::Intrinsic, value.origin, value.basis);
            line.text.push('(');
            self.vector_source = Some((domain, self.vector_access_aligned(value.origin)));
            let shown = self.source_operand(line, source, 128, reads, args, false);
            self.vector_source = None;
            if !shown {
                line.text.truncate(at);
                line.tokens.truncate(tokens);
                return false;
            }
            line.text.push(')');
            line.text.push_str(after);
            return true;
        };
        let Some(operand) = read_of(slice.root.as_str()) else {
            return false;
        };
        if slice.low_bit != 0 || self.bits(operand) != 128 {
            return false;
        }
        open(self, line);
        self.token(line, name, TokenKind::Intrinsic, value.origin, value.basis);
        line.text.push('(');
        match vector::conversion_source(*op, *bits) {
            Some(domain) => self.vector_operand(line, operand, domain, TOP),
            None => self.operand(line, operand, TOP),
        }
        line.text.push(')');
        line.text.push_str(after);
        true
    }

    /// CVTSS2SI or CVTSD2SI whose register result alone is read, as the
    /// intrinsic of the instruction on the lane:
    /// `(uint32_t)_mm_cvtss_si32(_mm_set_ss(x))`. It rounds as MXCSR says at
    /// that moment, which a call or an instruction may change, so it stays an
    /// effect: it is printed where the instruction stands among them, and is
    /// never a value that moves to its reader.
    fn rounding_conversion(
        &mut self,
        line: &mut Line,
        id: ValueId,
        effect: &Effect,
        results: &[(ValueId, VarIx)],
        folded: bool,
    ) -> bool {
        let Effect::X86Float {
            op: crate::ir::X86FloatOp::ToSigned,
            bits,
            integer_bits: Some(width),
            register,
            source,
            ..
        } = effect
        else {
            return false;
        };
        let (name, single) = match (bits, width) {
            (32, 32) => ("_mm_cvtss_si32", "_mm_set_ss"),
            (32, 64) => ("_mm_cvtss_si64", "_mm_set_ss"),
            (64, 32) => ("_mm_cvtsd_si32", "_mm_set_sd"),
            (64, 64) => ("_mm_cvtsd_si64", "_mm_set_sd"),
            _ => return false,
        };
        let function = self.function;
        let value = function.value(id);
        let Op::Intrinsic {
            name: intrinsic,
            args,
        } = &value.op
        else {
            return false;
        };
        let Some(IntrinsicDef::Effect { reads, writes, .. }) =
            function.intrinsics.get(*intrinsic as usize)
        else {
            return false;
        };
        let &[(bind, var)] = results else {
            return false;
        };
        let written = match function.value(bind).op {
            Op::Result { index, .. } => writes.get(usize::from(index)).copied(),
            _ => None,
        };
        let read_of = |root: &str| {
            reads
                .iter()
                .zip(args.iter())
                .find(|&(&var, _)| function.var_name(var) == root)
                .map(|(_, &arg)| arg)
        };
        let entry_mxcsr = read_of("mxcsr").is_some_and(|arg| {
            matches!(function.value(arg).op, Op::LiveIn(var) if function.var_name(var) == "mxcsr")
        });
        let IrValue::Read { location } = source else {
            return false;
        };
        if !self.floats
            || !entry_mxcsr
            || written.map(|var| function.var_name(var)).as_deref() != Some(register.root.as_str())
        {
            return false;
        }
        let operand = match location.as_ref() {
            Location::Register { slice } if slice.low_bit == 0 => {
                match read_of(slice.root.as_str()).filter(|&operand| self.bits(operand) == 128) {
                    Some(operand) => Some(operand),
                    None => return false,
                }
            }
            Location::Memory { .. } => None,
            _ => return false,
        };
        let (at, tokens) = (line.text.len(), line.tokens.len());
        // A cast to the integer's width printed just before it reads the
        // intrinsic's `int` or `long long` directly.
        let cast_before = folded
            && ["int", "uint"]
                .iter()
                .any(|kind| line.text.ends_with(&format!("({kind}{width}_t)")));
        let parens = folded && !cast_before;
        if parens {
            line.text.push('(');
            let held = self.tree.vars.get(var as usize).map(|var| var.bits);
            if held.is_some_and(|held| held > *width) {
                self.cast(line, id, "uint64_t");
            }
        }
        if !cast_before {
            self.cast(line, id, &format!("uint{width}_t"));
        }
        self.token(line, name, TokenKind::Intrinsic, value.origin, value.basis);
        line.text.push('(');
        self.token(
            line,
            single,
            TokenKind::Intrinsic,
            value.origin,
            value.basis,
        );
        line.text.push('(');
        match operand {
            Some(operand) => self.low_lane(line, operand, *bits, TOP),
            None => {
                self.lane_source = true;
                let shown = self.source_operand(line, source, *bits, reads, args, false);
                self.lane_source = false;
                if !shown {
                    line.text.truncate(at);
                    line.tokens.truncate(tokens);
                    return false;
                }
            }
        }
        line.text.push_str(if parens { ")))" } else { "))" });
        true
    }

    fn spu_quadword_address(
        &mut self,
        line: &mut Line,
        id: ValueId,
        value: &IrValue,
        read_of: &impl Fn(&str) -> Option<ValueId>,
        depth: u8,
    ) {
        match value {
            IrValue::Constant { value, bits: 32 } => {
                let source = self.function.value(id);
                self.token(
                    line,
                    &literal(u128::from(*value)),
                    TokenKind::Literal,
                    source.origin,
                    source.basis,
                );
            }
            IrValue::Read { location } => {
                if let Location::Register { slice } = location.as_ref()
                    && slice.low_bit == 0
                    && slice.bits == 32
                    && let Some(argument) = read_of(&slice.root)
                {
                    self.operand(line, argument, UNARY);
                } else {
                    line.text.push_str("__invalid_intrinsic()");
                }
            }
            IrValue::Binary {
                op: op @ (BinaryOp::And | BinaryOp::Add),
                left,
                right,
                bits: 32,
            } if depth < 4 => {
                let operator = match op {
                    BinaryOp::Add => {
                        line.text.push_str("(uint32_t)");
                        " + "
                    }
                    _ => " & ",
                };
                line.text.push('(');
                self.spu_quadword_address(line, id, left, read_of, depth + 1);
                line.text.push_str(operator);
                self.spu_quadword_address(line, id, right, read_of, depth + 1);
                line.text.push(')');
            }
            _ => line.text.push_str("__invalid_intrinsic()"),
        }
    }

    /// `__x86_bit_count_<op>_bits<N>(src=<source>[, <root>=<prior>]` of an
    /// x86 BSF, BSR, POPCNT, LZCNT or TZCNT: the operand width is in the
    /// name, the source is printed as the value the instruction reads (a
    /// register narrowed to the width, or a memory read at its address),
    /// and a 16-bit destination also names its root's prior value, whose
    /// upper bits the instruction keeps. A source whose address cannot be
    /// printed as a plain memory read (a segment override, a 16- or 32-bit
    /// address) prints no `src=`: the operation's input is then not in the
    /// text, and `include/zword.h` stops there. Returns whether nothing was
    /// printed after the parenthesis.
    #[allow(clippy::too_many_arguments)]
    fn x86_bit_count(
        &mut self,
        line: &mut Line,
        id: ValueId,
        op: X86BitCountOp,
        destination: &RegisterSlice,
        source: &IrValue,
        reads: &[super::hir::VarId],
        args: &[ValueId],
    ) -> bool {
        let function = self.function;
        let value = function.value(id);
        let bits = u16::from(destination.bits);
        let name = match op {
            X86BitCountOp::ForwardScan => "forward_scan",
            X86BitCountOp::ReverseScan => "reverse_scan",
            X86BitCountOp::Population => "population",
            X86BitCountOp::LeadingZeros => "leading_zeros",
            X86BitCountOp::TrailingZeros => "trailing_zeros",
        };
        let text = format!("__x86_bit_count_{name}_bits{bits}");
        self.token(line, &text, TokenKind::Intrinsic, value.origin, value.basis);
        line.text.push('(');
        // The value read before the instruction of one variable.
        let read_of = |variable: &Variable| {
            reads
                .iter()
                .zip(args.iter())
                .find(|&(&var, _)| {
                    function.vars.get(usize::from(var)).map(|v| &v.variable) == Some(variable)
                })
                .map(|(_, &arg)| arg)
        };
        let register = |slice: &RegisterSlice| Variable::Register {
            root: slice.root.as_str().to_owned(),
        };
        let mut first = !self.source_operand(line, source, bits, reads, args, false);
        if bits == 16
            && let Some(prior) = read_of(&register(destination))
        {
            if !std::mem::replace(&mut first, false) {
                line.text.push_str(", ");
            }
            let _ = write!(line.text, "{}=", destination.root);
            self.operand(line, prior, TERNARY + 1);
        }
        first
    }

    /// `src=<value>` of an operation's source as the value it reads: a
    /// register narrowed to `bits` (printed in place), or a memory read at
    /// its address. Nothing is printed for a source whose address cannot
    /// be printed as a plain memory read (a segment override, a 16- or
    /// 32-bit address); the operation's input is then not in the text.
    /// Returns whether `src=` was printed.
    fn source_operand(
        &mut self,
        line: &mut Line,
        source: &IrValue,
        bits: u16,
        reads: &[super::hir::VarId],
        args: &[ValueId],
        separate: bool,
    ) -> bool {
        let function = self.function;
        let read_of = |variable: &Variable| {
            reads
                .iter()
                .zip(args.iter())
                .find(|&(&var, _)| {
                    function.vars.get(usize::from(var)).map(|v| &v.variable) == Some(variable)
                })
                .map(|(_, &arg)| arg)
        };
        let register = |slice: &RegisterSlice| Variable::Register {
            root: slice.root.as_str().to_owned(),
        };
        let whole = |slice: &RegisterSlice| slice.low_bit == 0 && slice.bits == 64;
        let mut first = true;
        match source {
            IrValue::Read { location } => match location.as_ref() {
                Location::Register { slice } if slice.low_bit == 0 => {
                    if let Some(arg) = read_of(&register(slice)) {
                        if separate {
                            line.text.push_str(", ");
                        }
                        line.text.push_str("src=");
                        if bits < 64 || self.bits(arg) > bits {
                            // The register as a zero-extension printed in
                            // place: its low bits are the extended value's
                            // when that value is no wider than the count.
                            let narrow = match function.value(arg).op {
                                Op::Ext { signed: false, v }
                                    if self.tree.var(arg).is_none() && self.bits(v) <= bits =>
                                {
                                    v
                                }
                                _ => arg,
                            };
                            // An operand that prints its own cast to the
                            // count's width needs no second one.
                            if !self.prints_cast_to(narrow, bits) {
                                self.cast(line, arg, &type_name(bits));
                            }
                            self.integer_operand(line, narrow, UNARY);
                        } else {
                            self.integer_operand(line, arg, TERNARY + 1);
                        }
                        first = false;
                    }
                }
                Location::Memory {
                    address,
                    bits: width,
                } if address.segment.is_none()
                    && address.linear_bits.is_none()
                    && address.address_bits == 64
                    && address.base.as_ref().is_none_or(whole)
                    && address.index.as_ref().is_none_or(whole) =>
                {
                    let base = address.base.as_ref().map(|s| read_of(&register(s)));
                    let index = address.index.as_ref().map(|s| read_of(&register(s)));
                    if !matches!(base, Some(None)) && !matches!(index, Some(None)) {
                        if separate {
                            line.text.push_str(", ");
                        }
                        // A vector source: 16 bytes through the type (an
                        // instruction that requires alignment) or its
                        // unaligned form, or the 64-bit load (MOVQ, the
                        // upper half zero) of the 8 bytes CVTPS2PD and
                        // CVTDQ2PD read.
                        let closing = match self.vector_source {
                            Some((domain, _)) if *width == 64 => {
                                let cast = match domain {
                                    vector::Domain::Si => String::new(),
                                    other => format!("_mm_castsi128_{}(", other.suffix()),
                                };
                                let _ = write!(line.text, "{cast}_mm_loadl_epi64((__m128i*)");
                                if cast.is_empty() { ")" } else { "))" }
                            }
                            Some((domain, aligned)) => {
                                let name = if aligned {
                                    domain.type_name()
                                } else {
                                    domain.unaligned_name()
                                };
                                let _ = write!(line.text, "*({name}*)");
                                ""
                            }
                            None if self.lane_source => {
                                let _ = write!(line.text, "*({}*)", float::float_type(bits));
                                ""
                            }
                            None => {
                                let _ = write!(line.text, "src=*({}*)", type_name(bits));
                                ""
                            }
                        };
                        match address.absolute {
                            Some(absolute) => line.text.push_str(&literal(u128::from(absolute))),
                            None => {
                                line.text.push('(');
                                let mut terms = 0;
                                if let Some(Some(base)) = base {
                                    self.operand(line, base, ADD);
                                    terms += 1;
                                }
                                if let Some(Some(index)) = index {
                                    if terms > 0 {
                                        line.text.push_str(" + ");
                                    }
                                    if address.scale == 1 {
                                        self.operand(line, index, ADD + 1);
                                    } else {
                                        self.operand(line, index, MULTIPLY);
                                        let _ = write!(line.text, " * {}", address.scale);
                                    }
                                    terms += 1;
                                }
                                let displacement = address.displacement;
                                if terms == 0 {
                                    line.text
                                        .push_str(&literal(u128::from(displacement as u64)));
                                } else if displacement > 0 {
                                    let _ = write!(
                                        line.text,
                                        " + {}",
                                        literal(u128::from(displacement.unsigned_abs()))
                                    );
                                } else if displacement < 0 {
                                    let _ = write!(
                                        line.text,
                                        " - {}",
                                        literal(u128::from(displacement.unsigned_abs()))
                                    );
                                }
                                line.text.push(')');
                            }
                        }
                        line.text.push_str(closing);
                        first = false;
                    }
                }
                _ => {}
            },
            _ => {}
        }
        !first
    }

    /// The expression of a call or effect whose one result `bind` is read
    /// where the effect is folded into its reader.
    fn effect_expression(&mut self, line: &mut Line, id: ValueId, bind: ValueId) {
        let value = self.function.value(id);
        match &value.op {
            Op::Call(site) => match self.calls.of_value(id) {
                Some(call) => self.call(line, call, value.origin, site.target),
                None => {
                    self.record_unrecovered_call_site(line, value.origin, site.target, false);
                    self.token(
                        line,
                        "__unrecovered_call()",
                        TokenKind::Unknown,
                        value.origin,
                        Basis::Unknown,
                    );
                }
            },
            Op::Intrinsic { .. } => {
                let var = self.tree.var(bind).unwrap_or(0);
                self.intrinsic_effect(line, id, &[(bind, var)], true);
            }
            _ => self.token(
                line,
                "__invalid_operand",
                TokenKind::Unknown,
                value.origin,
                Basis::Unknown,
            ),
        }
    }

    /// Whether `value` is computed between the old value of an atomic
    /// operation and its store (`x86_atomic::Form::chain`), so that each
    /// time the operation prints, the assignment follows it: until then
    /// the variable of the old value has none.
    fn waits_for_atomic(&self, value: ValueId) -> bool {
        self.function.atomics.iter().any(|form| {
            form.old.is_some_and(|old| old != value)
                && form.chain.contains(&value)
                && self.atomic_done != Some(form.store)
        })
    }

    /// An x86 atomic read-modify-write (`x86_atomic`) at its store: the
    /// builtin of the image's compiler on the destination's address, with
    /// the old value assigned to its variable where the text reads it.
    fn atomic_operation(&mut self, line: &mut Line, form: &super::x86_atomic::Form) {
        use super::x86_atomic::Rmw;
        let function = self.function;
        let store = function.value(form.store);
        let Op::Store { addr, v, .. } = store.op else {
            return;
        };
        let bits = self.bits(v);
        let old = form.old.and_then(|old| Some((old, self.tree.var(old)?)));
        if let Some((old, var)) = old {
            let value = function.value(old);
            self.var_write(line, var, value.origin, value.basis);
            line.text.push_str(" = ");
        }
        let msvc = self.summary.convention == Some(crate::ir::CallConvention::MicrosoftX64);
        let name = form.rmw.builtin(old.is_some(), msvc, bits);
        self.token(line, &name, TokenKind::Intrinsic, store.origin, store.basis);
        line.text.push('(');
        if form.rmw == Rmw::Fence {
            if !msvc {
                line.text.push_str("__ATOMIC_SEQ_CST");
            }
            line.text.push(')');
            return;
        }
        if msvc {
            // The intrinsic's own pointer type: the destination's pointer
            // converts to it only by a cast in C++ (and with a warning in C).
            if let Some(pointer) = super::x86_atomic::msvc_pointer(bits) {
                line.text.push('(');
                line.text.push_str(pointer);
                line.text.push(')');
            }
        }
        line.text.push('&');
        self.dereference(line, form.store, bits, addr);
        let operands = if msvc {
            [form.operand, form.expected]
        } else {
            [form.expected, form.operand]
        };
        if let Some(literal) = form.literal {
            let _ = write!(line.text, ", {literal}");
        }
        for operand in operands.into_iter().flatten() {
            line.text.push_str(", ");
            if msvc && form.rmw == Rmw::Sub {
                line.text.push('-');
                self.integer_operand(line, operand, UNARY);
            } else {
                self.integer_operand(line, operand, TERNARY + 1);
            }
        }
        if !msvc && form.rmw != Rmw::CompareExchange {
            line.text.push_str(", __ATOMIC_SEQ_CST");
        }
        line.text.push(')');
    }

    /// Whether `v` is the low part of a vector register as the caller left
    /// it: a store of it says how much it takes, `(uint32_t)xmm2`, since
    /// the parameter may be a `float` of that width.
    fn low_of_entry(&self, v: ValueId) -> bool {
        matches!(self.function.value(v).op, Op::Extract { lo: 0, v }
            if self.bits(v) == 128 && matches!(self.function.value(v).op, Op::LiveIn(_)))
    }

    fn effect(&mut self, indent: usize, id: ValueId, binds: &[ValueId]) {
        let function = self.function;
        let value = function.value(id);
        let mut line = Line::new(indent);
        // Results something reads, with their variables.
        let results: Vec<(ValueId, VarIx)> = binds
            .iter()
            .filter_map(|&bind| self.tree.var(bind).map(|var| (bind, var)))
            .collect();
        let mut after: Vec<(ValueId, VarIx)> = Vec::new();
        match &value.op {
            Op::Store { .. } if function.atomic(id).is_some() => {
                if let Some(form) = function.atomic(id) {
                    self.atomic_operation(&mut line, form);
                }
            }
            Op::Store { addr, v, .. } => {
                let bits = self.bits(*v);
                let big_endian = bits > 8
                    && is_standard(bits)
                    && emit::big_endian_memory(self.summary.convention);
                if big_endian {
                    // Big-endian code stores the swap of the value; a store
                    // of anything else keeps the little-endian order.
                    match emit::whole_byte_swap(function, *v) {
                        Some(inner) => {
                            self.dereference(&mut line, id, bits, *addr);
                            line.text.push_str(" = ");
                            self.operand(&mut line, inner, TERNARY);
                        }
                        None => {
                            let name = format!("__store_le{bits}");
                            self.call_like(&mut line, id, &name, &[*addr, *v]);
                        }
                    }
                } else if bits == 128
                    && let Some(domain) = self.vector_domain(*v)
                {
                    // A vector stored as its type, at any alignment.
                    self.deref_vector = Some(domain);
                    self.dereference(&mut line, id, bits, *addr);
                    self.deref_vector = None;
                    line.text.push_str(" = ");
                    self.vector_operand(&mut line, *v, domain, TERNARY);
                } else if let (mark, Some(lane)) = self.lane_store(id, *addr, *v) {
                    // A lane stored as its type.
                    self.deref_float = Some(lane);
                    self.dereference(&mut line, id, bits, *addr);
                    line.text.push_str(" = ");
                    self.lane_operand(&mut line, *v, lane, TERNARY);
                    self.lane_read_done(mark);
                } else if is_standard(bits) || bits == 128 {
                    self.dereference(&mut line, id, bits, *addr);
                    line.text.push_str(" = ");
                    // A field keeps its declared type; a plain store is of
                    // the access's unsigned width.
                    let field = self
                        .types
                        .and_then(|types| types.field(*addr, bits))
                        .is_some();
                    let width =
                        matches!(bits, 32 | 64) || (self.inferred_types && matches!(bits, 8 | 16));
                    // The propagated-types layer: a slot or global of a
                    // library type or `const char *` is given its values
                    // as that type.
                    let named_type = self
                        .decls
                        .named_access(*addr, bits)
                        .and_then(|(index, _)| self.decls.named_types.get(&index))
                        .filter(|_| self.propagated_types);
                    // The cast-types layer: a slot or global declared an
                    // inferred pointer is given its values as that pointer.
                    let named_decl = self
                        .decls
                        .named_access(*addr, bits)
                        .and_then(|(index, _)| self.decls.named_decls.get(&index))
                        .filter(|_| self.cast_types);
                    let dest = if let Some(&decl) = named_decl {
                        match decl {
                            super::inferred_types::Decl::Struct(index) => {
                                Dest::StructPointer(index)
                            }
                            super::inferred_types::Decl::Pointer(width, group) => {
                                Dest::TypedPointer(width, group)
                            }
                            _ => Dest::Other,
                        }
                    } else if let Some(ty) = named_type {
                        if ty.ends_with('*') {
                            Dest::Pointer
                        } else {
                            Dest::Other
                        }
                    } else if let Some(pointee) = self.pointer_field(*addr, bits) {
                        // A field that points to a recovered structure.
                        Dest::StructPointer(pointee)
                    } else if self.readable_text && !field && width && !self.low_of_entry(*v) {
                        Dest::Unsigned(bits)
                    } else {
                        Dest::Other
                    };
                    self.give(&mut line, *v, dest, TERNARY, false);
                    self.lane_read_done(0);
                } else {
                    let name = format!("__store{bits}");
                    self.call_like(&mut line, id, &name, &[*addr, *v]);
                }
            }
            Op::Call(site) => {
                // The first result is the statement's value. A further
                // result of Go's register convention is written through its
                // address after the arguments, `&x1=v2`, as an effect's; any
                // other further result (`super::call_results`) is printed
                // after the call as `__result_<register>()`.
                let further = |bind: ValueId| {
                    matches!(
                        function.value(bind).op,
                        Op::CallResult {
                            loc: RetLoc::Live(_),
                            ..
                        }
                    )
                };
                let mut others: Vec<(ValueId, VarIx)> = results
                    .iter()
                    .copied()
                    .filter(|&(bind, _)| further(bind))
                    .collect();
                let go_results = site
                    .convention
                    .map_or(&[][..], super::ssa_build::go_further_result_registers);
                let (in_call, later): (Vec<_>, Vec<_>) =
                    others
                        .into_iter()
                        .partition(|&(bind, _)| match function.value(bind).op {
                            Op::CallResult {
                                loc: RetLoc::Live(register),
                                ..
                            } => go_results.contains(&function.var_name(register).as_str()),
                            _ => false,
                        });
                others = in_call;
                after.extend(later);
                // In the convention's result order.
                others.sort_by_key(|&(bind, _)| match function.value(bind).op {
                    Op::CallResult {
                        loc: RetLoc::Live(register),
                        ..
                    } => go_result_position(&function.var_name(register)),
                    _ => usize::MAX,
                });
                for &(bind, var) in &others {
                    // As for an effect's several results: a variable shared
                    // across blocks is declared after the header, not here.
                    if self.open_blocks.len() > 1 {
                        self.declare_at_top(var);
                    }
                    if !self.declared[var as usize] {
                        let mut declaration = Line::new(indent);
                        let source = function.value(bind);
                        self.var_write(&mut declaration, var, source.origin, source.basis);
                        declaration.text.push(';');
                        self.push(declaration);
                    }
                }
                // The scalar the callee leaves in XMM0, its one result.
                if let &[(bind, var)] = after.as_slice()
                    && results.len() == 1
                    && self.scalar_result(site, id, bind, var)
                {
                    after.clear();
                    let source = function.value(bind);
                    self.var_write(&mut line, var, source.origin, source.basis);
                    self.note_typed_write(var);
                    line.text.push_str(" = ");
                }
                if let Some(&(result, var)) = results.iter().find(|&&(bind, _)| !further(bind)) {
                    let source = function.value(result);
                    self.var_write(&mut line, var, source.origin, source.basis);
                    line.text.push_str(" = ");
                    // A pointer the inferred-types layer declares, from
                    // the integer the call returns.
                    if self.inferred()
                        && let Some(
                            decl @ (super::inferred_types::Decl::Pointer(..)
                            | super::inferred_types::Decl::Struct(_)),
                        ) = self.decls.var(var)
                    {
                        let spelling = self.decl_spelling(decl);
                        self.cast(&mut line, result, &spelling);
                    } else if let Some(ty) = self
                        .types
                        .and_then(|types| types.var_type(var))
                        .filter(|ty| ty.ends_with('*'))
                        .map(str::to_owned)
                        && let Some(call) = self.calls.of_value(id)
                        && !self
                            .types
                            .is_some_and(|types| types.prototyped_call(call.instruction))
                    {
                        // A pointer the library types declare, from the
                        // integer a call no prototype types returns.
                        self.cast(&mut line, result, &ty);
                    }
                }
                match self.calls.of_value(id) {
                    Some(call) => {
                        self.call_with(&mut line, call, value.origin, site.target, &others)
                    }
                    None => {
                        self.record_unrecovered_call_site(
                            &mut line,
                            value.origin,
                            site.target,
                            false,
                        );
                        self.token(
                            &mut line,
                            "__unrecovered_call()",
                            TokenKind::Unknown,
                            value.origin,
                            Basis::Unknown,
                        );
                    }
                }
            }
            Op::Aarch64DitWrite { value: argument } => {
                self.token(
                    &mut line,
                    "__aarch64_write_dit",
                    TokenKind::Intrinsic,
                    value.origin,
                    value.basis,
                );
                line.text.push('(');
                self.operand(&mut line, *argument, TERNARY + 1);
                line.text.push(')');
            }
            Op::OpaqueEffect { reason, memory } => {
                let reason = function
                    .symbols
                    .get(*reason as usize)
                    .map_or("", String::as_str)
                    .replace(['"', '\\', '\n', '\r'], " ");
                let text = format!(
                    "__opaque(\"{reason}\"{})",
                    if *memory { ", memory" } else { "" }
                );
                self.token(
                    &mut line,
                    &text,
                    TokenKind::Unknown,
                    value.origin,
                    Basis::Unknown,
                );
            }
            Op::Intrinsic { name, .. } => {
                let Some(IntrinsicDef::Effect { .. }) = function.intrinsics.get(*name as usize)
                else {
                    self.token(
                        &mut line,
                        "__invalid_intrinsic()",
                        TokenKind::Unknown,
                        value.origin,
                        Basis::Unknown,
                    );
                    line.text.push(';');
                    self.push(line);
                    return;
                };
                // `rep stos` / `rep movs` as the C function, then the
                // registers it leaves that something reads.
                if !results.is_empty()
                    && let Some(lines) = self.inline_memory_results(indent, id, &results)
                {
                    let mut copy = Line::new(indent);
                    if let Some(IntrinsicDef::Effect { effect, reads, .. }) =
                        function.intrinsics.get(*name as usize)
                        && let Op::Intrinsic { args, .. } = &value.op
                        && self.inline_memory(&mut copy, id, effect, reads, args)
                    {
                        copy.text.push(';');
                        if let Some(comment) = self.trailing.take() {
                            copy.text.push_str(&comment);
                        }
                        self.notes(&mut copy, condense::NoteHost::Effect(id));
                        self.push(copy);
                        for line in lines {
                            self.push(line);
                        }
                        return;
                    }
                }
                // One result is the value of the statement; several are
                // written through their addresses.
                if results.len() > 1 {
                    for &(bind, var) in &results {
                        if self.open_blocks.len() > 1 {
                            self.declare_at_top(var);
                        }
                        if !self.declared[var as usize] {
                            let mut declaration = Line::new(indent);
                            let source = function.value(bind);
                            self.var_write(&mut declaration, var, source.origin, source.basis);
                            declaration.text.push(';');
                            self.push(declaration);
                        }
                    }
                } else if let Some(&(bind, var)) = results.first() {
                    let source = function.value(bind);
                    self.var_write(&mut line, var, source.origin, source.basis);
                    line.text.push_str(" = ");
                    if self.floats && self.bits(bind) == 128 {
                        self.effect_vector = self.vectors.vars.get(var as usize).copied().flatten();
                    }
                }
                if let [(bind, _)] = results.as_slice()
                    && self.memcmp.contains_key(bind)
                {
                    self.memcmp_call(&mut line, id);
                } else if let [(bind, var)] = results.as_slice()
                    && self.bits(*bind) == 128
                    && let Some(bits) = self.float_vars.get(*var as usize).copied().flatten()
                {
                    // A packed conversion read for its low lane: the scalar.
                    self.low_lane_in(&mut line, *bind, bits, TERNARY, true);
                } else {
                    self.intrinsic_effect(&mut line, id, &results, false);
                }
                self.effect_vector = None;
            }
            _ => self.token(
                &mut line,
                "__invalid_statement()",
                TokenKind::Unknown,
                value.origin,
                Basis::Unknown,
            ),
        }
        line.text.push(';');
        if let Some(comment) = self.trailing.take() {
            line.text.push_str(&comment);
        }
        self.notes(&mut line, condense::NoteHost::Effect(id));
        line.frame_store = self
            .tree
            .private_stores
            .iter()
            .find(|private| private.store == id)
            .and_then(|private| match &private.kind {
                super::emit::PrivateKind::Register(register) => {
                    // The unwind data is asked about one instruction.
                    let &[store] = self.function.origins.members(value.origin) else {
                        return None;
                    };
                    Some(FrameStore::SavedRegister {
                        register: register.clone(),
                        offset: private.offset,
                        store: self.function.insns.get(store as usize)?.address,
                    })
                }
                super::emit::PrivateKind::ExceptionState => Some(FrameStore::ExceptionState {
                    offset: private.offset,
                }),
                super::emit::PrivateKind::Parked => Some(FrameStore::Parked {
                    offset: private.offset,
                }),
            });
        if line.frame_store.is_none()
            && let [(bind, _)] = results.as_slice()
            && after.is_empty()
        {
            line.frame_store = self.held(*bind);
        }
        self.push(line);
        if function.atomic(id).is_some() {
            self.atomic_done = Some(id);
            self.printed_atomics.push(id);
            for (indent, statement) in std::mem::take(&mut self.after_atomic) {
                self.statement(indent, &statement);
            }
            self.atomic_done = None;
        }
        for (bind, var) in after {
            let source = function.value(bind);
            let Op::CallResult {
                loc: RetLoc::Live(register),
                ..
            } = source.op
            else {
                continue;
            };
            let mut line = Line::new(indent);
            self.var_write(&mut line, var, source.origin, source.basis);
            self.note_typed_write(var);
            line.text.push_str(" = ");
            let lane = self.float_vars.get(var as usize).copied().flatten();
            // The register's low lane.
            if let Some(bits) = lane {
                line.text.push_str(if bits == 32 {
                    "_mm_cvtss_f32((__m128)"
                } else {
                    "_mm_cvtsd_f64((__m128d)"
                });
            }
            // A register's bits given to a vector variable.
            if self.floats
                && lane.is_none()
                && let Some(domain) = self.vectors.vars.get(var as usize).copied().flatten()
            {
                self.cast(&mut line, bind, domain.type_name());
            }
            let text = format!("__result_{}()", function.var_name(register));
            self.token(
                &mut line,
                &text,
                TokenKind::Intrinsic,
                source.origin,
                source.basis,
            );
            if lane.is_some() {
                line.text.push(')');
            }
            line.text.push(';');
            line.frame_store = self.held(bind);
            self.push(line);
        }
    }

    /// The frame slots the code keeps `value` in, which the text shows as
    /// its variable alone.
    fn held(&self, value: ValueId) -> Option<FrameStore> {
        let mut slots: Vec<(i64, i64)> = self
            .function
            .parked_in
            .iter()
            .filter(|(held, ..)| *held == value)
            .map(|&(_, offset, size)| (offset, size))
            .collect();
        slots.sort_unstable();
        slots.dedup();
        (!slots.is_empty()).then_some(FrameStore::Held { slots })
    }

    /// The function's last top-level node and its block, when it is a
    /// `return;` of a `void` function that nothing jumps to. A label before
    /// it would be left before the brace.
    fn trailing_return(&self, nodes: &[Node]) -> Option<BlockId> {
        if !matches!(self.summary.returns, Returns::Nothing) && self.void_return.is_none() {
            return None;
        }
        let at = nodes.len().checked_sub(1)?;
        let Node::Exit { block } = nodes[at] else {
            return None;
        };
        let Terminator::Return { target, values, .. } = &self.function.blocks[block as usize].term
        else {
            return None;
        };
        if emit::pac_lr_return_target(self.function, *target).is_some()
            || emit::returned(self.function, values).is_some()
        {
            return None;
        }
        // The node before it prints something that falls through into it,
        // or nothing at all.
        let before = nodes[..at].iter().rev().find(|node| match node {
            Node::Stmt(statement) => !self.silent(statement),
            Node::Label(label) => self.tree.label_used[*label as usize],
            _ => true,
        });
        match before {
            Some(Node::Label(_)) => None,
            _ => Some(block),
        }
    }

    /// The closing brace of a function whose last statement is `return;`:
    /// it stands for that line, runs what it runs and cites the return. The
    /// text may end otherwise, where the statement printed in an arm that
    /// several tests lead to.
    fn closing_return(&mut self, block: BlockId) {
        let returns = |line: &mut SourceLine| line.text == "    return;";
        let Some(last) = self.lines.pop_if(returns) else {
            self.plain(0, "}");
            return;
        };
        self.stats.tokens -= last.tokens.len() as u32;
        if self.record
            && let Some(pieces) = self.runs.pop()
        {
            self.hidden = pieces;
        }
        let mut line = Line::new(0);
        let origin = self.end_origin(block);
        self.token(&mut line, "}", TokenKind::Keyword, origin, Basis::Assumed);
        self.push(line);
    }

    /// The reasons of the opaque effects that run without a line of their
    /// own (`condense::Plan::notes`), as comments citing them.
    fn notes(&mut self, line: &mut Line, host: condense::NoteHost) {
        let notes: Vec<ValueId> = self.condensed.notes_on(host).collect();
        for value in notes {
            let source = self.function.value(value);
            let Op::OpaqueEffect { reason, memory } = source.op else {
                continue;
            };
            let reason = self
                .function
                .symbols
                .get(reason as usize)
                .map_or("", String::as_str)
                .replace(['\n', '\r'], " ")
                .replace("*/", "* /");
            let text = format!(
                "/* opaque{}: {reason} */",
                if memory { " memory" } else { "" }
            );
            line.text.push(' ');
            self.token(
                line,
                &text,
                TokenKind::Unknown,
                source.origin,
                Basis::Unknown,
            );
        }
    }

    fn statement(&mut self, indent: usize, statement: &Stmt) {
        let mark = self.lines.len();
        self.statement_text(indent, statement);
        if self.record && !self.silent(statement) {
            let piece = Piece::Stmt {
                stmt: statement.clone(),
                prefix: false,
            };
            match self.runs.last_mut() {
                Some(run) if self.lines.len() > mark => run.push(piece),
                // Nothing was printed: the output limit.
                _ => {}
            }
        }
    }

    /// Queue a statement that prints nothing for the next line, when
    /// recording.
    fn hide(&mut self, statement: &Stmt) {
        if self.record {
            self.hidden.push(Piece::Stmt {
                stmt: statement.clone(),
                prefix: true,
            });
        }
    }

    fn statement_text(&mut self, indent: usize, statement: &Stmt) {
        match statement {
            Stmt::MemJoin { .. } | Stmt::HiddenSave { .. } => self.hide(statement),
            // The old value of an atomic operation is assigned where the
            // operation prints, at its store.
            Stmt::Assign { value, .. }
                if self
                    .function
                    .atomics
                    .iter()
                    .any(|form| form.old == Some(*value)) =>
            {
                self.hide(statement)
            }
            // A value computed from the old value of an atomic operation
            // whose store has not printed yet.
            Stmt::Assign { value, .. } if self.waits_for_atomic(*value) => {
                self.after_atomic.push((indent, statement.clone()));
            }
            Stmt::Assign { .. } | Stmt::Copy { .. } => {
                let mut line = Line::new(indent);
                self.assignment(&mut line, statement);
                line.text.push(';');
                if let Stmt::Assign { value, .. } = statement {
                    line.frame_store = self.held(*value);
                }
                self.push(line);
            }
            Stmt::Move { dst, src } => {
                let mut line = Line::new(indent);
                self.declare_at_top(*src);
                self.var_write(&mut line, *dst, EMPTY_ORIGIN, Basis::Derived);
                line.text.push_str(" = ");
                self.named(*src);
                self.note_other_read(*src);
                self.note_lane_move(*dst, *src);
                let name = self.var_name(*src);
                // Between a vector and a `uint128_t` variable, or two
                // vector types: the conversion that keeps every bit.
                let lane = |var: VarIx| self.float_vars.get(var as usize).copied().flatten();
                let close = match (self.var_vector(*dst), self.var_vector(*src)) {
                    // Between a lane's variable and one of its bits.
                    _ if self.floats && lane(*dst) != lane(*src) => {
                        let _ = match (lane(*dst), lane(*src)) {
                            (Some(bits), None) => {
                                write!(line.text, "{}(", float::from_bits_helper(bits))
                            }
                            (_, bits) => {
                                write!(line.text, "{}(", float::bits_helper(bits.unwrap_or(32)))
                            }
                        };
                        ")"
                    }
                    (Some(Some(to)), Some(None)) => {
                        let _ = write!(line.text, "({})", to.type_name());
                        ""
                    }
                    (Some(None), Some(Some(_))) => {
                        line.text.push_str("(uint128_t)");
                        ""
                    }
                    (Some(Some(to)), Some(Some(from))) if to != from => {
                        let _ = write!(line.text, "_mm_cast{}_{}(", from.suffix(), to.suffix());
                        ")"
                    }
                    _ => "",
                };
                line.text.push_str(&name);
                line.text.push_str(close);
                line.text.push(';');
                self.push(line);
            }
            Stmt::Effect { value, .. } if self.condensed.is_quiet(*value) => self.hide(statement),
            Stmt::Effect { value, binds } => self.effect(indent, *value, binds),
        }
    }

    /// `var = value` of an assignment or a copy, without the semicolon.
    fn assignment(&mut self, line: &mut Line, statement: &Stmt) {
        let function = self.function;
        match statement {
            Stmt::Assign { var, value } => {
                let source = function.value(*value);
                self.var_write(line, *var, source.origin, source.basis);
                line.text.push_str(" = ");
                let mark = self.lane_assignment(*var, *value);
                match self.float_vars.get(*var as usize).copied().flatten() {
                    Some(bits) if self.floats => self.lane_value(line, *value, bits),
                    _ => {
                        let dest = self.var_dest(*var);
                        let start = line.text.len();
                        self.give_var(line, *var, *value, dest, true);
                        self.whole_register(line, start, *value);
                        self.note_typed_write(*var);
                    }
                }
                self.lane_assignment_done(mark);
            }
            Stmt::Copy { var, source } => {
                let value = function.value(*source);
                self.var_write(line, *var, value.origin, value.basis);
                line.text.push_str(" = ");
                let mark = match self.tree.var(*source) {
                    Some(_) => self.lane_read_as(*source, lanes::LaneRead::Into(*var)),
                    None => self.lane_assignment(*var, *source),
                };
                match self.float_vars.get(*var as usize).copied().flatten() {
                    Some(bits) if self.floats && self.bits(*source) == 128 => {
                        self.low_lane(line, *source, bits, TERNARY)
                    }
                    Some(bits) if self.floats => self.lane_operand(line, *source, bits, TERNARY),
                    _ => {
                        let dest = self.var_dest(*var);
                        let start = line.text.len();
                        self.give_var(line, *var, *source, dest, false);
                        self.whole_register(line, start, *source);
                        self.note_typed_write(*var);
                    }
                }
                self.lane_assignment_done(mark);
            }
            _ => {}
        }
    }

    /// Whether the `while` loop `next`, which the tree marks as a `for`
    /// loop (`Tree::for_loops`), prints as one with `init` before it: both
    /// statements print a line of their own, no call waits to be printed
    /// in a variable's place, and the variable holds no lanes.
    fn prints_for(&self, init: &Stmt, next: Option<&Node>) -> bool {
        let Some(Node::While { header, body, .. }) = next else {
            return false;
        };
        let Some(Node::Stmt(step)) = body.last() else {
            return false;
        };
        let (Stmt::Assign { var, .. } | Stmt::Copy { var, .. }) = *init else {
            return false;
        };
        self.tree.for_loops.binary_search(header).is_ok()
            && !self.silent(init)
            && !self.silent(step)
            && self.folded.is_empty()
            && self.substitute.is_none()
            && self
                .float_vars
                .get(var as usize)
                .copied()
                .flatten()
                .is_none()
    }

    /// `for (init; cond; step) {`, the body without its last statement,
    /// and `}`. The loop's own variables are declared outside it.
    fn for_(&mut self, indent: usize, init: &Stmt, next: &Node) {
        let Node::While {
            header,
            prelude,
            cond,
            body,
        } = next
        else {
            return;
        };
        let Some((Node::Stmt(step), body)) = body.split_last() else {
            return;
        };
        let (waiting, mark) = (self.hidden.len(), self.lines.len());
        self.nodes(prelude, indent);
        if self.record {
            let start = if self.lines.len() > mark { 0 } else { waiting };
            for piece in &mut self.hidden[start.min(waiting)..] {
                if let Piece::Stmt { stmt, .. } = piece {
                    *piece = Piece::Head { stmt: stmt.clone() };
                }
            }
        }
        // A block of its own: what the line writes is declared outside.
        let number = self.block_open.len() as u32;
        self.block_open.push(true);
        self.open_blocks.push(number);
        let origin = self.end_origin(*header);
        let mut line = Line::new(indent);
        self.token(&mut line, "for", TokenKind::Keyword, origin, Basis::Derived);
        line.text.push_str(" (");
        self.assignment(&mut line, init);
        if self.record {
            let end = line.text.len() as u32;
            line.pieces.push(Piece::ForInit {
                stmt: init.clone(),
                end,
            });
        }
        line.text.push_str("; ");
        self.condition(&mut line, *cond);
        line.text.push_str("; ");
        self.assignment(&mut line, step);
        if self.record {
            line.pieces.push(Piece::ForStep { stmt: step.clone() });
        }
        line.text.push_str(") {");
        self.push(line);
        self.loop_body(body, indent, None);
        self.plain(indent, "}");
        self.open_blocks.pop();
        self.block_open[number as usize] = false;
    }

    /// The body of a loop, whose `continue`s print after `step`.
    fn loop_body(&mut self, body: &[Node], indent: usize, step: Option<Stmt>) {
        self.steps.push(step);
        self.block(body, indent + 1);
        self.steps.pop();
    }

    fn exit(&mut self, indent: usize, block: BlockId, landings: &[BlockId]) {
        let mut line = Line::new(indent);
        self.exit_into(&mut line, block, landings, None);
        self.push(line);
    }

    /// The statement of a block's own terminator, appended to `line`. A
    /// returned value is printed as `returned` when one is given: the
    /// value a copy just before the return put into the returned variable.
    fn exit_into(
        &mut self,
        line: &mut Line,
        block: BlockId,
        landings: &[BlockId],
        returned: Option<Returned>,
    ) {
        let function = self.function;
        if self.record {
            line.pieces.push(Piece::Exit { block });
        }
        let origin = self.end_origin(block);
        let name = |printer: &Self, target: BlockId| {
            if landings.contains(&target) {
                printer.landing_name(block, target)
            } else {
                printer.label_name(target)
            }
        };
        match &function.blocks[block as usize].term {
            Terminator::Return { target, values, .. } => {
                let target = emit::pac_lr_return_target(function, *target);
                if let Some(target) = target {
                    // The symbolic transfer keeps the authenticated address
                    // separate from the function's data return value.
                    self.token(
                        line,
                        "__return_to",
                        TokenKind::Keyword,
                        origin,
                        Basis::Derived,
                    );
                    line.text.push('(');
                    self.operand(line, target, TERNARY + 1);
                } else {
                    self.token(line, "return", TokenKind::Keyword, origin, Basis::Assumed);
                }
                if target.is_none()
                    && let Some(parts) = emit::pair_returned(function, values)
                    && let Some(proof) = function.result_pair
                {
                    // Both registers of a two-register result, as the
                    // structure the header declares.
                    line.text.push(' ');
                    if function
                        .return_claim
                        .as_ref()
                        .is_some_and(|claim| claim.mark)
                    {
                        line.text.push_str("/*?*/ ");
                    }
                    line.text.push('(');
                    self.token(
                        line,
                        proof.pair.type_name(),
                        TokenKind::Type,
                        origin,
                        Basis::Assumed,
                    );
                    line.text.push_str("){ ");
                    for (index, ((value, lane), name)) in
                        parts.into_iter().zip(proof.pair.registers()).enumerate()
                    {
                        if index > 0 {
                            line.text.push_str(", ");
                        }
                        match lane {
                            // The whole register: its bits, as the
                            // member holds them.
                            Some(FloatLane::Register) => {
                                self.float_label(line, FloatLane::Register, name, origin, None);
                                self.integer_operand(line, value, TOP);
                            }
                            Some(lane) => {
                                self.float_label(line, lane, name, origin, None);
                                self.bits_operand(line, value, lane, origin);
                            }
                            None => self.operand(line, value, TOP),
                        }
                    }
                    line.text.push_str(" }");
                } else if let Some(value) = emit::returned(function, values)
                    && let Some(lane) = emit::float_returned_lane(function, values)
                {
                    // XMM0's value, under the type its writer's width gives.
                    line.text
                        .push_str(if target.is_some() { ", " } else { " " });
                    // A System V return whose XMM0 may be no result, or
                    // half of a two-register one.
                    if emit::float_return_uncertain(function, values)
                        || function
                            .return_claim
                            .as_ref()
                            .is_some_and(|claim| claim.floats)
                    {
                        line.text.push_str("/*?*/ ");
                    }
                    let header = self.header_lane.filter(|_| self.floats);
                    match header {
                        // The number the header declares, also of a value
                        // that fills the register: C converts an integer
                        // to a `float` by its value, not by its bits.
                        Some((scalar @ (FloatLane::Float | FloatLane::Double), _))
                            if lane == scalar || lane == FloatLane::Register =>
                        {
                            self.number_operand(line, value, scalar, TOP);
                        }
                        // The whole register, as the header declares it.
                        Some((FloatLane::Register, Some(domain)))
                            if lane == FloatLane::Register =>
                        {
                            self.float_label(line, lane, "xmm0", origin, None);
                            self.vector_operand(line, value, domain, TOP);
                        }
                        Some((FloatLane::Register, None)) if lane == FloatLane::Register => {
                            self.float_label(line, lane, "xmm0", origin, None);
                            self.integer_operand(line, value, TOP);
                        }
                        _ => {
                            self.float_label(line, lane, "xmm0", origin, None);
                            self.bits_operand(line, value, lane, origin);
                        }
                    }
                } else if let Some(value) = emit::returned(function, values) {
                    line.text
                        .push_str(if target.is_some() { ", " } else { " " });
                    // RAX may be no result: the return type is not decided.
                    if function
                        .return_claim
                        .as_ref()
                        .is_some_and(|claim| claim.mark)
                    {
                        line.text.push_str("/*?*/ ");
                    }
                    // The exact-casts layer: a constant just put into the
                    // variable whose unsigned extension is returned is the
                    // constant, which C converts to the return type.
                    if self.exact_casts
                        && let Some(returned) = returned
                        && let Some(constant) = self.returned_constant(value, returned)
                    {
                        let source = match returned {
                            Returned::Operand(_, source) | Returned::Operation(_, source) => source,
                        };
                        self.cite(line, value);
                        if let Op::Ext { v: cut, .. } = function.value(value).op
                            && self.tree.var(cut).is_none()
                        {
                            self.cite(line, cut);
                        }
                        if let Op::Extract { v, .. } = function.value(source).op {
                            self.cite(line, source);
                            self.cite(line, v);
                        } else {
                            self.cite(line, source);
                        }
                        let shown = function.value(source);
                        self.token(
                            line,
                            &literal(constant),
                            TokenKind::Literal,
                            shown.origin,
                            shown.basis,
                        );
                    } else {
                        match returned {
                            Some(returned) if self.tree.var(value) != Some(returned.var()) => {
                                // The returned expression reads the variable.
                                self.substitute = Some(returned);
                                self.operand(line, value, TOP);
                                self.substitute = None;
                            }
                            Some(Returned::Operand(_, source)) => {
                                self.give(line, source, self.return_dest, TOP, false)
                            }
                            Some(Returned::Operation(_, source)) => {
                                self.give(line, source, self.return_dest, TOP, true)
                            }
                            None => self.give(line, value, self.return_dest, TOP, false),
                        }
                    }
                }
                if target.is_some() {
                    line.text.push(')');
                }
                line.text.push(';');
                self.changed_preserved(line, values);
            }
            Terminator::TailCall { site, .. } => {
                // In a `void` function (readable-declarations layer) the
                // call is a statement and `return;` follows it. In one that
                // returns a vector type, so is a call of another function,
                // whose declared result C would not convert to the vector:
                // the return gives what the callee left in XMM0.
                let vector = match self.header_lane.filter(|_| self.floats) {
                    Some((FloatLane::Register, Some(domain)))
                        if self
                            .calls
                            .of_block(block)
                            .is_none_or(|call| call.target != Some(function.entry)) =>
                    {
                        Some(domain)
                    }
                    _ => None,
                };
                // In one whose returns show XMM0, the callee's result is
                // in XMM0 too: the return gives its lane as the header
                // declares it, and the call is a statement before it.
                let scalar = match self.header_lane.filter(|_| self.floats) {
                    Some((lane @ (FloatLane::Float | FloatLane::Double), _))
                    | Some((lane @ FloatLane::Register, None))
                        if self
                            .calls
                            .of_block(block)
                            .is_none_or(|call| call.target != Some(function.entry)) =>
                    {
                        Some(lane)
                    }
                    _ => None,
                };
                let statement = self.void_tail_calls || vector.is_some() || scalar.is_some();
                if !statement {
                    self.token(line, "return", TokenKind::Keyword, origin, Basis::Assumed);
                    line.text.push(' ');
                }
                match self.calls.of_block(block) {
                    // A call through a pointer is bracketed whole, so that
                    // `return` is never read as applied to the pointer.
                    Some(call)
                        if call.name.is_none()
                            && matches!(site.target, Target::Indirect { .. }) =>
                    {
                        line.text.push('(');
                        self.call(line, call, origin, site.target);
                        line.text.push(')');
                    }
                    Some(call) => self.call(line, call, origin, site.target),
                    None => {
                        self.record_unrecovered_call_site(line, origin, site.target, true);
                        line.text.push_str("__unrecovered_call()");
                    }
                }
                if statement {
                    line.text.push_str("; ");
                    self.token(line, "return", TokenKind::Keyword, origin, Basis::Assumed);
                }
                if let Some(domain) = vector {
                    line.text.push_str(" /*xmm0*/ (");
                    line.text.push_str(domain.type_name());
                    line.text.push_str(")__result_xmm0()");
                } else if let Some(lane) = scalar {
                    line.text.push(' ');
                    // A System V header whose XMM0 may be no result.
                    // The callee may not write the register at all.
                    if self.header_uncertain || function.kept_tail_results.contains(&block) {
                        line.text.push_str("/*?*/ ");
                    }
                    if lane == FloatLane::Register {
                        self.float_label(line, lane, "xmm0", origin, None);
                    }
                    line.text.push_str(match lane {
                        FloatLane::Float => "_mm_cvtss_f32((__m128)__result_xmm0())",
                        FloatLane::Double => "_mm_cvtsd_f64((__m128d)__result_xmm0())",
                        FloatLane::Register => "__result_xmm0()",
                    });
                }
                line.text.push_str("; /* tail call */");
            }
            Terminator::IndirectJump {
                target, targets, ..
            } => {
                self.token(
                    line,
                    "__jump_indirect",
                    TokenKind::Unknown,
                    origin,
                    Basis::Unknown,
                );
                line.text.push('(');
                self.operand(line, *target, TOP);
                line.text.push_str(");");
                if !targets.is_empty() {
                    let mut sorted = targets.clone();
                    sorted.sort_unstable();
                    sorted.dedup();
                    let names: Vec<String> =
                        sorted.iter().map(|&target| name(self, target)).collect();
                    let _ = write!(line.text, " /* inferred: {}", names.join(", "));
                    if let Some(refusal) = self.refusals.get(&block) {
                        let _ = write!(line.text, "; not a switch: {}", refusal.reason());
                    }
                    line.text.push_str(" */");
                }
            }
            Terminator::Unrecovered {
                target: Some(target),
                targets,
                values,
            } if targets.is_empty()
                && self
                    .function
                    .routine_exits
                    .iter()
                    .any(|(start, _)| start == target) =>
            {
                // A landing pad going on in code shown once as another
                // routine of this function, or in the function's own body,
                // in this function's frame.
                let name = self
                    .function
                    .routine_exits
                    .iter()
                    .find(|(start, _)| start == target)
                    .map_or_else(String::new, |(_, name)| name.clone());
                let body = super::emit::body_exit(self.function, *target);
                let text = if body {
                    format!("__continue_in_body(0x{target:x})")
                } else {
                    format!("__continue_in({name})")
                };
                self.token(line, &text, TokenKind::Keyword, origin, Basis::Derived);
                line.text.push(';');
                self.handed_over(line, *target, values);
                self.notes(line, condense::NoteHost::Exit(block));
            }
            Terminator::Unrecovered {
                target: Some(target),
                targets,
                ..
            } if targets.is_empty() && {
                let info = &self.function.blocks[block as usize];
                (info.first_insn + info.insn_count)
                    .checked_sub(1)
                    .and_then(|last| self.function.insns.get(last as usize))
                    .is_some_and(|insn| self.function.fragment_exits.contains(&insn.address))
            } =>
            {
                // A compiler-split part continuing in the function it
                // belongs to, in that function's frame.
                let text = format!("__continue_in_parent(0x{target:x})");
                self.token(line, &text, TokenKind::Keyword, origin, Basis::Derived);
                line.text.push(';');
                self.notes(line, condense::NoteHost::Exit(block));
            }
            Terminator::Unrecovered {
                target, targets, ..
            } => {
                let text = match target {
                    Some(target) => format!("__jump_unrecovered(0x{target:x})"),
                    None => {
                        let mut sorted = targets.clone();
                        sorted.sort_unstable();
                        sorted.dedup();
                        let names: Vec<String> =
                            sorted.iter().map(|&target| name(self, target)).collect();
                        format!("__unknown_continuation({})", names.join(", "))
                    }
                };
                self.token(line, &text, TokenKind::Unknown, origin, Basis::Unknown);
                line.text.push(';');
                self.notes(line, condense::NoteHost::Exit(block));
            }
            Terminator::NoReturn if self.precise_noreturn && self.ends_in_call(block) => {
                self.token(
                    line,
                    "__no_fallthrough",
                    TokenKind::Keyword,
                    EMPTY_ORIGIN,
                    Basis::Derived,
                );
                if self.assumed_noreturn(block) {
                    // Only the layout says the call does not return: a
                    // declared function starts after it, or after a call
                    // of the callee that it rests on.
                    self.stats.assumed_noreturn += 1;
                    line.text.push_str(
                        "(); /* assumed: only the layout shows the call does not return */",
                    );
                } else {
                    line.text.push_str("(); /* inferred after call */");
                }
            }
            Terminator::NoReturn => {
                self.token(line, "__trap", TokenKind::Keyword, origin, Basis::Derived);
                line.text.push_str("();");
            }
            Terminator::Switch { sel, cases, .. } => {
                self.token(line, "__switch", TokenKind::Unknown, origin, Basis::Unknown);
                line.text.push('(');
                self.operand(line, *sel, TOP);
                let _ = write!(line.text, "); /* {} cases */", cases.len());
            }
            Terminator::Jump(_) | Terminator::Branch { .. } => {
                self.token(
                    line,
                    "__invalid_exit()",
                    TokenKind::Unknown,
                    origin,
                    Basis::Unknown,
                );
                line.text.push(';');
            }
        }
    }

    fn keyword_line(&mut self, indent: usize, keyword: &str, block: BlockId, rest: &str) {
        let origin = self.end_origin(block);
        let mut line = Line::new(indent);
        self.token(
            &mut line,
            keyword,
            TokenKind::Keyword,
            origin,
            Basis::Derived,
        );
        line.text.push_str(rest);
        self.push(line);
    }

    fn label(&mut self, indent: usize, name: &str) {
        let mut line = Line::new(indent.saturating_sub(1));
        self.token(
            &mut line,
            name,
            TokenKind::Label,
            EMPTY_ORIGIN,
            Basis::Derived,
        );
        line.text.push(':');
        self.push(line);
    }

    /// The value printed in place of a returned variable when the copy at
    /// `index` only feeds the return that follows it: `v = x; return v;`
    /// prints as `return x;`. Nothing but statements that print nothing
    /// may stand between the two, and in particular no label.
    fn returned_copy(&self, nodes: &[Node], index: usize) -> Option<(Returned, usize)> {
        let (var, returned) = match nodes.get(index)? {
            Node::Stmt(Stmt::Copy { var, source }) => (*var, Returned::Operand(*var, *source)),
            Node::Stmt(Stmt::Assign { var, value }) => (*var, Returned::Operation(*var, *value)),
            _ => return None,
        };
        let mut next = index + 1;
        // A label no jump names prints nothing, and nothing enters there.
        loop {
            match nodes.get(next) {
                Some(Node::Stmt(statement)) if self.silent(statement) => next += 1,
                Some(Node::Label(label)) if !self.tree.label_used[*label as usize] => next += 1,
                _ => break,
            }
        }
        let Node::Exit { block } = nodes.get(next)? else {
            return None;
        };
        let Terminator::Return { target, values, .. } = &self.function.blocks[*block as usize].term
        else {
            return None;
        };
        if emit::pac_lr_return_target(self.function, *target).is_some() {
            return None;
        }
        // A two-register result prints both registers, and the copy would
        // stand in for one of them only.
        if target.is_none() && emit::pair_returned(self.function, values).is_some() {
            return None;
        }
        let value = emit::returned(self.function, values)?;
        // A floating-point return prints its lane, not the copied value.
        if emit::float_returned(self.function, values).is_some() {
            return None;
        }
        (self.tree.var(value) == Some(var) || self.reads(value, var, 0) == 1)
            .then_some((returned, next))
    }

    /// How many times the printed expression of `id` reads `var`.
    fn reads(&self, id: ValueId, var: VarIx, depth: usize) -> usize {
        if self.tree.var(id) == Some(var) {
            return 1;
        }
        if depth > 32 || !self.is_inline(id) {
            return 0;
        }
        let mut operands = Vec::new();
        emit::printed_operands(self.function, self.calls, id, &mut operands);
        let reads: usize = operands
            .iter()
            .map(|&operand| self.reads(operand, var, depth + 1))
            .sum();
        // The text of a shuffle names a vector once for each lane it takes
        // from it, however the code moved them.
        if reads == 1
            && let Some(named) = self.shuffle_reads(id)
        {
            return (named.iter())
                .map(|&operand| self.reads(operand, var, depth + 1))
                .sum();
        }
        reads * self.mask_reads(id)
    }

    /// Whether two operands print as the same text and mean the same.
    fn same_printed_operand(&self, a: ValueId, b: ValueId) -> bool {
        if a == b {
            return true;
        }
        let (x, y) = (self.function.value(a), self.function.value(b));
        if x.bits != y.bits || self.tree.var(a).is_some() || self.tree.var(b).is_some() {
            return self.tree.var(a).is_some() && self.tree.var(a) == self.tree.var(b);
        }
        match (&x.op, &y.op) {
            (Op::Const(p), Op::Const(q)) => {
                p.get() & mask(x.bits) == q.get() & mask(y.bits)
                    && super::address_constants::moves(self.function, a)
                        == super::address_constants::moves(self.function, b)
            }
            (Op::LiveIn(p), Op::LiveIn(q)) => p == q,
            _ => false,
        }
    }

    /// An arm that is one statement leaving the construct: printed on the
    /// line of its `if`. Returns the exit's block and the substituted
    /// returned value, or the jump node.
    fn one_line_jump<'n>(&self, nodes: &'n [Node]) -> Option<(&'n Node, Option<Returned>)> {
        let shown = self.shown(nodes);
        let jump = |node: &Node| match node {
            Node::Exit { block } => matches!(
                self.function.blocks[*block as usize].term,
                Terminator::Return { .. } | Terminator::NoReturn | Terminator::Unrecovered { .. }
            ),
            // With the step it needs, a `continue` takes two lines.
            Node::Continue { .. } => !matches!(self.steps.last(), Some(Some(_))),
            Node::Break { .. } | Node::Goto { .. } => true,
            _ => false,
        };
        match shown[..] {
            [node] if jump(node) => Some((node, None)),
            [
                Node::Stmt(Stmt::Copy { .. } | Stmt::Assign { .. }),
                node @ Node::Exit { .. },
            ] if jump(node) => {
                let index = nodes.iter().position(|candidate| {
                    matches!(
                        candidate,
                        Node::Stmt(Stmt::Copy { .. } | Stmt::Assign { .. })
                    )
                })?;
                let (source, _) = self.returned_copy(nodes, index)?;
                Some((node, Some(source)))
            }
            _ => None,
        }
    }

    /// Append a jump statement to `line`.
    fn jump_into(&mut self, line: &mut Line, node: &Node, returned: Option<Returned>) {
        match node {
            Node::Exit { block } => self.exit_into(line, *block, &[], returned),
            Node::Break { block } | Node::Continue { block } => {
                let keyword = if matches!(node, Node::Break { .. }) {
                    "break"
                } else {
                    "continue"
                };
                let origin = self.end_origin(*block);
                self.token(line, keyword, TokenKind::Keyword, origin, Basis::Derived);
                line.text.push(';');
            }
            Node::Goto { block, target } => {
                let origin = self.end_origin(*block);
                self.token(line, "goto", TokenKind::Keyword, origin, Basis::Derived);
                let _ = write!(line.text, " {};", self.label_name(*target));
            }
            _ => {}
        }
    }

    /// `if (cond) {` with the arms, whose test `joined` holds, with the
    /// tests of its arms that lead to the same places taken in (`absorb`).
    /// An `else if` chain stays flat, an `else` after an arm that never
    /// falls through prints after the `if`, and an arm that is one jump
    /// prints on the `if` line.
    fn if_chain(&mut self, indent: usize, joined: Joined<'_>) {
        let (mut test, mut then_, mut else_) = self.absorbed(joined);
        // `if (c) X else Y` where only Y never falls through prints as
        // `if (!c) Y` followed by X.
        // Where both leave and only Y is one jump: `if (c) X else Y`
        // prints as `if (!c) Y` followed by X, one brace fewer. So it does
        // where X nests deeper than Y: X stands one level less deep.
        if (!self.shown(else_).is_empty() && !self.leaves(then_) && self.leaves(else_))
            || (self.leaves(then_)
                && self.leaves(else_)
                && self.one_line_jump(then_).is_none()
                && (self.one_line_jump(else_).is_some()
                    || super::early_outs::shorter(else_, then_, &self.tree.label_used)))
        {
            test = test.negated();
            (then_, else_) = (else_, then_);
        }
        let origin = self.end_origin(test.first_block());
        let mut line = Line::new(indent);
        // What waits for a line runs before the test, not inside its arm.
        line.pieces = std::mem::take(&mut self.hidden);
        self.token(&mut line, "if", TokenKind::Keyword, origin, Basis::Derived);
        line.text.push_str(" (");
        self.conditions(&mut line, &test);
        line.text.push(')');
        let flatten = self.leaves(then_);
        if (flatten || self.shown(else_).is_empty())
            && let Some((jump, returned)) = self.one_line_jump(then_)
        {
            line.text.push(' ');
            if self.record {
                // What the arm runs before its jump: statements that print
                // nothing, and the copy a returned value stands for.
                for node in then_ {
                    if let Node::Stmt(statement) = node
                        && (self.silent(statement)
                            || returned.is_some_and(|returned| {
                                matches!(statement,
                                    Stmt::Copy { var, .. } | Stmt::Assign { var, .. }
                                        if *var == returned.var())
                            }))
                    {
                        line.pieces.push(Piece::Stmt {
                            stmt: statement.clone(),
                            prefix: false,
                        });
                    }
                }
            }
            self.jump_into(&mut line, jump, returned);
            self.push(line);
            self.nodes(else_, indent);
            return;
        }
        if self.shown(else_).is_empty()
            && let [Node::Stmt(statement)] = self.shown(then_)[..]
            && self.declares_nothing(statement)
        {
            // One statement that declares nothing: on the `if` line.
            let mark = self.lines.len();
            // The arm is a block of its own for what it names.
            let number = self.block_open.len() as u32;
            self.block_open.push(true);
            self.open_blocks.push(number);
            self.statement(indent + 1, statement);
            self.open_blocks.pop();
            self.block_open[number as usize] = false;
            if self.lines.len() == mark + 1 {
                let body = self.lines.pop().expect("the statement line");
                if self.record {
                    // The arm's statements in their order: those that print
                    // nothing, and the one on the line.
                    let mut run = self.runs.pop().unwrap_or_default();
                    for node in then_ {
                        match node {
                            Node::Stmt(hidden) if self.silent(hidden) => {
                                line.pieces.push(Piece::Stmt {
                                    stmt: hidden.clone(),
                                    prefix: false,
                                });
                            }
                            Node::Stmt(shown) if shown == statement => {
                                line.pieces.append(&mut run);
                            }
                            _ => {}
                        }
                    }
                    line.pieces.append(&mut run);
                }
                let skip = (indent + 1) * 4;
                line.text.push(' ');
                let offset = line.text.len() as u32 - skip as u32;
                line.text.push_str(body.text.get(skip..).unwrap_or(""));
                for mut token in body.tokens {
                    token.start = token.start.saturating_add(offset);
                    line.tokens.push(token);
                }
                for site in body.call_sites {
                    line.add_call_site(site);
                }
                // The accesses of `body` keep the place it was printed at,
                // which this line takes.
                self.push(line);
            } else {
                // The output limit: whatever was printed stays braced.
                line.text.push_str(" {");
                self.push(line);
                if let Some(head) = self.lines.pop() {
                    self.lines.insert(mark, head);
                    if self.record
                        && let Some(run) = self.runs.pop()
                    {
                        self.runs.insert(mark, run);
                    }
                }
                self.plain(indent, "}");
            }
            return;
        }
        line.text.push_str(" {");
        self.push(line);
        self.block(then_, indent + 1);
        if self.shown(else_).is_empty() {
            self.plain(indent, "}");
            return;
        }
        if flatten {
            // The `then` arm never falls through: what the `else` holds
            // follows the `if`.
            self.plain(indent, "}");
            self.nodes(else_, indent);
            return;
        }
        // An else arm that is exactly one `if` continues the chain.
        if let Some((before, mut joined, after)) = self.lone_test(else_, false) {
            let origin = self.end_origin(joined.test.first_block());
            let mut line = Line::new(indent);
            joined.test = joined.test.after(before);
            // Statements after the `if` in the arm run on no line.
            self.orphan(after);
            line.text.push_str("} else ");
            self.token(&mut line, "if", TokenKind::Keyword, origin, Basis::Derived);
            // Print the rest of the chain as an `if` of its own whose first
            // line is this one.
            self.else_if(indent, line, joined);
            return;
        }
        self.plain(indent, "} else {");
        self.block(else_, indent + 1);
        self.plain(indent, "}");
    }

    /// Whether printing a statement declares no variable: each variable it
    /// writes is already declared.
    fn declares_nothing(&self, statement: &Stmt) -> bool {
        // A variable shared by several blocks is declared after the header
        // when a nested block names it first.
        let declared = |var: VarIx| {
            let slot = var as usize;
            self.declared[slot] || self.tree.vars[slot].web || self.hoisted[slot]
        };
        match statement {
            Stmt::Assign { var, .. } | Stmt::Copy { var, .. } => declared(*var),
            Stmt::Move { dst, .. } => declared(*dst),
            Stmt::Effect { value, binds } => {
                !self.condensed.folds(*value)
                    && binds
                        .iter()
                        .filter_map(|&bind| self.tree.var(bind))
                        .all(declared)
            }
            Stmt::MemJoin { .. } | Stmt::HiddenSave { .. } => false,
        }
    }

    /// The `if` of an `else if`, whose line starts with `} else if`.
    fn else_if(&mut self, indent: usize, mut line: Line, joined: Joined<'_>) {
        let (test, then_, else_) = self.absorbed(joined);
        line.text.push_str(" (");
        self.conditions(&mut line, &test);
        line.text.push_str(") {");
        self.push(line);
        self.block(then_, indent + 1);
        if self.shown(else_).is_empty() {
            self.plain(indent, "}");
            return;
        }
        if let Some((before, mut joined, after)) = self.lone_test(else_, false) {
            let origin = self.end_origin(joined.test.first_block());
            let mut line = Line::new(indent);
            joined.test = joined.test.after(before);
            // Statements after the `if` in the arm run on no line.
            self.orphan(after);
            line.text.push_str("} else ");
            self.token(&mut line, "if", TokenKind::Keyword, origin, Basis::Derived);
            self.else_if(indent, line, joined);
            return;
        }
        self.plain(indent, "} else {");
        self.block(else_, indent + 1);
        self.plain(indent, "}");
    }

    /// `joined` with every test taken in that `absorb` can, the arm that
    /// prints first, and what the copies left out account for counted.
    fn absorbed<'n>(&mut self, joined: Joined<'n>) -> (Test, &'n [Node], &'n [Node]) {
        let Joined {
            mut test,
            mut then_,
            mut else_,
            dropped,
        } = self.absorb_all(joined);
        for nodes in dropped {
            self.orphan(nodes);
        }
        if self.shown(then_).is_empty() && !self.shown(else_).is_empty() {
            test = test.negated();
            (then_, else_) = (else_, then_);
        }
        (test, then_, else_)
    }

    /// Count the statements at the top of `nodes` that print nothing and
    /// that no recorded line runs: memory joins apart from stores.
    fn orphan(&mut self, nodes: &[Node]) {
        for node in nodes {
            match node {
                Node::Stmt(Stmt::MemJoin { .. }) => self.orphan_joins += 1,
                Node::Stmt(Stmt::HiddenSave { .. }) => self.orphans += 1,
                Node::Stmt(statement) if self.silent(statement) => self.orphans += 1,
                _ => {}
            }
        }
    }

    fn nodes(&mut self, nodes: &[Node], indent: usize) {
        let mut index = 0;
        // A folded call's result, with the node that must read it.
        let mut waiting: Vec<(usize, VarIx)> = Vec::new();
        while index < nodes.len() {
            self.check_folded(&mut waiting, index);
            if self.limited {
                return;
            }
            let node = &nodes[index];
            index += 1;
            match node {
                Node::Stmt(Stmt::Effect { value, binds }) if self.condensed.folds(*value) => {
                    // `v = f(); g(v);` is `g(f());`: the call runs on the
                    // line of its reader, before it.
                    let reader = (index..nodes.len()).find(|&at| match &nodes[at] {
                        Node::Stmt(statement) => !self.silent(statement),
                        Node::Label(block) => self.tree.label_used[*block as usize],
                        _ => true,
                    });
                    let reader = reader.or(self.test_follows.then_some(usize::MAX));
                    let bound = binds
                        .iter()
                        .find_map(|&bind| self.tree.var(bind).map(|var| (bind, var)));
                    match (reader, bound) {
                        (Some(reader), Some((bind, var))) => {
                            // A call folded into this one is printed where
                            // this one is: `h(g(f()))`.
                            for entry in waiting.iter_mut() {
                                if entry.0 == index - 1 {
                                    entry.0 = reader;
                                }
                            }
                            if self.record {
                                self.hidden.push(Piece::Stmt {
                                    stmt: Stmt::Effect {
                                        value: *value,
                                        binds: binds.clone(),
                                    },
                                    prefix: false,
                                });
                            }
                            self.folded.push((var, *value, bind));
                            waiting.push((reader, var));
                        }
                        _ => {
                            self.fold_failed = true;
                            if let Node::Stmt(statement) = node {
                                self.statement(indent, statement);
                            }
                        }
                    }
                }
                Node::Stmt(statement) => {
                    if self.prints_for(statement, nodes.get(index)) {
                        // `v = 0; while (c) { ...; v = v + 1; }` is
                        // `for (v = 0; c; v = v + 1) { ... }`.
                        self.for_(indent, statement, &nodes[index]);
                        index += 1;
                    } else if let Some(end) = self.store_chain(nodes, index - 1) {
                        // `*a = 0; *b = 0;` is `*a = *b = 0;`.
                        self.chained_stores(indent, &nodes[index - 1..end]);
                        index = end;
                    } else if let Some((source, exit)) = self.returned_copy(nodes, index - 1)
                        && let Node::Exit { block } = &nodes[exit]
                    {
                        // `v = x; return v;` is `return x;`. The copy still
                        // runs on the line of the return.
                        if self.record {
                            self.hidden.push(Piece::Stmt {
                                stmt: statement.clone(),
                                prefix: false,
                            });
                        }
                        for skipped in &nodes[index..exit] {
                            if let Node::Stmt(statement) = skipped {
                                self.statement(indent, statement);
                            }
                        }
                        let mut line = Line::new(indent);
                        self.exit_into(&mut line, *block, &[], Some(source));
                        self.push(line);
                        index = exit + 1;
                    } else if let Some((sel, end)) = self.selector_copy(nodes, index - 1)
                        && let Node::Switch {
                            block,
                            cases,
                            default,
                            ..
                        } = &nodes[end]
                    {
                        // `v = x - 1; switch (v)` is `switch (x)`. The
                        // assignment is not recorded: the text names `v`
                        // nowhere, so a check that reads it must fail.
                        if let Stmt::Assign { var, .. } = statement {
                            self.unassigned.push(*var);
                        }
                        for skipped in &nodes[index..end] {
                            if let Node::Stmt(statement) = skipped {
                                self.statement(indent, statement);
                            }
                        }
                        self.switch(indent, *block, sel, cases, default.as_deref());
                        index = end + 1;
                    } else {
                        self.statement(indent, statement);
                    }
                }
                Node::Label(block) => {
                    if self.tree.label_used[*block as usize] {
                        let name = self.label_name(*block);
                        self.label(indent, &name);
                    }
                }
                Node::Landing { block, target } => {
                    let name = self.landing_name(*block, *target);
                    self.label(indent, &name);
                }
                Node::If {
                    block,
                    cond,
                    then_,
                    else_,
                } => {
                    // `if (a) X; if (b) X;` where X never falls through is
                    // `if (a || b) X;`.
                    let mut joined = Joined::one(*block, *cond, then_, else_);
                    index = self.absorb_following(&mut joined, nodes, index);
                    // Behind an arm that leaves, the rest of the list is the
                    // other arm: `if_chain` has the shorter one first.
                    let rest = &nodes[index..];
                    if self.shown(joined.else_).is_empty()
                        && self.leaves(joined.then_)
                        && self.leaves(rest)
                        && super::early_outs::shorter(rest, joined.then_, &self.tree.label_used)
                    {
                        joined.else_ = rest;
                        index = nodes.len();
                    }
                    self.if_chain(indent, joined);
                }
                Node::While {
                    header,
                    prelude,
                    cond,
                    body,
                } => {
                    let (waiting, mark) = (self.hidden.len(), self.lines.len());
                    let pending = self.folded.len();
                    let outer = std::mem::replace(&mut self.test_follows, true);
                    self.nodes(prelude, indent);
                    self.test_follows = outer;
                    let into_test: Vec<ValueId> = self.folded[pending.min(self.folded.len())..]
                        .iter()
                        .map(|&(_, effect, _)| effect)
                        .collect();
                    if self.record {
                        // What the prelude runs without printing is part of
                        // each test; what waited before the loop runs once.
                        let start = if self.lines.len() > mark { 0 } else { waiting };
                        for piece in &mut self.hidden[start.min(waiting)..] {
                            if let Piece::Stmt { stmt, .. } = piece {
                                *piece = Piece::Head { stmt: stmt.clone() };
                            }
                        }
                    }
                    let origin = self.end_origin(*header);
                    let mut line = Line::new(indent);
                    self.token(
                        &mut line,
                        "while",
                        TokenKind::Keyword,
                        origin,
                        Basis::Derived,
                    );
                    line.text.push_str(" (");
                    self.condition(&mut line, *cond);
                    line.text.push_str(") {");
                    // A call folded into the test that the test did not
                    // print fails the fold.
                    let before = self.folded.len();
                    self.folded
                        .retain(|&(_, effect, _)| !into_test.contains(&effect));
                    self.fold_failed |= self.folded.len() != before;
                    self.push(line);
                    let step = match body.last() {
                        Some(Node::Stmt(step))
                            if self.tree.for_loops.binary_search(header).is_ok() =>
                        {
                            Some(step.clone())
                        }
                        _ => None,
                    };
                    self.loop_body(body, indent, step);
                    self.plain(indent, "}");
                }
                Node::DoWhile { latch, body, cond } => {
                    self.plain(indent, "do {");
                    self.loop_body(body, indent, None);
                    let origin = self.end_origin(*latch);
                    let mut line = Line::new(indent);
                    line.text.push_str("} ");
                    self.token(
                        &mut line,
                        "while",
                        TokenKind::Keyword,
                        origin,
                        Basis::Derived,
                    );
                    line.text.push_str(" (");
                    self.condition(&mut line, *cond);
                    line.text.push_str(");");
                    self.push(line);
                }
                Node::Loop { body, .. } => {
                    self.plain(indent, "while (true) {");
                    self.loop_body(body, indent, None);
                    self.plain(indent, "}");
                }
                Node::Once { body } => {
                    self.plain(indent, "do {");
                    self.block(body, indent + 1);
                    self.plain(indent, "} while (0);");
                }
                Node::Switch {
                    block,
                    sel,
                    cases,
                    default,
                } => {
                    let sel = self.moved_selector(*sel, None, cases).unwrap_or((*sel, 0));
                    self.switch(indent, *block, sel, cases, default.as_deref());
                }
                Node::Break { block } => self.keyword_line(indent, "break", *block, ";"),
                Node::Continue { block } => {
                    if let Some(Some(step)) = self.steps.last().cloned() {
                        self.statement(indent, &step);
                    }
                    self.keyword_line(indent, "continue", *block, ";");
                }
                Node::Goto { block, target } => {
                    let rest = format!(" {};", self.label_name(*target));
                    self.keyword_line(indent, "goto", *block, &rest);
                }
                Node::Exit { block } => {
                    // The landings of this exit follow it directly.
                    let mut landings = Vec::new();
                    for later in &nodes[index..] {
                        match later {
                            Node::Landing {
                                block: from,
                                target,
                            } if from == block => landings.push(*target),
                            Node::Stmt(_) | Node::Goto { .. } => {}
                            _ => break,
                        }
                    }
                    self.exit(indent, *block, &landings);
                }
            }
        }
        self.check_folded(&mut waiting, usize::MAX);
    }

    /// The base and constant offset of an address: `base + c`, `base - c`,
    /// or the address itself at offset zero.
    fn base_offset(&self, addr: ValueId) -> (ValueId, i128) {
        let value = self.function.value(addr);
        let signed = |c: ValueId| {
            self.constant(c).map(|constant| {
                let bits = self.bits(c);
                if bits >= 128 {
                    constant as i128
                } else if constant >> (bits - 1) & 1 == 1 {
                    constant as i128 - (1i128 << bits)
                } else {
                    constant as i128
                }
            })
        };
        match value.op {
            Op::Bin(BinaryOp::Add, a, b) if self.tree.var(addr).is_none() => match signed(b) {
                Some(offset) => (a, offset),
                None => match signed(a) {
                    Some(offset) => (b, offset),
                    None => (addr, 0),
                },
            },
            Op::Bin(BinaryOp::Subtract, a, b) if self.tree.var(addr).is_none() => match signed(b) {
                Some(offset) => (a, -offset),
                None => (addr, 0),
            },
            _ => (addr, 0),
        }
    }

    /// Whether two bases print as the same name and hold the same value.
    fn same_base(&self, a: ValueId, b: ValueId) -> bool {
        if a == b {
            return true;
        }
        match (self.tree.var(a), self.tree.var(b)) {
            (Some(x), Some(y)) => x == y && !self.tree.vars[x as usize].web,
            (None, None) => matches!(
                (&self.function.value(a).op, &self.function.value(b).op),
                (Op::LiveIn(p), Op::LiveIn(q)) if p == q
            ),
            _ => false,
        }
    }

    /// A run of two or more stores, from `start`, of one value at one
    /// width to bytes that do not overlap, at constant offsets from one
    /// base that cannot change in between: printed as one chained
    /// assignment. C does not order the stores of `a = b = v`; with
    /// disjoint bytes the order does not matter. An atomic operation is a
    /// line of its own. Returns the end of the run.
    fn store_chain(&self, nodes: &[Node], start: usize) -> Option<usize> {
        let store = |node: &Node| match node {
            Node::Stmt(Stmt::Effect { value, .. })
                if !self.condensed.is_quiet(*value)
                    && !super::x86_atomic::made(self.function, *value) =>
            {
                match self.function.value(*value).op {
                    Op::Store { addr, v, .. } => {
                        let bits = self.bits(v);
                        (is_standard(bits) || bits == 128).then_some((addr, v, bits))
                    }
                    _ => None,
                }
            }
            _ => None,
        };
        let (addr, first, bits) = store(nodes.get(start)?)?;
        // A field that points to a recovered structure is given its value
        // on its own line (`effect`).
        if self.pointer_field(addr, bits).is_some() {
            return None;
        }
        // The value is evaluated once: a variable, a constant or an entry
        // value, nothing that reads memory.
        let simple = |v: ValueId| self.tree.var(v).is_some() || self.function.value(v).op.is_leaf();
        if !simple(first) {
            return None;
        }
        let same_value = |v: ValueId| {
            v == first
                || match (self.tree.var(v), self.tree.var(first)) {
                    (Some(x), Some(y)) => x == y,
                    (None, None) => {
                        self.bits(v) == self.bits(first)
                            && self.constant(v).is_some()
                            && self.constant(v) == self.constant(first)
                    }
                    _ => false,
                }
        };
        let bytes = i128::from(bits.div_ceil(8));
        let (base, offset) = self.base_offset(addr);
        let fixed = match self.tree.var(base) {
            Some(var) => !self.tree.vars[var as usize].web,
            None => self.function.value(base).op.is_leaf(),
        };
        if !fixed {
            return None;
        }
        let mut taken = vec![offset];
        let mut end = start + 1;
        while taken.len() < MAX_CHAINED_STORES
            && let Some((next, v, width)) = nodes.get(end).and_then(store)
        {
            let (other, at) = self.base_offset(next);
            if width != bits
                || self.pointer_field(next, width).is_some()
                || !same_value(v)
                || !self.same_base(base, other)
                || taken
                    .iter()
                    .any(|&known| known < at + bytes && at < known + bytes)
            {
                break;
            }
            taken.push(at);
            end += 1;
        }
        (end - start >= 2).then_some(end)
    }

    /// Print a run of stores that `store_chain` found as one line.
    fn chained_stores(&mut self, indent: usize, run: &[Node]) {
        let mut line = Line::new(indent);
        let mut last = None;
        // A vector is stored as its type, as one store is (`effect`).
        let vector = |printer: &Self, v: ValueId| {
            (printer.bits(v) == 128)
                .then(|| printer.vector_domain(v))
                .flatten()
        };
        // One type for the line: a lane where the value is one or some
        // place is declared as one.
        let stores = |printer: &Self, node: &Node| match node {
            Node::Stmt(Stmt::Effect { value, .. }) => match printer.function.value(*value).op {
                Op::Store { addr, v, .. } => Some((*value, addr, v)),
                _ => None,
            },
            _ => None,
        };
        let mark = self.lane_mark();
        let mut lane = None;
        // The places given a zero of 32 bits, with the type of each.
        let mut zeros = Vec::new();
        for node in run {
            if let Some((value, addr, v)) = stores(self, node) {
                let own = self.lane_store(value, addr, v).1;
                if self.bits(v) == 32 && self.constant(v) == Some(0) {
                    zeros.push(own);
                }
                lane = lane.or(own);
            }
        }
        // Zero is the same bits as either: `x = n = 0`, a number and an
        // integer each stored as its own type.
        let mixed = zeros.len() == run.len() && zeros.contains(&None) && lane.is_some();
        if mixed {
            lane = None;
        }
        self.lane_stores_joined(mark);
        for (index, node) in run.iter().enumerate() {
            if let Some((value, addr, v)) = stores(self, node) {
                let value = &value;
                self.deref_float = if mixed { zeros[index] } else { lane };
                self.deref_vector = vector(self, v);
                self.dereference(&mut line, *value, self.bits(v), addr);
                self.deref_vector = None;
                line.text.push_str(" = ");
                last = Some(v);
            }
        }
        if let Some(v) = last {
            match (lane, vector(self, v)) {
                (Some(bits), _) => self.lane_operand(&mut line, v, bits, TERNARY),
                (None, Some(domain)) => self.vector_operand(&mut line, v, domain, TERNARY),
                (None, None) => {
                    self.operand(&mut line, v, TERNARY);
                }
            }
        }
        self.lane_read_done(mark);
        line.text.push(';');
        let mark = self.lines.len();
        self.push(line);
        if self.record
            && self.lines.len() > mark
            && let Some(pieces) = self.runs.last_mut()
        {
            for node in run {
                if let Node::Stmt(statement) = node {
                    pieces.push(Piece::Stmt {
                        stmt: statement.clone(),
                        prefix: false,
                    });
                }
            }
        }
    }

    /// A folded call whose reader is behind `index` and did not print it is
    /// a planning error: the text is printed again without folds.
    fn check_folded(&mut self, waiting: &mut Vec<(usize, VarIx)>, index: usize) {
        if waiting.is_empty() {
            return;
        }
        let folded = &mut self.folded;
        let mut failed = false;
        waiting.retain(|&(reader, var)| {
            if reader >= index {
                return true;
            }
            if let Some(position) = folded.iter().position(|&(other, ..)| other == var) {
                folded.remove(position);
                failed = true;
            }
            false
        });
        self.fold_failed |= failed;
    }

    /// `switch (sel) {`, each case's labels on one line with its statements
    /// below them, and `}`. The `switch` cites the indirect jump and the
    /// bracket the computation of its address, which the switch replaces:
    /// both hold only while the table holds the bytes its evidence read.
    fn switch(
        &mut self,
        indent: usize,
        block: BlockId,
        // `switch (x - 1)`, of a compiler that counts its cases from zero,
        // has the numbers of the source with `x`.
        (sel, offset): (ValueId, u64),
        cases: &[SwitchCase],
        default: Option<&[Node]>,
    ) {
        let function = self.function;
        let origin = self.end_origin(block);
        let computed = match &function.blocks[block as usize].term {
            Terminator::IndirectJump { target, .. } => function.value(*target).origin,
            _ => origin,
        };
        let width = function.value(sel).bits;
        let mut line = Line::new(indent);
        self.token(
            &mut line,
            "switch",
            TokenKind::Keyword,
            origin,
            Basis::Assumed,
        );
        line.text.push(' ');
        self.token(&mut line, "(", TokenKind::Punct, computed, Basis::Assumed);
        let start = line.text.len() as u32;
        self.operand(&mut line, sel, TOP);
        if self.record {
            line.pieces.push(Piece::Sel {
                value: sel,
                start,
                end: line.text.len() as u32,
            });
        }
        line.text.push_str(") {");
        self.push(line);
        for case in cases {
            let mut line = Line::new(indent);
            line.text
                .push_str(&case_labels(&moved_labels(&case.values, offset, width)));
            self.push(line);
            self.block(&case.body, indent + 1);
        }
        if let Some(default) = default {
            self.plain(indent, "default:");
            self.block(default, indent + 1);
        }
        self.plain(indent, "}");
    }

    /// The selector of the `switch` behind the assignment at `index`, and
    /// where that stands, when the variable holds `x + c` for the `switch`
    /// and nothing else reads it.
    fn selector_copy(&self, nodes: &[Node], index: usize) -> Option<((ValueId, u64), usize)> {
        let Node::Stmt(statement @ Stmt::Assign { var, value }) = nodes.get(index)? else {
            return None;
        };
        if !self.tree.riders.allow(statement) {
            return None;
        }
        let after = nodes[index + 1..].iter().position(|node| match node {
            Node::Stmt(statement) => !self.silent(statement),
            Node::Label(label) => self.tree.label_used[*label as usize],
            _ => true,
        })?;
        let end = index + 1 + after;
        let Node::Switch {
            block, sel, cases, ..
        } = &nodes[end]
        else {
            return None;
        };
        let tree = self.tree;
        if tree.vars[*var as usize].web || tree.var(*value) != Some(*var) {
            return None;
        }
        let moved = self.moved_selector(*sel, Some(*value), cases)?;
        (!emit::reads_var(self.function, self.calls, tree, *var, *block)).then_some((moved, end))
    }

    /// The `x` of a selector `x + c`, and what added to a label makes it
    /// one of `x`. The arithmetic wraps at the width of `x`, and so do the
    /// labels: one width of at least an `int`, which C does not promote.
    /// `held` is the value of a variable whose assignment then goes.
    fn moved_selector(
        &self,
        sel: ValueId,
        held: Option<ValueId>,
        cases: &[SwitchCase],
    ) -> Option<(ValueId, u64)> {
        let function = self.function;
        let here = |value: ValueId| Some(value) == held || held.is_none() && self.is_inline(value);
        if !self.readable_structure || !self.is_inline(sel) && held != Some(sel) {
            return None;
        }
        let mut sum = sel;
        if let Op::Ext {
            signed: false,
            v: value,
        } = function.value(sel).op
            && held != Some(sel)
            && here(value)
        {
            sum = value;
        }
        if !here(sum) {
            return None;
        }
        let Op::Bin(operator, x, constant) = function.value(sum).op else {
            return None;
        };
        let constant = super::address_constants::number(function, constant)? as u64;
        let offset = match operator {
            BinaryOp::Add => constant.wrapping_neg(),
            BinaryOp::Subtract => constant,
            _ => return None,
        };
        let bits = function.value(x).bits;
        let fits = |label: &u64| bits == 64 || label >> 32 == 0;
        (function.value(x).class == Class::Int
            && (bits == 32 || bits == 64)
            && bits == function.value(sum).bits
            && !matches!(function.value(x).op, Op::Const(_))
            && !self.prints_pointer(x)
            && cases.iter().all(|case| case.values.iter().all(fits)))
        .then_some((x, offset))
    }

    /// Number variables in the order the text first assigns them.
    fn number_all(&mut self, nodes: &[Node]) {
        for (index, node) in nodes.iter().enumerate() {
            match node {
                Node::Stmt(Stmt::Copy { .. } | Stmt::Assign { .. })
                    if self.returned_copy(nodes, index).is_some()
                        || self.selector_copy(nodes, index).is_some() => {}
                Node::Stmt(Stmt::Assign { var, .. } | Stmt::Copy { var, .. }) => {
                    self.number(*var);
                }
                Node::Stmt(Stmt::Move { dst, src }) => {
                    self.number(*src);
                    self.number(*dst);
                }
                Node::Stmt(Stmt::Effect { value, .. }) if self.condensed.folds(*value) => {}
                Node::Stmt(Stmt::Effect { binds, .. }) => {
                    for &bind in binds {
                        if let Some(var) = self.tree.var(bind) {
                            self.number(var);
                        }
                    }
                }
                Node::If { then_, else_, .. } => {
                    self.number_all(then_);
                    self.number_all(else_);
                }
                Node::While { prelude, body, .. } => {
                    self.number_all(prelude);
                    self.number_all(body);
                }
                Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => {
                    self.number_all(body)
                }
                Node::Switch { cases, default, .. } => {
                    for case in cases {
                        self.number_all(&case.body);
                    }
                    if let Some(default) = default {
                        self.number_all(default);
                    }
                }
                _ => {}
            }
        }
    }

    /// The clauses naming the registers the text lists as arguments that
    /// may only be left over from an earlier read (`calls::leftovers`):
    /// `sub_X r9` for a callee proven not to use them, and the base
    /// address a register still holds. A register some call sets for a
    /// callee, or a base some call passes any other way, is an argument at
    /// every call here and is not named. The readable view takes the named
    /// ones out of the lists (`guesses::leftover_arguments`).
    fn leftover_arguments(&self) -> Vec<String> {
        let shown =
            |call: &RecoveredCall| call.displayed_arguments().len().saturating_sub(call.kept());
        let mut parts = Vec::new();
        let mut unread: Vec<String> = Vec::new();
        for call in self.calls.calls.iter().filter(|call| call.unread > 0) {
            let (Some(target), Some(registers)) =
                (call.target, call.convention.map(argument_registers))
            else {
                continue;
            };
            let callee = call
                .name
                .clone()
                .unwrap_or_else(|| format!("sub_{target:x}"));
            let same = || {
                self.calls
                    .calls
                    .iter()
                    .filter(|other| other.target == call.target)
            };
            let kept = same()
                .map(|other| shown(other) - other.unread.min(shown(other)))
                .max()
                .unwrap_or(0);
            let listed = same().map(shown).max().unwrap_or(0);
            let Some(names) = registers
                .get(kept..listed)
                .filter(|names| !names.is_empty())
            else {
                continue;
            };
            // Overloads print alike: the address tells which is meant, and
            // no call of the name is taken for it by its text.
            let alike = self.calls.calls.iter().any(|other| {
                other.target != call.target
                    && match (&other.name, other.target) {
                        (Some(name), _) => *name == callee,
                        (None, Some(target)) => format!("sub_{target:x}") == callee,
                        (None, None) => false,
                    }
            });
            let callee = if alike {
                format!("{callee}@0x{target:x}")
            } else {
                callee
            };
            let entry = format!("{callee} {}", names.join(" "));
            if !unread.contains(&entry) {
                unread.push(entry);
            }
        }
        if !unread.is_empty() {
            parts.push(format!("{}: {}", super::guesses::UNREAD, unread.join(", ")));
        }
        let mut bases: Vec<u64> = Vec::new();
        for call in self.calls.calls.iter().filter(|call| call.bases > 0) {
            let held = &call.args[..call.args.len() - call.kept()];
            for arg in &held[held.len() - call.bases..] {
                bases.extend(super::calls::base_address(self.function, arg.value));
            }
        }
        bases.sort_unstable();
        bases.dedup();
        bases.retain(|&base| {
            self.calls.calls.iter().all(|call| {
                let args = call.displayed_arguments();
                let args = &args[..args.len().saturating_sub(call.kept())];
                args[..args.len() - call.bases.min(args.len())]
                    .iter()
                    .all(|arg| super::calls::base_address(self.function, arg.value) != Some(base))
            })
        });
        if !bases.is_empty() {
            let bases: Vec<String> = bases.iter().map(|base| format!("0x{base:x}")).collect();
            parts.push(format!("{}: {}", super::guesses::BASES, bases.join(", ")));
        }
        parts
    }

    fn header(&mut self) {
        let function = self.function;
        let assumed: Vec<&RecoveredCall> = self
            .calls
            .calls
            .iter()
            .filter(|call| {
                if self.qualified_abi_header {
                    call.assumption.is_some()
                } else {
                    call.convention.is_some()
                }
            })
            .collect();
        // What the text rests on, in one line.
        let mut parts = Vec::new();
        match self.frame_reloads {
            0 => {}
            1 => parts.push(
                "stores to the function's own frame between the switch's test and its dispatch leave its selector unchanged"
                    .to_owned(),
            ),
            count => parts.push(format!(
                "stores to the function's own frame between each of {count} switches' test and dispatch leave its selector unchanged"
            )),
        }
        if let Some(first) = assumed.first() {
            parts.push(format!(
                "{} at {} call{} with inferred arguments",
                crate::x86_32_abi::header_conventions(assumed.iter().map(|call| call.convention))
                    .unwrap_or_else(|| first
                        .convention
                        .map_or("", |convention| convention.name())
                        .to_owned()),
                assumed.len(),
                if assumed.len() == 1 { "" } else { "s" }
            ));
        }
        // Why a function is declared `void`, beside the declaration.
        if let Some(void) = &self.void_return {
            let mut names: Vec<&str> = void.via.iter().map(|callee| callee.name.as_str()).collect();
            names.extend(void.own.as_deref());
            names.sort_unstable();
            names.dedup();
            parts.push(format!(
                "declared void: every exit leaves no value or what a callee that returns nothing left ({})",
                names.join(", ")
            ));
        }
        // A call whose callee's reads, or the registers the caller set,
        // show no argument prints `(?)`: it may take arguments this
        // function received, and the parameters below list only what its
        // own code reads. So does a jump to a destination whose reads are
        // not known that hands on what this function received past the
        // arguments it shows (`?` after them).
        if self.explicit_call_arguments
            && !self.lists_own_parameters()
            && self.calls.calls.iter().any(|call| {
                call.arity == Source::Heuristic
                    && (call.args.is_empty() && !call.takes_nothing
                        || call.incomplete_arguments
                        || call.undecided_positions != 0)
                    && !call.hide_arguments
            })
        {
            parts.push(
                "a call shown with `(?)` may take arguments this function received; its parameters list only the registers its own code reads"
                    .to_owned(),
            );
        }
        if self.calls.calls.iter().any(|call| call.handed_on != 0) {
            parts.push(
                "a call of a variadic function lists as `/*?*/` the registers this function received that it may pass; the parameters list only the registers its own code reads"
                    .to_owned(),
            );
        }
        // A call whose callee may hand its stack argument slots on to code
        // not known, past slots an earlier call's stores left in place
        // (`RecoveredCall::stale_stack`).
        if self.explicit_call_arguments && self.calls.calls.iter().any(|call| call.stale_stack) {
            parts.push(
                "a call shown with `?` after its arguments may also pass on what this function stored in its stack argument slots for an earlier call"
                    .to_owned(),
            );
        }
        // The direction flag the function is entered with, read as clear
        // (`Function::direction_assumed`).
        if self.function.direction_assumed {
            parts.push(DIRECTION_CLEAR.to_owned());
        }
        // Registers the convention passes nothing in, whose entry value is
        // read as 0 where a partial write keeps bits of it
        // (`Function::entry_merges`).
        if !self.function.entry_merges.is_empty() {
            let them = if self.function.entry_merges.len() == 1 {
                "it"
            } else {
                "them"
            };
            parts.push(format!(
                "{} read as 0 where code writes only part of {them}: the convention passes nothing in {them}",
                self.function.entry_merges.join(", "),
            ));
        }
        // RAX cleared to 0 for the return after a call that may leave a
        // double, in code that shows no clearing of call-used registers
        // (`Function::zero_return_assumed`).
        // A System V variadic function tests AL, which its caller sets to
        // the vector registers the call uses, before it saves them for
        // `va_arg` (`if ((uint8_t)rax != 0)`): the convention, not a
        // parameter, gives AL that meaning.
        if self.summary.convention == Some(crate::ir::CallConvention::SysvAmd64)
            && super::callee_reads::variadic_prologue(self.function)
        {
            parts.push(
                "the function is variadic: AL, `(uint8_t)rax` at entry, holds an upper bound on the number of vector registers its caller passes arguments in"
                    .to_owned(),
            );
        }
        if self.function.zero_return_assumed {
            parts.push(
                "RAX cleared before a return after a call is the result, not cleared for hardening"
                    .to_owned(),
            );
        }
        if let Some(second) = self.function.second_beside {
            let register = match (second.rax, second.xmm1) {
                (true, true) => "RAX or XMM1",
                (true, false) => "RAX",
                _ => "XMM1",
            };
            parts.push(format!(
                "the result is XMM0 alone: {register} may hold a second one"
            ));
        }
        // A scalar written over XMM0's low lane, the other lanes what
        // scalar code left: the code of a `__m128d` result (`__vectorcall`,
        // an intrinsic) is that of a `double` one, under either convention.
        if matches!(
            self.summary.convention,
            Some(crate::ir::CallConvention::MicrosoftX64 | crate::ir::CallConvention::SysvAmd64)
        ) && let Some(lane) = emit::low_lane_result(self.function)
        {
            parts.push(
                match lane {
                    super::calls::FloatLane::Double => {
                        "XMM0's result read as its low double; its upper lane is not shown"
                    }
                    _ => "XMM0's result read as its low float; its upper lanes are not shown",
                }
                .to_owned(),
            );
        }
        // A call of a function with no known prototype, under System V, as
        // the first call: XMM0 still holds what this function received, and
        // nothing says whether the call takes it.
        // The same past the integer arguments it shows: an integer
        // argument register still holds what this function received. One
        // line says both.
        let float = self.calls.calls.iter().any(|call| call.float_unshown);
        let integer = self.calls.calls.iter().any(|call| call.integer_unshown);
        let kind = match (float, integer) {
            (true, true) => Some(""),
            (true, false) => Some("floating-point "),
            (false, true) => Some("integer "),
            (false, false) => None,
        };
        if let Some(kind) = kind {
            parts.push(format!(
                "a call of a function with no known prototype may also take {kind}arguments this function received"
            ));
        }
        // A number other code reads too, still in the register the next
        // argument would be in: the list leaves it out as a temporary.
        let mut calls: Vec<u64> = (self.calls.calls.iter())
            .filter(|call| call.number_left)
            .filter_map(|call| self.function.insns.get(call.instruction as usize))
            .map(|insn| insn.address)
            .collect();
        calls.sort_unstable();
        calls.dedup();
        if !calls.is_empty() {
            let calls: Vec<String> = calls.iter().map(|at| format!("{at:#x}")).collect();
            parts.push(format!(
                "a call of a function with no known prototype may also take a number this function works with and leaves in an XMM register (at {})",
                calls.join(", ")
            ));
        }
        // Nothing says whether the function received a number in the XMM
        // register beside the table a call is shown with.
        let mut calls: Vec<u64> = (self.calls.calls.iter())
            .filter(|call| call.table_or_number)
            .filter_map(|call| self.function.insns.get(call.instruction as usize))
            .map(|insn| insn.address)
            .collect();
        calls.sort_unstable();
        calls.dedup();
        if !calls.is_empty() {
            let calls: Vec<String> = calls.iter().map(|at| format!("{at:#x}")).collect();
            parts.push(format!(
                "a call through a table may take a floating-point argument this function received instead of the address of the call's table shown (at {})",
                calls.join(", ")
            ));
        }
        // What the inferred-types layer's frame names rest on. Only while
        // the body prints such a name (`settle_assumptions`).
        let mut frame_parts: Vec<(usize, FrameAssumption)> = Vec::new();
        let frame_named = self
            .decls
            .named
            .iter()
            .any(|named| matches!(named.place, super::inferred_types::Place::Frame(_)));
        if self.inferred() && self.decls.arithmetic_assumed && frame_named {
            frame_parts.push((parts.len(), FrameAssumption::Slots));
            parts.push(
                "a pointer indexed from a frame address stays below the register saves".to_owned(),
            );
        }
        // Floating-point operators print the operation of the default
        // MXCSR state; NaN payloads are not part of what they say.
        // x87 operators print the operation of the default control word,
        // on a register stack that never faults.
        let sse = self.floats && float::prints_float_operations(self.function, self.tree);
        let x87 = self.floats && float::prints_x87_operations(self.function, self.tree);
        if sse {
            parts.push(
                "default MXCSR (round to nearest, exceptions masked); NaN payloads unspecified"
                    .to_owned(),
            );
        }
        if x87 {
            if !sse {
                parts.push("NaN payloads unspecified".to_owned());
            }
            parts.push(
                "default x87 control word; x87 stack neither overflows nor underflows".to_owned(),
            );
        }
        // System V passes integer and floating-point arguments in two
        // register sequences: without a prototype the order between them
        // is not known.
        if self.summary.convention == Some(crate::ir::CallConvention::SysvAmd64)
            && (self.summary.params.iter().any(|param| {
                matches!(param.place, ParamPlace::Register(_))
                    && super::xmm_results::float_parameter(self.summary.convention, &param.name)
            }) || self.calls.calls.iter().any(|call| {
                call.convention == Some(crate::ir::CallConvention::SysvAmd64)
                    // A declaration gives the order.
                    && !call.prototyped
                    && call
                        .displayed_arguments()
                        .iter()
                        .any(|arg| arg.float.is_some())
            }))
        {
            parts.push(
                "floating-point arguments are listed after integer arguments; their positions are not known"
                    .to_owned(),
            );
        }
        if self.inferred() && self.decls.layout_sized {
            frame_parts.push((parts.len(), FrameAssumption::Sized));
            parts.push(
                "the size of an object passed by address is bounded by the frame layout".to_owned(),
            );
        }
        // Callees named from their code by a library rule rather than by a
        // table: each name once, with the address it stands for.
        let mut identified: Vec<String> = Vec::new();
        for call in &self.calls.calls {
            if call
                .inferred
                .as_deref()
                .is_some_and(|evidence| evidence.starts_with("libid:"))
                && let (Some(name), Some(target)) = (&call.name, call.target)
            {
                let entry = format!("{name} = sub_{target:x}");
                if !identified.contains(&entry) {
                    identified.push(entry);
                }
            }
        }
        if !identified.is_empty() {
            parts.push(format!(
                "{} identified from {} code: {}",
                if identified.len() == 1 {
                    "callee"
                } else {
                    "callees"
                },
                if identified.len() == 1 {
                    "its"
                } else {
                    "their"
                },
                identified.join(", ")
            ));
        }
        // Callees a library signature names: each once, with its address.
        let mut recognised: Vec<String> = Vec::new();
        for call in &self.calls.calls {
            if call
                .inferred
                .as_deref()
                .is_some_and(|evidence| evidence.starts_with(super::callees::SIGNATURE_EVIDENCE))
                && let (Some(name), Some(target)) = (&call.name, call.target)
            {
                let entry = format!("{name} = sub_{target:x}");
                if !recognised.contains(&entry) {
                    recognised.push(entry);
                }
            }
        }
        if !recognised.is_empty() {
            parts.push(format!(
                "{} matched by library signatures: {}",
                if recognised.len() == 1 {
                    "callee"
                } else {
                    "callees"
                },
                recognised.join(", ")
            ));
        }
        // Unnamed callees whose code resembles library code: the readable
        // view names those a tentative match names (`guesses`).
        let mut resembling: Vec<String> = Vec::new();
        for call in &self.calls.calls {
            if let (Some(resembles), Some(target)) = (&call.resembles, call.target) {
                let entry = format!("sub_{target:x} ~ {resembles}");
                if !resembling.contains(&entry) {
                    resembling.push(entry);
                }
            }
        }
        if !resembling.is_empty() {
            parts.push(format!(
                "{} {}: {}",
                if resembling.len() == 1 {
                    "callee"
                } else {
                    "callees"
                },
                super::guesses::RESEMBLES,
                resembling.join(", ")
            ));
        }
        parts.extend(self.leftover_arguments());
        let plural = |count: usize| if count == 1 { "" } else { "s" };
        let register_of = |call: &RecoveredCall| {
            call.convention
                .and_then(integer_return_register)
                .unwrap_or("the return register")
        };
        // A register the convention does not pass, set for a call: the
        // callee is not what the convention says it is. A register a Go
        // runtime routine's own contract reads (`Medium`) is no surprise.
        let carried: Vec<&RecoveredCall> = self
            .calls
            .calls
            .iter()
            .filter(|call| {
                call.carried
                    .is_some_and(|carried| carried.confidence == Confidence::Low)
            })
            .collect();
        if let Some(first) = carried.first() {
            parts.push(format!(
                "{} is set for {} call{}, which the convention does not pass",
                register_of(first),
                carried.len(),
                plural(carried.len())
            ));
        }
        let checks: Vec<&RecoveredCall> = self
            .calls
            .calls
            .iter()
            .filter(|call| call.keeps_result)
            .collect();
        if let Some(first) = checks.first() {
            parts.push(format!(
                "{} stack-cookie check{} taken to keep {}",
                checks.len(),
                plural(checks.len()),
                register_of(first)
            ));
        }
        if self.condensed.quiet_overwritten_stores > 0 {
            parts.push(format!(
                "{} store{} overwritten before any read not shown",
                self.condensed.quiet_overwritten_stores,
                plural(self.condensed.quiet_overwritten_stores)
            ));
        }
        if self.condensed.quiet_argument_stores > 0 {
            parts.push(format!(
                "{} store{} of stack arguments shown only as the arguments of their calls",
                self.condensed.quiet_argument_stores,
                plural(self.condensed.quiet_argument_stores)
            ));
        }
        if self.condensed.quiet_canary_stores > 0 {
            parts.push(
                "the stack canary at fs:0x28 is intact: its copy in the frame and its checks are not shown"
                    .to_owned(),
            );
        }
        let quiet = self.condensed.quiet_checks;
        if quiet > 0 {
            parts.push(format!(
                "the stack cookie is intact: {quiet} check{}{} not shown",
                plural(quiet),
                match self.condensed.quiet_cookie_stores {
                    0 => String::new(),
                    1 => " and its store".to_owned(),
                    stores => format!(" and {stores} stores"),
                }
            ));
        }
        if function
            .assumptions
            .iter()
            .any(|known| known.kind == super::hir::AssumptionKind::AuthenticatedReturn)
        {
            parts.push("return-address authentication succeeds".to_owned());
        }
        if function
            .assumptions
            .iter()
            .any(|known| known.kind == super::hir::AssumptionKind::ExclusiveStoreSucceeds)
        {
            parts.push("retried exclusive stores succeed".to_owned());
        }
        if let Some((handler, runtime)) = function.assumptions.iter().find_map(|known| match known
            .kind
        {
            super::hir::AssumptionKind::LanguageHandlerByData { handler, runtime } => {
                Some((handler, runtime))
            }
            _ => None,
        }) {
            parts.push(format!(
                "the language handler sub_{handler:x} reads its data as {} does (the data of the functions that name it decodes as that runtime's; its code is not checked)",
                runtime.name()
            ));
        }
        let assumed_noreturn = (0..function.blocks.len() as BlockId)
            .filter(|&block| {
                matches!(function.blocks[block as usize].term, Terminator::NoReturn)
                    && self.precise_noreturn
                    && self.ends_in_call(block)
                    && self.assumed_noreturn(block)
            })
            .count();
        if assumed_noreturn > 0 {
            parts.push(format!(
                "{assumed_noreturn} call{} that a declared function starts after (in the caller or down the callee's calls) do{} not return",
                if assumed_noreturn == 1 { "" } else { "s" },
                if assumed_noreturn == 1 { "es" } else { "" },
            ));
        }
        if !self.tree.hidden_saves.is_empty() {
            parts.push(format!(
                "saves of {} not shown, {CALLS_REACH_HANDED}",
                self.tree.hidden_saves.join(", ")
            ));
        }
        if self.tree.bounded_stores > 0 {
            parts.push(if self.tree.bounded_through_calls {
                format!("{BOUNDED_STORES}, {CALLS_REACH_HANDED}")
            } else {
                BOUNDED_STORES.to_owned()
            });
        }
        let within = [
            (self.tree.stores_within_objects, STORES_WITHIN_OBJECTS),
            (self.tree.stores_not_found, STORES_NOT_FOUND),
        ];
        let within: Vec<&str> = (within.into_iter())
            .filter_map(|(stores, clause)| (stores > 0).then_some(clause))
            .collect();
        if !within.is_empty() {
            parts.push(format!("{}, {CALLS_REACH_HANDED}", within.join(", ")));
        }
        // An address that starts outside every object leaves the function
        // partial instead; the clause above covers those only stores use.
        let open = |address: &&super::indexed_frame::Indexed| {
            !address.outside && !(address.stored_only && self.tree.stores_within_objects > 0)
        };
        let indexed = &self.tree.indexed;
        if indexed.unproven(&[]).any(|address| open(&address)) {
            parts.push(super::indexed_frame::WITHIN_OBJECT.to_owned());
        } else if indexed
            .unproven(&named_frame_slots(self.decls))
            .any(|address| open(&address))
        {
            frame_parts.push((parts.len(), FrameAssumption::Slots));
            parts.push(super::indexed_frame::WITHIN_OBJECT.to_owned());
        }
        if !self.tree.homes.registers.is_empty() {
            parts.push(format!(
                "spills of {} to the home space not shown",
                self.tree.homes.registers.join(", ")
            ));
        }
        if !self.tree.variadic.registers.is_empty() {
            // The basis of the inference, then what it means.
            let basis = if self.tree.variadic.stepped {
                "inferred from its stepping of the va_start pointer through the home slots as va_arg does"
            } else {
                "inferred from spills of the argument registers after its named ones that nothing else uses, which compilers emit only for va_start"
            };
            parts.push(format!(
                "the function is variadic ({basis}): the arguments after its named ones arrive in the remaining argument registers and on the stack, and it reads them through its va_list"
            ));
            parts.push(format!(
                "spills of {} to the home space for va_start not shown",
                self.tree.variadic.registers.join(", ")
            ));
        }
        self.assumes_at = self.lines.len();
        if !parts.is_empty() {
            let mut line = Line::new(0);
            let text = format!("// assumes: {}", parts.join("; "));
            let at = self.lines.len();
            self.assumes = Some((
                at,
                parts
                    .iter()
                    .enumerate()
                    .map(|(index, part)| {
                        let frame = frame_parts
                            .iter()
                            .find(|&&(at, _)| at == index)
                            .map(|&(_, kind)| kind);
                        (part.clone(), frame)
                    })
                    .collect(),
            ));
            self.token_with(
                &mut line,
                &text,
                TokenKind::Punct,
                EMPTY_ORIGIN,
                Basis::Assumed,
                None,
                assumed.first().and_then(|call| call.assumption),
            );
            self.push(line);
            if self.lines.len() == at {
                self.assumes = None;
            }
        }
        // The function's own name, when a table of the binary (or, marked,
        // a vtable slot or a library rule) gives one. A table that names
        // the function itself names its definition (below); a stub's or a
        // thunk's forwarded name, or an inferred one, is printed here and
        // the definition keeps `sub_<entry>`.
        if let Some((name, inferred)) = &self.calls.own_name
            && self.calls.definition_name.as_ref() != Some(name)
        {
            let mut line = Line::new(0);
            let text = if *inferred {
                format!("// name: {name} (inferred)")
            } else {
                format!("// name: {name}")
            };
            self.token_with(
                &mut line,
                &text,
                TokenKind::Punct,
                EMPTY_ORIGIN,
                Basis::Derived,
                Some(EntityRef::Address {
                    address: function.entry,
                }),
                None,
            );
            self.push(line);
        }
        // What the return type rests on, where the code alone does not
        // decide it (`return_type::classify`), printed above the header
        // once the header has its type.
        let claim_line = function
            .return_claim
            .as_ref()
            .and_then(|claim| claim.line.clone());
        let mut line = Line::new(0);
        let scalar_type = if self.summary.convention == Some(crate::ir::CallConvention::AvrGcc) {
            "uint16_t"
        } else if matches!(
            self.summary.convention,
            Some(
                crate::ir::CallConvention::MipsO32
                    | crate::ir::CallConvention::Ppc32Sysv
                    | crate::ir::CallConvention::Sparc32
                    | crate::ir::CallConvention::XtensaCall0
                    | crate::ir::CallConvention::XtensaWindowed
                    | crate::ir::CallConvention::Mips32O32
                    | crate::ir::CallConvention::Mips32O32Be
            )
        ) {
            "uint32_t"
        } else {
            "uint64_t"
        };
        let typed_return = self.types.and_then(|types| types.return_type());
        // A result narrower than the return register.
        let narrow_return = function.integer_result_bits.map(type_name);
        let returns = match self.summary.returns {
            // The readable-declarations layer: every exit leaves no value
            // or what a `void` callee left.
            _ if self.void_return.is_some() => "void",
            Returns::Value | Returns::Sometimes => typed_return
                .as_deref()
                .or(narrow_return.as_deref())
                .unwrap_or(scalar_type),
            Returns::Nothing | Returns::NoReturn => "void",
        };
        // Returns that show XMM0: the function returns its lane when every
        // return that shows a value does. The lane is the scalar one the
        // returns agree on; a return that hands the register on whole says
        // nothing against it.
        let mut float_lanes: Vec<FloatLane> = Vec::new();
        // The returns that show the register whole.
        let mut whole_returns = Vec::new();
        let mut integer_returns = false;
        let mut uncertain = false;
        // The vector type every whole register returned has.
        let mut vector_returns: Option<Option<vector::Domain>> = None;
        for block in &function.blocks {
            if let Terminator::Return { values, .. } = &block.term {
                match emit::float_returned_lane(function, values) {
                    Some(lane) => {
                        float_lanes.push(lane);
                        uncertain |= emit::float_return_uncertain(function, values);
                        if lane == FloatLane::Register {
                            whole_returns.push(&values[..]);
                            // The type the return statement shows the
                            // register with.
                            let domain = emit::returned_at(function, values).and_then(
                                |(_, shown)| match self.shown_vector(shown, false) {
                                    vector::Shown::Vector(domain) => Some(domain),
                                    vector::Shown::Other => self.vector_domain(shown),
                                    vector::Shown::Integer => None,
                                },
                            );
                            vector_returns = match vector_returns {
                                Some(known) if known != domain => Some(None),
                                _ => Some(domain),
                            };
                        }
                    }
                    None => integer_returns |= emit::returned(function, values).is_some(),
                }
            }
        }
        // A return type the code alone does not decide: the header claims
        // none (`return_type::Claim::mark`).
        let claimed = function.return_claim.as_ref().is_some_and(|claim| {
            claim.mark
                && (float_lanes.is_empty() || integer_returns || returns == "void" || claim.floats)
        });
        if claimed {
            line.text.push_str("/*?*/ ");
        }
        let returns = match (function.result_pair, float_lanes.first()) {
            // A proven two-register result: the structure of both
            // registers (`include/zword.h`), whatever each holds.
            (Some(proof), _) => {
                self.return_dest = Dest::Other;
                proof.pair.type_name()
            }
            (None, Some(&first)) if !integer_returns && returns != "void" => {
                let scalar = float_lanes
                    .iter()
                    .copied()
                    .find(|lane| *lane != FloatLane::Register)
                    .unwrap_or(first);
                // A whole register that holds data above the scalar
                // disagrees with it (`if (c) return _mm_loadu_ps(p);`).
                let lane = if float_lanes
                    .iter()
                    .all(|lane| *lane == scalar || *lane == FloatLane::Register)
                    && !whole_returns
                        .iter()
                        .any(|&values| emit::data_above(function, values, scalar))
                {
                    scalar
                } else {
                    FloatLane::Register
                };
                if uncertain && !claimed {
                    line.text.push_str("/*?*/ ");
                }
                self.header_uncertain = uncertain;
                // The lane is the result: the function returns a number.
                let number = self.floats && lane != FloatLane::Register;
                if !number {
                    self.float_label(&mut line, lane, "xmm0", EMPTY_ORIGIN, None);
                }
                self.header_lane = Some((lane, vector_returns.flatten()));
                match lane {
                    FloatLane::Float if number => "float",
                    FloatLane::Double if number => "double",
                    FloatLane::Float => "uint32_t",
                    FloatLane::Double => "uint64_t",
                    FloatLane::Register => vector_returns
                        .flatten()
                        .map_or("uint128_t", vector::Domain::type_name),
                }
            }
            _ if returns == scalar_type
                && typed_return.is_none()
                && narrow_return.is_none()
                && !function.forwarded_returns.is_empty() =>
            {
                // Every exit hands on what a call left in the result
                // registers, and nothing says what some of those calls
                // return: the function returns what they return, which
                // `auto` names whatever its type, where each return prints
                // its call (`return f(args);`) or a variable that holds the
                // call's result alone, declared `auto` where the call is.
                let mut auto_vars = Vec::new();
                self.unforwarded = function
                    .forwarded_returns
                    .iter()
                    .filter_map(|&block| {
                        let block = function.blocks.get(block as usize)?;
                        let Terminator::Return { values, .. } = &block.term else {
                            return None;
                        };
                        let printed = values.iter().any(|&(loc, value)| {
                            if !matches!(loc, RetLoc::Integer(_)) {
                                return false;
                            }
                            let Op::CallResult { call, .. } = function.value(value).op else {
                                return false;
                            };
                            if self.condensed.folds(call) {
                                return true;
                            }
                            let Some(var) = self.tree.var(value) else {
                                return false;
                            };
                            let alone = !self.tree.vars[var as usize].web
                                && !self.hoisted.get(var as usize).copied().unwrap_or(true)
                                && (0..function.values.len() as ValueId).all(|other| {
                                    other == value || self.tree.var(other) != Some(var)
                                });
                            if alone {
                                auto_vars.push(var);
                            }
                            alone
                        });
                        (!printed).then(|| {
                            block
                                .insn_count
                                .checked_sub(1)
                                .and_then(|last| {
                                    function.insns.get((block.first_insn + last) as usize)
                                })
                                .map_or(function.entry, |insn| insn.address)
                        })
                    })
                    .collect();
                self.return_dest = Dest::Other;
                if self.unforwarded.is_empty() {
                    self.auto_vars = auto_vars;
                    "auto"
                } else {
                    returns
                }
            }
            _ => {
                // What a return statement gives its value to, for the
                // readable-text layer's implicit conversions.
                self.return_dest = if !self.readable_text || returns == "void" {
                    Dest::Other
                } else if typed_return.as_deref() == Some(returns) {
                    if returns.ends_with('*') {
                        Dest::Pointer
                    } else {
                        Dest::Other
                    }
                } else {
                    match returns {
                        "uint64_t" => Dest::Unsigned(64),
                        "uint32_t" => Dest::Unsigned(32),
                        _ => Dest::Other,
                    }
                };
                returns
            }
        };
        self.token(
            &mut line,
            returns,
            TokenKind::Type,
            EMPTY_ORIGIN,
            Basis::Assumed,
        );
        // `char *name(`, as a pointer declaration is spelled elsewhere.
        if !(self.readable_text && returns.ends_with('*')) {
            line.text.push(' ');
        }
        let (name, basis) = match &self.calls.definition_name {
            Some(name) => (name.clone(), Basis::Observed),
            None => (format!("sub_{:x}", function.entry), Basis::Derived),
        };
        self.token_with(
            &mut line,
            &name,
            TokenKind::Function,
            EMPTY_ORIGIN,
            basis,
            Some(EntityRef::Address {
                address: function.entry,
            }),
            None,
        );
        line.text.push('(');
        let params = self.summary.params.clone();
        for (index, param) in params.iter().enumerate() {
            if index > 0 {
                line.text.push_str(", ");
            }
            // A parameter in an XMM register is the whole register, as
            // the text reads it; a library type never replaces that.
            let float = matches!(param.place, ParamPlace::Register(_))
                && super::xmm_results::float_parameter(self.summary.convention, &param.name);
            let (typed, renamed) = match (self.types, param.place) {
                (Some(types), ParamPlace::Register(var)) if !float => {
                    (types.param_type(var), types.param_name(var))
                }
                _ => (None, None),
            };
            let inferred = match param.place {
                ParamPlace::Register(var) if !float && typed.is_none() && renamed.is_none() => {
                    match self.decls.param(var) {
                        // The named-types layer: a narrow parameter whose
                        // low bits are read with one unsigned library type
                        // of that width is spelled with it.
                        Some(super::inferred_types::Decl::Uint(bits)) => self
                            .types
                            .and_then(|types| types.narrow_param_type(var, bits))
                            .map(str::to_owned)
                            .or(Some(super::inferred_types::Decl::Uint(bits).spelling())),
                        decl => decl.map(|decl| self.decl_spelling(decl)),
                    }
                }
                ParamPlace::Stack { offset } => self
                    .decls
                    .stack_params
                    .at(i64::from(offset))
                    .filter(|param| param.bits < 64)
                    .map(|param| type_name(param.bits)),
                _ => None,
            };
            let inferred = match param.place {
                ParamPlace::Stack { offset } => self
                    .declared_lane(lanes::LanePlace::Stack(i64::from(offset)))
                    .map(|bits| float::float_type(bits).to_owned())
                    .or(inferred),
                _ => inferred,
            };
            let ty = if float {
                match param.place {
                    ParamPlace::Register(var) => self.vector_param_type(var),
                    _ => None,
                }
                .unwrap_or("uint128_t")
            } else {
                typed.or(inferred.as_deref()).unwrap_or(scalar_type)
            };
            if param.doubtful {
                line.text.push_str("/*?*/ ");
            }
            line.text.push_str(ty);
            if !line.text.ends_with('*') {
                line.text.push(' ');
            }
            let name = renamed.unwrap_or(&param.name);
            if let ParamPlace::Register(var) = param.place {
                self.params_shown
                    .push((var, name.to_owned(), ty.to_owned()));
            }
            self.token(
                &mut line,
                name,
                TokenKind::Param,
                EMPTY_ORIGIN,
                Basis::Assumed,
            );
        }
        line.text.push_str(") {");
        if let Some(text) = claim_line {
            let text = if returns == "auto" {
                auto_claim(text)
            } else {
                text
            };
            let mut claim = Line::new(0);
            self.token_with(
                &mut claim,
                &text,
                TokenKind::Punct,
                EMPTY_ORIGIN,
                Basis::Derived,
                None,
                None,
            );
            self.push(claim);
        }
        self.push(line);
        // Variables shared by several blocks are declared here once the
        // body is printed: `declarations`.
        self.header_end = self.lines.len();
    }

    /// Drop the parts of the `// assumes:` line about frame names the body
    /// did not print (a slot named but read nowhere, a frame address whose
    /// object stayed memory), and the line when nothing is left of it.
    fn settle_assumptions(&mut self) {
        // A register the body names for a value it was entered with that no
        // parameter carries and no note before the text describes: said,
        // never left for the reader to guess.
        let mut undeclared = self.undeclared_registers();
        if self.function.entry_registers_declared {
            // A note before the text says what they hold.
            undeclared.clear();
        }
        // Microsoft x64 keeps XMM6 to XMM15 over a call, as RBX: a function
        // that saves one reads what its caller left, and no parameter.
        let volatile = if self.function.sysv_float_returns {
            16
        } else {
            6
        };
        self.undeclared_floats = undeclared
            .iter()
            .filter(|name| {
                name.strip_prefix("xmm")
                    .and_then(|number| number.parse::<u8>().ok())
                    .is_some_and(|number| number < volatile)
            })
            .cloned()
            .collect();
        // The default MXCSR the header assumes is the value MXCSR is read as.
        if self.assumes.as_ref().is_some_and(|(_, parts)| {
            parts
                .iter()
                .any(|(part, _)| part.starts_with("default MXCSR"))
        }) {
            undeclared.retain(|name| name != "mxcsr");
        }
        // The stack pointer is no value a caller passes: the text names
        // addresses in this function's frame by it (`rsp - 0x48`), and it
        // is declared as what it is.
        let stack: Vec<String> = undeclared
            .iter()
            .filter(|name| STACK_POINTERS.contains(&name.as_str()))
            .cloned()
            .collect();
        undeclared.retain(|name| !STACK_POINTERS.contains(&name.as_str()));
        let mut clauses: Vec<String> = Vec::new();
        if !undeclared.is_empty() {
            // `flags` and `nzcv` name several flags.
            let them =
                if undeclared.len() > 1 || ["flags", "nzcv"].contains(&undeclared[0].as_str()) {
                    "them"
                } else {
                    "it"
                };
            clauses.push(format!(
                "{} read as the caller left {them}; no parameter carries {them}",
                undeclared.join(", "),
            ));
        }
        for name in &stack {
            clauses.push(format!(
                "{name} is the stack pointer this code is entered with"
            ));
        }
        if self.read_only_literal
            || self.function.image_masks
            || !self.tree.constant_loads.is_empty()
        {
            clauses.push(READ_ONLY_DATA.to_owned());
        }
        if super::load_order::matters(self.function, self.summary.convention, &self.accessed) {
            clauses.push(super::load_order::CLAUSE.to_owned());
        }
        let read = (!clauses.is_empty()).then(|| clauses.join("; "));
        let Some((at, parts)) = self.assumes.take() else {
            if let Some(read) = read {
                self.insert_assumes(format!("// assumes: {read}"));
            }
            return;
        };
        // The frame names the body's lines print (a statement built only
        // to be hidden, such as a register save, prints none).
        let mut printed: Vec<&str> = Vec::new();
        for line in self.lines.get(self.header_end..).unwrap_or_default() {
            for token in &line.tokens {
                if token.kind == TokenKind::Local
                    && let Some(text) = line
                        .text
                        .get(token.start as usize..token.start as usize + usize::from(token.len))
                {
                    printed.push(text);
                }
            }
        }
        let used = |kind: FrameAssumption| {
            self.decls.named.iter().any(|named| {
                matches!(named.place, super::inferred_types::Place::Frame(_))
                    && (kind == FrameAssumption::Slots || named.array > 0)
                    && {
                        let name = named.name();
                        printed.iter().any(|text| {
                            text.strip_prefix(name.as_str())
                                .is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '[']))
                        })
                    }
            })
        };
        // The low lane's clause, where the header shows that lane alone.
        let low_lane = matches!(self.header_lane, Some((lane, _)) if lane != FloatLane::Register);
        let mut kept: Vec<&str> = parts
            .iter()
            .filter(|(part, _)| low_lane || !part.starts_with(LOW_LANE_CLAUSE))
            .filter(|(_, frame)| frame.is_none_or(used))
            .map(|(part, _)| part.as_str())
            .collect();
        if let Some(read) = &read {
            kept.push(read);
        }
        if (kept.len() == parts.len() && read.is_none()) || at >= self.lines.len() {
            return;
        }
        let old = self.lines[at].text.len();
        if kept.is_empty() {
            self.lines.remove(at);
            if self.record && at < self.runs.len() {
                let pieces = self.runs.remove(at);
                match self.runs.get_mut(at) {
                    Some(next) => {
                        let mut joined = pieces;
                        joined.append(next);
                        *next = joined;
                    }
                    None => {
                        let mut joined = pieces;
                        joined.append(&mut self.hidden);
                        self.hidden = joined;
                    }
                }
            }
            self.header_end = self.header_end.saturating_sub(1);
            self.bytes = self.bytes.saturating_sub(old + 1 + 16);
            return;
        }
        let text = format!("// assumes: {}", kept.join("; "));
        let line = &mut self.lines[at];
        if let Some(token) = line.tokens.first_mut() {
            token.len = text.len().min(usize::from(u16::MAX)) as u16;
        }
        self.bytes = self.bytes.saturating_sub(old) + text.len();
        line.text = text;
    }

    /// The registers the body's lines name for a value the routine was
    /// entered with that is no parameter (`Op::LiveIn` printed by the
    /// register's name), in the order they are first named.
    fn undeclared_registers(&self) -> Vec<String> {
        let roots: std::collections::HashSet<&str> = self
            .function
            .vars
            .iter()
            .filter_map(|var| match &var.variable {
                Variable::Register { root } => Some(root.as_str()),
                // The flags print by these names (`Function::var_name`).
                Variable::Flags => Some("flags"),
                Variable::Nzcv => Some("nzcv"),
                Variable::DirectionFlag => Some("df"),
                _ => None,
            })
            .collect();
        let mut named: Vec<String> = Vec::new();
        for line in self.lines.get(self.header_end..).unwrap_or_default() {
            for token in &line.tokens {
                if token.kind != TokenKind::Global {
                    continue;
                }
                let start = token.start as usize;
                let Some(text) = line.text.get(start..start + usize::from(token.len)) else {
                    continue;
                };
                if roots.contains(text) && !named.iter().any(|name| name == text) {
                    named.push(text.to_owned());
                }
            }
        }
        named
    }

    /// Insert an `// assumes:` line where the header puts it.
    fn insert_assumes(&mut self, text: String) {
        let at = self.assumes_at.min(self.lines.len());
        let mut line = Line::new(0);
        self.token_with(
            &mut line,
            &text,
            TokenKind::Punct,
            EMPTY_ORIGIN,
            Basis::Assumed,
            None,
            None,
        );
        self.bytes += line.text.len() + 1 + line.tokens.len() * 16;
        self.lines.insert(
            at,
            SourceLine {
                frame_store: None,
                text: line.text,
                source: None,
                call_sites: Vec::new(),
                stack_accesses: Vec::new(),
                tokens: line.tokens,
            },
        );
        if self.record && at <= self.runs.len() {
            self.runs.insert(at, Vec::new());
        }
        if self.header_end >= at {
            self.header_end += 1;
        }
    }

    /// The declarations after the header: the variables that are assigned
    /// on several paths or named outside the block of their assignment,
    /// unless the function's own block declared them where it first
    /// assigns them. Inserted after the header, with nothing recorded.
    fn declarations(&mut self) {
        // A variable with a library type (`library_types`) is declared on a
        // line of its own after the others: `T *a, b` would not make `b`
        // a pointer.
        let types = self.types;
        let decls = self.decls;
        // A pointer the inferred-types layer declares is declared on a line
        // of its own, as a library type is.
        let floats: Vec<Option<&'static str>> = (0..self.tree.vars.len())
            .map(|var| self.float_var_type(var as VarIx))
            .collect();
        let lane_vars = self.vectors.lanes.clone();
        let typed = |var: usize| -> Option<String> {
            if let Some(float) = floats[var] {
                return Some(float.to_owned());
            }
            types
                .and_then(|types| types.var_type(var as VarIx))
                .map(str::to_owned)
                .or_else(|| match decls.var(var as VarIx) {
                    Some(
                        decl @ (super::inferred_types::Decl::Pointer(..)
                        | super::inferred_types::Decl::Struct(_)
                        | super::inferred_types::Decl::Int32
                        | super::inferred_types::Decl::Int64
                        | super::inferred_types::Decl::String),
                    ) => Some(lanes::decl_spelling(decls, lane_vars.as_ref(), decl)),
                    _ => None,
                })
        };
        // A variable the inferred-types layer declares narrower is declared
        // with the variables of that width.
        let width = |var: usize, info: &emit::VarInfo| match decls.var(var as VarIx) {
            Some(super::inferred_types::Decl::Uint(bits)) => bits,
            Some(super::inferred_types::Decl::Bool) => 1,
            Some(super::inferred_types::Decl::Int32) => 32,
            _ => info.bits,
        };
        let mut widths: Vec<(u16, Class, Option<String>)> = Vec::new();
        for (var, info) in self.tree.vars.iter().enumerate() {
            let key = (width(var, info), info.class, typed(var));
            if self.top_declared[var] && self.names[var] != 0 && !widths.contains(&key) {
                widths.push(key);
            }
        }
        widths.sort_by(
            |(bits, class, typed), (other_bits, other_class, other_typed)| {
                (typed.is_some(), *class == Class::Flags, *bits, typed).cmp(&(
                    other_typed.is_some(),
                    *other_class == Class::Flags,
                    *other_bits,
                    other_typed,
                ))
            },
        );
        let mut lines = Vec::new();
        // The frame slots and globals the inferred-types layer names, by
        // width: `uint64_t local_28, local_30;`, `extern uint32_t g_6b094;`.
        for global in [false, true] {
            let widths = [8u16, 16, 32, 64].map(|bits| (bits, false));
            for (bits, lane) in widths.into_iter().chain([(32, true), (64, true)]) {
                let names: Vec<String> = self
                    .decls
                    .named
                    .iter()
                    .enumerate()
                    .filter(|&(index, named)| {
                        self.named_used[index]
                            && named.bits == bits
                            && self.declared_lane(lanes::LanePlace::Named(index)).is_some() == lane
                            && named.array == 0
                            && !self.decls.named_types.contains_key(&index)
                            && matches!(named.place, super::inferred_types::Place::Global(_))
                                == global
                    })
                    .map(|(_, named)| named.name())
                    .collect();
                if names.is_empty() {
                    continue;
                }
                let mut line = Line::new(1);
                if global {
                    line.text.push_str("extern ");
                }
                match lane {
                    true => line.text.push_str(float::float_type(bits)),
                    false => line.text.push_str(&type_name(bits)),
                }
                for (index, name) in names.iter().enumerate() {
                    line.text.push_str(if index == 0 { " " } else { ", " });
                    let kind = if global {
                        TokenKind::Global
                    } else {
                        TokenKind::Local
                    };
                    self.token(&mut line, name, kind, EMPTY_ORIGIN, Basis::Assumed);
                }
                line.text.push(';');
                lines.push(line);
            }
        }
        // Frame objects passed by address that only the frame layout
        // sizes, one per line (`uint8_t local_30[0x18];`).
        for (index, named) in self.decls.named.iter().enumerate() {
            if !self.named_used[index] || named.array == 0 {
                continue;
            }
            let mut line = Line::new(1);
            // The struct-types layer: a frame object laid out as a
            // structure (`struct s_1400010a0_1 local_58;`).
            if let Some(structure) = named
                .structure
                .and_then(|index| self.decls.structs.get(usize::from(index)))
            {
                let _ = write!(line.text, "struct {} ", structure.name);
                self.token(
                    &mut line,
                    &named.name(),
                    TokenKind::Local,
                    EMPTY_ORIGIN,
                    Basis::Assumed,
                );
                line.text.push(';');
                lines.push(line);
                continue;
            }
            line.text.push_str("uint8_t ");
            self.token(
                &mut line,
                &named.name(),
                TokenKind::Local,
                EMPTY_ORIGIN,
                Basis::Assumed,
            );
            let _ = write!(line.text, "[{:#x}];", named.array);
            lines.push(line);
        }
        // The array-types layer: arrays at fixed addresses, one per line
        // (`extern uint64_t g_78bda0[];`).
        for (index, &(base, bits)) in self.decls.global_arrays.iter().enumerate() {
            if !self.arrays_used[index] {
                continue;
            }
            let mut line = Line::new(1);
            line.text.push_str("extern ");
            match self.declared_lane(lanes::LanePlace::Array(index)) {
                Some(bits) => line.text.push_str(float::float_type(bits)),
                None => line.text.push_str(&type_name(bits)),
            }
            line.text.push(' ');
            self.token(
                &mut line,
                &format!("g_{base:x}"),
                TokenKind::Global,
                EMPTY_ORIGIN,
                Basis::Assumed,
            );
            line.text.push_str("[];");
            lines.push(line);
        }
        // The propagated-types layer: the slots and globals of a library
        // type or `const char *`, by type; a pointer spelled with `*` on a
        // line of its own (`T *a, b` would not make `b` a pointer).
        let named_types: std::collections::HashMap<usize, String> = self
            .decls
            .named_types
            .iter()
            .map(|(&index, ty)| (index, self.named_type(index).unwrap_or_else(|| ty.clone())))
            .collect();
        for global in [false, true] {
            let mut groups: Vec<(&str, Vec<String>)> = Vec::new();
            for (index, named) in self.decls.named.iter().enumerate() {
                let Some(ty) = named_types.get(&index) else {
                    continue;
                };
                if !self.named_used[index]
                    || matches!(named.place, super::inferred_types::Place::Global(_)) != global
                {
                    continue;
                }
                match groups
                    .iter_mut()
                    .find(|(known, _)| *known == ty.as_str() && !ty.ends_with('*'))
                {
                    Some((_, names)) => names.push(named.name()),
                    None => groups.push((ty.as_str(), vec![named.name()])),
                }
            }
            for (ty, names) in groups {
                let mut line = Line::new(1);
                if global {
                    line.text.push_str("extern ");
                }
                line.text.push_str(ty);
                let kind = if global {
                    TokenKind::Global
                } else {
                    TokenKind::Local
                };
                for (index, name) in names.iter().enumerate() {
                    if index > 0 {
                        line.text.push_str(", ");
                    } else if !ty.ends_with('*') {
                        line.text.push(' ');
                    }
                    self.token(&mut line, name, kind, EMPTY_ORIGIN, Basis::Assumed);
                }
                line.text.push(';');
                lines.push(line);
            }
        }
        // The strings behind the pointers of the data the text names.
        for (address, strings) in self.calls.constants.pointed() {
            let (name, strings) = strings.split_at(
                strings
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .unwrap_or(strings.len()),
            );
            let named = |text: &str| {
                text.match_indices(name).any(|(at, _)| {
                    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
                    !text[..at].ends_with(word) && !text[at + name.len()..].starts_with(word)
                })
            };
            if !self.lines.iter().any(|line| named(&line.text)) {
                continue;
            }
            let mut line = Line::new(1);
            line.text.push_str("// ");
            self.token_with(
                &mut line,
                name,
                TokenKind::Global,
                EMPTY_ORIGIN,
                Basis::Assumed,
                Some(EntityRef::Address { address: *address }),
                None,
            );
            line.text.push_str(strings);
            lines.push(line);
        }
        // The stack buffers of the readable-text layer, first.
        let buffers = if self.readable_text {
            types
                .map(|types| types.buffer_declarations())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        for declaration in buffers {
            let mut line = Line::new(1);
            let (ty, rest) = declaration
                .split_once(' ')
                .unwrap_or(("", declaration.as_str()));
            let (name, rest) = rest.split_once('[').unwrap_or((rest, ""));
            self.token(&mut line, ty, TokenKind::Type, EMPTY_ORIGIN, Basis::Assumed);
            line.text.push(' ');
            self.token(
                &mut line,
                name,
                TokenKind::Local,
                EMPTY_ORIGIN,
                Basis::Assumed,
            );
            line.text.push('[');
            line.text.push_str(rest);
            lines.push(line);
        }
        for (bits, class, ty) in widths {
            let mut names: Vec<u32> = self
                .tree
                .vars
                .iter()
                .enumerate()
                .filter(|(var, info)| {
                    self.top_declared[*var]
                        && width(*var, info) == bits
                        && info.class == class
                        && typed(*var).as_deref() == ty.as_deref()
                        && self.names[*var] != 0
                })
                .map(|(var, _)| self.names[var])
                .collect();
            names.sort_unstable();
            let groups: Vec<Vec<u32>> = match ty.as_deref() {
                Some(ty) if !matches!(ty, "float" | "double" | "int32_t") => {
                    names.into_iter().map(|name| vec![name]).collect()
                }
                _ => vec![names],
            };
            let spelled = ty.clone().unwrap_or_else(|| self.type_of(bits, class));
            for (var, &number) in self.names.iter().enumerate() {
                if number != 0
                    && self.top_declared[var]
                    && groups.iter().flatten().any(|&name| name == number)
                {
                    self.var_types[var] = Some(spelled.clone());
                }
            }
            for names in groups {
                let mut line = Line::new(1);
                match &ty {
                    Some(ty) => line.text.push_str(ty),
                    None => line.text.push_str(&self.type_of(bits, class)),
                }
                for (index, name) in names.iter().enumerate() {
                    let separator = match (index, line.text.ends_with('*')) {
                        (0, true) => "",
                        (0, false) => " ",
                        _ => ", ",
                    };
                    line.text.push_str(separator);
                    self.token_with(
                        &mut line,
                        &format!("v{name}"),
                        TokenKind::Local,
                        EMPTY_ORIGIN,
                        Basis::Derived,
                        Some(EntityRef::Variable { id: *name }),
                        None,
                    );
                }
                line.text.push(';');
                lines.push(line);
            }
        }
        if lines.is_empty() {
            return;
        }
        // The body gives way to the declarations at the output limits.
        let room = (MAX_LINES - 1).saturating_sub(lines.len());
        let stored = self.call_sites_stored;
        let size = |line: &SourceLine| {
            line.text.len()
                + 1
                + line.tokens.len() * 16
                + if stored {
                    call_site_bytes(&line.call_sites)
                } else {
                    0
                }
        };
        let wanted: usize = lines
            .iter()
            .map(|line| line.text.len() + 1 + line.tokens.len() * 16)
            .sum();
        while self.lines.len() > self.header_end
            && (self.lines.len() > room || self.bytes + wanted > MAX_TEXT_BYTES - 64)
        {
            if let Some(line) = self.lines.pop() {
                self.bytes = self.bytes.saturating_sub(size(&line));
            }
            self.limited = true;
        }
        if self.record {
            self.runs.truncate(self.lines.len());
        }
        let at = self.header_end.min(self.lines.len());
        for (offset, line) in lines.into_iter().enumerate() {
            self.bytes += line.text.len() + 1 + line.tokens.len() * 16;
            self.stats.tokens += line.tokens.len() as u32;
            self.lines.insert(
                at + offset,
                SourceLine {
                    frame_store: None,
                    text: line.text,
                    source: None,
                    call_sites: Vec::new(),
                    stack_accesses: Vec::new(),
                    tokens: line.tokens,
                },
            );
            if self.record {
                self.runs
                    .insert((at + offset).min(self.runs.len()), Vec::new());
            }
        }
    }
}

/// A rendered constant (`literals`) without the `(uintN_t)` cast it carries
/// where its value is used as an integer: `"..."` or `&name`. An address
/// inside an object (`((uint64_t)&name + 0x10)`) keeps its form.
fn without_integer_cast(text: &str, bits: u16) -> Option<&str> {
    let bare = text.strip_prefix(&format!("(uint{bits}_t)"))?;
    (bare.starts_with('"') || bare.starts_with("L\"") || bare.starts_with('&')).then_some(bare)
}

/// The label a `goto` to `block` names.
/// The number of leading lines of a text that define the structures of the
/// struct-types layer (`struct s_<entry>_<n> {` ... `};`), which the printer
/// puts above the function and records no run for.
pub(crate) fn type_definition_lines(lines: &[&str]) -> usize {
    let mut at = 0;
    while lines
        .get(at)
        .is_some_and(|line| line.starts_with("struct s_") && line.ends_with(" {"))
    {
        match lines[at..].iter().position(|line| *line == "};") {
            Some(end) => at += end + 1,
            None => return 0,
        }
    }
    at
}

pub(crate) fn label_name(function: &Function, block: BlockId) -> String {
    match function.blocks.get(block as usize) {
        Some(target) => match target.kind {
            BlockKind::Code => format!("L_{:x}", target.start),
            BlockKind::EntryStub => "L_entry".to_owned(),
            BlockKind::Leave => format!("L_leave_{block}_{:x}", target.start),
        },
        None => format!("L_invalid_{block}"),
    }
}

/// The label of the landing of an indirect jump out of `block` to `target`.
pub(crate) fn landing_name(function: &Function, block: BlockId, target: BlockId) -> String {
    let from = function
        .blocks
        .get(block as usize)
        .map_or(0, |block| block.start);
    format!("{}_from_{from:x}", label_name(function, target))
}

/// Labels with `offset` added, as numbers of `bits` bits.
fn moved_labels(values: &[u64], offset: u64, bits: u16) -> Vec<u64> {
    let mask = if bits < 64 { (1 << bits) - 1 } else { u64::MAX };
    let moved = |value: &u64| match offset {
        0 => *value,
        _ => value.wrapping_add(offset) & mask,
    };
    values.iter().map(moved).collect()
}

/// The labels of one case: runs of three or more consecutive values as a
/// GNU C range `case a ... b:`, the others one by one.
pub(crate) fn case_labels(values: &[u64]) -> String {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut labels = Vec::new();
    let mut index = 0;
    while index < sorted.len() {
        let start = sorted[index];
        let mut end = index;
        while end + 1 < sorted.len() && sorted[end + 1] == sorted[end].wrapping_add(1) {
            end += 1;
        }
        if end - index >= 2 {
            labels.push(format!(
                "case {} ... {}:",
                literal(u128::from(start)),
                literal(u128::from(sorted[end]))
            ));
            index = end + 1;
        } else {
            labels.push(format!("case {}:", literal(u128::from(start))));
            index += 1;
        }
    }
    labels.join(" ")
}

/// The numbers `n` where `v<n>` is a name of the image the text may show: a
/// callee's, the function's own, or that of what a constant points at. A
/// value of that number would read as the function or the object.
fn numbers_of_names(calls: &CallTable) -> std::collections::HashSet<u32> {
    let mut numbers = std::collections::HashSet::new();
    let mut note = |name: &str| {
        let number = name
            .strip_prefix('v')
            .filter(|digits| digits.bytes().all(|byte| byte.is_ascii_digit()))
            .and_then(|digits| digits.parse::<u32>().ok());
        numbers.extend(number);
    };
    let own = calls.own_name.as_ref().map(|(name, _)| name);
    for name in own.into_iter().chain(&calls.definition_name).chain(
        calls
            .calls
            .iter()
            .flat_map(|call| [&call.name, &call.via])
            .flatten(),
    ) {
        note(name.split('(').next().unwrap_or(name));
    }
    for text in calls.constants.names() {
        for word in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
            note(word);
        }
    }
    numbers
}

/// Where a register stands among Go's further integer result registers
/// (`ssa_build::go_further_result_registers`), on either architecture.
fn go_result_position(register: &str) -> usize {
    use crate::ir::CallConvention;
    [
        CallConvention::GoInternalArm64,
        CallConvention::GoInternalAmd64,
    ]
    .into_iter()
    .find_map(|convention| {
        super::ssa_build::go_further_result_registers(convention)
            .iter()
            .position(|&root| root == register)
    })
    .unwrap_or(usize::MAX)
}

/// Emit a simplified function as C-like pseudocode.
///
/// The decompilation's status is `Complete` unless an issue other than an
/// assumed call convention, a printed unknown value, an indirect or
/// unrecovered continuation, or the output limit makes it partial.
pub fn emit(
    ir: &FunctionIr,
    function: &Function,
    calls: &CallTable,
    summary: &FunctionSummary,
    profile: &SemanticProfile,
    jump_tables: &[(u64, JumpTableEvidence)],
    budget: Budget,
) -> Result<Emitted, EmitError> {
    emit_typed(
        ir,
        function,
        calls,
        summary,
        profile,
        jump_tables,
        budget,
        None,
    )
}

/// As `emit`, printing the types of `library_types` (see that module).
#[allow(clippy::too_many_arguments)]
pub fn emit_typed(
    ir: &FunctionIr,
    function: &Function,
    calls: &CallTable,
    summary: &FunctionSummary,
    profile: &SemanticProfile,
    jump_tables: &[(u64, JumpTableEvidence)],
    budget: Budget,
    types: Option<&super::library_types::Typing>,
) -> Result<Emitted, EmitError> {
    emit_with(
        ir,
        function,
        calls,
        summary,
        profile,
        jump_tables,
        budget,
        false,
        types,
    )
    .map(|(emitted, _)| emitted)
}

/// As `emit`, with what each printed line runs, for the check of the
/// printed text. The lines are the ones `emit` prints.
#[allow(clippy::too_many_arguments)]
pub fn emit_recorded(
    ir: &FunctionIr,
    function: &Function,
    calls: &CallTable,
    summary: &FunctionSummary,
    profile: &SemanticProfile,
    jump_tables: &[(u64, JumpTableEvidence)],
    budget: Budget,
    types: Option<&super::library_types::Typing>,
) -> Result<(Emitted, Recorded), EmitError> {
    let (emitted, recorded) = emit_with(
        ir,
        function,
        calls,
        summary,
        profile,
        jump_tables,
        budget,
        true,
        types,
    )?;
    Ok((
        emitted,
        recorded.ok_or(EmitError::Internal("nothing was recorded"))?,
    ))
}

/// The text; where it declares a buffer of a library call whose bytes other
/// lines reach through the stack pointer, the text with addresses alone: as C
/// the buffer would be another object.
#[allow(clippy::too_many_arguments)]
fn emit_with(
    ir: &FunctionIr,
    function: &Function,
    calls: &CallTable,
    summary: &FunctionSummary,
    profile: &SemanticProfile,
    jump_tables: &[(u64, JumpTableEvidence)],
    budget: Budget,
    record: bool,
    types: Option<&super::library_types::Typing>,
) -> Result<(Emitted, Option<Recorded>), EmitError> {
    let emit = |types| {
        emit_once(
            ir,
            function,
            calls,
            summary,
            profile,
            jump_tables,
            budget.clone(),
            record,
            types,
        )
    };
    let printed = emit(types)?;
    let lines = printed.0.decompilation.lines.iter();
    match types
        .and_then(|types| types.with_buffers_in_the_frame(lines.map(|line| line.text.as_str())))
    {
        Some(joined) => emit(Some(&joined)),
        None => Ok(printed),
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_once(
    ir: &FunctionIr,
    function: &Function,
    calls: &CallTable,
    summary: &FunctionSummary,
    profile: &SemanticProfile,
    jump_tables: &[(u64, JumpTableEvidence)],
    budget: Budget,
    record: bool,
    types: Option<&super::library_types::Typing>,
) -> Result<(Emitted, Option<Recorded>), EmitError> {
    let (switches, refusals) = switch::recover_with_refusals(
        function,
        jump_tables,
        profile.has_reloaded_selector(),
        summary.convention,
    );
    let build = |riders: Riders| {
        emit::build_declared(
            function,
            calls,
            summary.convention,
            &switches,
            budget.clone(),
            profile.is_readable(),
            profile.has_readable_structure(),
            profile.has_readable_declarations(),
            riders,
        )
    };
    let render = |tree: Tree| {
        emit_tree(
            ir, function, calls, summary, profile, record, types, &switches, &refusals, tree,
        )
    };
    let share = |tree: &Tree| {
        profile
            .has_readable_structure()
            .then(|| emit::ends_shared(function, calls, tree))?
    };
    let mut failed = Vec::new();
    for round in 0..=MAX_RIDE_ROUNDS {
        let riders = if profile.has_readable_structure() && round < MAX_RIDE_ROUNDS {
            Riders::Except(failed.clone())
        } else {
            Riders::None
        };
        let (printed, shared) = emit_laid_out(build(riders)?, &render, &share)?;
        match printed {
            // The layout that counts on rides is another one, and may copy
            // more for them than they save.
            Printed::Text(text) if text.0.stats.rides != 0 => {
                // (Only the text without rides may be complete.)
                let partial = text.0.decompilation.status != DecompilationStatus::Complete
                    && !partial_in_any_layout(function);
                if !partial && text.0.decompilation.lines.len() > MAX_COMPARED_LINES {
                    return Ok(with_shared_ends(*text, shared, &render));
                }
                let tree = build(Riders::None)?;
                if !partial && emit::surely_pays(function, calls, &text.0.tree, &tree) {
                    return Ok(with_shared_ends(*text, shared, &render));
                }
                return Ok(match emit_laid_out(tree, &render, &share) {
                    Ok((Printed::Text(plain), shared)) if !pays(&text.0, &plain.0) => {
                        with_shared_ends(*plain, shared, &render)
                    }
                    _ => with_shared_ends(*text, shared, &render),
                });
            }
            Printed::Text(text) => return Ok(with_shared_ends(*text, shared, &render)),
            Printed::Unridden(vars) => failed.extend(vars),
        }
    }
    Err(EmitError::Internal("an assignment rides that none may"))
}

/// Whether a text is kept over the plain one: a complete one over a partial
/// one, else by [`emit::shortening_pays`].
fn pays(text: &Emitted, plain: &Emitted) -> bool {
    let complete =
        |emitted: &Emitted| emitted.decompilation.status == DecompilationStatus::Complete;
    if complete(text) != complete(plain) {
        return complete(text);
    }
    let lines = |emitted: &Emitted| emitted.decompilation.lines.len() as i64;
    let added = i64::from(emit::jump_cost(&text.tree)) - i64::from(emit::jump_cost(&plain.tree));
    let gotos = emit::more_gotos(&text.tree, &plain.tree);
    emit::shortening_pays(lines(plain) - lines(text), added, gotos)
}

/// A layout with the tails several arms end in written once behind them
/// ([`emit::ends_shared`]).
type Shared = Option<Tree>;

/// The text chosen for a function, or that of its layout with shared ends:
/// where that is as complete, needs no more jumps and no more lines (a test
/// printed for several arms may have come apart), and says something fewer
/// times. The printer joins some copies itself, `a || b` for two arms of one
/// body: the shared ends would only turn such a test around.
fn with_shared_ends(
    text: (Emitted, Option<Recorded>),
    shared: Shared,
    render: &dyn Fn(Tree) -> Result<Printed, EmitError>,
) -> (Emitted, Option<Recorded>) {
    let Some(tree) = shared else {
        return text;
    };
    let Ok(Printed::Text(other)) = render(tree) else {
        return text;
    };
    // Lines, and those of them that hold a statement.
    let size = |emitted: &Emitted| {
        let lines = &emitted.decompilation.lines;
        let says = |line: &&SourceLine| {
            let text = line.text.trim();
            !text.is_empty() && !text.starts_with('}') && text != "break;"
        };
        (lines.len(), lines.iter().filter(says).count())
    };
    let (before, after) = (size(&text.0), size(&other.0));
    if other.0.decompilation.status == text.0.decompilation.status
        && emit::more_gotos(&other.0.tree, &text.0.tree) <= 0
        && after.0 <= before.0
        && after != before
        && after.1 <= before.1
    {
        *other
    } else {
        text
    }
}

/// The text of a tree, or of the one made without the shortening passes
/// (`Tree::unshortened`), and the tree that `share` makes of the one printed.
fn emit_laid_out(
    mut tree: Tree,
    render: &dyn Fn(Tree) -> Result<Printed, EmitError>,
    share: &dyn Fn(&Tree) -> Shared,
) -> Result<(Printed, Shared), EmitError> {
    let unshortened = tree.unshortened.take();
    let shared = share(&tree);
    let shortened = match (render(tree)?, &unshortened) {
        (Printed::Text(text), Some(_)) => text,
        (printed, _) => return Ok((printed, shared)),
    };
    let Some(plain) = unshortened else {
        return Ok((Printed::Text(shortened), shared));
    };
    // A tail printed once, or a cleanup chain behind one label, stays only
    // where the finished text is shorter by more lines than its jumps and
    // depth cost (`emit::shortening_pays`): tests the printer joins (`a || b`, `a && b`) can
    // make the copies print shorter than the tree suggests.
    let of_plain = share(&plain);
    let plain = match render(*plain) {
        Ok(Printed::Text(text)) => text,
        Ok(unridden) => return Ok((unridden, None)),
        Err(_) => return Ok((Printed::Text(shortened), shared)),
    };
    if pays(&shortened.0, &plain.0) {
        Ok((Printed::Text(shortened), shared))
    } else {
        Ok((Printed::Text(plain), of_plain))
    }
}

/// The frame slots the inferred-types layer names.
fn named_frame_slots(decls: &super::inferred_types::Inferred) -> Vec<(i64, i64)> {
    decls
        .named
        .iter()
        .filter_map(|named| match named.place {
            super::inferred_types::Place::Frame(at) => {
                let bytes = u32::from(named.bits.div_ceil(8)).max(named.array);
                Some((at, i64::from(bytes)))
            }
            super::inferred_types::Place::Global(_) => None,
        })
        .collect()
}

/// Whether the function itself, not a layout, leaves its text partial.
fn partial_in_any_layout(function: &Function) -> bool {
    function.omitted_issues > 0
        || (function.issues.iter()).any(|issue| issue.kind != IssueKind::InferredCallAbi)
        || (function.blocks.iter()).any(|block| matches!(block.term, Terminator::Switch { .. }))
}

/// Layouts tried without the assignments the one before could not print in
/// a test; then none prints there.
const MAX_RIDE_ROUNDS: usize = 3;

/// A text with more lines is not compared with the one without rides: laying
/// out such a function again takes seconds.
const MAX_COMPARED_LINES: usize = 1000;

/// What printing one tree came to.
enum Printed {
    Text(Box<(Emitted, Option<Recorded>)>),
    /// Assignments the layout counted on in a test (`rides`) that did not
    /// print there exactly once.
    Unridden(Vec<VarIx>),
}

/// [`emit_with`] for one tree of the function.
#[allow(clippy::too_many_arguments)]
fn emit_tree(
    ir: &FunctionIr,
    function: &Function,
    calls: &CallTable,
    summary: &FunctionSummary,
    profile: &SemanticProfile,
    record: bool,
    types: Option<&super::library_types::Typing>,
    switches: &switch::Switches,
    refusals: &std::collections::HashMap<BlockId, switch::Refusal>,
    mut tree: Tree,
) -> Result<Printed, EmitError> {
    let return_slot_stores = tree.return_slot_stores;
    let void_return = types
        .filter(|_| profile.has_readable_declarations())
        .and_then(|types| {
            super::readable_declarations::void_return(function, summary, types.void_exits())
        });
    let void_tail_calls = profile.has_readable_declarations()
        && (void_return.is_some() || matches!(summary.returns, Returns::Nothing));
    let mut coverage = Coverage {
        blocks: ir.blocks.len(),
        recorded_instructions: ir.blocks.iter().map(|block| block.instructions.len()).sum(),
        structured_diamonds: tree.stats.ifs as usize,
        structured_loops: tree.stats.loops as usize,
        ..Coverage::default()
    };
    if profile.has_readable_structure() {
        coverage.chain_switches = tree.stats.chain_switches;
        for cause in &tree.goto_causes {
            *coverage
                .goto_causes
                .entry(cause.name().to_owned())
                .or_default() += 1;
        }
    }
    for insn in &function.insns {
        coverage.rendered_instructions += 1;
        match insn.status {
            LiftStatus::Exact => coverage.rendered_exact += 1,
            LiftStatus::Partial => coverage.rendered_partial += 1,
            LiftStatus::Opaque => coverage.rendered_opaque += 1,
        }
    }
    let condensed = condense::plan(function, calls, &tree, summary.convention);
    // `while (true) { v = f(); if (!v) break; ... }` is `while (f()) { ... }`
    // when the plan folds the call into the test. The plain printing that
    // follows a failed fold prints the tree as it was.
    let tested = {
        let quiet = |statement: &Stmt| {
            condensed.silent(statement)
                || matches!(statement, Stmt::Effect { value, .. } if condensed.folds(*value))
        };
        super::loop_tests::testable(&tree.nodes, &tree.label_used, &quiet).then(|| {
            let mut nodes = tree.nodes.clone();
            super::loop_tests::tested_with(&mut nodes, &tree.label_used, &quiet);
            nodes
        })
    };
    let rendered = types.map(|types| types.for_tree(function, &tree));
    let in_buffer = |value| {
        rendered
            .as_ref()
            .is_some_and(|rendered| rendered.in_buffer(value))
    };
    let prototyped = |value| {
        rendered.as_ref().is_some_and(|rendered| {
            calls.calls.iter().any(|call| {
                call.args.iter().any(|arg| arg.value == value)
                    && rendered.prototyped_call(call.instruction)
            })
        })
    };
    let typed_slot = |offset| {
        rendered
            .as_ref()
            .and_then(|rendered| rendered.stack_slot_bits(offset))
    };
    let folded = |id: ValueId| condensed.fold.get(id as usize).copied().unwrap_or(false);
    let var_type = |var| {
        rendered
            .as_ref()
            .and_then(|rendered| rendered.var_type(var).map(str::to_owned))
    };
    let var_unsigned = |var| {
        rendered
            .as_ref()
            .is_some_and(|rendered| rendered.var_unsigned(var).is_some())
    };
    let var_word_type = |var| {
        rendered
            .as_ref()
            .and_then(|rendered| rendered.var_word_type(var).map(str::to_owned))
    };
    let integer_argument = |value| {
        rendered
            .as_ref()
            .is_some_and(|rendered| rendered.integer_argument(value))
    };
    let mut decls = if profile.has_readable_text() && profile.has_inferred_types() {
        super::inferred_types::infer(
            function,
            calls,
            &tree,
            |var| {
                rendered
                    .as_ref()
                    .is_some_and(|rendered| rendered.var_type(var).is_some())
            },
            // Only a parameter the header declares can take a type: any
            // other register is the entry value `include/zword.h` declares.
            |register| {
                let header = summary.params.iter().any(|param| {
                    param.place == ParamPlace::Register(register)
                        && !super::xmm_results::float_parameter(summary.convention, &param.name)
                });
                !header
                    || rendered.as_ref().is_some_and(|rendered| {
                        rendered.param_type(register).is_some()
                            || rendered.param_name(register).is_some()
                    })
            },
            // A pointer of big-endian code would read in the target's byte
            // order, which the text's loads do not.
            !emit::big_endian_memory(summary.convention),
            Some(super::inferred_types::FrameInputs {
                in_buffer: &in_buffer,
                buffers: rendered
                    .as_ref()
                    .map(|rendered| rendered.buffer_extents())
                    .unwrap_or_default(),
                typed_slot: &typed_slot,
                prototyped: &prototyped,
                home: if summary.convention == Some(crate::ir::CallConvention::MicrosoftX64) {
                    0x20
                } else {
                    0
                },
            }),
            profile.has_exact_casts(),
            // The struct-types layer names its structures after the entry.
            profile.has_struct_types().then_some(ir.entry),
            // The propagated-types layer reads the fold plan the text is
            // printed with (a second printing only folds less).
            (profile.has_exact_casts() && profile.has_propagated_types()).then_some(
                super::inferred_types::PropagateInputs {
                    folded: &folded,
                    var_type: &var_type,
                    var_unsigned: &var_unsigned,
                    var_word_type: &var_word_type,
                    integer_argument: &integer_argument,
                },
            ),
            // The array-types layer: scaled indexes print as subscripts.
            profile.has_exact_casts() && profile.has_array_types(),
            // The cast-types layer: 64-bit signed variables.
            profile.has_exact_casts() && profile.has_cast_types(),
        )
    } else {
        super::inferred_types::Inferred::default()
    };
    // The inferred-types layer: incoming stack-argument slots the header
    // declares read and write as those parameters (x86-64).
    if profile.has_readable_text()
        && profile.has_inferred_types()
        && matches!(
            summary.convention,
            Some(crate::ir::CallConvention::SysvAmd64 | crate::ir::CallConvention::MicrosoftX64)
        )
        && let Some(sp) = function
            .vars
            .iter()
            .position(|var| matches!(&var.variable, Variable::Register { root } if root == "rsp"))
    {
        let declared: Vec<(i64, String)> = summary
            .params
            .iter()
            .filter_map(|param| match param.place {
                ParamPlace::Stack { offset } => Some((i64::from(offset), param.name.clone())),
                ParamPlace::Register(_) => None,
            })
            .collect();
        decls.stack_params =
            super::home_space::stack_parameters(function, sp as super::hir::VarId, &declared);
    }
    let vectors = if profile.has_readable_text()
        && matches!(
            summary.convention,
            Some(crate::ir::CallConvention::SysvAmd64 | crate::ir::CallConvention::MicrosoftX64)
        ) {
        vector::vectors(function, &tree)
    } else {
        vector::Vectors::default()
    };
    let own_lanes = if profile.has_readable_text() {
        float::float_vars(function, &tree)
    } else {
        Vec::new()
    };
    let named_numbers = numbers_of_names(calls);
    let print = |hoisted: Vec<bool>,
                 condensed: condense::Plan,
                 vectors: vector::Vectors,
                 nodes: &[Node]| {
        let memcmp = memcmp_compares(function, |result| tree.var(result).is_some());
        let mut printer = Printer {
            ir,
            function,
            calls,
            summary,
            tree: &tree,
            frame_reloads: switches
                .values()
                .filter(|switch| switch.frame_reload)
                .count(),
            lines: Vec::new(),
            bytes: 0,
            limited: false,
            call_site_evidence: profile.has_call_site_evidence() || FORCED_CALL_SITES.get(),
            call_sites_stored: profile.has_call_site_evidence(),
            explicit_call_arguments: profile.has_explicit_call_arguments(),
            precise_noreturn: profile.has_precise_noreturn(),
            qualified_abi_header: profile.has_qualified_abi_header(),
            names: vec![0; tree.vars.len()],
            next_name: function.var_number_base,
            named_numbers: &named_numbers,
            params_shown: Vec::new(),
            var_types: vec![None; tree.vars.len()],
            declared: vec![false; tree.vars.len()],
            hoisted,
            // Block zero is the function body, which never ends.
            steps: Vec::new(),
            block_open: vec![true],
            open_blocks: vec![0],
            declared_in: vec![0; tree.vars.len()],
            escaped: vec![false; tree.vars.len()],
            cited: vec![false; function.insns.len()],
            unknown_seen: vec![false; function.values.len()],
            accessed: std::collections::HashMap::new(),
            substitute: None,
            stats: EmitStats {
                tree: tree.stats,
                ..EmitStats::default()
            },
            record,
            hidden: Vec::new(),
            after_atomic: Vec::new(),
            atomic_done: None,
            printed_atomics: Vec::new(),
            runs: Vec::new(),
            orphans: 0,
            orphan_joins: 0,
            condensed,
            folded: Vec::new(),
            fold_read: None,
            fold_failed: false,
            riding: Vec::new(),
            rode: Vec::new(),
            ride_failed: Vec::new(),
            unassigned: Vec::new(),
            test_follows: false,
            top_declared: vec![false; tree.vars.len()],
            header_end: 0,
            assumes_at: 0,
            assumes: None,
            types: rendered.as_ref(),
            readable_text: profile.has_readable_text(),
            inferred_types: profile.has_readable_text() && profile.has_inferred_types(),
            decls: &decls,
            readable_structure: profile.has_readable_structure(),
            exact_casts: profile.has_readable_text()
                && profile.has_inferred_types()
                && profile.has_exact_casts(),
            void_return: void_return.clone(),
            void_tail_calls,
            refusals: if profile.has_readable_structure() {
                refusals.clone()
            } else {
                std::collections::HashMap::new()
            },
            return_dest: Dest::Other,
            header_lane: None,
            header_uncertain: false,
            unforwarded: Vec::new(),
            undeclared_floats: Vec::new(),
            auto_vars: Vec::new(),
            pointer_ok: None,
            lane_form: false,
            propagated_types: profile.has_readable_text()
                && profile.has_inferred_types()
                && profile.has_exact_casts()
                && profile.has_propagated_types(),
            named_used: vec![false; decls.named.len()],
            arrays_used: vec![false; decls.global_arrays.len()],
            array_types: profile.has_array_types(),
            cast_types: profile.has_exact_casts() && profile.has_cast_types(),
            floats: profile.has_readable_text(),
            float_vars: match &vectors.lanes {
                Some(lanes) => lanes.vars.clone(),
                None => own_lanes.clone(),
            },
            own_lanes: own_lanes.clone(),
            lanes: lanes::LaneLog::new(tree.vars.len()),
            float_ok: false,
            read_only_literal: false,
            bare_signed: None,
            integer128: false,
            deref_float: None,
            vectors,
            deref_vector: None,
            vector_read: None,
            lane_read: None,
            reads: vector::ReadLog::new(tree.vars.len()),
            vector_source: None,
            lane_source: false,
            effect_vector: None,
            trailing: None,
            memcmp_vars: {
                let mut vars = vec![false; tree.vars.len()];
                for &flags in memcmp.keys() {
                    if let Some(var) = tree.var(flags) {
                        vars[var as usize] = true;
                    }
                }
                vars
            },
            memcmp,
            char_literal: None,
        };
        printer.number_all(nodes);
        printer.header();
        match printer.trailing_return(nodes) {
            // A `void` function's last statement `return;` is its closing
            // brace: the brace cites the return and stands for it.
            Some(block) => {
                printer.nodes(nodes, 1);
                printer.closing_return(block);
            }
            None => {
                printer.nodes(nodes, 1);
                printer.plain(0, "}");
            }
        }
        // (A variable has no number until the text names it.)
        let named = (printer.unassigned.iter()).filter(|&&var| printer.names[var as usize] != 0);
        printer
            .ride_failed
            .extend(named.copied().collect::<Vec<_>>());
        printer.settle_assumptions();
        printer.declarations();
        printer
    };
    // A variable is declared where it is first assigned. When a statement
    // outside that block names it too, the text is printed again with the
    // variable declared at the top: the second printing only moves
    // declarations, so nothing new can escape in it.
    //
    // A printing that is given up is released before the next one starts:
    // its lines and tokens are as large as the ones that replace them, and
    // a large function would otherwise hold both at once.
    let mut printed: &[Node] = tested.as_deref().unwrap_or(&tree.nodes);
    let mut printed_tested = tested.is_some();
    let mut printer = print(
        vec![false; tree.vars.len()],
        condensed.clone(),
        vectors.clone(),
        printed,
    );
    if printer.fold_failed {
        // A fold the plan made did not print: print without folds.
        drop(printer);
        let mut plain = condensed;
        plain.fold.iter_mut().for_each(|fold| *fold = false);
        printed = &tree.nodes;
        printed_tested = false;
        printer = print(
            vec![false; tree.vars.len()],
            plain,
            vectors.clone(),
            printed,
        );
    }
    if !printer.ride_failed.is_empty() {
        return Ok(Printed::Unridden(printer.ride_failed));
    }
    printer.note_crossed();
    if printer.escaped.contains(&true) {
        // The rest of the first printing ends with this block.
        let (hoisted, plan) = {
            let first = printer;
            (first.escaped, first.condensed)
        };
        printer = print(hoisted, plan, vectors, printed);
    }
    // A `uint128_t` variable or parameter that the text reads only as one
    // vector type is declared as that type, and a variable it reads as a
    // lane as `float` or `double` (`lanes`): the text is printed again with
    // it (the reads lose their casts), which may let another one follow.
    // Only one printing is held at a time: the one replaced is released
    // first, and printed again from its inputs in the rare case that the
    // new one is given up.
    for _ in 0..MAX_RETYPED {
        let Some(retyped) = printer.retyped() else {
            break;
        };
        let hoisted = printer.hoisted.clone();
        let condensed = printer.condensed.clone();
        let escaped = std::mem::take(&mut printer.escaped);
        let holds = printer.lanes_hold();
        let mut kept = std::mem::replace(&mut printer.vectors, retyped.clone());
        drop(printer);
        let next = print(hoisted.clone(), condensed.clone(), retyped, printed);
        if next.fold_failed || !next.ride_failed.is_empty() || next.escaped != escaped {
            drop(next);
            if !holds {
                kept.lanes = None;
            }
            printer = print(hoisted, condensed, kept, printed);
            break;
        }
        printer = next;
    }
    // The last printing holds a register as its low lane that some reader
    // takes whole: without the lanes.
    if !printer.lanes_hold() {
        let hoisted = printer.hoisted.clone();
        let condensed = printer.condensed.clone();
        let mut vectors = printer.vectors.clone();
        drop(printer);
        vectors.lanes = None;
        printer = print(hoisted, condensed, vectors, printed);
    }
    if !printer.ride_failed.is_empty() {
        return Ok(Printed::Unridden(printer.ride_failed));
    }
    let Printer {
        mut lines,
        limited,
        cited,
        printed_atomics,
        stats,
        runs,
        hidden,
        orphans,
        orphan_joins,
        names,
        params_shown,
        var_types,
        unforwarded,
        undeclared_floats,
        vectors,
        ..
    } = printer;
    // The places the text declares `float` or `double` (`lanes`).
    let lane_of = |place: lanes::LanePlace| {
        let lanes = vectors.lanes.as_ref()?;
        lanes.places.get(&place).copied()
    };
    let mut library_types = rendered
        .as_ref()
        .and_then(|rendered| rendered.report(function, summary, &names));
    // The types the inferred-types layer printed, each labelled inferred.
    let mut inferred = Vec::new();
    for (var, &number) in names.iter().enumerate() {
        let lane = vectors
            .lanes
            .as_ref()
            .is_some_and(|lanes| lanes.vars[var].is_some());
        if let Some(decl) = decls.var(var as VarIx).filter(|_| number != 0 && !lane) {
            inferred.push((format!("v{number}"), "local", decl));
        }
    }
    for param in &summary.params {
        if let ParamPlace::Register(register) = param.place
            && let Some(decl) = decls.param(register)
        {
            // The named-types layer's spelling of a narrow parameter, with
            // the evidence of its library type.
            let named = match decl {
                super::inferred_types::Decl::Uint(bits) => rendered.as_ref().and_then(|rendered| {
                    let ty = rendered.narrow_param_type(register, bits)?.to_owned();
                    Some((ty, rendered.narrow_param_evidence(register, bits)?))
                }),
                _ => None,
            };
            match named {
                Some((ty, (source, via, role))) => {
                    let report =
                        library_types.get_or_insert_with(|| super::library_types::LibraryTypes {
                            basis: "inferred".to_owned(),
                            ..super::library_types::LibraryTypes::default()
                        });
                    report.counts.typed_parameters += 1;
                    if report.variables.len() < super::library_types::MAX_REPORTED {
                        report.variables.push(super::library_types::TypedName {
                            name: param.name.clone(),
                            kind: "parameter".to_owned(),
                            ty,
                            c_type: decl.spelling(),
                            source,
                            via,
                            role: format!(
                                "{role}; the parameter's every read takes its low {} bits",
                                match decl {
                                    super::inferred_types::Decl::Uint(bits) => bits,
                                    _ => 0,
                                }
                            ),
                        });
                    }
                }
                None => inferred.push((param.name.clone(), "parameter", decl)),
            }
        }
        if let ParamPlace::Stack { offset } = param.place
            && let Some(stack) = decls
                .stack_params
                .at(i64::from(offset))
                .filter(|stack| stack.bits < 64)
            && lane_of(lanes::LanePlace::Stack(stack.offset)).is_none()
        {
            inferred.push((
                param.name.clone(),
                "parameter",
                super::inferred_types::Decl::Uint(stack.bits),
            ));
        }
    }
    if !inferred.is_empty() {
        let report = library_types.get_or_insert_with(|| super::library_types::LibraryTypes {
            basis: "inferred".to_owned(),
            ..super::library_types::LibraryTypes::default()
        });
        for (name, kind, decl) in inferred
            .into_iter()
            .take(super::library_types::MAX_REPORTED)
        {
            let ty = lanes::decl_spelling(&decls, vectors.lanes.as_ref(), decl);
            let role = decl.evidence().to_owned();
            report.inferred.push(super::library_types::TypedName {
                name,
                kind: kind.to_owned(),
                c_type: ty.clone(),
                ty,
                source: "inferred_from_use".to_owned(),
                via: Vec::new(),
                role,
            });
        }
    }
    // The readable-declarations layer's `void`, with its evidence: the
    // `void` callees whose tail calls end the function or whose leftover
    // results its returns would have shown, and its own prototype.
    let forgotten = types
        .filter(|_| profile.has_readable_declarations())
        .map(|types| types.void_exits().forgotten.clone())
        .unwrap_or_default();
    let void_header = void_return.is_some()
        || (!forgotten.is_empty() && matches!(summary.returns, Returns::Nothing));
    if void_header {
        let mut via: Vec<super::library_types::VoidCallee> = forgotten;
        if let Some(void) = &void_return {
            for callee in &void.via {
                if !via.contains(callee) {
                    via.push(callee.clone());
                }
            }
        }
        let own = void_return.as_ref().and_then(|void| void.own.clone());
        let by_symbol = own.is_some() || via.iter().any(|callee| callee.by_symbol);
        let mut names: Vec<String> = via.iter().map(|callee| callee.name.clone()).collect();
        names.extend(own.clone());
        names.sort();
        names.dedup();
        let role = match (&own, via.is_empty()) {
            (Some(own), true) => format!("the function's own prototype ({own}) declares no result"),
            (Some(own), false) => format!(
                "every exit leaves no value or what a void callee left; the function's own prototype ({own}) declares no result"
            ),
            (None, _) => "every exit leaves no value or what a void callee left".to_owned(),
        };
        let report = library_types.get_or_insert_with(|| super::library_types::LibraryTypes {
            basis: "inferred".to_owned(),
            ..super::library_types::LibraryTypes::default()
        });
        report.returns = Some(super::library_types::TypedName {
            name: "return".to_owned(),
            kind: "return".to_owned(),
            ty: "void".to_owned(),
            c_type: "void".to_owned(),
            // A callee whose own text is `void` (the callee-types layer) is
            // inferred: it names the source unless the function's own
            // prototype documents the result.
            source: if own.is_none() && via.iter().any(|callee| callee.from_body) {
                "callee_body"
            } else if by_symbol {
                "symbol"
            } else if via.iter().any(|callee| callee.by_signature) {
                "signature_match"
            } else {
                "built_in_table"
            }
            .to_owned(),
            via: names,
            role,
        });
    }
    let recorded = record.then(|| Recorded {
        lines: lines.clone(),
        runs,
        orphans,
        orphan_joins: orphan_joins + hidden.len(),
    });

    let mut result = Decompilation {
        schema_version: profile.decompilation_schema,
        ir_schema_version: ir.schema_version,
        ssa_schema_version: profile.ssa_schema,
        entry: ir.entry,
        status: DecompilationStatus::Complete,
        boundary_confidence: ir.boundary_confidence,
        coverage,
        lines: Vec::new(),
        unknowns: Vec::new(),
        omitted_unknowns: 0,
        confidence: None,
        library_types,
        return_type: function
            .return_claim
            .as_ref()
            .map(|claim| claim.stored.clone()),
    };
    for issue in &function.issues {
        // An assumed convention is an assumption, counted on its own axis.
        if issue.kind != IssueKind::InferredCallAbi {
            result.unknown(issue.address, function_issue_reason(function, issue.kind));
        }
    }
    if function.omitted_issues > 0 {
        result.unknown(
            None,
            format!("{} further issues omitted", function.omitted_issues),
        );
    }
    for address in unforwarded {
        result.unknown(
            Some(address),
            issue_reason(IssueKind::FloatReturnNotRendered),
        );
    }
    // The header lacks a parameter the code reads. A general register is
    // named in the `// assumes:` line alone.
    if !undeclared_floats.is_empty() {
        let (are, them) = if undeclared_floats.len() > 1 {
            ("are", "them")
        } else {
            ("is", "it")
        };
        result.unknown(
            None,
            format!(
                "{} {are} read before the code sets {them}, and no recovered parameter carries {them}",
                undeclared_floats.join(", ")
            ),
        );
    }
    for (index, block) in function.blocks.iter().enumerate() {
        // A dispatch laid out as a switch goes nowhere but its cases, unless
        // its table evidence takes more than the table's bytes for granted.
        let switched = switches
            .get(&(index as BlockId))
            .is_some_and(|switch| !switch.assumed);
        let address = (block.insn_count > 0)
            .then(|| {
                function
                    .insns
                    .get((block.first_insn + block.insn_count - 1) as usize)
            })
            .flatten()
            .map(|insn| insn.address);
        match &block.term {
            Terminator::IndirectJump { targets, .. } if !targets.is_empty() && !switched => {
                let refusal = refusals
                    .get(&(index as BlockId))
                    .filter(|_| profile.has_readable_structure());
                result.unknown(
                    address,
                    match refusal {
                        Some(refusal) => format!(
                            "indirect jump may continue outside its inferred destinations \
                             (not a switch: {})",
                            refusal.reason()
                        ),
                        None => {
                            "indirect jump may continue outside its inferred destinations".into()
                        }
                    },
                )
            }
            Terminator::Switch { .. } => {
                result.unknown(address, "switch dispatch is not structured")
            }
            _ => {}
        }
    }
    if stats.live_unknowns > 0 {
        result.unknown(
            None,
            format!("{} unknown values are read", stats.live_unknowns),
        );
    }
    if stats.unexpressed_handovers > 0 {
        result.unknown(
            None,
            format!(
                "{} register{} handed over to other code of the function {} no expression in the text",
                stats.unexpressed_handovers,
                if stats.unexpressed_handovers == 1 { "" } else { "s" },
                if stats.unexpressed_handovers == 1 { "has" } else { "have" },
            ),
        );
    }
    if return_slot_stores > 0 {
        result.unknown(
            None,
            format!(
                "{} store{} through a frame address may write the return address",
                return_slot_stores,
                if return_slot_stores == 1 { "" } else { "s" },
            ),
        );
    }
    let indexed_outside = (tree.indexed.unproven(&named_frame_slots(&decls)))
        .filter(|address| address.outside)
        .count();
    if indexed_outside > 0 {
        result.unknown(
            None,
            format!(
                "{} frame address{} with an index start{} outside every object of the frame and may reach a slot shown apart from it",
                indexed_outside,
                if indexed_outside == 1 { "" } else { "es" },
                if indexed_outside == 1 { "s" } else { "" },
            ),
        );
    }
    if stats.unexpressed_preserved > 0 {
        result.unknown(
            None,
            format!(
                "{} preserved register{} a return leaves changed {} no expression in the text",
                stats.unexpressed_preserved,
                if stats.unexpressed_preserved == 1 {
                    ""
                } else {
                    "s"
                },
                if stats.unexpressed_preserved == 1 {
                    "has"
                } else {
                    "have"
                },
            ),
        );
    }
    if stats.assumed_noreturn > 0 {
        result.unknown(
            None,
            format!(
                "{} call{} end{} {} path only because of the layout (a declared function starting after a call)",
                stats.assumed_noreturn,
                if stats.assumed_noreturn == 1 { "" } else { "s" },
                if stats.assumed_noreturn == 1 { "s" } else { "" },
                if stats.assumed_noreturn == 1 { "its" } else { "their" },
            ),
        );
    }
    if limited {
        result.coverage.output_limited = true;
        result.unknown(None, "pseudocode output limit reached");
        lines.push(SourceLine {
            frame_store: None,
            text: "    /* output limit reached */".to_owned(),
            source: None,
            call_sites: Vec::new(),
            stack_accesses: Vec::new(),
            tokens: Vec::new(),
        });
    }
    // The struct-types layer: the structures the text names, defined
    // above the function. The lines cite nothing; the mechanised check
    // compares the text after them (`type_definition_lines`).
    let definitions: Vec<SourceLine> = decls
        .structs
        .iter()
        .enumerate()
        .filter(|(_, structure)| {
            let spelled = format!("struct {} ", structure.name);
            lines.iter().any(|line| line.text.contains(&spelled))
        })
        .flat_map(|(index, structure)| {
            let mut definition = decls.definition(structure);
            for field in &structure.fields {
                // A pointer to a structure that is an array of lanes.
                if let Some(to) = field.pointee
                    && let Some(bits) = lane_of(lanes::LanePlace::Elements(usize::from(to)))
                    && let Some(to) = decls.structs.get(usize::from(to))
                {
                    let name = field.name();
                    let pointer = format!("    struct {} *{name};", to.name);
                    if let Some(line) = definition.iter_mut().find(|line| **line == pointer) {
                        *line = format!("    {} *{name};", float::float_type(bits));
                    }
                }
                if let Some(bits) = lane_of(lanes::LanePlace::Field(index, field.offset)) {
                    let name = field.name();
                    let integer = format!("    {} {name};", type_name(field.bits));
                    if let Some(line) = definition.iter_mut().find(|line| **line == integer) {
                        *line = format!("    {} {name};", float::float_type(bits));
                    }
                }
            }
            definition
        })
        .map(|text| SourceLine {
            frame_store: None,
            text,
            source: None,
            call_sites: Vec::new(),
            stack_accesses: Vec::new(),
            tokens: Vec::new(),
        })
        .collect();
    if !definitions.is_empty() {
        lines.splice(0..0, definitions);
    }
    result.lines = lines;

    // What became of every instruction no token cites.
    let mut by_value = vec![false; function.insns.len()];
    for value in &function.values {
        for &instruction in function.origins.members(value.origin) {
            if let Some(slot) = by_value.get_mut(instruction as usize) {
                *slot = true;
            }
        }
    }
    let mut ends_block = vec![false; function.insns.len()];
    for block in &function.blocks {
        if block.insn_count > 0
            && matches!(block.term, Terminator::Jump(_) | Terminator::Branch { .. })
            && let Some(slot) =
                ends_block.get_mut((block.first_insn + block.insn_count - 1) as usize)
        {
            *slot = true;
        }
    }
    let mut elided = Vec::new();
    for (index, insn) in function.insns.iter().enumerate() {
        if cited[index] || !matches!(insn.fate, Fate::Lowered | Fate::Opaque) {
            continue;
        }
        let reason = if limited {
            Elimination::OutputLimit
        } else if by_value[index] {
            Elimination::Unobserved
        } else if ends_block[index] {
            Elimination::Structured
        } else {
            Elimination::Forwarded
        };
        elided.push((index as InsnIx, reason));
    }
    if let Some(nodes) = tested.filter(|_| printed_tested) {
        tree.nodes = nodes;
    }
    Ok(Printed::Text(Box::new((
        Emitted {
            decompilation: result,
            tree,
            var_numbers: names,
            params_shown,
            var_types,
            elided,
            unshown_atomics: super::x86_atomic::unshown(function, &printed_atomics),
            stats,
        },
        recorded,
    ))))
}

/// The return-type line above an `auto` header. Callers that read no
/// result say `void`, but a function that returns its calls' results
/// (`return f(x);`) cannot be `void` in C. The header names what those
/// calls return, which is unknown, and the callers' reading stays as
/// evidence.
fn auto_claim(text: String) -> String {
    const VOID: &str = "// return type: inferred void (";
    const LEFT: &str = "RAX or XMM0 as the call whose result it returns leaves them";
    match text.strip_prefix(VOID) {
        Some(evidence) if evidence.starts_with("RAX or XMM0") => {
            format!("// return type: unknown ({evidence}")
        }
        Some(evidence) => format!("// return type: unknown ({LEFT}; {evidence}"),
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decompile::emit::tests::{run_profile, side, text};
    use crate::decompile::profile;
    use crate::decompile::ssa_build::tests::{instruction, read_bits, straight_line};

    #[test]
    fn a_shortened_text_stays_only_where_it_pays_for_its_gotos() {
        use crate::decompile::emit::shortening_pays;
        // (lines saved, cost of the jumps added, jumps added)
        assert!(shortening_pays(1, 0, 0));
        assert!(shortening_pays(3, 2, 2));
        assert!(!shortening_pays(2, 2, 2));
        assert!(!shortening_pays(1, 2, 2));
        assert!(!shortening_pays(0, 0, 0));
        // Cheaper jumps for as many lines: kept.
        assert!(shortening_pays(0, -1, 0));
        assert!(!shortening_pays(-1, -1, -1));
        // Longer with as many jumps, whichever way they lead: never kept,
        // and never kept over the shorter text.
        assert!(!shortening_pays(-1, -4, 0));
        assert!(shortening_pays(1, 4, 0));
        // Longer for fewer jumps still weighs the two.
        assert!(shortening_pays(-1, -4, -1));
    }

    #[test]
    fn a_complete_text_is_kept_over_a_partial_one() {
        let output = run_profile(
            &crate::decompile::emit::tests::diamond(),
            None,
            profile::native(),
        );
        let emitted = output.emitted.unwrap();
        let long = Emitted {
            decompilation: output.decompilation,
            tree: emitted.tree,
            var_numbers: emitted.var_numbers,
            params_shown: emitted.params_shown,
            var_types: emitted.var_types,
            elided: Vec::new(),
            unshown_atomics: Vec::new(),
            stats: emitted.stats,
        };
        let mut short = long.clone();
        short.decompilation.lines.truncate(3);
        let partial = |text: &Emitted| {
            let mut text = text.clone();
            text.decompilation.status = DecompilationStatus::Partial;
            text
        };
        assert_eq!(long.decompilation.status, DecompilationStatus::Complete);
        // Of two alike the shorter one is kept.
        assert!(pays(&short, &long) && !pays(&long, &short));
        assert!(pays(&partial(&short), &partial(&long)));
        // The longer one, where it alone is complete.
        assert!(!pays(&partial(&short), &long));
        assert!(pays(&long, &partial(&short)));
    }

    #[test]
    fn an_auto_header_has_no_void_return_line() {
        // A function that returns its calls' results is no `void` one,
        // whatever its callers read: the line says the type is unknown
        // and keeps their reading.
        assert_eq!(
            auto_claim("// return type: inferred void (no caller reads RAX, RDX or XMM0)".into()),
            "// return type: unknown (RAX or XMM0 as the call whose result it returns \
             leaves them; no caller reads RAX, RDX or XMM0)"
        );
        assert_eq!(
            auto_claim(
                "// return type: inferred void (RAX or XMM0 from a call through a pointer; \
                 no caller reads RAX, RDX or XMM0)"
                    .into()
            ),
            "// return type: unknown (RAX or XMM0 from a call through a pointer; \
             no caller reads RAX, RDX or XMM0)"
        );
        // Lines that do not say `void` stay as they are.
        for line in [
            "// return type: unknown (RAX or XMM0 as the call whose result it returns leaves them)",
            "// return type: inferred integer (RAX read at 2 call sites)",
        ] {
            assert_eq!(auto_claim(line.into()), line);
        }
    }

    #[test]
    fn a_printed_expression_binds_as_its_loosest_operator_outside_brackets() {
        // The left operand of `<< 1` that a movemask's bit was: `&` binds
        // looser than `<<`, so it needs parentheses there.
        let bit = "(uint32_t)((uint32_t)_mm_cvtsi128_si32(_mm_srli_si128(v, 15)) >> 7) & 1";
        assert_eq!(text_precedence(bit), AND);
        assert!(text_precedence(bit) < SHIFT);
        assert_eq!(text_precedence("a | b << 1"), OR);
        assert_eq!(text_precedence("x == 3 ? a : b"), TERNARY);
        assert_eq!(text_precedence("a && b"), LOGICAL);
        assert_eq!(text_precedence("a * b"), MULTIPLY);
        assert_eq!(text_precedence("rsp - 0x18"), ADD);
        // Brackets, comments and literals hide their operators.
        assert_eq!(text_precedence("(a & 1)"), PRIMARY);
        assert_eq!(text_precedence("f(a | b, c)"), PRIMARY);
        assert_eq!(text_precedence("p[i + 1]"), PRIMARY);
        assert_eq!(text_precedence("v7 /* 0x10 + bytes */"), PRIMARY);
        assert_eq!(text_precedence("\"a | b\""), PRIMARY);
        assert_eq!(text_precedence("'|'"), PRIMARY);
        // Prefix operators and casts.
        assert_eq!(text_precedence("-v1"), UNARY);
        assert_eq!(text_precedence("*(uint64_t*)p"), UNARY);
        assert_eq!(text_precedence("(uint32_t)(x >> 3)"), UNARY);
        assert_eq!(text_precedence("(uint64_t *)v2"), UNARY);
        // A bracketed expression read on, or a call through one.
        assert_eq!(text_precedence("(*v5)(v5, 1)"), PRIMARY);
        assert_eq!(text_precedence("(a + b)"), PRIMARY);
        assert_eq!(text_precedence("/*?*/ v4"), PRIMARY);
    }

    #[test]
    fn parentheses_put_around_text_move_its_tokens() {
        let mut line = Line::new(0);
        line.text.push_str("x = ");
        let start = line.text.len();
        line.text.push_str("a & 1");
        line.tokens.push(Token {
            start: start as u32 + 4,
            len: 1,
            kind: TokenKind::Literal,
            origin: Default::default(),
            basis: Basis::Derived,
            origin_truncated: false,
            entity: None,
            assumption: None,
        });
        parenthesize(&mut line, start, 0, 0);
        assert_eq!(line.text, "x = (a & 1)");
        assert_eq!(line.tokens[0].start as usize, line.text.find('1').unwrap());
    }

    #[test]
    fn a_rendered_constant_loses_only_its_integer_cast() {
        assert_eq!(
            without_integer_cast("(uint64_t)\"Max depth exceeded\\n\"", 64),
            Some("\"Max depth exceeded\\n\"")
        );
        assert_eq!(
            without_integer_cast("(uint64_t)L\"Notepad\"", 64),
            Some("L\"Notepad\"")
        );
        assert_eq!(
            without_integer_cast("(uint64_t)&_Py_NoneStruct", 64),
            Some("&_Py_NoneStruct")
        );
        // An interior address and a bare form keep theirs; the width must
        // be the value's.
        assert_eq!(without_integer_cast("((uint64_t)&_gTable + 0x8)", 64), None);
        assert_eq!(without_integer_cast("\"bare\"", 64), None);
        assert_eq!(without_integer_cast("(uint32_t)&name", 64), None);
    }

    #[test]
    fn spu_quadword_text_retains_direction_displacement_and_limit() {
        let constant = |value| IrValue::Constant { value, bits: 32 };
        let binary = |op, left, right| IrValue::Binary {
            op,
            left: Box::new(left),
            right: Box::new(right),
            bits: 32,
        };
        let mask = |address| {
            binary(
                BinaryOp::And,
                binary(BinaryOp::And, address, read_bits("spu_lslr", 32)),
                constant(0xffff_fff0),
            )
        };
        let lanes = std::sync::Arc::new(std::array::from_fn(|word| RegisterSlice {
            root: format!("spu_r3_w{word}").into(),
            low_bit: 0,
            bits: 32,
        }));
        let mut ir = straight_line(vec![
            instruction(
                0,
                LiftStatus::Exact,
                vec![Effect::SpuLocalStoreQuadword {
                    address: std::sync::Arc::new(mask(binary(
                        BinaryOp::Add,
                        read_bits("spu_r3_w0", 32),
                        constant(0xffff_ffb0),
                    ))),
                    lanes: lanes.clone(),
                    store: false,
                }],
            ),
            instruction(
                4,
                LiftStatus::Exact,
                vec![Effect::SpuLocalStoreQuadword {
                    address: std::sync::Arc::new(mask(constant(0x3_fff0))),
                    lanes,
                    store: true,
                }],
            ),
            instruction(
                8,
                LiftStatus::Exact,
                vec![Effect::Return { stack_pop_bytes: 0 }],
            ),
        ]);
        ir.schema_version = profile::current().ir_schema;
        let output = run_profile(&ir, Some(side("elf", "cell_spu")), profile::current());
        let listing = text(&output);
        assert!(output.fallback.is_none(), "{listing}");
        assert!(
            listing.contains(
                "__spu_load_quadword((((uint32_t)(spu_r3_w0 + 0xffffffb0) & spu_lslr) & 0xfffffff0)"
            ),
            "{listing}"
        );
        assert!(
            listing.contains("__spu_store_quadword(((0x3fff0 & spu_lslr) & 0xfffffff0), "),
            "{listing}"
        );
    }
}
