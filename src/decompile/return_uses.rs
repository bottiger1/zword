//! The return-types layer (`PassSet::RETURN_TYPES`, docs/pseudocode-semantics.md
//! "Return types"): what the callers in the image do with what a function
//! leaves in the return registers, the evidence `return_type::classify`
//! infers a return type from.
//!
//! The value an x86-64 function leaves in RAX at a return is often no result
//! at all: the last store's source, a callee's result the function never
//! meant to pass on. Whether it is a result is decided at the callers, not in
//! the body, so the layer reads the callers' own instructions.
//!
//! The evidence is image-wide and observed ([`CallerIndex`]):
//!
//! - every direct call (`call rel32`) to the function's entry, found by
//!   scanning every executable byte of the image; a byte sequence that only
//!   looks like a call adds a call site to check, never removes one;
//! - every direct jump (`jmp`/`jcc` with an 8- or 32-bit displacement) to
//!   the entry: control reaching the entry by a jump returns to whoever
//!   called the jumping code, so each jump must be one of the function's own
//!   instructions (a loop back to its entry or its own tail recursion);
//! - every place that may take the entry's address: a RIP-relative `lea`, a
//!   64-bit immediate (`movabs`), a 32-bit immediate when the image's code
//!   lies below 4 GiB at a fixed address, any 64-bit value of the image's
//!   data segments, a PE relative virtual address in its data (exports,
//!   unwind handlers, catch handlers and unwind actions of exception tables)
//!   other than the words that only say which code a record covers (the
//!   exception directory's rows, unwind records and the chained rows in
//!   them, C scope ranges, the instruction column of C++ instruction-to-state
//!   maps: [`pe_range_words`]), the Control Flow Guard function table, an ELF
//!   relative relocation's addend, and the image's entry point. A function
//!   whose address may be taken has callers the image does not show (a
//!   callback, a virtual method, an export), so it gets no answer.
//! - every slot of an ELF image's `.preinit_array`, `.init_array` and
//!   `.fini_array` that holds the entry (`Image::elf_lifecycle_starts`):
//!   the loader calls each entry of these arrays and ignores what it
//!   returns, so such a slot is a call site that reads no result, and
//!   neither the slot's word nor its relocation (nor that relocation's
//!   addend word in the table) takes the address. A function only such
//!   slots reach is answered as `lifecycle_only`; code may still reach it
//!   through references the scan does not see (a table of 32-bit offsets),
//!   so that answer too is evidence, not proof.
//! - in a PE image, every place the C runtime calls a function from
//!   ([`Registrars`]): an entry of a table that a direct call passes to
//!   `_initterm` or `_initterm_e` as `lea rcx, [first]; lea rdx, [last]`,
//!   and a `lea` of the function whose register goes, with nothing else
//!   reading it, straight into the first argument of `atexit`,
//!   `_crt_atexit`, `at_quick_exit`, `_crt_at_quick_exit` or `_onexit`
//!   or the second of `_register_onexit_function` ([`registrations`]).
//!   The runtime calls each with no argument; the function's type is the
//!   one those routines declare for it, `_PVFV` (`void (*)(void)`) for
//!   `_initterm` and the `atexit` family, `_PIFV` or `_onexit_t` (`int
//!   (*)(void)`) for the others. A table only that call refers to (no
//!   other instruction's operand and no data word, absolute or relative,
//!   points into it) takes no address with its entries, and such a `lea`
//!   takes none either. A function the runtime alone reaches this way,
//!   with no other reference the scan sees, is answered as `registered`:
//!   its return type is proven by the type it is registered as. One that
//!   is also called is answered from its call sites when the runtime
//!   ignores its result, and not at all when the runtime reads it.
//!
//! At each call site the instructions after the call are followed on every
//! path (both arms of a branch, direct jumps, at most [`MAX_STEPS`]
//! instructions in all) until each of the registers a result may be returned
//! in (RAX, RDX, XMM0, XMM1, ST0) is overwritten or a call clobbers them. A
//! read of one of them before that is a use of the result; so is anything
//! the walk cannot follow: a return (the caller hands the value on), an
//! indirect jump, an undecodable byte, the end of the code, or the bound.
//! Only a function with at least one call site, no use at any of them and
//! no other way in is answered: its result is unread.
//!
//! A caller that returns with RAX as the function left it hands the result
//! on to its own callers. Where the image's unwind table says which
//! function the call and that return belong to (the same one, its
//! `.pdata` or `.eh_frame` rows with chained and cold parts counted as
//! their owner's), the call site is no use when that function's result is
//! unread in turn; so is a direct jump to the entry from another function
//! (a tail call). The answers depend on each other along these hand-ons,
//! cycles included: every function reached is checked the same way, and
//! a function is answered when every function its result reaches is (the
//! greatest such set, [`MAX_HANDED_ON`] functions at most). A function a
//! hand-on reaches must also have no direct call or jump from another
//! function into its body past its entry, and every jump to its entry must
//! lie in a function the unwind table names.
//!
//! The answers change no text by themselves: the type they suggest is
//! printed as inferred, with the evidence, and the function keeps every
//! value it leaves (`return_type`). A function the image's own name tables
//! give a documented prototype keeps it.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use iced_x86::{
    Code, Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory, Mnemonic,
    OpAccess, OpKind, Register, RflagsBits,
};
use serde::{Deserialize, Serialize};

use crate::image::Image;

use crate::ir::FunctionIr;

/// Executable bytes one index reads.
const MAX_CODE_BYTES: u64 = 256 << 20;
/// Data bytes one index reads.
const MAX_DATA_BYTES: u64 = 512 << 20;
/// ELF relative relocations one index reads; more leave no index.
const MAX_RELOCATIONS: usize = 1 << 24;
/// Rows of a PE Control Flow Guard function table one index reads.
const MAX_GUARD_ROWS: usize = 1 << 22;
/// Call sites one answer checks: a function called from more places gets
/// none.
pub const MAX_CALL_SITES: usize = 64;
/// Bytes of a function before a call that are read for what it passes.
const MAX_BEFORE_CALL: usize = 64 << 10;
/// Call sites [`CallerIndex::direct_reads`] follows.
const MAX_READERS: usize = 1024;
/// Jumps to the entry one answer lists.
pub const MAX_JUMPS: usize = 16;
/// Instructions followed after one call site, on all paths together.
pub const MAX_STEPS: usize = 512;
/// Functions one answer may depend on through hand-ons, the function
/// itself included; more give no answer.
pub const MAX_HANDED_ON: usize = 1024;

/// Why a function's result is unread: the call sites the image holds, every
/// one of which overwrites the result registers before reading them, and the
/// jumps to its entry, which must be the function's own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnreadResult {
    /// The addresses of the `call` instructions, ascending.
    pub calls: Vec<u64>,
    /// The addresses of the jumps to the entry, ascending.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub jumps: Vec<u64>,
    /// Some caller returns while XMM0 or ST0 may still hold what the
    /// function left there (`Outcome::float_handed_on`): the function is
    /// answered only if it never writes those registers itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub float_handed_on: bool,
    /// The calls after which XMM0, as the function left it, is an argument
    /// of the next call: the function called next reads it
    /// (`g(f(x))`, `Outcome::passed`), ascending. It is the function's
    /// result only where the function changes XMM0: a compiler that sees it
    /// does not (`-fipa-ra`) keeps a value of the caller's own there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub float_passed: Vec<u64>,
    /// How wide the callers take the number in XMM0 to be.
    #[serde(default, skip_serializing_if = "Width::unknown")]
    pub float_width: Width,
    /// The ELF lifecycle array slots that hold the entry, ascending: the
    /// loader calls it from each and ignores the result.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lifecycle: Vec<u64>,
    /// The entries of the other functions the result reaches, ascending:
    /// a caller of each returns it, or each jumps to the entry; none of
    /// their own callers reads it (see the module documentation).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub via: Vec<u64>,
    /// What the call sites read, when some of them read the result
    /// ([`CallerIndex::result_use`]); `None` when none does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reads: Option<ResultReads>,
    /// The function is called only by the loader from the lifecycle slots
    /// it has: no code calls it and nothing else takes its address.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lifecycle_only: bool,
    /// The sections of the lifecycle slots of a `lifecycle_only` function
    /// (`.init_array`, `.fini_array`, `.preinit_array`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lifecycle_arrays: Vec<String>,
    /// The function is called only by the C runtime, which it is
    /// registered with: no code calls it and nothing else takes its
    /// address (see the module documentation).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registered: Option<Registration>,
}

/// What the direct calls of a function do with its result in RAX or XMM0
/// ([`CallerIndex::direct_reads`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DirectReads {
    /// The image holds no direct call.
    NoCall,
    /// There is one, and none reads it.
    Unread,
    /// The code after one of them could not be followed.
    Unknown,
    /// One reads it.
    Read,
}

impl DirectReads {
    /// The two together.
    #[must_use]
    pub fn with(self, other: Self) -> Self {
        self.max(other)
    }
}

/// What a function the C runtime alone calls is registered as.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registration {
    /// The type the registration routines declare for it.
    pub returns: RegisteredAs,
    /// The routines it is registered with, sorted (`_initterm`, `atexit`).
    pub with: Vec<String>,
}

/// The function types the C runtime's registration routines take.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegisteredAs {
    /// `_PVFV`, `void (*)(void)`: `_initterm`, `atexit`, `_crt_atexit`,
    /// `at_quick_exit`, `_crt_at_quick_exit`.
    Void,
    /// `_PIFV` or `_onexit_t`, `int (*)(void)`: `_initterm_e`, `_onexit`,
    /// `_register_onexit_function`. `_initterm_e` reads the result.
    Int,
}

/// Where a registration routine takes the function it registers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegistrarKind {
    /// A table `[first, last)` of functions, first in RCX, last in RDX.
    Table(RegisteredAs),
    /// One function, in RCX.
    First(RegisteredAs),
    /// One function, in RDX.
    Second(RegisteredAs),
}

/// A C runtime routine that registers functions it calls later.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Registrar {
    pub name: &'static str,
    pub kind: RegistrarKind,
}

impl Registrar {
    /// The routine of the C runtime called `name` (the library's own
    /// spelling), if it registers functions.
    pub fn named(name: &str) -> Option<Self> {
        let (name, kind) = match name {
            "_initterm" => ("_initterm", RegistrarKind::Table(RegisteredAs::Void)),
            "_initterm_e" => ("_initterm_e", RegistrarKind::Table(RegisteredAs::Int)),
            "atexit" => ("atexit", RegistrarKind::First(RegisteredAs::Void)),
            "_crt_atexit" => ("_crt_atexit", RegistrarKind::First(RegisteredAs::Void)),
            "at_quick_exit" => ("at_quick_exit", RegistrarKind::First(RegisteredAs::Void)),
            "_crt_at_quick_exit" => (
                "_crt_at_quick_exit",
                RegistrarKind::First(RegisteredAs::Void),
            ),
            "_onexit" => ("_onexit", RegistrarKind::First(RegisteredAs::Int)),
            "_register_onexit_function" => (
                "_register_onexit_function",
                RegistrarKind::Second(RegisteredAs::Int),
            ),
            _ => return None,
        };
        Some(Self { name, kind })
    }
}

/// The C runtime's registration routines of one image: by entry for calls
/// and jumps to them, by import slot for calls through one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Registrars {
    pub direct: HashMap<u64, Registrar>,
    pub slots: HashMap<u64, Registrar>,
}

impl Registrars {
    pub fn is_empty(&self) -> bool {
        self.direct.is_empty() && self.slots.is_empty()
    }
}

impl ResultReads {
    /// Whether the call sites that read RAX or RDX read RDX alone: the upper
    /// half of a result, or nothing (`push rdx` makes room on the stack).
    pub(crate) fn rdx_alone(&self) -> bool {
        self.registers & (RAX | RDX) == RDX
    }
}

/// The scalar widths at which code reads a number: a `float`, a `double`,
/// both (paths differ) or neither (`movaps`, which copies the register).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Width {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub float: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub double: bool,
}

impl Width {
    fn unknown(&self) -> bool {
        !self.float && !self.double
    }

    /// 32 or 64 where every read whose width is known has that one.
    pub fn bits(self) -> Option<u16> {
        match (self.float, self.double) {
            (true, false) => Some(32),
            (false, true) => Some(64),
            _ => None,
        }
    }

    fn join(&mut self, other: Self) {
        self.float |= other.float;
        self.double |= other.double;
    }
}

impl UnreadResult {
    /// Whether no caller reads the result: the call sites (and lifecycle
    /// slots) read nothing of it.
    pub fn unread(&self) -> bool {
        self.reads.is_none()
    }
}

/// Which result registers the call sites of a function read, every call
/// site and jump to its entry being known (see [`CallerIndex::result_use`]):
/// the addresses of the calls after which some path reads RAX or RDX
/// (`integer`) or XMM0 (`float`), or XMM1 or ST0 and not XMM0 (`beside`), and
/// of the calls and jumps whose code hands the result on to its own callers
/// (`handed_on`: a return or a tail call, which may pass on either).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResultReads {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub integer: Vec<u64>,
    /// The result registers some call site reads on some path, past its
    /// first read (`Mode::AllReads`), as [`ResultPair::bits`]: evidence of
    /// a two-register result ([`result_pair`]).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub registers: u8,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub float: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub beside: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub handed_on: Vec<u64>,
}

/// The direct calls, direct jumps and possible address references of one
/// x86-64 image, read once from its bytes (see the module documentation).
#[derive(Debug, Default)]
pub struct CallerIndex {
    /// The executable segments' bytes, by start address, ascending.
    code: Vec<(u64, Vec<u8>)>,
    /// `(target, return address)` of every `call rel32`, sorted.
    calls: Vec<(u64, u64)>,
    /// `(target, jump address)` of every direct jump, sorted.
    jumps: Vec<(u64, u64)>,
    /// Addresses some instruction or datum may take, sorted.
    taken: Vec<u64>,
    /// `(entry, slot)` of every ELF lifecycle array slot, sorted.
    lifecycle: Vec<(u64, u64)>,
    /// The section of each lifecycle slot, by slot.
    lifecycle_arrays: HashMap<u64, &'static str>,
    /// `(entry, table slot or lea, routine, type)` of every place the C
    /// runtime is given a function to call ([`registrations`]), sorted.
    registered: Vec<(u64, u64, &'static str, RegisteredAs)>,
    /// The unwind table's rows: start, exclusive end and the entry of the
    /// function the row belongs to (`None` when that is not known), sorted
    /// by start and disjoint.
    rows: Vec<(u64, u64, Option<u64>)>,
    /// The rows of each function, by its entry.
    rows_of: HashMap<u64, Vec<(u64, u64)>>,
    /// What the call sites and jumps of each function say on their own
    /// ([`Local`]), by entry, computed once.
    locals: std::sync::Mutex<HashMap<u64, Option<std::sync::Arc<Local>>>>,
    /// What [`doubles_passed`](Self::doubles_passed) found, by entry.
    doubles: std::sync::Mutex<HashMap<u64, u8>>,
    /// The code clears call-used registers before its returns
    /// ([`clears_call_used`](Self::clears_call_used)).
    clears_call_used: bool,
    /// The image base of a PE image, which its jump tables are relative to.
    image_base: Option<u64>,
}

/// Returns an image's code must end with a clear of a register that never
/// holds a result for the image to count as built to clear call-used
/// registers (`CallerIndex::clears_call_used`).
const HARDENED_RETURNS: usize = 2;

/// The zeroing idiom whose bytes end just before `end` in `bytes`, as
/// GCC and clang emit them to clear registers before a return (`xor` of a
/// general register with itself in either direction, `pxor` and `xorps`
/// of an XMM register with itself), or a `pop` or `leave` such a run may
/// follow: its length, and whether it clears a register that never holds
/// a result (RCX, RSI, RDI, R8 to R11).
fn clear_ending(bytes: &[u8], end: usize) -> Option<(usize, bool)> {
    let tail = |length: usize| end.checked_sub(length).map(|start| &bytes[start..end]);
    // `xor r32, r32` and `xor r64, r64`, with a REX prefix for R8 to R15.
    for length in [3, 2] {
        let Some(code) = tail(length) else {
            continue;
        };
        let (rex, opcode, modrm) = match code {
            [rex, opcode, modrm] if rex & 0xf0 == 0x40 => (*rex, *opcode, *modrm),
            // Not the end of an instruction with a REX prefix that names
            // other registers (`41 31 c9` is `xor r9d, ecx`).
            [opcode, modrm] if end < 3 || bytes[end - 3] & 0xf0 != 0x40 => (0x40, *opcode, *modrm),
            _ => continue,
        };
        let (r, b) = (rex & 4 != 0, rex & 1 != 0);
        if matches!(opcode, 0x31 | 0x33)
            && modrm >> 6 == 3
            && (modrm >> 3) & 7 == modrm & 7
            && r == b
        {
            let number = (modrm & 7) | if r { 8 } else { 0 };
            // RCX, RSI, RDI, R8 to R11.
            return Some((length, matches!(number, 1 | 6 | 7 | 8..=11)));
        }
    }
    // `pxor xmm, xmm` (66 [REX] 0f ef), `xorpd xmm, xmm` (66 [REX] 0f 57)
    // and `xorps xmm, xmm` ([REX] 0f 57).
    for length in [5, 4, 3] {
        let Some(code) = tail(length) else {
            continue;
        };
        let modrm = code[length - 1];
        let same = modrm >> 6 == 3 && (modrm >> 3) & 7 == modrm & 7;
        let rex = |byte: u8| byte & 0xf0 == 0x40 && (byte & 4 != 0) == (byte & 1 != 0);
        let matched = match code {
            [0x66, 0x0f, 0xef | 0x57, _] => true,
            [0x66, prefix, 0x0f, 0xef | 0x57, _] => rex(*prefix),
            [0x0f, 0x57, _] => true,
            [prefix, 0x0f, 0x57, _] => rex(*prefix),
            _ => false,
        };
        if matched && same {
            return Some((length, false));
        }
    }
    // VEX `vxorps`, `vxorpd` and `vpxor` of a register with itself into
    // itself: two-byte (c5) and three-byte (c4, map 0f) prefixes.
    for length in [5, 4] {
        let Some(code) = tail(length) else {
            continue;
        };
        let (inverted_r, inverted_b, payload, opcode, modrm) = match code {
            [0xc5, payload, opcode, modrm] => (payload >> 7, 1, *payload, *opcode, *modrm),
            [0xc4, first, payload, opcode, modrm] if first & 0x1f == 1 => {
                (first >> 7, (first >> 5) & 1, *payload, *opcode, *modrm)
            }
            _ => continue,
        };
        let pp = payload & 3;
        let clear = matches!((opcode, pp), (0x57, 0 | 1) | (0xef, 1));
        let destination = ((modrm >> 3) & 7) | if inverted_r == 0 { 8 } else { 0 };
        let source = (modrm & 7) | if inverted_b == 0 { 8 } else { 0 };
        let other = !(payload >> 3) & 15;
        if clear && modrm >> 6 == 3 && destination == source && source == other {
            return Some((length, false));
        }
    }
    match tail(1)? {
        [0x58..=0x5f | 0xc9] => Some((1, false)),
        _ => None,
    }
}

/// Whether the return at `ret` of `bytes` follows a run of clears
/// ([`clear_ending`]) that clears a register that never holds a result.
fn hardened_return(bytes: &[u8], ret: usize) -> bool {
    let mut end = ret;
    let mut never_result = false;
    for _ in 0..32 {
        let Some((length, never)) = clear_ending(bytes, end) else {
            break;
        };
        never_result |= never;
        end -= length;
    }
    never_result
}

/// How the C runtime calls a function ([`CallerIndex::registration`]).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Registered {
    /// It is registered with no routine.
    Not,
    /// The runtime alone calls it: the registration, and the jumps to its
    /// entry, all from its own code.
    Only(Registration, Vec<u64>),
    /// Something else reaches it too, and the runtime ignores its result:
    /// the call sites decide.
    Ignored,
    /// Something else reaches it too, and the runtime reads its result.
    Read,
}

/// What the call sites and jumps of one function say about its result,
/// before the functions they hand it on to are checked.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Local {
    calls: Vec<u64>,
    lifecycle: Vec<u64>,
    /// Jumps to the entry inside the function's own rows, or in no row.
    jumps: Vec<u64>,
    /// Some jump to the entry lies in no row of the unwind table: only the
    /// function's own decoded instructions can say it is its own.
    open_jumps: bool,
    float_handed_on: bool,
    /// As [`UnreadResult::float_passed`].
    float_passed: Vec<u64>,
    float_width: Width,
    /// The functions the result is handed on to, the function itself
    /// included when it calls or jumps to itself.
    via: std::collections::BTreeSet<u64>,
}

/// The facts of a PE32+ image the index needs: its base, and the exception
/// directory, whose rows name every function without taking its address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeLayout {
    pub image_base: u64,
    pub exception_directory: Option<Range<u64>>,
    /// The base relocation directory, whose page addresses are no
    /// references.
    pub base_relocations: Option<Range<u64>>,
    /// The debug directory, whose POGO record lists the linker's section
    /// contributions ([`section_contribution_words`]).
    pub debug_directory: Option<Range<u64>>,
    /// The load configuration directory, whose volatile metadata lists
    /// instructions ([`section_contribution_words`]).
    pub load_config: Option<Range<u64>>,
}

/// `IMAGE_DEBUG_TYPE_POGO`.
const DEBUG_TYPE_POGO: u32 = 13;
/// Section contributions one POGO record lists at most.
const MAX_CONTRIBUTIONS: usize = 1 << 16;

/// Offset of `VolatileMetadataPointer` in `IMAGE_LOAD_CONFIG_DIRECTORY64`.
const VOLATILE_METADATA_FIELD: usize = 0x100;
/// Rows of a volatile metadata table one index reads.
const MAX_VOLATILE_ROWS: u64 = 1 << 22;

/// The addresses of the PE data words the linker writes only to describe
/// the image's code and sections, never to call or read through:
/// - the relative virtual addresses of the POGO records of the debug
///   directory: the list of the COFF sections it merged, a signature
///   (`PGU`, `PGI`, `LTCG`, or none) then rows of `(rva, size, name)`, each
///   name NUL-terminated and padded to four bytes, saying which bytes a
///   section (`.text$mn`, `.CRT$XCU`) covers. A record that does not parse
///   to its end gives none.
/// - the volatile metadata the load configuration points to
///   (`IMAGE_VOLATILE_METADATA`: its size, a version, then the RVA and size
///   of an access table and of a range table): the access table's RVAs of
///   instructions that make volatile accesses, and the starts of the range
///   table's `(rva, size)` rows. Such an instruction may be a function's
///   first one.
fn section_contribution_words(data: &[(u64, Vec<u8>)], pe: &PeLayout) -> HashSet<u64> {
    let mut words = HashSet::new();
    let bytes_at = |address: u64, length: u64| -> Option<&[u8]> {
        data.iter().find_map(|(start, bytes)| {
            let offset = usize::try_from(address.checked_sub(*start)?).ok()?;
            bytes.get(offset..offset.checked_add(usize::try_from(length).ok()?)?)
        })
    };
    let read = |bytes: &[u8], at: usize| -> Option<u32> {
        Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
    };
    if let Some(config) = pe.load_config.clone()
        && let Some(header) = bytes_at(config.start, 4)
        && let Some(size) = read(header, 0)
        && size as usize >= VOLATILE_METADATA_FIELD + 8
        && config.end - config.start >= VOLATILE_METADATA_FIELD as u64 + 8
        && let Some(field) = bytes_at(config.start + VOLATILE_METADATA_FIELD as u64, 8)
        && let Ok(field) = <[u8; 8]>::try_from(field)
        && let metadata = u64::from_le_bytes(field)
        && metadata != 0
        && let Some(header) = bytes_at(metadata, 24)
        && read(header, 0).is_some_and(|size| size >= 24)
    {
        // (table at, table size, row size)
        for (at, row) in [(8usize, 4u64), (16, 8)] {
            let (Some(rva), Some(size)) = (read(header, at), read(header, at + 4)) else {
                continue;
            };
            let size = u64::from(size);
            if rva == 0 || size % row != 0 || size / row > MAX_VOLATILE_ROWS {
                continue;
            }
            let start = pe.image_base.wrapping_add(u64::from(rva));
            if bytes_at(start, size).is_some() {
                words.extend((0..size / row).map(|index| start + index * row));
            }
        }
    }
    let Some(directory) = pe.debug_directory.clone() else {
        return words;
    };
    let mut entry = directory.start;
    while entry.saturating_add(28) <= directory.end {
        let Some(record) = bytes_at(entry, 28) else {
            break;
        };
        entry += 28;
        let (Some(kind), Some(size), Some(rva)) =
            (read(record, 12), read(record, 16), read(record, 20))
        else {
            break;
        };
        if kind != DEBUG_TYPE_POGO || rva == 0 || size < 4 {
            continue;
        }
        let start = pe.image_base.wrapping_add(u64::from(rva));
        let Some(body) = bytes_at(start, u64::from(size)) else {
            continue;
        };
        let mut found = Vec::new();
        let mut at = 4usize;
        let mut whole = true;
        while at < body.len() {
            let name = at + 8;
            let Some(length) = body
                .get(name..)
                .and_then(|rest| rest.iter().position(|&byte| byte == 0))
            else {
                whole = false;
                break;
            };
            if read(body, at).is_none() || found.len() >= MAX_CONTRIBUTIONS {
                whole = false;
                break;
            }
            found.push(start + at as u64);
            at = (name + length + 1).next_multiple_of(4);
            // Trailing zero padding ends the record.
            if body
                .get(at..)
                .is_some_and(|rest| rest.iter().all(|&byte| byte == 0))
            {
                break;
            }
        }
        if whole {
            words.extend(found);
        }
    }
    words
}

/// Unwind records one index reads past the exception directory's rows.
const MAX_UNWIND_ROWS: usize = 1 << 21;
/// Instruction-to-state rows of C++ exception tables one index reads.
const MAX_STATE_ROWS: usize = 1 << 22;
const UNW_FLAG_HANDLERS: u8 = 3;
const UNW_FLAG_CHAININFO: u8 = 4;

/// The addresses of the PE data words outside the exception directory that
/// hold a relative virtual address only to say which code a record covers,
/// never to call it: every word of an `UNWIND_INFO` header and its unwind
/// codes, a chained `RUNTIME_FUNCTION` after them, the begin and end of each
/// row of a C scope table (`__C_specific_handler`) whose rows lie in the
/// function the record describes, and the instruction column of the
/// instruction-to-state map of a C++ `FuncInfo` (magic `0x19930520` to
/// `0x19930522`). The handler's own address, catch handlers and unwind
/// actions stay references: the runtime calls them.
fn pe_range_words(data: &[(u64, Vec<u8>)], pe: &PeLayout) -> HashSet<u64> {
    let mut words = HashSet::new();
    let Some(directory) = pe.exception_directory.clone() else {
        return words;
    };
    let read = |address: u64| -> Option<u32> {
        data.iter().find_map(|(start, bytes)| {
            let offset = usize::try_from(address.checked_sub(*start)?).ok()?;
            Some(u32::from_le_bytes(
                bytes.get(offset..offset.checked_add(4)?)?.try_into().ok()?,
            ))
        })
    };
    let rva = |value: u32| pe.image_base.wrapping_add(u64::from(value));
    let mut state_rows = 0usize;
    let mut maps = HashSet::new();
    let mut row = directory.start;
    let mut rows = 0usize;
    while row.saturating_add(12) <= directory.end && rows < MAX_UNWIND_ROWS {
        rows += 1;
        let (Some(begin), Some(end), Some(unwind)) = (read(row), read(row + 4), read(row + 8))
        else {
            break;
        };
        row += 12;
        let info = rva(unwind);
        let Some(header) = read(info) else {
            continue;
        };
        let [first, _, codes, _] = header.to_le_bytes();
        if !matches!(first & 7, 1 | 2) {
            continue;
        }
        let flags = first >> 3;
        let length = 4 + 2 * ((u64::from(codes) + 1) & !1);
        for offset in (0..length).step_by(4) {
            words.insert(info + offset);
        }
        let after = info + length;
        if flags & UNW_FLAG_CHAININFO != 0 {
            words.extend([after, after + 4, after + 8]);
            continue;
        }
        if flags & UNW_FLAG_HANDLERS == 0 {
            continue;
        }
        let handler_data = after + 4;
        let Some(first_word) = read(handler_data) else {
            continue;
        };
        // A C scope table: a row count, then begin, end, handler and
        // target of each row.
        let scope_rows = (1..=256).contains(&first_word).then(|| {
            (0..u64::from(first_word))
                .map(|index| {
                    let at = handler_data + 4 + 16 * index;
                    Some((at, read(at)?, read(at + 4)?))
                })
                .collect::<Option<Vec<_>>>()
        });
        if let Some(Some(scope_rows)) = scope_rows
            && scope_rows
                .iter()
                .all(|&(_, from, to)| begin <= from && from < end && from < to)
        {
            for (at, _, _) in scope_rows {
                words.extend([at, at + 4]);
            }
            continue;
        }
        let function_info = rva(first_word);
        if !read(function_info).is_some_and(|magic| (0x1993_0520..=0x1993_0522).contains(&magic)) {
            continue;
        }
        let (Some(count), Some(map)) = (read(function_info + 20), read(function_info + 24)) else {
            continue;
        };
        // The rows the file holds: a count the map's bytes do not hold
        // is not read, and a map several tables name is read once.
        let map = rva(map);
        let holds = data.iter().any(|(start, bytes)| {
            map.checked_sub(*start)
                .zip(u64::from(count).checked_mul(8))
                .is_some_and(|(offset, length)| {
                    offset
                        .checked_add(length)
                        .is_some_and(|end| end <= bytes.len() as u64)
                })
        });
        if count == 0 || !holds || !maps.insert(map) {
            continue;
        }
        let count = count as usize;
        if count > MAX_STATE_ROWS - state_rows {
            break;
        }
        state_rows += count;
        for index in 0..count as u64 {
            words.insert(map + 8 * index);
        }
    }
    words
}

/// The data words (every four bytes) of a mapped little-endian ELF64
/// header and its program header table, when `bytes`, mapped at `start`,
/// begin with one.
fn elf_header_words(start: u64, bytes: &[u8]) -> Vec<u64> {
    const HEADER: u64 = 64;
    if bytes.len() < HEADER as usize || !bytes.starts_with(b"\x7fELF\x02\x01") {
        return Vec::new();
    }
    let word = |at: usize, size: usize| -> u64 {
        bytes[at..at + size]
            .iter()
            .rev()
            .fold(0, |value, &byte| value << 8 | u64::from(byte))
    };
    let (phoff, entry_size, count) = (word(0x20, 8), word(0x36, 2), word(0x38, 2));
    let table = phoff
        .checked_add(entry_size * count)
        .filter(|&end| end <= bytes.len() as u64)
        .map_or(0..0, |end| phoff & !3..end);
    (0..HEADER)
        .chain(table)
        .filter(|offset| offset % 4 == 0)
        .map(|offset| start.wrapping_add(offset))
        .collect()
}

/// Entries a jump table is followed to.
const MAX_SWITCH_CASES: u64 = 1024;

/// Entries one table of the C runtime may have.
const MAX_TABLE_ENTRIES: u64 = 1 << 20;

/// What [`registrations`] finds.
#[derive(Debug, Default)]
struct Registrations {
    /// `(entry, table slot or lea, routine, type)`.
    registered: Vec<(u64, u64, &'static str, RegisteredAs)>,
    /// The table entries that hold a function: no references.
    slots: HashSet<u64>,
    /// The opcode bytes of the `lea`s that hand a function to a
    /// registration routine: no references either.
    leas: HashSet<u64>,
}

/// The places a PE image hands the C runtime functions to call (see the
/// module documentation). The code is decoded linearly from the start of
/// each executable segment and of each row of the unwind table, and every
/// gap between rows from where it starts, so that decoding falls back in
/// step at every function the table names. Along each such run:
///
/// - `lea rcx, [rip+x]` or `lea rdx, [rip+x]` holds `x` in the register
///   until an instruction reads or writes the register (it then flows
///   elsewhere, and the `lea` stays a reference) or control leaves the
///   straight line (a branch, a call, a return, a trap: other paths reach
///   what follows);
/// - a call or jump to a registration routine (by its entry, or through
///   its import slot) with the registers it takes held is a registration:
///   a table `[first, last)` of eight-byte words in the image's data, or a
///   function in the code.
///
/// A table is kept only when nothing but those `lea`s refers into it: no
/// RIP-relative operand of any decoded instruction and no data word, an
/// absolute address or (outside the exception and base relocation
/// directories) an image-relative one, points into `[first, last)`. Its
/// words that hold an address in the code are the runtime's calls.
fn registrations(
    code: &[(u64, Vec<u8>)],
    data: &[(u64, Vec<u8>)],
    pe: &PeLayout,
    rows: &[(u64, u64, Option<u64>)],
    registrars: &Registrars,
) -> Registrations {
    let executable = |address: u64| {
        code.iter()
            .any(|(start, bytes)| address >= *start && address - start < bytes.len() as u64)
    };
    let mut cuts: Vec<u64> = rows
        .iter()
        .flat_map(|&(start, end, _)| [start, end])
        .collect();
    cuts.sort_unstable();
    cuts.dedup();
    // Every RIP-relative operand: (address, instruction).
    let mut operands: Vec<(u64, u64)> = Vec::new();
    // (first, last, routine, type, the two leas).
    let mut tables: Vec<(u64, u64, &'static str, RegisteredAs, [u64; 2])> = Vec::new();
    let mut found = Registrations::default();
    let mut factory = InstructionInfoFactory::new();
    for (start, bytes) in code {
        let end = start.saturating_add(bytes.len() as u64);
        let from = cuts.partition_point(|&cut| cut <= *start);
        let to = cuts.partition_point(|&cut| cut < end);
        let points: Vec<u64> = std::iter::once(*start)
            .chain(cuts[from..to].iter().copied())
            .chain(std::iter::once(end))
            .collect();
        for run in points.windows(2) {
            let (Ok(low), Ok(high)) = (
                usize::try_from(run[0] - start),
                usize::try_from(run[1] - start),
            ) else {
                continue;
            };
            let mut decoder = Decoder::with_ip(64, &bytes[low..high], run[0], DecoderOptions::NONE);
            // What `lea` last put in RCX and in RDX: (instruction, address).
            let mut held: [Option<(Instruction, u64)>; 2] = [None, None];
            let mut instruction = Instruction::default();
            while decoder.can_decode() {
                decoder.decode_out(&mut instruction);
                if instruction.is_invalid() {
                    held = [None, None];
                    continue;
                }
                if instruction.is_ip_rel_memory_operand() {
                    operands.push((instruction.ip_rel_memory_address(), instruction.ip()));
                }
                match instruction.flow_control() {
                    FlowControl::Next => {
                        let slot = match instruction.op0_register() {
                            Register::RCX => Some(0),
                            Register::RDX => Some(1),
                            _ => None,
                        };
                        if instruction.code() == Code::Lea_r64_m
                            && instruction.is_ip_rel_memory_operand()
                            && let Some(slot) = slot
                        {
                            held[slot] = Some((instruction, instruction.ip_rel_memory_address()));
                            continue;
                        }
                        for used in factory.info(&instruction).used_registers() {
                            match used.register().full_register() {
                                Register::RCX => held[0] = None,
                                Register::RDX => held[1] = None,
                                _ => {}
                            }
                        }
                    }
                    FlowControl::Call
                    | FlowControl::IndirectCall
                    | FlowControl::UnconditionalBranch
                    | FlowControl::IndirectBranch => {
                        let registrar = match instruction.op0_kind() {
                            OpKind::NearBranch64 => {
                                registrars.direct.get(&instruction.near_branch_target())
                            }
                            OpKind::Memory if instruction.is_ip_rel_memory_operand() => {
                                registrars.slots.get(&instruction.ip_rel_memory_address())
                            }
                            _ => None,
                        };
                        let argument = |at: usize| held[at].filter(|&(_, x)| executable(x));
                        match registrar.map(|registrar| (registrar.name, registrar.kind)) {
                            Some((name, RegistrarKind::Table(returns))) => {
                                if let [Some((first_lea, first)), Some((last_lea, last))] = held
                                    && first < last
                                    && (last - first) % 8 == 0
                                    && (last - first) / 8 <= MAX_TABLE_ENTRIES
                                    && !executable(first)
                                {
                                    tables.push((
                                        first,
                                        last,
                                        name,
                                        returns,
                                        [first_lea.ip(), last_lea.ip()],
                                    ));
                                }
                            }
                            Some((name, RegistrarKind::First(returns))) => {
                                if let Some((lea, function)) = argument(0) {
                                    found.registered.push((function, lea.ip(), name, returns));
                                    found.leas.insert(lea.next_ip() - 6);
                                }
                            }
                            Some((name, RegistrarKind::Second(returns))) => {
                                if let Some((lea, function)) = argument(1) {
                                    found.registered.push((function, lea.ip(), name, returns));
                                    found.leas.insert(lea.next_ip() - 6);
                                }
                            }
                            None => {}
                        }
                        held = [None, None];
                    }
                    _ => held = [None, None],
                }
            }
        }
    }
    if tables.is_empty() {
        return found;
    }
    tables.sort_unstable();
    tables.dedup();
    operands.sort_unstable();
    let allowed: HashSet<u64> = tables.iter().flat_map(|table| table.4).collect();
    let mut blocked = vec![false; tables.len()];
    for (index, &(first, last, ..)) in tables.iter().enumerate() {
        let from = operands.partition_point(|&(address, _)| address < first);
        let to = operands.partition_point(|&(address, _)| address < last);
        if operands[from..to]
            .iter()
            .any(|(_, instruction)| !allowed.contains(instruction))
        {
            blocked[index] = true;
        }
    }
    let directories = [&pe.exception_directory, &pe.base_relocations];
    let contributions = section_contribution_words(data, pe);
    let mut block = |value: u64| {
        for (index, &(first, last, ..)) in tables.iter().enumerate() {
            if value >= first && value < last {
                blocked[index] = true;
            }
        }
    };
    for (start, bytes) in data {
        let mut offset = 0usize;
        while offset + 4 <= bytes.len() {
            let address = start.wrapping_add(offset as u64);
            if let Some(word) = bytes.get(offset..offset + 8) {
                block(u64::from_le_bytes(word.try_into().expect("eight bytes")));
            }
            if !contributions.contains(&address)
                && !directories.iter().any(|directory| {
                    directory
                        .as_ref()
                        .is_some_and(|range| range.contains(&address))
                })
            {
                let rva =
                    u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("four bytes"));
                block(pe.image_base.wrapping_add(u64::from(rva)));
            }
            offset += 4;
        }
    }
    let word = |address: u64| -> Option<u64> {
        data.iter().find_map(|(start, bytes)| {
            let offset = usize::try_from(address.checked_sub(*start)?).ok()?;
            Some(u64::from_le_bytes(
                bytes.get(offset..offset.checked_add(8)?)?.try_into().ok()?,
            ))
        })
    };
    for (index, &(first, last, name, returns, _)) in tables.iter().enumerate() {
        if blocked[index] {
            continue;
        }
        let Some(values) = (first..last)
            .step_by(8)
            .map(|slot| Some((slot, word(slot)?)))
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        for (slot, value) in values {
            if value != 0 && executable(value) {
                found.registered.push((value, slot, name, returns));
                found.slots.insert(slot);
            }
        }
    }
    found
}

impl CallerIndex {
    /// The index of an x86-64 PE or ELF image; `None` for any other image,
    /// or when a bound is reached or a read fails (no answer is then
    /// better than one that missed a caller).
    pub fn build(image: &Image) -> Option<Self> {
        Self::build_with(image, &Registrars::default())
    }

    /// [`build`](Self::build), with the C runtime's registration routines
    /// of a PE image ([`registrations`]).
    pub fn build_with(image: &Image, registrars: &Registrars) -> Option<Self> {
        if image.info.architecture != "x86_64" {
            return None;
        }
        let pe = match image.info.format.as_str() {
            "pe" => Some(image.pe64_layout()?),
            "elf" => None,
            _ => return None,
        };
        let mut code: Vec<(u64, Vec<u8>)> = Vec::new();
        let mut data: Vec<(u64, Vec<u8>)> = Vec::new();
        let (mut code_bytes, mut data_bytes) = (0u64, 0u64);
        for (index, segment) in image.info.segments.iter().enumerate() {
            let backed = segment.file_size.min(segment.memory_size);
            if backed == 0 {
                continue;
            }
            if segment.executable {
                code_bytes = code_bytes.checked_add(backed)?;
                if code_bytes > MAX_CODE_BYTES {
                    return None;
                }
                let mut bytes = Vec::with_capacity(backed as usize);
                while (bytes.len() as u64) < backed {
                    let at = segment.address.checked_add(bytes.len() as u64)?;
                    let want = (backed - bytes.len() as u64).min(64 * 1024) as usize;
                    let chunk = image.read_code(at, want).ok()?;
                    if chunk.is_empty() {
                        break;
                    }
                    bytes.extend_from_slice(&chunk);
                }
                code.push((segment.address, bytes));
            } else if segment.readable {
                data_bytes = data_bytes.checked_add(backed)?;
                if data_bytes > MAX_DATA_BYTES {
                    return None;
                }
                let mut bytes = Vec::with_capacity(backed as usize);
                while (bytes.len() as u64) < backed {
                    let want = (backed - bytes.len() as u64).min(64 * 1024) as usize;
                    let chunk = image
                        .read_data_chunk(index, bytes.len() as u64, want)
                        .ok()?;
                    if chunk.is_empty() {
                        break;
                    }
                    bytes.extend_from_slice(&chunk);
                }
                data.push((segment.address, bytes));
            }
        }
        if code.is_empty() {
            return None;
        }
        code.sort_by_key(|(start, _)| *start);
        let lowest = image
            .info
            .segments
            .iter()
            .filter(|segment| segment.memory_size != 0)
            .map(|segment| segment.address)
            .min()
            .unwrap_or(0);
        // The loader calls the functions of the ELF lifecycle arrays and
        // ignores their results: their slots are no references. Arrays
        // that cannot be read leave their slots taking addresses.
        let starts = if pe.is_none() {
            image.elf_lifecycle_starts().unwrap_or_default().entries
        } else {
            Vec::new()
        };
        let lifecycle: Vec<(u64, u64)> = starts
            .iter()
            .filter_map(|start| Some((start.address, start.slot?)))
            .collect();
        let lifecycle_arrays: HashMap<u64, &'static str> = starts
            .iter()
            .filter_map(|start| {
                let name = match start.kind {
                    crate::image::ElfLifecycleKind::PreinitArray => ".preinit_array",
                    crate::image::ElfLifecycleKind::InitArray => ".init_array",
                    crate::image::ElfLifecycleKind::FiniArray => ".fini_array",
                    crate::image::ElfLifecycleKind::Init | crate::image::ElfLifecycleKind::Fini => {
                        return None;
                    }
                };
                Some((start.slot?, name))
            })
            .collect();
        let slots: HashSet<u64> = lifecycle.iter().map(|&(_, slot)| slot).collect();
        let relocations = if pe.is_none() {
            let (rows, more) = image.elf_relative_relocation_rows(MAX_RELOCATIONS).ok()?;
            if more {
                return None;
            }
            rows
        } else {
            Vec::new()
        };
        // The slots' words, and the addends of the relocations that fill
        // them where the relocation table lies in a data segment.
        let mut skipped = slots.clone();
        skipped.extend(
            relocations
                .iter()
                .filter(|(_, slot, _)| slots.contains(slot))
                .map(|(row, _, _)| row + 16),
        );
        // The ELF header and program header table mapped at the start of
        // the first segment describe the image, not its data: a segment
        // that starts with the code names the first function.
        if pe.is_none() {
            skipped.extend(
                data.iter()
                    .flat_map(|(start, bytes)| elf_header_words(*start, bytes)),
            );
        }
        let rows = image.x64_function_rows();
        // The C runtime's tables and registration arguments.
        let found = match &pe {
            Some(pe) if !registrars.is_empty() => registrations(
                &code,
                &data,
                pe,
                rows.as_deref().unwrap_or_default(),
                registrars,
            ),
            _ => Registrations::default(),
        };
        skipped.extend(found.slots.iter().copied());
        let mut index =
            Self::scan_skipping(code, &data, pe.as_ref(), lowest, &skipped, &found.leas);
        index.lifecycle = lifecycle;
        index.lifecycle.sort_unstable();
        index.lifecycle_arrays = lifecycle_arrays;
        index.registered = found.registered;
        index.registered.sort_unstable();
        index.registered.dedup();
        if let Some(entry) = image.info.entry {
            index.taken.push(entry);
        }
        if pe.is_some() {
            let (rows, more) = image.pe_guard_cf_functions(MAX_GUARD_ROWS).ok()?;
            if more {
                return None;
            }
            index
                .taken
                .extend(rows.into_iter().map(|(address, _)| address));
        } else {
            index.taken.extend(
                relocations
                    .into_iter()
                    .filter(|(_, slot, _)| !slots.contains(slot))
                    .map(|(_, _, addend)| addend),
            );
            // Other modules call what the image exports, wherever its
            // dynamic symbol table lies.
            let (exported, more) = image.elf_exported_functions(MAX_RELOCATIONS).ok()?;
            if more {
                return None;
            }
            index.taken.extend(exported);
        }
        index.taken.sort_unstable();
        index.taken.dedup();
        if let Some(rows) = rows {
            index.set_rows(rows);
        }
        Some(index)
    }

    /// Give the index the unwind table's rows: `(start, exclusive end,
    /// entry of the function the row belongs to)`. Overlapping rows are
    /// dropped, both of them.
    pub fn set_rows(&mut self, mut rows: Vec<(u64, u64, Option<u64>)>) {
        rows.retain(|(start, end, _)| start < end);
        rows.sort_unstable();
        let mut kept: Vec<(u64, u64, Option<u64>)> = Vec::with_capacity(rows.len());
        let mut overlapped = false;
        for row in rows {
            if let Some(last) = kept.last()
                && row.0 < last.1
            {
                if !overlapped {
                    kept.pop();
                }
                overlapped = true;
                continue;
            }
            overlapped = false;
            kept.push(row);
        }
        let mut rows_of: HashMap<u64, Vec<(u64, u64)>> = HashMap::new();
        for &(start, end, owner) in &kept {
            if let Some(owner) = owner {
                rows_of.entry(owner).or_default().push((start, end));
            }
        }
        self.rows = kept;
        self.rows_of = rows_of;
        self.locals = Default::default();
    }

    /// The function whose row holds `address`: `None` outside every row
    /// or in a row whose function is not known.
    fn owner(&self, address: u64) -> Option<u64> {
        let at = self.rows.partition_point(|&(start, _, _)| start <= address);
        let &(_, end, owner) = self.rows.get(at.checked_sub(1)?)?;
        (address < end).then_some(owner).flatten()
    }

    /// The index of the given executable and data bytes (see
    /// [`build`](Self::build)); `lowest` is the lowest mapped address.
    pub fn scan(
        code: Vec<(u64, Vec<u8>)>,
        data: &[(u64, Vec<u8>)],
        pe: Option<&PeLayout>,
        lowest: u64,
    ) -> Self {
        Self::scan_skipping(code, data, pe, lowest, &HashSet::new(), &HashSet::new())
    }

    /// [`scan`](Self::scan), with the eight-byte data words at `skipped`
    /// (ELF lifecycle array slots, the C runtime's table entries) and the
    /// `lea`s whose opcode byte is at an address in `leas` (registration
    /// arguments) taking no address.
    fn scan_skipping(
        code: Vec<(u64, Vec<u8>)>,
        data: &[(u64, Vec<u8>)],
        pe: Option<&PeLayout>,
        lowest: u64,
        skipped: &HashSet<u64>,
        leas: &HashSet<u64>,
    ) -> Self {
        let ranges: Vec<Range<u64>> = code
            .iter()
            .map(|(start, bytes)| *start..start.saturating_add(bytes.len() as u64))
            .collect();
        let executable = |address: u64| ranges.iter().any(|range| range.contains(&address));
        let highest = ranges.iter().map(|range| range.end).max().unwrap_or(0);
        // Code at a fixed address below 4 GiB may name an address in a
        // 32-bit immediate (`mov edi, offset f`, `push offset f`).
        let absolute32 = lowest >= 0x10000 && highest <= u64::from(u32::MAX);
        let mut calls = Vec::new();
        let mut jumps = Vec::new();
        let mut taken = Vec::new();
        let mut hardened = 0usize;
        for (start, bytes) in &code {
            let at = |offset: usize| start.wrapping_add(offset as u64);
            let rel32 = |offset: usize| -> Option<i64> {
                Some(i64::from(i32::from_le_bytes(
                    bytes.get(offset..offset + 4)?.try_into().ok()?,
                )))
            };
            for offset in 0..bytes.len() {
                let byte = bytes[offset];
                match byte {
                    0xe8 | 0xe9 => {
                        if let Some(displacement) = rel32(offset + 1) {
                            let next = at(offset + 5);
                            let target = next.wrapping_add_signed(displacement);
                            if executable(target) {
                                if byte == 0xe8 {
                                    calls.push((target, next));
                                } else {
                                    jumps.push((target, at(offset)));
                                }
                            }
                        }
                    }
                    0xeb | 0x70..=0x7f => {
                        if let Some(&displacement) = bytes.get(offset + 1) {
                            let target =
                                at(offset + 2).wrapping_add_signed(i64::from(displacement as i8));
                            if executable(target) {
                                jumps.push((target, at(offset)));
                            }
                        }
                    }
                    0x0f => {
                        if let Some(0x80..=0x8f) = bytes.get(offset + 1)
                            && let Some(displacement) = rel32(offset + 2)
                        {
                            let target = at(offset + 6).wrapping_add_signed(displacement);
                            if executable(target) {
                                jumps.push((target, at(offset)));
                            }
                        }
                    }
                    // `lea r, [rip + disp32]`: the only way x86-64 code
                    // computes a code address relative to itself.
                    0x8d => {
                        if let Some(modrm) = bytes.get(offset + 1)
                            && modrm & 0xc7 == 0x05
                            && !leas.contains(&at(offset))
                            && let Some(displacement) = rel32(offset + 2)
                        {
                            let target = at(offset + 6).wrapping_add_signed(displacement);
                            if executable(target) {
                                taken.push(target);
                            }
                        }
                    }
                    // `movabs r64, imm64`.
                    0x48..=0x4f => {
                        if let Some(0xb8..=0xbf) = bytes.get(offset + 1)
                            && let Some(value) = bytes.get(offset + 2..offset + 10)
                        {
                            let value = u64::from_le_bytes(value.try_into().expect("eight bytes"));
                            if executable(value) {
                                taken.push(value);
                            }
                        }
                    }
                    0xc3 if hardened < HARDENED_RETURNS && hardened_return(bytes, offset) => {
                        hardened += 1;
                    }
                    _ => {}
                }
                if absolute32 && let Some(value) = bytes.get(offset..offset + 4) {
                    let value =
                        u64::from(u32::from_le_bytes(value.try_into().expect("four bytes")));
                    if executable(value) {
                        taken.push(value);
                    }
                }
            }
        }
        let mut ranges_only = pe.map(|pe| pe_range_words(data, pe)).unwrap_or_default();
        if let Some(pe) = pe {
            ranges_only.extend(section_contribution_words(data, pe));
        }
        for (start, bytes) in data {
            let mut offset = 0usize;
            while offset + 4 <= bytes.len() {
                let address = start.wrapping_add(offset as u64);
                if let Some(value) = bytes.get(offset..offset + 8)
                    && !skipped.contains(&address)
                {
                    let value = u64::from_le_bytes(value.try_into().expect("eight bytes"));
                    if executable(value) {
                        taken.push(value);
                    }
                }
                if let Some(pe) = pe
                    && !pe
                        .exception_directory
                        .as_ref()
                        .is_some_and(|directory| directory.contains(&address))
                    && !ranges_only.contains(&address)
                {
                    let rva = u32::from_le_bytes(
                        bytes[offset..offset + 4].try_into().expect("four bytes"),
                    );
                    let value = pe.image_base.wrapping_add(u64::from(rva));
                    if executable(value) {
                        taken.push(value);
                    }
                }
                offset += 4;
            }
        }
        calls.sort_unstable();
        jumps.sort_unstable();
        taken.sort_unstable();
        taken.dedup();
        Self {
            code,
            calls,
            jumps,
            taken,
            clears_call_used: hardened >= HARDENED_RETURNS,
            image_base: pe.map(|pe| pe.image_base),
            ..Self::default()
        }
    }

    /// Whether the image's code clears call-used registers before its
    /// returns (`-fzero-call-used-regs`): at least [`HARDENED_RETURNS`]
    /// returns follow a run of zeroing idioms that clears a register that
    /// never holds a result. In such code a function returning a call's
    /// XMM0 after a call through RAX clears RAX alone before its return
    /// (`lone_rax_zeroes`), which is then no result.
    pub fn clears_call_used(&self) -> bool {
        self.clears_call_used
    }

    /// Whether the entry's result is unread (see the module documentation):
    /// the call sites and the jumps to the entry when it is, `None` when it
    /// may be read or the evidence does not say.
    pub fn unread_result(&self, entry: u64) -> Option<UnreadResult> {
        let root = self.local(entry)?;
        if !root.via.is_empty() {
            self.handed_on_unread(entry)?;
        }
        Some(UnreadResult {
            calls: root.calls.clone(),
            jumps: root.jumps.clone(),
            float_handed_on: root.float_handed_on,
            float_passed: root.float_passed.clone(),
            float_width: root.float_width,
            lifecycle: root.lifecycle.clone(),
            via: root
                .via
                .iter()
                .copied()
                .filter(|&via| via != entry)
                .collect(),
            reads: None,
            lifecycle_only: false,
            lifecycle_arrays: Vec::new(),
            registered: None,
        })
    }

    /// What the callers of `entry` do with its result, every way in being
    /// known: [`unread_result`](Self::unread_result) when none reads it;
    /// otherwise the same preconditions (no address taken, 1 to
    /// [`MAX_CALL_SITES`] call sites, at most [`MAX_JUMPS`] jumps) and, at
    /// each call site, what the first read on each path reads
    /// ([`ResultReads`]); a jump to the entry from another function, or a
    /// caller's return reached with the result live, hands it on. A
    /// function the loader alone calls from lifecycle slots, with no call
    /// site and nothing else taking its address, is `lifecycle_only`; one
    /// the C runtime alone calls is `registered` ([`registration`]).
    /// `None` when a call site's code cannot be followed.
    ///
    /// [`registration`]: Self::registration
    pub fn result_use(&self, entry: u64) -> Option<UnreadResult> {
        match self.registration(entry) {
            Registered::Not | Registered::Ignored => {}
            Registered::Only(registration, jumps) => {
                return Some(UnreadResult {
                    calls: Vec::new(),
                    jumps,
                    float_handed_on: false,
                    float_passed: Vec::new(),
                    float_width: Width::default(),
                    lifecycle: Vec::new(),
                    via: Vec::new(),
                    reads: None,
                    lifecycle_only: false,
                    lifecycle_arrays: Vec::new(),
                    registered: Some(registration),
                });
            }
            Registered::Read => return None,
        }
        if let Some(mut unread) = self.unread_result(entry) {
            if unread.calls.is_empty() && unread.jumps.is_empty() && !unread.lifecycle.is_empty() {
                let mut arrays: Vec<String> = unread
                    .lifecycle
                    .iter()
                    .filter_map(|slot| self.lifecycle_arrays.get(slot))
                    .map(|name| (*name).to_owned())
                    .collect();
                if arrays.len() == unread.lifecycle.len() {
                    arrays.sort_unstable();
                    arrays.dedup();
                    unread.lifecycle_only = true;
                    unread.lifecycle_arrays = arrays;
                }
            }
            return Some(unread);
        }
        if self.taken.binary_search(&entry).is_ok() {
            return None;
        }
        let sites = targeted(&self.calls, entry);
        let jumps = targeted(&self.jumps, entry);
        let lifecycle: Vec<u64> = targeted(&self.lifecycle, entry)
            .iter()
            .map(|&(_, slot)| slot)
            .collect();
        if sites.is_empty() {
            // The loader alone calls it, and reads nothing.
            if lifecycle.is_empty() || !jumps.is_empty() {
                return None;
            }
            let mut arrays: Vec<String> = lifecycle
                .iter()
                .filter_map(|slot| self.lifecycle_arrays.get(slot))
                .map(|name| (*name).to_owned())
                .collect();
            if arrays.len() != lifecycle.len() {
                return None;
            }
            arrays.sort_unstable();
            arrays.dedup();
            return Some(UnreadResult {
                calls: Vec::new(),
                jumps: Vec::new(),
                float_handed_on: false,
                float_passed: Vec::new(),
                float_width: Width::default(),
                lifecycle,
                via: Vec::new(),
                reads: None,
                lifecycle_only: true,
                lifecycle_arrays: arrays,
                registered: None,
            });
        }
        if sites.len() > MAX_CALL_SITES || jumps.len() > MAX_JUMPS {
            return None;
        }
        let mut reads = ResultReads::default();
        let mut calls = Vec::with_capacity(sites.len());
        let mut passed = Vec::new();
        let mut width = Width::default();
        let mut factory = InstructionInfoFactory::new();
        let mut callees = Callees::default();
        for &(_, next) in sites {
            let call = next - 5;
            let outcome =
                self.walk(next, LIVE_ALL, Mode::Readers, 0, &mut factory, &mut callees)?;
            let mut read = outcome.read;
            width.join(outcome.width);
            if read != 0
                && let Some(all) = self.walk(
                    next,
                    LIVE_ALL,
                    Mode::AllReads,
                    0,
                    &mut factory,
                    &mut callees,
                )
            {
                reads.registers |= all.read & (RAX | RDX | XMM0 | XMM1);
                // `addss xmm1, xmm2` before `movaps [m], xmm0`: both.
                if read & (RAX | RDX) == 0 {
                    read |= all.read & XMM0;
                    width.join(all.width);
                }
            }
            if outcome.read & (RAX | RDX) != 0 {
                reads.integer.push(call);
            }
            if read & XMM0 != 0 {
                reads.float.push(call);
            } else if read & (XMM1 | ST0) != 0 {
                reads.beside.push(call);
            }
            if outcome.passed {
                passed.push(call);
            }
            if !outcome.returns.is_empty() || outcome.float_handed_on {
                reads.handed_on.push(call);
            }
            calls.push(call);
        }
        let own = self.owner(entry);
        let mut listed = Vec::new();
        for &(_, jump) in jumps {
            match self.owner(jump) {
                Some(owner) if Some(owner) == own => {}
                // A tail call from another function, or from code no row
                // places: it hands the result on.
                _ => reads.handed_on.push(jump),
            }
            listed.push(jump);
        }
        for list in [
            &mut calls,
            &mut listed,
            &mut reads.integer,
            &mut reads.float,
            &mut reads.beside,
            &mut passed,
            &mut reads.handed_on,
        ] {
            list.sort_unstable();
            list.dedup();
        }
        Some(UnreadResult {
            calls,
            jumps: listed,
            float_handed_on: false,
            float_passed: passed,
            float_width: width,
            lifecycle,
            via: Vec::new(),
            reads: Some(reads),
            lifecycle_only: false,
            lifecycle_arrays: Vec::new(),
            registered: None,
        })
    }

    /// What the direct calls of `entry` in the image do with what the
    /// function leaves in RAX or XMM0, however else it may be reached: an
    /// exported function, or one whose address is taken, has other callers
    /// too, but a result one of them reads is a result. A caller that
    /// returns with them as the call left them reads nothing here. A call of a
    /// jump to the entry (the thunks of an incremental link) is a call of
    /// the entry.
    pub fn direct_reads(&self, entry: u64) -> DirectReads {
        let through = (targeted(&self.jumps, entry).iter())
            .take(MAX_JUMPS)
            .flat_map(|&(_, jump)| targeted(&self.calls, jump));
        let mut factory = InstructionInfoFactory::new();
        let mut callees = Callees::default();
        let mut answer = DirectReads::NoCall;
        for (at, &(_, next)) in targeted(&self.calls, entry)
            .iter()
            .chain(through)
            .enumerate()
        {
            if at >= MAX_READERS {
                return DirectReads::Unknown;
            }
            answer = answer.with(
                match self.walk(
                    next,
                    RAX | XMM0,
                    Mode::Readers,
                    0,
                    &mut factory,
                    &mut callees,
                ) {
                    Some(outcome) if outcome.read != 0 => return DirectReads::Read,
                    Some(_) => DirectReads::Unread,
                    None => DirectReads::Unknown,
                },
            );
        }
        answer
    }

    /// Whether some direct caller of `entry` reads XMM1 after the call before
    /// it writes it: the second part of a structure returned, or a value the
    /// caller had there and knows the callee to leave alone.
    pub fn xmm1_read(&self, entry: u64) -> bool {
        let mut factory = InstructionInfoFactory::new();
        let mut callees = Callees::default();
        (targeted(&self.calls, entry).iter().take(MAX_READERS)).any(|&(_, next)| {
            let walked = self.walk(next, XMM1, Mode::Readers, 0, &mut factory, &mut callees);
            walked.is_some_and(|outcome| outcome.read & XMM1 != 0)
        })
    }

    /// The registers XMM0 to XMM7 (bit N for XMM N) in which some direct
    /// caller of `entry`, or a function that jumps there, leaves a `double`
    /// ([`Self::held_before`]): one it computed or received, or one it loaded
    /// where no such caller leaves a `float`, as MOVSD also loads a pair of
    /// two floats, of which the callee takes the first. A sign and no proof.
    /// At most [`MAX_CALL_SITES`] sites of each kind are looked at.
    pub fn doubles_passed(&self, entry: u64) -> u8 {
        let locked = || {
            self.doubles
                .lock()
                .unwrap_or_else(|error| error.into_inner())
        };
        if let Some(&known) = locked().get(&entry) {
            return known;
        }
        let mut factory = InstructionInfoFactory::new();
        let calls = (targeted(&self.calls, entry).iter())
            .take(MAX_CALL_SITES)
            .map(|&(_, next)| next - 5);
        let jumps = (targeted(&self.jumps, entry).iter())
            .filter(|&&(_, jump)| self.owner(jump).is_none_or(|owner| owner != entry))
            .take(MAX_CALL_SITES)
            .map(|&(_, jump)| jump);
        let (mut doubles, mut loaded, mut singles) = (0u8, 0u8, 0u8);
        for site in calls.chain(jumps) {
            let held = self.held_before(site, &mut factory).unwrap_or_default();
            for (index, held) in held.iter().take(8).enumerate() {
                match held {
                    Held::Double => doubles |= 1 << index,
                    Held::Loaded => loaded |= 1 << index,
                    Held::Single => singles |= 1 << index,
                    Held::Unknown | Held::Other => {}
                }
            }
        }
        let found = doubles | loaded & !singles;
        locked().insert(entry, found);
        found
    }

    /// What the XMM registers hold at `site`, by the instructions of its
    /// function that stand before it, in the order of their addresses, which is
    /// not that of the paths. `None` where that code cannot be read.
    fn held_before(&self, site: u64, factory: &mut InstructionInfoFactory) -> Option<[Held; 16]> {
        use Mnemonic::*;
        let (start, several) = self.code_start(site)?;
        let length = usize::try_from(site - start).ok()?;
        let bytes = (self.code_at(start)?.get(..length)).filter(|_| length <= MAX_BEFORE_CALL)?;
        let mut held = [Held::Unknown; 16];
        for instruction in Decoder::with_ip(64, bytes, start, DecoderOptions::NONE) {
            if instruction.code() == Code::INVALID {
                return None;
            }
            match instruction.flow_control() {
                FlowControl::Call | FlowControl::IndirectCall => {
                    held[..6].fill(Held::Other);
                    continue;
                }
                FlowControl::Return | FlowControl::UnconditionalBranch if several => {
                    held = [Held::Unknown; 16];
                    continue;
                }
                _ => {}
            }
            let mnemonic = instruction.mnemonic();
            let memory = instruction.op0_kind() == OpKind::Memory
                || instruction.op1_kind() == OpKind::Memory;
            // A value received that is read as a `double` is one.
            let reads_double = match mnemonic {
                Movsd => memory,
                Addsd | Subsd | Mulsd | Divsd | Sqrtsd | Minsd | Maxsd | Comisd | Ucomisd
                | Cvtsd2ss | Cvtsd2si | Cvttsd2si => true,
                _ => false,
            };
            if reads_double {
                for used in factory.info(&instruction).used_registers() {
                    if let Some(index) = xmm_index(used.register())
                        && !matches!(used.access(), OpAccess::Write | OpAccess::CondWrite)
                        && held[index] == Held::Unknown
                    {
                        held[index] = Held::Double;
                    }
                }
            }
            if instruction.op0_kind() != OpKind::Register
                || matches!(mnemonic, Comisd | Ucomisd | Comiss | Ucomiss)
            {
                continue;
            }
            let Some(index) = xmm_index(instruction.op0_register()) else {
                continue;
            };
            held[index] = match mnemonic {
                Movaps | Movapd if !memory => {
                    xmm_index(instruction.op1_register()).map_or(Held::Other, |from| held[from])
                }
                Movsd if memory => Held::Loaded,
                Addsd | Subsd | Mulsd | Divsd | Sqrtsd | Minsd | Maxsd | Cvtss2sd | Cvtsi2sd
                | Cvtps2pd => Held::Double,
                Movss if memory => Held::Single,
                Addss | Subss | Mulss | Divss | Sqrtss | Minss | Maxss | Cvtsd2ss | Cvtsi2ss
                | Cvtpd2ps => Held::Single,
                _ => Held::Other,
            };
        }
        Some(held)
    }

    /// Where the code that holds `address` starts: its row of the unwind
    /// table. For a function without one, behind the row before it or where the
    /// segment starts (and `true`): others like it may come first.
    fn code_start(&self, address: u64) -> Option<(u64, bool)> {
        let before = self.rows.partition_point(|&(start, _, _)| start <= address);
        let row = before.checked_sub(1).map(|at| self.rows[at]);
        if let Some((start, end, _)) = row
            && address < end
        {
            return Some((start, false));
        }
        let segment = self.code.partition_point(|(start, _)| *start <= address);
        let segment = self.code[segment.checked_sub(1)?].0;
        Some((row.map_or(segment, |(_, end, _)| end.max(segment)), true))
    }

    /// Where the code at `entry` jumps at once, for a function that is only
    /// a jump; `entry` otherwise.
    pub fn jumped_to(&self, entry: u64) -> u64 {
        match self.code_at(entry) {
            Some([0xe9, a, b, c, d, ..]) => {
                (entry + 5).wrapping_add_signed(i64::from(i32::from_le_bytes([*a, *b, *c, *d])))
            }
            _ => entry,
        }
    }

    /// How the C runtime calls `entry` (see the module documentation).
    fn registration(&self, entry: u64) -> Registered {
        let from = self.registered.partition_point(|row| row.0 < entry);
        let to = self.registered.partition_point(|row| row.0 <= entry);
        let rows = &self.registered[from..to];
        if rows.is_empty() {
            return Registered::Not;
        }
        let read = rows.iter().any(|row| row.3 == RegisteredAs::Int);
        let only = self.taken.binary_search(&entry).is_err()
            && targeted(&self.calls, entry).is_empty()
            && targeted(&self.lifecycle, entry).is_empty()
            && rows.iter().all(|row| row.3 == rows[0].3);
        // Jumps to the entry only from its own code: a loop back to it.
        let own = self.owner(entry);
        let jumps: Option<Vec<u64>> = targeted(&self.jumps, entry)
            .iter()
            .map(|&(_, jump)| (own.is_some() && self.owner(jump) == own).then_some(jump))
            .collect();
        match jumps {
            Some(mut jumps) if only && jumps.len() <= MAX_JUMPS => {
                jumps.sort_unstable();
                jumps.dedup();
                let mut with: Vec<String> = rows.iter().map(|row| row.2.to_owned()).collect();
                with.sort_unstable();
                with.dedup();
                Registered::Only(
                    Registration {
                        returns: rows[0].3,
                        with,
                    },
                    jumps,
                )
            }
            _ if read => Registered::Read,
            _ => Registered::Ignored,
        }
    }

    /// Whether the result of every function the entry's result is handed
    /// on to is unread: the greatest set of the functions reached from the
    /// entry whose call sites and jumps read nothing but hand-ons to the
    /// set. `Some(())` when the entry is in it.
    fn handed_on_unread(&self, entry: u64) -> Option<()> {
        let mut found: HashMap<u64, Option<std::sync::Arc<Local>>> = HashMap::new();
        let mut pending = vec![entry];
        while let Some(function) = pending.pop() {
            if found.contains_key(&function) {
                continue;
            }
            if found.len() >= MAX_HANDED_ON {
                return None;
            }
            // A function a hand-on reaches must be entered only at its
            // entry, and (but for the entry itself, whose decoded
            // instructions are checked later) only from code the unwind
            // table places.
            let local = self.local(function).filter(|local| {
                (function == entry || !local.open_jumps) && self.entered_only_at_entry(function)
            });
            if let Some(local) = &local {
                pending.extend(local.via.iter().copied());
            }
            found.insert(function, local);
        }
        let mut unread: HashSet<u64> = found
            .iter()
            .filter_map(|(&function, local)| local.as_ref().map(|_| function))
            .collect();
        loop {
            let failing: Vec<u64> = unread
                .iter()
                .copied()
                .filter(|function| {
                    found[function]
                        .as_ref()
                        .is_some_and(|local| local.via.iter().any(|via| !unread.contains(via)))
                })
                .collect();
            if failing.is_empty() {
                break;
            }
            for function in failing {
                unread.remove(&function);
            }
        }
        unread.contains(&entry).then_some(())
    }

    /// Whether something in the image may take the address of `address`
    /// (see the module documentation): it then has callers the image does
    /// not show.
    pub fn may_be_taken(&self, address: u64) -> bool {
        self.taken.binary_search(&address).is_ok()
    }

    /// The addresses of the `call rel32` instructions to `entry` and of the
    /// direct jumps to it, each ascending, or `None` past `limit` of either.
    pub fn sites_of(&self, entry: u64, limit: usize) -> Option<(Vec<u64>, Vec<u64>)> {
        let calls = targeted(&self.calls, entry);
        let jumps = targeted(&self.jumps, entry);
        if calls.len() > limit || jumps.len() > limit {
            return None;
        }
        // A call is listed by its return address, five bytes past it.
        let mut calls: Vec<u64> = calls
            .iter()
            .map(|&(_, next)| next.wrapping_sub(5))
            .collect();
        let mut jumps: Vec<u64> = jumps.iter().map(|&(_, site)| site).collect();
        calls.sort_unstable();
        jumps.sort_unstable();
        Some((calls, jumps))
    }

    /// Whether no direct call or jump from outside the function at `entry`
    /// lands in its rows past the entry: its code then runs only in the
    /// frame its own callers made.
    fn entered_only_at_entry(&self, entry: u64) -> bool {
        let Some(rows) = self.rows_of.get(&entry) else {
            return false;
        };
        rows.iter()
            .all(|&row| self.entered_from(entry, row, |target, _| target == entry))
    }

    /// Whether every direct call and jump to an address from `start` to `end`
    /// is in the rows of the function at `entry`, but for those `open` takes,
    /// by the address they go to and their own.
    fn entered_from(
        &self,
        entry: u64,
        (start, end): (u64, u64),
        open: impl Fn(u64, u64) -> bool,
    ) -> bool {
        // A call is listed by its return address, five bytes past it.
        [(&self.calls, 5), (&self.jumps, 0)]
            .into_iter()
            .all(|(list, back)| {
                let from = list.partition_point(|&(target, _)| target < start);
                let to = list.partition_point(|&(target, _)| target < end);
                list[from..to].iter().all(|&(target, site)| {
                    let site = site.wrapping_sub(back);
                    open(target, site) || self.owner(site) == Some(entry)
                })
            })
    }

    /// Whether nothing in the image but the function at `entry` goes to the
    /// code from `start` to `end`, one of its rows: no direct call or jump from
    /// outside its rows lands there, and nothing takes an address there.
    pub fn only_its_own(&self, entry: u64, (start, end): (u64, u64)) -> bool {
        let taken = self.taken.partition_point(|&address| address < start);
        self.rows_of
            .get(&entry)
            .is_some_and(|rows| rows.contains(&(start, end)))
            && self.taken.get(taken).is_none_or(|&address| address >= end)
            && self.entered_from(entry, (start, end), |_, _| false)
    }

    /// Whether no direct call or jump from outside the function at `entry`
    /// lands in its row from `start` to `end`. Bytes in the middle of an
    /// instruction of another row are none.
    pub fn entered_only_by(&self, entry: u64, (start, end): (u64, u64)) -> bool {
        self.rows_of
            .get(&entry)
            .is_some_and(|rows| rows.contains(&(start, end)))
            && self.entered_from(entry, (start, end), |_, site| self.inside_another(site))
    }

    /// Whether `address` lies in the middle of an instruction of its unwind
    /// row, read from the start of that on.
    fn inside_another(&self, address: u64) -> bool {
        let at = self.rows.partition_point(|&(start, _, _)| start <= address);
        let Some(&(start, end, _)) = at.checked_sub(1).and_then(|at| self.rows.get(at)) else {
            return false;
        };
        let Some(bytes) = self.code_at(start).filter(|_| address < end) else {
            return false;
        };
        let mut decoder = Decoder::with_ip(64, bytes, start, DecoderOptions::NONE);
        while decoder.can_decode() && decoder.ip() < address {
            if decoder.decode().is_invalid() {
                return false;
            }
        }
        decoder.ip() > address
    }

    /// The entry's [`Local`], computed once.
    fn local(&self, entry: u64) -> Option<std::sync::Arc<Local>> {
        if let Some(known) = self
            .locals
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&entry)
        {
            return known.clone();
        }
        let found = self.compute_local(entry).map(std::sync::Arc::new);
        self.locals
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(entry, found.clone());
        found
    }

    fn compute_local(&self, entry: u64) -> Option<Local> {
        if self.taken.binary_search(&entry).is_ok() {
            return None;
        }
        // The C runtime reads the result of what `_initterm_e` calls.
        if matches!(
            self.registration(entry),
            Registered::Only(..) | Registered::Read
        ) {
            return None;
        }
        let sites = targeted(&self.calls, entry);
        let lifecycle: Vec<u64> = targeted(&self.lifecycle, entry)
            .iter()
            .map(|&(_, slot)| slot)
            .collect();
        // Lifecycle slots only add to call sites the image shows: a
        // function no instruction calls may be reached in ways the scan
        // does not see (a table of 32-bit offsets from some base), so the
        // loader's slots alone are no evidence that every caller is known.
        if sites.is_empty() || sites.len() > MAX_CALL_SITES {
            return None;
        }
        let jumps = targeted(&self.jumps, entry);
        if jumps.len() > MAX_JUMPS {
            return None;
        }
        let mut via = std::collections::BTreeSet::new();
        let mut calls = Vec::with_capacity(sites.len());
        let mut float_handed_on = false;
        let mut float_passed = Vec::new();
        let mut float_width = Width::default();
        for &(_, next) in sites {
            let call = next - 5;
            let outcome = self.after_call(next)?;
            float_handed_on |= outcome.float_handed_on;
            float_width.join(outcome.width);
            if outcome.passed {
                float_passed.push(call);
            }
            if !outcome.returns.is_empty() {
                // The result reaches the callers of the function the call
                // is in, when the returns are that function's too.
                let caller = self.owner(call)?;
                if outcome
                    .returns
                    .iter()
                    .any(|&ret| self.owner(ret) != Some(caller))
                {
                    return None;
                }
                via.insert(caller);
            }
            calls.push(call);
        }
        calls.sort_unstable();
        calls.dedup();
        float_passed.sort_unstable();
        float_passed.dedup();
        let own = self.owner(entry);
        let mut open_jumps = false;
        let mut listed = Vec::new();
        for &(_, jump) in jumps {
            match self.owner(jump) {
                None => {
                    open_jumps = true;
                    listed.push(jump);
                }
                Some(owner) if Some(owner) == own => listed.push(jump),
                // A tail call from another function: the result reaches
                // that function's callers.
                Some(owner) => {
                    via.insert(owner);
                }
            }
        }
        listed.sort_unstable();
        listed.dedup();
        Some(Local {
            calls,
            lifecycle,
            jumps: listed,
            open_jumps,
            float_handed_on,
            float_passed,
            float_width,
            via,
        })
    }

    /// Whether some direct caller of `entry` reads more of the vector the
    /// function leaves in XMM0 than its low lane of `lane_bits`: an
    /// instruction after the call reads a lane that came from one of them
    /// ([`vector_step`]). Paths are followed until the
    /// register is overwritten, a call clobbers it, or the path leaves; a
    /// return hands the value on and says nothing, and so does a jump out of
    /// the function ([`tail_jump`]); a jump through a bounded table goes to
    /// each of its entries ([`Self::table_targets`]). Any other indirect
    /// jump, an instruction the walk cannot decode, or more than
    /// [`MAX_STEPS`] instructions, counts as a read of the vector.
    pub fn xmm0_vector_read(&self, entry: u64, lane_bits: u16) -> bool {
        let mut factory = InstructionInfoFactory::new();
        targeted(&self.calls, entry)
            .iter()
            .take(MAX_CALL_SITES)
            .any(|&(_, next)| self.vector_read_after(next, lane_bits, false, &mut factory))
    }

    /// Whether some caller of `entry` the scan found is not proven to use
    /// only the low lane of `lane_bits` of what the function leaves in XMM0,
    /// or nothing of it: the question of [`Self::xmm0_vector_read`] turned
    /// round. The upper lanes must be gone from the registers before each
    /// call (a compiler may know that the callee leaves them alone), return
    /// and jump out of the function that could hand them on; a jump to the
    /// entry from another function hands them on, and more than
    /// [`MAX_CALL_SITES`] calls are not all looked at. `false` where no
    /// caller was found.
    pub fn xmm0_vector_possible(&self, entry: u64, lane_bits: u16) -> bool {
        let mut factory = InstructionInfoFactory::new();
        let calls = targeted(&self.calls, entry);
        calls.len() > MAX_CALL_SITES
            || targeted(&self.jumps, entry)
                .iter()
                .any(|&(_, site)| self.owner(site) != Some(entry))
            || calls
                .iter()
                .any(|&(_, next)| self.vector_read_after(next, lane_bits, true, &mut factory))
    }

    /// Whether the code at `next` reads an upper lane of the vector in XMM0,
    /// or (`handed`) may hand one to other code.
    fn vector_read_after(
        &self,
        next: u64,
        lane_bits: u16,
        handed: bool,
        factory: &mut InstructionInfoFactory,
    ) -> bool {
        // System V passes vectors in XMM0 to XMM7, Microsoft x64 in fewer
        // and has the callee keep XMM6 and XMM7.
        let passed: UpperLanes = match self.image_base {
            Some(_) => 0xff_ffff,
            None => 0xffff_ffff,
        };
        // XMM0 and XMM1.
        const RETURNED: UpperLanes = 0xff;
        let mut seen: HashSet<(u64, UpperLanes)> = HashSet::new();
        let upper = if lane_bits == 32 { 0b1110 } else { 0b1100 };
        let mut work: Vec<(u64, UpperLanes, Recent)> = vec![(next, upper, Recent::default())];
        let mut steps = 0usize;
        while let Some((mut address, mut tracked, mut recent)) = work.pop() {
            while tracked != 0 && seen.insert((address, tracked)) {
                steps += 1;
                if steps > MAX_STEPS {
                    return true;
                }
                let Some(bytes) = self.code_at(address) else {
                    return true;
                };
                let window = &bytes[..bytes.len().min(16)];
                let mut decoder = Decoder::with_ip(64, window, address, DecoderOptions::NONE);
                let instruction = decoder.decode();
                if instruction.code() == Code::INVALID {
                    return true;
                }
                match vector_step(factory, &instruction, tracked) {
                    Some(after) => tracked = after,
                    None => return true,
                }
                recent.push(instruction);
                match instruction.flow_control() {
                    FlowControl::Next => address = instruction.next_ip(),
                    FlowControl::ConditionalBranch => {
                        let Some(target) = near_target(&instruction) else {
                            return true;
                        };
                        work.push((target, tracked, Recent::default()));
                        address = instruction.next_ip();
                    }
                    FlowControl::UnconditionalBranch => match near_target(&instruction) {
                        Some(target) => address = target,
                        None => return true,
                    },
                    // Microsoft x64 and System V let a callee overwrite
                    // XMM0 to XMM5.
                    FlowControl::Call | FlowControl::IndirectCall => {
                        if handed && tracked & passed != 0 {
                            return true;
                        }
                        tracked &= !0xff_ffff;
                        address = instruction.next_ip();
                    }
                    FlowControl::Return if handed && tracked & RETURNED != 0 => return true,
                    // A return hands the value on; a trap ends the path.
                    FlowControl::Return | FlowControl::Exception | FlowControl::Interrupt => {
                        break;
                    }
                    FlowControl::IndirectBranch if tail_jump(window) => {
                        if handed && tracked & passed != 0 {
                            return true;
                        }
                        break;
                    }
                    FlowControl::IndirectBranch => {
                        let Some(targets) = self.table_targets(&recent, factory) else {
                            return true;
                        };
                        work.extend(
                            targets
                                .into_iter()
                                .map(|target| (target, tracked, Recent::default())),
                        );
                        break;
                    }
                    _ => return true,
                }
            }
        }
        false
    }

    /// The addresses the last instruction of `recent` may jump to, where it
    /// is the end of a `switch` as MSVC compiles one:
    ///
    /// ```text
    /// cmp eax, 8 ; ja other ; cdqe
    /// mov ecx, [rsi + rax*4 + table] ; add rcx, rsi ; jmp rcx
    /// ```
    ///
    /// with the image base in RSI. The compare bounds the table; `None`
    /// where anything else could reach the jump, or an entry leads out of
    /// the function.
    fn table_targets(
        &self,
        recent: &Recent,
        factory: &mut InstructionInfoFactory,
    ) -> Option<Vec<u64>> {
        let image_base = self.image_base?;
        let mut path = recent.newest_first();
        let jump = path.next()?;
        let target = general_register(jump, 0)?;
        let mut writes = |instruction: &Instruction, register: Register| {
            factory
                .info(instruction)
                .used_registers()
                .iter()
                .any(|used| {
                    used.register().full_register() == register
                        && !matches!(
                            used.access(),
                            OpAccess::Read | OpAccess::CondRead | OpAccess::None
                        )
                })
        };
        // add rcx, rsi
        let add = path.find(|instruction| writes(instruction, target))?;
        let base = general_register(add, 1)?;
        if add.code() != Code::Add_r64_rm64 && add.code() != Code::Add_rm64_r64 {
            return None;
        }
        // mov ecx, [rsi + rax*4 + table]
        let load =
            path.find(|instruction| writes(instruction, target) || writes(instruction, base))?;
        if load.code() != Code::Mov_r32_rm32
            || load.op1_kind() != OpKind::Memory
            || load.op0_register().full_register() != target
            || load.memory_base() != base
            || load.memory_index_scale() != 4
            || base == target
        {
            return None;
        }
        let index = load.memory_index();
        // cmp eax, 8 ; ja other: the path went on past the branch.
        let mut above = None;
        let mut after = load.ip();
        let compare = loop {
            let instruction = path.next()?;
            if instruction.next_ip() != after {
                return None;
            }
            after = instruction.ip();
            match instruction.mnemonic() {
                Mnemonic::Cmp if above.is_some() => break instruction,
                Mnemonic::Ja if above.is_none() => above = Some(()),
                Mnemonic::Cdqe if index == Register::RAX => {}
                Mnemonic::Movsxd
                    if general_register(instruction, 0) == Some(index)
                        && general_register(instruction, 1) == Some(index) => {}
                _ if above.is_some() || writes(instruction, index) => return None,
                _ => {}
            }
        };
        if general_register(compare, 0) != Some(index)
            || !matches!(
                compare.op1_kind(),
                OpKind::Immediate8 | OpKind::Immediate32 | OpKind::Immediate8to32
            )
            || compare.op0_register().size() != 4
        {
            return None;
        }
        let last = compare.immediate(1);
        if last >= MAX_SWITCH_CASES {
            return None;
        }
        let table = image_base.wrapping_add(load.memory_displacement64());
        let bytes = self
            .code_at(table)?
            .get(..4 * (usize::try_from(last).ok()? + 1))?;
        let owner = self.owner(jump.ip());
        let mut targets = Vec::new();
        for &entry in bytes.as_chunks::<4>().0 {
            let entry = u32::from_le_bytes(entry);
            let to = image_base.wrapping_add(u64::from(entry));
            if self.code_at(to).is_none() || self.owner(to) != owner {
                return None;
            }
            if !targets.contains(&to) {
                targets.push(to);
            }
        }
        Some(targets)
    }

    /// The bytes from `address` to the end of its executable segment.
    fn code_at(&self, address: u64) -> Option<&[u8]> {
        let at = self.code.partition_point(|(start, _)| *start <= address);
        let (start, bytes) = self.code.get(at.checked_sub(1)?)?;
        bytes.get(usize::try_from(address - start).ok()?..)
    }

    /// What the code after a call that returns to `next` does with the
    /// result registers (see the module documentation): `None` when it may
    /// read one, the walk's outcome otherwise. Whatever the walk cannot
    /// follow is a read.
    pub fn after_call(&self, next: u64) -> Option<Outcome> {
        let mut factory = InstructionInfoFactory::new();
        let mut callees = Callees::default();
        self.walk(next, LIVE_ALL, Mode::Caller, 0, &mut factory, &mut callees)
    }

    /// Follow every path from `start` with `live` result registers.
    ///
    /// In `Mode::Caller` a return with RAX live hands the result on: a
    /// read. In `Mode::Callee` (the body of a function the walk calls, with
    /// RAX alone live) a return with RAX live means the callee may leave
    /// RAX as it found it (`keeps`): compilers do call helpers that keep
    /// every register (`__security_check_cookie`) between a call and the
    /// return that hands its result on.
    fn walk(
        &self,
        start: u64,
        live: u8,
        mode: Mode,
        depth: usize,
        factory: &mut InstructionInfoFactory,
        callees: &mut Callees,
    ) -> Option<Outcome> {
        let mut outcome = Outcome::default();
        let mut seen: HashSet<(u64, u8, Beside)> = HashSet::new();
        let beside = Beside {
            above: 0,
            low: 0,
            no_al: live & NO_AL != 0,
        };
        // An instruction met again with another `Beside` is not one more.
        let mut counted: HashSet<(u64, u8)> = HashSet::new();
        let mut work: Vec<(u64, u8, Beside)> = vec![(start, live & !NO_AL, beside)];
        let mut steps = 0usize;
        while let Some((mut address, mut live, mut beside)) = work.pop() {
            // The flags are those of `test al, al`.
            let mut tested = false;
            loop {
                beside.keep_for(live);
                if live == 0 || !seen.insert((address, live, beside)) {
                    break;
                }
                steps += usize::from(counted.insert((address, live)));
                if steps > MAX_STEPS {
                    // A callee too long to follow may keep RAX.
                    return match mode {
                        Mode::Caller | Mode::Readers | Mode::AllReads => None,
                        Mode::Callee => {
                            outcome.keeps = true;
                            Some(outcome)
                        }
                        Mode::Argument => Some(outcome),
                    };
                }
                let bytes = self.code_at(address)?;
                let window = &bytes[..bytes.len().min(16)];
                let mut decoder = Decoder::with_ip(64, window, address, DecoderOptions::NONE);
                let instruction = decoder.decode();
                if instruction.code() == Code::INVALID {
                    return None;
                }
                live = match step(factory, &instruction, live, beside) {
                    Some(live) => live,
                    None if matches!(mode, Mode::Readers | Mode::Argument) => {
                        let read = read_bits(factory, &instruction, live, beside);
                        outcome.read |= read;
                        if read & XMM0 != 0 {
                            outcome.width.join(self.width_read(&instruction));
                        }
                        break;
                    }
                    None if mode == Mode::AllReads => {
                        let read = read_bits(factory, &instruction, live, beside);
                        outcome.read |= read;
                        if read & XMM0 != 0 {
                            outcome.width.join(self.width_read(&instruction));
                        }
                        match step(factory, &instruction, live & !read, beside) {
                            Some(live) => live,
                            None => break,
                        }
                    }
                    None => return None,
                };
                let no_al = beside.no_al;
                let zero = tested && no_al;
                tested = tests_al(&instruction)
                    || tested && instruction.rflags_modified() & RflagsBits::ZF == 0;
                live = beside.after(factory, &instruction, live);
                match instruction.flow_control() {
                    FlowControl::Next => address = instruction.next_ip(),
                    // A function that takes `...` stores XMM0 to XMM7 where
                    // AL, the number of them in use, is not 0.
                    FlowControl::ConditionalBranch
                        if zero && instruction.mnemonic() == Mnemonic::Je =>
                    {
                        address = near_target(&instruction)?;
                    }
                    FlowControl::ConditionalBranch => {
                        work.push((near_target(&instruction)?, live, beside));
                        address = instruction.next_ip();
                    }
                    FlowControl::UnconditionalBranch => address = near_target(&instruction)?,
                    // A trap ends the path; ud2 and int3 have no
                    // continuation.
                    FlowControl::Exception => break,
                    FlowControl::Interrupt
                        if instruction.mnemonic() == Mnemonic::Int3 || fails_fast(&instruction) =>
                    {
                        break;
                    }
                    FlowControl::Call | FlowControl::IndirectCall => {
                        // The convention lets every callee overwrite the
                        // result registers. A direct call of the image's
                        // own code is followed: it may keep RAX.
                        let target = near_target(&instruction)
                            .filter(|target| self.code_at(*target).is_some());
                        if live & XMM0 != 0
                            && let Some(target) = target
                            && let Some(width) =
                                self.takes_xmm0(target, no_al, depth, factory, callees)
                        {
                            outcome.width.join(width);
                            if mode == Mode::Argument {
                                outcome.read |= XMM0;
                                break;
                            }
                            outcome.passed = true;
                        }
                        let keeps = live & RAX != 0
                            && match target {
                                Some(target) if depth < MAX_CALL_DEPTH => {
                                    let known = callees.keep.get(&target).copied();
                                    let found = match known {
                                        Some(found) => found,
                                        None => {
                                            let found = self
                                                .walk(
                                                    target,
                                                    RAX,
                                                    Mode::Callee,
                                                    depth + 1,
                                                    factory,
                                                    callees,
                                                )
                                                .map(|inner| inner.keeps);
                                            callees.keep.insert(target, found);
                                            found
                                        }
                                    };
                                    found?
                                }
                                // Too deep to follow: it may keep RAX.
                                Some(_) => true,
                                None => false,
                            };
                        live = if keeps { RAX } else { 0 };
                        address = instruction.next_ip();
                    }
                    FlowControl::Return => {
                        match mode {
                            Mode::Caller | Mode::Readers | Mode::AllReads => {
                                // The caller hands the result on: whether
                                // that is a use is decided at its callers.
                                if live & RAX != 0 {
                                    outcome.returns.push(address);
                                }
                                if live & (XMM0 | ST0) != 0 {
                                    outcome.float_handed_on = true;
                                }
                            }
                            Mode::Callee => outcome.keeps |= live & RAX != 0,
                            Mode::Argument => {}
                        }
                        break;
                    }
                    // A callee's jump through an import slot is a call of
                    // the import, under the convention; any other indirect
                    // jump (a switch) may keep RAX.
                    FlowControl::IndirectBranch if mode == Mode::Callee => {
                        if !(instruction.op0_kind() == OpKind::Memory
                            && instruction.memory_base() == Register::RIP)
                        {
                            outcome.keeps = true;
                        }
                        break;
                    }
                    FlowControl::IndirectBranch
                    | FlowControl::Interrupt
                    | FlowControl::XbeginXabortXend => return None,
                }
            }
        }
        Some(outcome)
    }

    /// Whether the function at `target` is shown to read XMM0 as its caller
    /// left it: a floating-point argument. `no_al`: the call has AL at 0.
    /// The answer is how wide it reads the number. Code that cannot be
    /// followed shows nothing.
    fn takes_xmm0(
        &self,
        target: u64,
        no_al: bool,
        depth: usize,
        factory: &mut InstructionInfoFactory,
        callees: &mut Callees,
    ) -> Option<Width> {
        if depth >= MAX_CALL_DEPTH {
            return None;
        }
        if let Some(&known) = callees.takes.get(&(target, no_al)) {
            return known;
        }
        // A cycle of calls shows no read.
        callees.takes.insert((target, no_al), None);
        let live = if no_al { XMM0 | NO_AL } else { XMM0 };
        let found = self
            .walk(target, live, Mode::Argument, depth + 1, factory, callees)
            .filter(|inner| inner.read & XMM0 != 0)
            .map(|inner| inner.width);
        callees.takes.insert((target, no_al), found);
        found
    }

    /// How wide `instruction`, which reads XMM0, takes the number there to
    /// be; where it copies the register, how wide the code after it takes
    /// the copy to be, up to the next jump.
    fn width_read(&self, instruction: &Instruction) -> Width {
        let width = scalar_read(instruction, Register::XMM0);
        let copy = instruction.op0_register();
        if !width.unknown()
            || !matches!(
                instruction.mnemonic(),
                Mnemonic::Movaps | Mnemonic::Movapd | Mnemonic::Movdqa
            )
            || !copy.is_xmm()
        {
            return width;
        }
        let mut address = instruction.next_ip();
        let mut factory = InstructionInfoFactory::new();
        for _ in 0..MAX_COPY_STEPS {
            let Some(next) = self
                .code_at(address)
                .map(|bytes| Decoder::with_ip(64, bytes, address, DecoderOptions::NONE).decode())
            else {
                break;
            };
            if next.code() == Code::INVALID
                || !matches!(
                    next.flow_control(),
                    FlowControl::Next | FlowControl::Call | FlowControl::IndirectCall
                )
            {
                break;
            }
            let width = scalar_read(&next, copy);
            if !width.unknown() {
                return width;
            }
            let touched = (factory.info(&next).used_registers().iter())
                .any(|used| used.register().full_register() == copy.full_register());
            if touched {
                break;
            }
            address = next.next_ip();
        }
        Width::default()
    }
}

/// What the walk found of the functions the code calls.
#[derive(Debug, Default)]
struct Callees {
    /// Whether the function may leave RAX as it found it.
    keep: HashMap<u64, Option<bool>>,
    /// Whether the function reads XMM0 as an argument, by whether the call
    /// has AL at 0 ([`CallerIndex::takes_xmm0`]).
    takes: HashMap<(u64, bool), Option<Width>>,
}

/// What the walk follows beside the result registers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
struct Beside {
    /// How many values the code pushed on the x87 stack after the call: the
    /// ST0 of the function called is that far down.
    above: u8,
    /// AL is 0.
    no_al: bool,
    /// How many of the low bits of RAX the code has written since: 0, 8 (AL)
    /// or 16 (AX).
    low: u8,
}

impl Beside {
    /// Forget what says nothing of the registers in `live`.
    fn keep_for(&mut self, live: u8) {
        if live & ST0 == 0 {
            self.above = 0;
        }
        if live & (XMM0 | XMM1) == 0 {
            self.no_al = false;
        }
        if live & RAX == 0 {
            self.low = 0;
        }
    }

    /// The result register of `live` that a read of `register` reads, as
    /// its bit; 0 for a part of RAX the code wrote itself and for another
    /// place of the x87 stack.
    fn result_bit(self, register: Register) -> u8 {
        if register.is_st() {
            let depth = register as u32 - Register::ST0 as u32;
            return if depth == u32::from(self.above) {
                ST0
            } else {
                0
            };
        }
        let own = match register {
            Register::AL => self.low >= 8,
            Register::AX | Register::AH => self.low >= 16,
            _ => false,
        };
        if own { 0 } else { result_bit(register) }
    }

    /// The state after `instruction`, and the registers of `live` it leaves:
    /// a pop below the function's own ST0 takes that off the stack.
    fn after(
        &mut self,
        factory: &mut InstructionInfoFactory,
        instruction: &Instruction,
        live: u8,
    ) -> u8 {
        if zeroing_idiom(instruction) == Some(Register::RAX)
            && instruction.op0_register() != Register::AH
        {
            self.no_al = true;
        } else if self.no_al {
            self.no_al = !matches!(
                instruction.flow_control(),
                FlowControl::Call | FlowControl::IndirectCall
            ) && !factory
                .info(instruction)
                .used_registers()
                .iter()
                .any(|used| {
                    used.register().full_register() == Register::RAX
                        && !matches!(used.access(), OpAccess::Read | OpAccess::CondRead)
                });
        }
        for used in factory.info(instruction).used_registers() {
            if used.access() == OpAccess::Write {
                self.low = match used.register() {
                    Register::AL => self.low.max(8),
                    Register::AX => 16,
                    _ => self.low,
                };
            }
        }
        if live & ST0 == 0 {
            return live;
        }
        // A push has the increment -1.
        let above = i32::from(self.above) - instruction.fpu_stack_increment_info().increment();
        match u8::try_from(above) {
            Ok(above) => {
                self.above = above.min(8);
                live
            }
            Err(_) => {
                self.above = 0;
                live & !ST0
            }
        }
    }
}

/// How wide `instruction` reads the number in the low lane of `register`,
/// where it is an instruction for one number. `movq` and `movlps` move 64
/// bits that may be two `float`s, and are none.
fn scalar_read(instruction: &Instruction, register: Register) -> Width {
    let reads = (0..instruction.op_count()).any(|operand| {
        instruction.op_kind(operand) == OpKind::Register
            && instruction.op_register(operand) == register
            && (operand != 0 || !writes_only_first(instruction.mnemonic()))
    });
    let mut width = Width::default();
    if !reads {
        return width;
    }
    match instruction.mnemonic() {
        Mnemonic::Movss
        | Mnemonic::Addss
        | Mnemonic::Subss
        | Mnemonic::Mulss
        | Mnemonic::Divss
        | Mnemonic::Minss
        | Mnemonic::Maxss
        | Mnemonic::Sqrtss
        | Mnemonic::Ucomiss
        | Mnemonic::Comiss
        | Mnemonic::Cmpss
        | Mnemonic::Cvtss2sd
        | Mnemonic::Cvtss2si
        | Mnemonic::Cvttss2si
        | Mnemonic::Movd => width.float = true,
        Mnemonic::Movsd
        | Mnemonic::Addsd
        | Mnemonic::Subsd
        | Mnemonic::Mulsd
        | Mnemonic::Divsd
        | Mnemonic::Minsd
        | Mnemonic::Maxsd
        | Mnemonic::Sqrtsd
        | Mnemonic::Ucomisd
        | Mnemonic::Comisd
        | Mnemonic::Cmpsd
        | Mnemonic::Cvtsd2ss
        | Mnemonic::Cvtsd2si
        | Mnemonic::Cvttsd2si => width.double = true,
        _ => {}
    }
    width
}

/// Whether an instruction for one number writes its first operand without
/// reading a number there.
fn writes_only_first(mnemonic: Mnemonic) -> bool {
    matches!(
        mnemonic,
        Mnemonic::Sqrtss
            | Mnemonic::Sqrtsd
            | Mnemonic::Cvtss2sd
            | Mnemonic::Cvtsd2ss
            | Mnemonic::Movss
            | Mnemonic::Movsd
            | Mnemonic::Movd
    )
}

/// `int 0x29`, `__fastfail`: the process ends, for the reason in ECX.
fn fails_fast(instruction: &Instruction) -> bool {
    instruction.mnemonic() == Mnemonic::Int && instruction.immediate8() == 0x29
}

/// `test al, al`.
fn tests_al(instruction: &Instruction) -> bool {
    instruction.mnemonic() == Mnemonic::Test
        && instruction.op_count() == 2
        && (0..2).all(|operand| {
            instruction.op_kind(operand) == OpKind::Register
                && instruction.op_register(operand) == Register::AL
        })
}

/// How many instructions after `movaps xmm1, xmm0` a read of the copy is
/// looked for.
const MAX_COPY_STEPS: usize = 32;

/// How deep the walk follows direct calls of the image's own code.
const MAX_CALL_DEPTH: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// The code after a call of the function.
    Caller,
    /// As `Caller`, but a read ends its path and is recorded
    /// (`Outcome::read`) instead of ending the walk.
    Readers,
    /// As `Readers`, but the path goes on after a read with the registers
    /// not yet read, so that every result register some path reads is
    /// recorded.
    AllReads,
    /// The body of a function that code calls.
    Callee,
    /// As `Callee`, with the argument register XMM0 alone live: whether the
    /// body reads it (`Outcome::read`).
    Argument,
}

/// What a walk found, when it found no read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    /// A path of a callee's body returns with RAX as it found it.
    pub keeps: bool,
    /// A path of a caller returns, with RAX overwritten, while XMM0 or ST0
    /// may still hold what the function left there: a caller returning a
    /// floating-point value would hand the function's on.
    pub float_handed_on: bool,
    /// A path of a caller comes to a direct call with XMM0 as the function
    /// left it, and the function called there reads it as an argument.
    pub passed: bool,
    /// The returns of a caller reached with RAX as the function left it:
    /// the caller hands the result on.
    pub returns: Vec<u64>,
    /// In `Mode::Readers`: the result registers some path read first.
    pub read: u8,
    /// How wide the reads of XMM0 take the number in it to be.
    width: Width,
}

/// The number of XMM register `register`.
fn xmm_index(register: Register) -> Option<usize> {
    register
        .is_xmm()
        .then(|| register.number())
        .filter(|&at| at < 16)
}

/// What an XMM register holds ([`CallerIndex::held_before`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Held {
    /// What the function received, or nothing.
    #[default]
    Unknown,
    /// A `float` it loaded or computed.
    Single,
    /// The 8 bytes MOVSD loaded.
    Loaded,
    /// A `double` it computed, or received and read as one.
    Double,
    /// Something else.
    Other,
}

/// The rows of a sorted `(target, site)` list whose target is `entry`.
fn targeted(rows: &[(u64, u64)], entry: u64) -> &[(u64, u64)] {
    let from = rows.partition_point(|&(target, _)| target < entry);
    let to = rows.partition_point(|&(target, _)| target <= entry);
    &rows[from..to]
}

fn near_target(instruction: &Instruction) -> Option<u64> {
    matches!(
        instruction.op0_kind(),
        OpKind::NearBranch16 | OpKind::NearBranch32 | OpKind::NearBranch64
    )
    .then(|| instruction.near_branch_target())
}

/// The registers a result may be returned in, as bits of the walk's live
/// set: RAX, RDX (the high half of a 128-bit result), XMM0 and XMM1 (a
/// floating-point or vector result), and ST0 (a `long double`).
const RAX: u8 = 1;
const RDX: u8 = 2;
const XMM0: u8 = 4;
const XMM1: u8 = 8;
const ST0: u8 = 16;
const LIVE_ALL: u8 = RAX | RDX | XMM0 | XMM1 | ST0;
/// Not a register: with it the walk starts with AL at 0 ([`Beside::no_al`]).
const NO_AL: u8 = 32;

/// The bit of a register the walk follows.
fn result_bit(register: Register) -> u8 {
    match register.full_register() {
        Register::RAX => RAX,
        Register::RDX => RDX,
        Register::ZMM0 => XMM0,
        Register::ZMM1 => XMM1,
        _ => 0,
    }
}

/// The bit a write of `register` clears: a write of the whole register, or
/// of its low 32 bits (which zero the rest), or of a whole vector register.
fn overwritten_bit(register: Register) -> u8 {
    match register {
        Register::RAX | Register::EAX => RAX,
        Register::RDX | Register::EDX => RDX,
        Register::XMM0 | Register::YMM0 | Register::ZMM0 => XMM0,
        Register::XMM1 | Register::YMM1 | Register::ZMM1 => XMM1,
        _ => 0,
    }
}

/// The register an instruction names as its operand and fills with a value
/// that does not depend on what it held: all bits set (`pcmpeqd xmm0, xmm0`,
/// `or eax, -1`), or 0 (`and eax, 0`).
fn same_whatever_it_held(instruction: &Instruction) -> Option<Register> {
    let register = |operand: u32| {
        (instruction.op_kind(operand) == OpKind::Register).then(|| instruction.op_register(operand))
    };
    let filled = register(0)?;
    if instruction.op_count() != 2 {
        return None;
    }
    let immediate = || {
        matches!(
            instruction.op1_kind(),
            OpKind::Immediate8
                | OpKind::Immediate8to32
                | OpKind::Immediate8to64
                | OpKind::Immediate32
                | OpKind::Immediate32to64
        )
        .then(|| instruction.immediate(1))
    };
    let ones = match filled.size() {
        4 => u64::from(u32::MAX),
        8 => u64::MAX,
        16 => 0,
        _ => return None,
    };
    let fills = match instruction.mnemonic() {
        Mnemonic::Pcmpeqb | Mnemonic::Pcmpeqw | Mnemonic::Pcmpeqd | Mnemonic::Pcmpeqq => {
            register(1) == Some(filled)
        }
        Mnemonic::Or => immediate().is_some_and(|value| value & ones == ones),
        Mnemonic::And => immediate() == Some(0),
        _ => false,
    };
    fills.then_some(filled)
}

/// The result registers still live after one instruction; `None` when it
/// reads one of them, or may.
fn step(
    factory: &mut InstructionInfoFactory,
    instruction: &Instruction,
    live: u8,
    beside: Beside,
) -> Option<u8> {
    let mnemonic = instruction.mnemonic();
    // A `nop` with a memory operand accesses nothing.
    if matches!(mnemonic, Mnemonic::Nop) || fails_fast(instruction) {
        return Some(live);
    }
    // The system call number is in RAX; whatever `syscall` reads, it is a
    // use.
    if matches!(
        mnemonic,
        Mnemonic::Syscall | Mnemonic::Sysenter | Mnemonic::Int | Mnemonic::Into
    ) {
        return None;
    }
    // The low 128 bits stay as they are.
    if mnemonic == Mnemonic::Vzeroupper {
        return Some(live);
    }
    if let Some(register) = same_whatever_it_held(instruction) {
        return Some(live & !overwritten_bit(register));
    }
    let info = factory.info(instruction);
    let mut after = live;
    for used in info.used_registers() {
        if beside.result_bit(used.register()) & live == 0 {
            continue;
        }
        match used.access() {
            OpAccess::Read | OpAccess::CondRead | OpAccess::ReadWrite | OpAccess::ReadCondWrite => {
                return None;
            }
            OpAccess::Write => after &= !overwritten_bit(used.register()),
            _ => {}
        }
    }
    Some(after)
}

/// The result registers of `live` that `instruction` reads (or may), for
/// one [`step`] found reading: a system call reads them all.
fn read_bits(
    factory: &mut InstructionInfoFactory,
    instruction: &Instruction,
    live: u8,
    beside: Beside,
) -> u8 {
    if matches!(
        instruction.mnemonic(),
        Mnemonic::Syscall | Mnemonic::Sysenter | Mnemonic::Int | Mnemonic::Into
    ) {
        return live;
    }
    let mut read = 0;
    for used in factory.info(instruction).used_registers() {
        if matches!(
            used.access(),
            OpAccess::Read | OpAccess::CondRead | OpAccess::ReadWrite | OpAccess::ReadCondWrite
        ) {
            read |= beside.result_bit(used.register()) & live;
        }
    }
    read
}

/// The XMM register a register operand names, if any.
fn xmm_number(register: Register) -> Option<u32> {
    let full = register.full_register();
    (full >= Register::ZMM0 && full <= Register::ZMM15).then(|| full as u32 - Register::ZMM0 as u32)
}

/// The last instructions of a path that no branch joined, the newest of
/// them last.
#[derive(Clone, Copy, Default)]
struct Recent {
    instructions: [Instruction; 10],
    count: usize,
}

impl Recent {
    fn push(&mut self, instruction: Instruction) {
        self.instructions[self.count % self.instructions.len()] = instruction;
        self.count += 1;
    }

    fn newest_first(&self) -> impl Iterator<Item = &Instruction> {
        let held = self.count.min(self.instructions.len());
        (1..=held).map(|back| &self.instructions[(self.count - back) % self.instructions.len()])
    }
}

/// The 64-bit register an operand of `instruction` is, or is a part of.
fn general_register(instruction: &Instruction, operand: u32) -> Option<Register> {
    (instruction.op_count() > operand && instruction.op_kind(operand) == OpKind::Register)
        .then(|| instruction.op_register(operand))
        .filter(|register| register.is_gpr32() || register.is_gpr64())
        .map(Register::full_register)
}

/// Whether the indirect jump of these `bytes` is a call in tail position:
/// MSVC gives such a jump a REX.W prefix it has no other use for (the
/// unwinder tells by it that the frame is gone), and the jump of a `switch`
/// none. No other form says so: g++ compiles a computed `goto` to
/// `jmp [rbx + 8]` where the label is a member, and to `jmp [rip + st]`
/// where it is in a variable.
fn tail_jump(bytes: &[u8]) -> bool {
    matches!(bytes, [0x48..=0x4f, 0xff, ..])
}

/// Which 32-bit lanes of XMM0 to XMM15 come from the upper lanes of a
/// tracked vector: four bits a register, the low lane first.
type UpperLanes = u64;

fn lanes_of(state: UpperLanes, register: u32) -> u8 {
    (state >> (4 * register) & 0xf) as u8
}

fn with_lanes(state: UpperLanes, register: u32, lanes: u8) -> UpperLanes {
    state & !(0xf << (4 * register)) | UpperLanes::from(lanes & 0xf) << (4 * register)
}

/// The lanes `picks` selects, one of the four of `from` for each lane.
fn picked(from: u8, picks: [u8; 4]) -> u8 {
    (0..4).fold(0, |out, lane| out | (from >> picks[lane] & 1) << lane)
}

/// Where the upper lanes of a tracked vector are after one legacy SSE
/// instruction; `None` when it reads one other than to move it or compute
/// a lane of a register from it. An instruction that computes lane by lane
/// (a sign mask is applied with XORPS to a scalar too), or that spreads the
/// low lane, leaves the vector's upper lanes where a later instruction must
/// still read them to say anything. A store of such a lane, a scalar
/// operation on one, and any instruction not listed reads it.
fn vector_step(
    factory: &mut InstructionInfoFactory,
    instruction: &Instruction,
    state: UpperLanes,
) -> Option<UpperLanes> {
    use Mnemonic as M;
    let mnemonic = instruction.mnemonic();
    if matches!(mnemonic, M::Nop) {
        return Some(state);
    }
    let register = |operand: u32| {
        (instruction.op_count() > operand && instruction.op_kind(operand) == OpKind::Register)
            .then(|| xmm_number(instruction.op_register(operand)))
            .flatten()
    };
    let lanes = |operand: u32| register(operand).map_or(0, |number| lanes_of(state, number));
    // The low lanes a scalar operation reads of its source and of its
    // destination, and those it writes; the rest of the destination stays.
    let scalar: Option<(u8, u8, u8)> = match mnemonic {
        M::Addss | M::Subss | M::Mulss | M::Divss | M::Minss | M::Maxss | M::Cmpss => {
            Some((1, 1, 1))
        }
        M::Comiss | M::Ucomiss => Some((1, 1, 0)),
        M::Sqrtss | M::Rcpss | M::Rsqrtss => Some((1, 0, 1)),
        M::Cvtss2sd => Some((1, 0, 3)),
        M::Cvtss2si | M::Cvttss2si => Some((1, 0, 0)),
        M::Addsd | M::Subsd | M::Mulsd | M::Divsd | M::Minsd | M::Maxsd | M::Cmpsd => {
            Some((3, 3, 3))
        }
        M::Comisd | M::Ucomisd => Some((3, 3, 0)),
        M::Sqrtsd => Some((3, 0, 3)),
        M::Cvtsd2ss => Some((3, 0, 1)),
        M::Cvtsd2si | M::Cvttsd2si => Some((3, 0, 0)),
        M::Cvtsi2ss => Some((0, 0, 1)),
        M::Cvtsi2sd => Some((0, 0, 3)),
        _ => None,
    };
    if let Some((source, destination, written)) = scalar {
        if lanes(1) & source != 0 || lanes(0) & destination != 0 {
            return None;
        }
        return Some(match register(0) {
            Some(number) => with_lanes(state, number, lanes(0) & !written),
            None => state,
        });
    }
    if let Some(target) = register(0) {
        let (old, new) = (lanes(0), lanes(1));
        let same = register(1) == Some(target);
        let imm = || instruction.immediate8();
        let pick = |from: u8, lane: u8| from >> lane & 1;
        let pairs = |lanes: u8| (u8::from(lanes & 3 != 0) * 3) | (u8::from(lanes & 0xc != 0) * 0xc);
        let after = match mnemonic {
            M::Movaps | M::Movups | M::Movapd | M::Movupd | M::Movdqa | M::Movdqu => Some(new),
            // From memory the rest of the register is cleared.
            M::Movss if register(1).is_some() => Some(old & !1 | new & 1),
            M::Movsd if register(1).is_some() => Some(old & !3 | new & 3),
            M::Movss | M::Movsd | M::Movd => Some(0),
            M::Movq => Some(new & 3),
            // A register combined with itself this way is zero.
            M::Xorps | M::Xorpd | M::Pxor if same => Some(0),
            M::Addps
            | M::Subps
            | M::Mulps
            | M::Divps
            | M::Minps
            | M::Maxps
            | M::Andps
            | M::Andnps
            | M::Orps
            | M::Xorps
            | M::Andpd
            | M::Andnpd
            | M::Orpd
            | M::Xorpd
            | M::Pand
            | M::Pandn
            | M::Por
            | M::Pxor => Some(old | new),
            M::Sqrtps => Some(new),
            M::Addpd | M::Subpd | M::Mulpd | M::Divpd | M::Minpd | M::Maxpd => {
                Some(pairs(old | new))
            }
            M::Shufps => {
                let imm = imm();
                Some(
                    pick(old, imm & 3)
                        | pick(old, imm >> 2 & 3) << 1
                        | pick(new, imm >> 4 & 3) << 2
                        | pick(new, imm >> 6) << 3,
                )
            }
            M::Pshufd => {
                let imm = imm();
                Some(picked(new, [imm & 3, imm >> 2 & 3, imm >> 4 & 3, imm >> 6]))
            }
            M::Unpcklps => {
                Some(pick(old, 0) | pick(new, 0) << 1 | pick(old, 1) << 2 | pick(new, 1) << 3)
            }
            M::Unpcklpd => Some(old & 3 | (new & 3) << 2),
            M::Movlhps => Some(old & 3 | (new & 3) << 2),
            M::Cvtps2pd => Some((pick(new, 0) * 3) | (pick(new, 1) * 0xc)),
            M::Cvtpd2ps => {
                let new = pairs(new);
                Some(pick(new, 0) | pick(new, 2) << 1)
            }
            _ => None,
        };
        if let Some(after) = after {
            return Some(with_lanes(state, target, after));
        }
    }
    // A scalar moved out reads its own lanes.
    let stored = match mnemonic {
        M::Movss | M::Movd => 1,
        M::Movsd | M::Movq | M::Movlps | M::Movlpd => 3,
        _ => 0xf,
    };
    let mut after = state;
    for used in factory.info(instruction).used_registers() {
        let Some(number) = xmm_number(used.register()) else {
            continue;
        };
        match used.access() {
            OpAccess::Write => after = with_lanes(after, number, 0),
            OpAccess::None | OpAccess::NoMemAccess => {}
            _ if lanes_of(state, number) & stored != 0 => return None,
            _ => {}
        }
    }
    Some(after)
}

/// Whether `instruction` writes RAX or XMM0 with a value a compiler makes
/// even when nothing reads it: a load from memory (a volatile or atomic
/// read whose result is dropped is a plain `mov`: `void v(volatile int *p)
/// { (void)*p; }` is `mov eax, [rdi]; ret`), a locked or exchanging access,
/// or a read of a counter, a random number, a port or the processor's
/// identity. Such a write is no evidence of a result.
pub(crate) fn kept_for_its_effect(instruction: &Instruction) -> bool {
    plain_load(instruction)
        || instruction.has_lock_prefix()
        || exchanges_or_reads_state(instruction)
}

/// A plain move from memory; arithmetic on a loaded operand is work a
/// compiler does only for a value it uses.
fn plain_load(instruction: &Instruction) -> bool {
    instruction.op_count() == 2
        && instruction.op1_kind() == OpKind::Memory
        && matches!(
            instruction.mnemonic(),
            Mnemonic::Mov
                | Mnemonic::Movzx
                | Mnemonic::Movsx
                | Mnemonic::Movsxd
                | Mnemonic::Movbe
                | Mnemonic::Movd
                | Mnemonic::Movq
                | Mnemonic::Movss
                | Mnemonic::Movsd
                | Mnemonic::Movaps
                | Mnemonic::Movups
                | Mnemonic::Movapd
                | Mnemonic::Movupd
                | Mnemonic::Movdqa
                | Mnemonic::Movdqu
                | Mnemonic::Lddqu
        )
}

/// An exchanging access, or a read of a counter, a random number, a port
/// or the processor's identity ([`kept_for_its_effect`]).
fn exchanges_or_reads_state(instruction: &Instruction) -> bool {
    matches!(
        instruction.mnemonic(),
        Mnemonic::Xchg
            | Mnemonic::Xadd
            | Mnemonic::Cmpxchg
            | Mnemonic::Cmpxchg8b
            | Mnemonic::Cmpxchg16b
            | Mnemonic::Rdtsc
            | Mnemonic::Rdtscp
            | Mnemonic::Rdpmc
            | Mnemonic::Rdrand
            | Mnemonic::Rdseed
            | Mnemonic::Rdpid
            | Mnemonic::Cpuid
            | Mnemonic::Xgetbv
            | Mnemonic::Rdmsr
            | Mnemonic::In
            | Mnemonic::Insb
            | Mnemonic::Lodsb
            | Mnemonic::Lodsw
            | Mnemonic::Lodsd
            | Mnemonic::Lodsq
    )
}

/// The register a zeroing idiom clears (`xor edx, edx`, `sub`, `pxor`,
/// `xorps`/`xorpd` and their VEX forms of a register with itself, a move
/// or `and` of 0): compilers emit it for a constant result and as often
/// for a value nothing reads (a cleared high half at -O0, registers
/// cleared for hardening before a return).
fn zeroing_idiom(instruction: &Instruction) -> Option<Register> {
    let register = |operand: u32| {
        (instruction.op_kind(operand) == OpKind::Register).then(|| instruction.op_register(operand))
    };
    let destination = register(0)?;
    let same = |a: u32, b: u32| register(a).is_some() && register(a) == register(b);
    let cleared = match instruction.mnemonic() {
        Mnemonic::Xor
        | Mnemonic::Sub
        | Mnemonic::Pxor
        | Mnemonic::Xorps
        | Mnemonic::Xorpd
        | Mnemonic::Psubb
        | Mnemonic::Psubw
        | Mnemonic::Psubd
        | Mnemonic::Psubq => instruction.op_count() == 2 && same(0, 1),
        Mnemonic::Vpxor
        | Mnemonic::Vpxord
        | Mnemonic::Vpxorq
        | Mnemonic::Vxorps
        | Mnemonic::Vxorpd => instruction.op_count() == 3 && same(1, 2),
        Mnemonic::Mov | Mnemonic::And => {
            instruction.op_count() == 2
                && matches!(
                    instruction.op1_kind(),
                    OpKind::Immediate8
                        | OpKind::Immediate8to16
                        | OpKind::Immediate8to32
                        | OpKind::Immediate8to64
                        | OpKind::Immediate16
                        | OpKind::Immediate32
                        | OpKind::Immediate32to64
                        | OpKind::Immediate64
                )
                && instruction.immediate(1) == 0
        }
        _ => false,
    };
    cleared.then(|| destination.full_register())
}

/// The zeroing idioms ([`zeroing_idiom`]) that clear registers for
/// hardening before a return (`-fzero-call-used-regs`): the run of them
/// that ends a block in a return (pops and `leave` between them
/// included), where it clears a register that never holds a result (RCX,
/// RSI, RDI, R8 to R11). Such a run clears every register the function
/// used, so its clearing of RAX, RDX or an XMM register proves no result.
pub(crate) fn hardening_zeroes(ir: &FunctionIr) -> HashMap<u64, Register> {
    let mut found = HashMap::new();
    for block in &ir.blocks {
        let mut decoded = Vec::with_capacity(block.instructions.len());
        for insn in &block.instructions {
            let Some(bytes) = crate::ir::decode_hex(insn.bytes.as_str()) else {
                break;
            };
            let mut decoder = Decoder::with_ip(64, &bytes, insn.address, DecoderOptions::NONE);
            decoded.push(decoder.decode());
        }
        let Some(last) = decoded.last() else {
            continue;
        };
        if last.flow_control() != FlowControl::Return {
            continue;
        }
        let mut run = Vec::new();
        let mut never_result = false;
        for instruction in decoded.iter().rev().skip(1) {
            if let Some(register) = zeroing_idiom(instruction) {
                never_result |= matches!(
                    register,
                    Register::RCX
                        | Register::RSI
                        | Register::RDI
                        | Register::R8
                        | Register::R9
                        | Register::R10
                        | Register::R11
                );
                run.push((instruction.ip(), register));
            } else if !matches!(instruction.mnemonic(), Mnemonic::Pop | Mnemonic::Leave) {
                break;
            }
        }
        if never_result {
            found.extend(run);
        }
    }
    found
}

/// The clears of RAX alone before a return: a run of zeroing idioms
/// ([`zeroing_idiom`], pops and `leave` between them included) that ends a
/// block in a return, clears RAX and no register that never holds a result
/// (unlike [`hardening_zeroes`]), after a call whose XMM0 nothing wrote
/// since (or, at the start of the block, in a function that calls).
/// `call rax; xor eax, eax; ret` is `long f(void) { fp(); return 0; }`,
/// and as much `double f(void) { return fp(); }` built to clear the
/// registers it used (`-fzero-call-used-regs=used-gpr`: RAX alone here).
pub(crate) fn lone_rax_zeroes(ir: &FunctionIr) -> HashSet<u64> {
    let mut found = HashSet::new();
    let calls = ir.blocks.iter().any(|block| {
        block.instructions.iter().any(|instruction| {
            instruction.effects.iter().any(|effect| {
                matches!(
                    effect,
                    crate::ir::Effect::Call { .. } | crate::ir::Effect::AbiCall { .. }
                )
            })
        })
    });
    if !calls {
        return found;
    }
    let mut factory = InstructionInfoFactory::new();
    for block in &ir.blocks {
        let mut decoded = Vec::with_capacity(block.instructions.len());
        for insn in &block.instructions {
            let Some(bytes) = crate::ir::decode_hex(insn.bytes.as_str()) else {
                break;
            };
            let mut decoder = Decoder::with_ip(64, &bytes, insn.address, DecoderOptions::NONE);
            decoded.push(decoder.decode());
        }
        if decoded.len() != block.instructions.len()
            || decoded
                .last()
                .is_none_or(|last| last.flow_control() != FlowControl::Return)
        {
            continue;
        }
        let mut rax = None;
        let mut before = decoded.len() - 1;
        let mut never_result = false;
        while before > 0 {
            let instruction = &decoded[before - 1];
            if let Some(register) = zeroing_idiom(instruction) {
                never_result |= matches!(
                    register,
                    Register::RCX
                        | Register::RSI
                        | Register::RDI
                        | Register::R8
                        | Register::R9
                        | Register::R10
                        | Register::R11
                );
                if register == Register::RAX {
                    rax = Some(instruction.ip());
                }
            } else if !matches!(instruction.mnemonic(), Mnemonic::Pop | Mnemonic::Leave) {
                break;
            }
            before -= 1;
        }
        let Some(rax) = rax.filter(|_| !never_result) else {
            continue;
        };
        // What XMM0 holds at the run: a call's result, unless an
        // instruction after the call writes it.
        let mut live = true;
        for instruction in decoded[..before].iter().rev() {
            if matches!(
                instruction.flow_control(),
                FlowControl::Call | FlowControl::IndirectCall
            ) {
                break;
            }
            if factory
                .info(instruction)
                .used_registers()
                .iter()
                .any(|used| {
                    used.register().full_register() == Register::ZMM0
                        && !matches!(used.access(), OpAccess::Read | OpAccess::CondRead)
                })
            {
                live = false;
                break;
            }
        }
        if live {
            found.insert(rax);
        }
    }
    found
}

/// The clears of [`lone_rax_zeroes`] that prove no result: in an image
/// whose code clears call-used registers before its returns (`hardened`,
/// `CallerIndex::clears_call_used`), or in a function one of whose returns
/// clears a register that never holds a result ([`hardening_zeroes`]).
/// Elsewhere such a clear is taken as the result, which assumes the
/// function was not built to clear only RAX (`Function::zero_return_assumed`).
pub(crate) fn unproven_rax_zeroes(ir: &FunctionIr, hardened: bool) -> HashSet<u64> {
    if hardened || !hardening_zeroes(ir).is_empty() {
        lone_rax_zeroes(ir)
    } else {
        HashSet::new()
    }
}

/// [`kept_for_its_effect`] of a lifted instruction; yes where its bytes do
/// not decode.
pub(crate) fn lifted_kept_for_its_effect(insn: &crate::ir::InstructionIr) -> bool {
    let Some(bytes) = crate::ir::decode_hex(insn.bytes.as_str()) else {
        return true;
    };
    let mut decoder = Decoder::with_ip(64, &bytes, insn.address, DecoderOptions::NONE);
    let instruction = decoder.decode();
    instruction.code() == Code::INVALID || kept_for_its_effect(&instruction)
}

/// Whether a lifted instruction is a `pop`.
pub(crate) fn lifted_pop(insn: &crate::ir::InstructionIr) -> bool {
    crate::ir::decode_hex(insn.bytes.as_str()).is_some_and(|bytes| {
        Decoder::with_ip(64, &bytes, insn.address, DecoderOptions::NONE)
            .decode()
            .mnemonic()
            == Mnemonic::Pop
    })
}

/// Whether a lifted instruction is a [`plain_load`].
pub(crate) fn lifted_plain_load(insn: &crate::ir::InstructionIr) -> bool {
    crate::ir::decode_hex(insn.bytes.as_str()).is_some_and(|bytes| {
        plain_load(&Decoder::with_ip(64, &bytes, insn.address, DecoderOptions::NONE).decode())
    })
}

/// Whether some return of the function hands back a value an instruction
/// wrote to RAX (or a part of it) for that return alone: a register move,
/// constant, address computation, extension, condition or arithmetic on
/// registers whose result nothing but a return observes, such as a value
/// kept in a callee-saved register across the last call and moved to RAX
/// before the return. An optimizing compiler removes such a write from a
/// function that returns nothing, so the function returns a value whether
/// or not its callers read it. A write that also sets flags counts only in
/// a block that ends in the return with nothing reading flags after it. A
/// load into RAX (`mov`, `movzx`, `movsx`, `movsxd` from memory) whose value
/// only a return observes counts too: it is either a result or a discarded
/// `volatile` read, and a text without the result would drop the read. A
/// register pop never counts, nor a register cleared for hardening before a
/// return ([`hardening_zeroes`]). Calls and exits other than returns count as reading
/// RAX. An instruction that does not decode, or a pass that does not settle,
/// gives the conservative answer: the function may return a value.
pub(crate) fn writes_dedicated_result(ir: &FunctionIr) -> bool {
    dedicated_write(ir, Register::RAX, false)
}

/// Under System V, the two registers a result may span where a register
/// cleared for hardening before a return is the second of them
/// ([`hardening_zeroes`]): the clear proves nothing, and the same code is
/// what a result with a zero member gives (`struct { long a, b; }` with `b`
/// 0, a widened `unsigned __int128`).
pub(crate) fn hardened_second_register(ir: &FunctionIr) -> Option<&'static str> {
    let cleared = hardening_zeroes(ir);
    if cleared.values().any(|register| *register == Register::RDX) {
        Some("RAX:RDX")
    } else if cleared.values().any(|register| *register == Register::ZMM1) {
        Some("XMM0:XMM1")
    } else {
        None
    }
}

/// Under System V, the second register of a two-register result that some
/// return hands back: an instruction that names RDX (or XMM1) as its
/// destination and whose value only a return observes
/// ([`writes_dedicated_result`]'s analysis, counting any explicit write,
/// loads included). `struct { long a, b; }` is returned in RAX:RDX and
/// `struct { double x, y; }` in XMM0:XMM1; a function returning one
/// register leaves no such write. The conservative answer is the pair, so
/// the call of a failed stack check, which takes no argument, reads neither,
/// and the check writes no result.
pub(crate) fn second_result_register(ir: &FunctionIr) -> Option<&'static str> {
    let checks = stack_checks(ir);
    if dedicated_write_with(ir, Register::RDX, true, true, &checks, &HashSet::new()) {
        Some("RAX:RDX")
    } else if dedicated_write_with(ir, Register::ZMM1, true, true, &checks, &HashSet::new()) {
        Some("XMM0:XMM1")
    } else {
        None
    }
}

/// A System V result in two registers: a structure of two eightbytes (or
/// a 128-bit integer), each register holding one of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultPair {
    /// Two INTEGER eightbytes: `struct { long a, b; }`, `__int128`.
    RaxRdx,
    /// Two SSE eightbytes: `struct { double x, y; }`, `struct { float x,
    /// y, z; }`.
    Xmm0Xmm1,
    /// One of each, in either order: `struct { long a; double b; }`.
    RaxXmm0,
}

impl ResultPair {
    /// The registers' names, as the text spells them.
    pub(crate) fn registers(self) -> [&'static str; 2] {
        match self {
            Self::RaxRdx => ["rax", "rdx"],
            Self::Xmm0Xmm1 => ["xmm0", "xmm1"],
            Self::RaxXmm0 => ["rax", "xmm0"],
        }
    }

    /// The pair as the evidence names it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::RaxRdx => "RAX:RDX",
            Self::Xmm0Xmm1 => "XMM0:XMM1",
            Self::RaxXmm0 => "RAX and XMM0",
        }
    }

    /// The type the header declares (`include/zword.h`).
    pub(crate) fn type_name(self) -> &'static str {
        match self {
            Self::RaxRdx => "zw_rax_rdx",
            Self::Xmm0Xmm1 => "zw_xmm0_xmm1",
            Self::RaxXmm0 => "zw_rax_xmm0",
        }
    }

    fn full_registers(self) -> [Register; 2] {
        match self {
            Self::RaxRdx => [Register::RAX, Register::RDX],
            Self::Xmm0Xmm1 => [Register::ZMM0, Register::ZMM1],
            Self::RaxXmm0 => [Register::RAX, Register::ZMM0],
        }
    }

    /// The walk's bits of the registers (`ResultReads::registers`).
    pub(crate) fn bits(self) -> u8 {
        match self {
            Self::RaxRdx => RAX | RDX,
            Self::Xmm0Xmm1 => XMM0 | XMM1,
            Self::RaxXmm0 => RAX | XMM0,
        }
    }
}

/// How a System V function's two-register result is shown: what its code
/// writes ([`written_for_every_return`]) or what its callers read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairProof {
    pub pair: ResultPair,
    /// Both registers written for every return; otherwise some caller
    /// reads both after a call and the function writes both for a return.
    pub every_return: bool,
}

/// The two-register result of a System V function, where its code or its
/// callers prove one. `read` gives the result registers the direct
/// callers read after a call (`ResultReads::registers`), asked only for a
/// function whose code writes the pair's registers for a return.
///
/// A pair is proven where every return hands back, in both registers, a
/// value an instruction of the function wrote for the returns alone
/// ([`written_for_every_return`]): a compiler computes no value nothing
/// reads, and a function returning one register leaves the other alone.
/// Or where the code writes both registers for some return
/// ([`pair_write`]) and the callers read both after a call: a caller
/// reads a register the convention does not preserve only for a result,
/// and the function's own write is what it reads, even where the compiler
/// allocates registers across functions.
pub(crate) fn result_pair(ir: &FunctionIr, read: impl FnOnce() -> u8) -> Option<PairProof> {
    let pair = if pair_write(ir, Register::RDX) {
        ResultPair::RaxRdx
    } else if pair_write(ir, Register::ZMM1) {
        ResultPair::Xmm0Xmm1
    } else if pair_write(ir, Register::RAX) && pair_write(ir, Register::ZMM0) {
        ResultPair::RaxXmm0
    } else {
        return None;
    };
    let [first, second] = pair.full_registers();
    let every_return = written_for_every_return(ir, second)
        && (pair != ResultPair::RaxXmm0 || written_for_every_return(ir, first));
    if every_return {
        return Some(PairProof { pair, every_return });
    }
    let both = pair.bits();
    (pair_write(ir, first) && read() & both == both).then_some(PairProof { pair, every_return })
}

/// Whether at every return the register `target` holds a value an
/// instruction of the function wrote for the returns alone: on every path
/// from the entry, the last write of the register names it as its
/// destination (a register operation or a plain load, not a call, a
/// register pop, a locked or exchanging access, a read of machine state
/// or a zeroing idiom ([`zeroing_idiom`]), which compilers emit for a value
/// nothing reads as well), and nothing
/// reads that value on any path before a return (a jump out of the
/// recovered blocks and a call read it). A write that sets flags counts
/// only in a block ending in the return with no flags read after it. The
/// function must return somewhere; an instruction that does not decode
/// gives no.
pub(crate) fn written_for_every_return(ir: &FunctionIr, target: Register) -> bool {
    #[derive(Clone, Copy, Default)]
    struct Step {
        reads: bool,
        writes: bool,
        /// The write replaces the whole register.
        kills: bool,
        candidate: bool,
        writes_flags: bool,
        reads_flags: bool,
    }
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum End {
        Return,
        Exit,
        Falls,
    }
    let vector = target.is_zmm();
    let starts: HashMap<u64, usize> = ir
        .blocks
        .iter()
        .enumerate()
        .map(|(index, block)| (block.start, index))
        .collect();
    let mut factory = InstructionInfoFactory::new();
    let mut steps: Vec<Vec<Step>> = Vec::with_capacity(ir.blocks.len());
    let mut ends: Vec<End> = Vec::with_capacity(ir.blocks.len());
    for block in &ir.blocks {
        let mut list = Vec::with_capacity(block.instructions.len());
        let mut end = End::Falls;
        for insn in &block.instructions {
            let Some(bytes) = crate::ir::decode_hex(insn.bytes.as_str()) else {
                return false;
            };
            let mut decoder = Decoder::with_ip(64, &bytes, insn.address, DecoderOptions::NONE);
            let instruction = decoder.decode();
            if instruction.code() == Code::INVALID {
                return false;
            }
            let mut step = Step::default();
            for used in factory.info(&instruction).used_registers() {
                if used.register().full_register() != target {
                    continue;
                }
                let whole = vector || matches!(used.register().size(), 4 | 8);
                match used.access() {
                    OpAccess::Read | OpAccess::CondRead => step.reads = true,
                    OpAccess::Write => {
                        step.writes = true;
                        step.kills |= whole;
                    }
                    OpAccess::CondWrite => step.writes = true,
                    OpAccess::ReadWrite => {
                        step.reads = true;
                        step.writes = true;
                        step.kills |= whole;
                    }
                    OpAccess::ReadCondWrite => {
                        step.reads = true;
                        step.writes = true;
                    }
                    _ => {}
                }
            }
            step.writes_flags = instruction.rflags_modified() != 0;
            step.reads_flags = instruction.rflags_read() != 0;
            let call = matches!(
                instruction.flow_control(),
                FlowControl::Call | FlowControl::IndirectCall
            );
            match instruction.flow_control() {
                FlowControl::Next | FlowControl::ConditionalBranch => {}
                FlowControl::Return => end = End::Return,
                FlowControl::UnconditionalBranch => {
                    if !starts.contains_key(&instruction.near_branch_target()) {
                        end = End::Exit;
                    }
                }
                // A call may read the register and leaves what the callee
                // left there.
                FlowControl::Call | FlowControl::IndirectCall => {
                    step.reads = true;
                    step.writes = true;
                    step.kills = true;
                }
                _ => {
                    step.reads = true;
                    end = End::Exit;
                }
            }
            let names = instruction.op_count() > 0
                && instruction.op0_kind() == OpKind::Register
                && instruction.op0_register().full_register() == target;
            step.candidate = step.writes
                && names
                && !call
                && instruction.mnemonic() != Mnemonic::Pop
                && !instruction.has_lock_prefix()
                && !exchanges_or_reads_state(&instruction)
                && zeroing_idiom(&instruction).is_none();
            list.push(step);
            if end != End::Falls {
                break;
            }
        }
        steps.push(list);
        ends.push(end);
    }
    if !ends.contains(&End::Return) {
        return false;
    }
    let successors = |index: usize| -> Option<Vec<usize>> {
        ir.blocks[index]
            .successors
            .iter()
            .map(|successor| starts.get(successor).copied())
            .collect()
    };
    // Whether the register is read before it is wholly written, from the
    // start of each block; returns read nothing, other exits read it.
    let mut live_in = vec![false; ir.blocks.len()];
    let live_out = |index: usize, live_in: &[bool]| match ends[index] {
        End::Return => false,
        End::Exit => true,
        End::Falls => match successors(index) {
            Some(next) => next.is_empty() || next.iter().any(|&next| live_in[next]),
            None => true,
        },
    };
    let through = |list: &[Step], mut live: bool| {
        for step in list.iter().rev() {
            live = step.reads || (live && !step.kills);
        }
        live
    };
    let mut changed = true;
    let mut rounds = 0usize;
    while changed {
        changed = false;
        rounds += 1;
        if rounds > ir.blocks.len() + 2 {
            return false;
        }
        for index in (0..ir.blocks.len()).rev() {
            let live = through(&steps[index], live_out(index, &live_in));
            if live && !live_in[index] {
                live_in[index] = true;
                changed = true;
            }
        }
    }
    // A candidate counts only where nothing reads its value afterwards.
    for (index, list) in steps.iter_mut().enumerate() {
        let out = live_out(index, &live_in);
        for at in 0..list.len() {
            if !list[at].candidate {
                continue;
            }
            let after = &list[at + 1..];
            let flags_read = list[at].writes_flags
                && (ends[index] != End::Return || after.iter().any(|step| step.reads_flags));
            if flags_read || through(after, out) {
                list[at].candidate = false;
            }
        }
    }
    // Whether, at the end of each block, every path from the entry left a
    // counted write last: the greatest solution, the entry's own value
    // counting as none.
    let entry = starts.get(&ir.entry).copied();
    let mut preds: Vec<Vec<usize>> = vec![Vec::new(); ir.blocks.len()];
    for (index, end) in ends.iter().enumerate() {
        if *end != End::Falls {
            continue;
        }
        let Some(next) = successors(index) else {
            continue;
        };
        for next in next {
            preds[next].push(index);
        }
    }
    let transfer = |list: &[Step], mut held: bool| {
        for step in list {
            if step.writes {
                held = step.candidate && (step.kills || held);
            }
        }
        held
    };
    let mut held_out = vec![true; ir.blocks.len()];
    let mut changed = true;
    let mut rounds = 0usize;
    while changed {
        changed = false;
        rounds += 1;
        if rounds > 2 * ir.blocks.len() + 2 {
            return false;
        }
        for index in 0..ir.blocks.len() {
            let held_in = Some(index) != entry
                && !preds[index].is_empty()
                && preds[index].iter().all(|&pred| held_out[pred]);
            let held = transfer(&steps[index], held_in);
            if held != held_out[index] {
                held_out[index] = held;
                changed = true;
            }
        }
    }
    ends.iter()
        .enumerate()
        .all(|(index, end)| *end != End::Return || held_out[index])
}

/// The instruction of `insn`'s bytes.
fn decoded(insn: &crate::ir::InstructionIr) -> Option<Instruction> {
    let bytes = crate::ir::decode_hex(insn.bytes.as_str())?;
    Some(Decoder::with_ip(64, &bytes, insn.address, DecoderOptions::NONE).decode())
}

/// Whether some return hands back in XMM0 what `movq` loaded there last: GCC
/// loads a `double` with `movsd`, and `struct { float x, y; }` with `movq`.
pub(crate) fn returns_64_bits_loaded(ir: &FunctionIr) -> bool {
    let mut factory = InstructionInfoFactory::new();
    ir.blocks.iter().any(|block| {
        let instructions: Vec<Instruction> =
            block.instructions.iter().filter_map(decoded).collect();
        instructions
            .last()
            .is_some_and(|last| last.flow_control() == FlowControl::Return)
            && instructions
                .iter()
                .rev()
                .find(|instruction| {
                    (factory.info(instruction).used_registers().iter()).any(|used| {
                        used.register().full_register() == Register::ZMM0
                            && !matches!(used.access(), OpAccess::Read | OpAccess::CondRead)
                    })
                })
                .is_some_and(|written| {
                    written.mnemonic() == Mnemonic::Movq
                        && written.op0_register() == Register::XMM0
                        && written.op1_kind() == OpKind::Memory
                })
    })
}

/// GCC's stack protector: the checks (`sub rdx, fs:[0x28]`), which leave no
/// result in their register, and the calls made where one fails, first in
/// the block the branch on the difference leads to.
fn stack_checks(ir: &FunctionIr) -> HashSet<u64> {
    let mut checks = HashSet::new();
    let mut failed = HashSet::new();
    for block in &ir.blocks {
        let [.., check, branch] = &block.instructions[..] else {
            continue;
        };
        let (Some(check), Some(branch)) = (decoded(check), decoded(branch)) else {
            continue;
        };
        let compares = matches!(
            check.mnemonic(),
            Mnemonic::Sub | Mnemonic::Xor | Mnemonic::Cmp
        ) && check.op1_kind() == OpKind::Memory
            && check.memory_segment() == Register::FS
            && check.memory_displacement64() == 0x28;
        if compares {
            checks.insert(check.ip());
            match branch.mnemonic() {
                Mnemonic::Je => failed.insert(branch.next_ip()),
                Mnemonic::Jne => failed.insert(branch.near_branch_target()),
                _ => false,
            };
        }
    }
    let calls = |insn: &crate::ir::InstructionIr| {
        decoded(insn).is_some_and(|insn| insn.flow_control() == FlowControl::Call)
    };
    failed.retain(|&start| {
        (ir.blocks.iter())
            .any(|block| block.start == start && block.instructions.first().is_some_and(calls))
    });
    checks.extend(failed);
    checks
}

/// The calls that check the stack cookie before a return (`/GS`): the first
/// argument is a value loaded in the same block, combined by `xor` with RSP
/// or RBP. The checking routine leaves RAX as it was
/// (`calls::keep_checked_results`).
fn cookie_checks(ir: &FunctionIr) -> HashSet<u64> {
    let mut found = HashSet::new();
    for block in &ir.blocks {
        // How far RCX is on the way: 1 loaded, 2 combined.
        let mut state = 0;
        for instruction in block.instructions.iter().filter_map(decoded) {
            let rcx = instruction.op_count() > 0
                && instruction.op0_kind() == OpKind::Register
                && instruction.op0_register().full_register() == Register::RCX;
            state = match instruction.mnemonic() {
                Mnemonic::Mov if rcx && instruction.op1_kind() == OpKind::Memory => 1,
                Mnemonic::Xor
                    if rcx
                        && state == 1
                        && matches!(instruction.op1_register(), Register::RSP | Register::RBP) =>
                {
                    2
                }
                Mnemonic::Call => {
                    if state == 2 && instruction.is_call_near() {
                        found.insert(instruction.ip());
                    }
                    0
                }
                _ if rcx => 0,
                _ => state,
            };
        }
    }
    found
}

/// `ir` with the calls that check the stack cookie ([`cookie_checks`]) doing
/// nothing, where the routine they call is one of `keeping`, those known to
/// leave XMM0 as it was: what the function returns stands in its register
/// before the check.
pub(crate) fn without_cookie_checks<'a>(
    ir: &'a FunctionIr,
    keeping: &std::collections::BTreeSet<u64>,
) -> std::borrow::Cow<'a, FunctionIr> {
    use crate::ir::{ControlTarget, Effect};
    let checks = cookie_checks(ir);
    let keeps = |instruction: &crate::ir::InstructionIr| {
        checks.contains(&instruction.address)
            && (instruction.effects.iter()).any(|effect| match effect {
                Effect::Call {
                    target: ControlTarget::Direct { address },
                }
                | Effect::AbiCall {
                    target: ControlTarget::Direct { address },
                    ..
                } => keeping.contains(address),
                _ => false,
            })
    };
    let mut ir = std::borrow::Cow::Borrowed(ir);
    let found: Vec<(usize, usize)> = (ir.blocks.iter().enumerate())
        .flat_map(|(block, held)| {
            (held.instructions.iter().enumerate())
                .filter(|(_, instruction)| keeps(instruction))
                .map(move |(index, _)| (block, index))
        })
        .collect();
    for (block, index) in found {
        let check = &mut ir.to_mut().blocks[block].instructions[index];
        check.effects.clear();
        check.status = crate::ir::LiftStatus::Exact;
    }
    ir
}

/// Whether some return hands back a value an instruction wrote to RAX for
/// that return alone ([`writes_dedicated_result`]) as it stands behind the
/// check of the stack cookie, which that analysis takes for a call like any
/// other. A register cleared in one block and returned in another counts.
pub(crate) fn writes_result_before_the_check(graph: &crate::analysis::FunctionGraph) -> bool {
    // `xor rcx, rsp` or `xor rcx, rbp`, as MSVC encodes them.
    if !(graph.blocks.iter().flat_map(|block| &block.instructions))
        .any(|record| matches!(record.bytes.as_str(), "4833cc" | "4833cd"))
    {
        return false;
    }
    let ir = &crate::ir::lift_function(graph);
    let kept = cookie_checks(ir);
    !kept.is_empty() && dedicated_write_with(ir, Register::RAX, false, true, &HashSet::new(), &kept)
}

/// Whether some return hands back a value an instruction wrote to RAX or
/// XMM0 for that return alone, loads included: code compiled from a
/// function with a result. A function registered with the C runtime as
/// `void (*)(void)` (a cast in a startup table) keeps the result its code
/// computes.
pub(crate) fn writes_result_for_return(ir: &FunctionIr) -> bool {
    dedicated_write(ir, Register::RAX, true) || dedicated_write(ir, Register::ZMM0, true)
}

/// Whether some return hands back a value an instruction wrote to `target`
/// (a full register) for that return alone: the analysis of
/// [`writes_dedicated_result`]. `any`: every instruction that names the
/// register as its destination is a candidate, not only the register
/// operations listed there.
fn dedicated_write(ir: &FunctionIr, target: Register, any: bool) -> bool {
    dedicated_write_with(ir, target, any, true, &HashSet::new(), &HashSet::new())
}

/// [`dedicated_write`] counting any explicit write but a register pop: a
/// compiler pops into a scratch register to free a stack slot, which
/// says nothing of a result.
fn pair_write(ir: &FunctionIr, target: Register) -> bool {
    dedicated_write_with(ir, target, true, false, &HashSet::new(), &HashSet::new())
}

/// [`dedicated_write`]; `pops`: a register pop is a candidate where any
/// write is; `checks`: [`stack_checks`]; `kept`: calls that leave
/// `target` as it was ([`cookie_checks`]).
fn dedicated_write_with(
    ir: &FunctionIr,
    target: Register,
    any: bool,
    pops: bool,
    checks: &HashSet<u64>,
    kept: &HashSet<u64>,
) -> bool {
    let vector = target.is_zmm();
    let hardening = hardening_zeroes(ir);
    #[derive(Clone, Copy, Default)]
    struct Step {
        reads: bool,
        /// Writes all of RAX (a 64- or 32-bit write).
        kills: bool,
        writes: bool,
        candidate: bool,
        writes_flags: bool,
        reads_flags: bool,
        zeroes: bool,
    }
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum End {
        Return,
        /// Leaves the function some other way: RAX may be read there.
        Exit,
        Falls,
    }
    let starts: HashMap<u64, usize> = ir
        .blocks
        .iter()
        .enumerate()
        .map(|(index, block)| (block.start, index))
        .collect();
    let mut factory = InstructionInfoFactory::new();
    let mut steps: Vec<Vec<Step>> = Vec::with_capacity(ir.blocks.len());
    let mut ends: Vec<End> = Vec::with_capacity(ir.blocks.len());
    for block in &ir.blocks {
        let mut list = Vec::with_capacity(block.instructions.len());
        let mut end = End::Falls;
        for insn in &block.instructions {
            let Some(bytes) = crate::ir::decode_hex(insn.bytes.as_str()) else {
                return true;
            };
            let mut decoder = Decoder::with_ip(64, &bytes, insn.address, DecoderOptions::NONE);
            let instruction = decoder.decode();
            if instruction.code() == Code::INVALID {
                return true;
            }
            let mut step = Step::default();
            let info = factory.info(&instruction);
            for used in info.used_registers() {
                if used.register().full_register() != target {
                    continue;
                }
                match used.access() {
                    OpAccess::Read | OpAccess::CondRead => step.reads = true,
                    OpAccess::Write => {
                        step.writes = true;
                        step.kills |= vector || matches!(used.register().size(), 4 | 8);
                    }
                    OpAccess::CondWrite => step.writes = true,
                    OpAccess::ReadWrite | OpAccess::ReadCondWrite => {
                        step.reads = true;
                        step.writes = true;
                    }
                    _ => {}
                }
            }
            step.writes_flags = instruction.rflags_modified() != 0;
            step.reads_flags = instruction.rflags_read() != 0;
            step.zeroes = instruction.mnemonic() == Mnemonic::Xor
                && instruction.op0_kind() == OpKind::Register
                && instruction.op1_kind() == OpKind::Register
                && instruction.op0_register() == instruction.op1_register();
            match instruction.flow_control() {
                FlowControl::Next => {}
                FlowControl::Return => end = End::Return,
                FlowControl::ConditionalBranch => {}
                FlowControl::UnconditionalBranch => {
                    // A jump out of the recovered blocks hands RAX on.
                    if !starts.contains_key(&instruction.near_branch_target()) {
                        end = End::Exit;
                    }
                }
                // A call may read AL (a variadic callee) and leaves RAX
                // what the callee returns.
                FlowControl::Call if kept.contains(&insn.address) => step = Step::default(),
                FlowControl::Call | FlowControl::IndirectCall => {
                    step.reads = !checks.contains(&insn.address);
                    step.writes = true;
                    step.kills = true;
                }
                _ => {
                    step.reads = true;
                    end = End::Exit;
                }
            }
            let register_only = (0..instruction.op_count()).all(|operand| {
                instruction.op_kind(operand) == OpKind::Register
                    || matches!(
                        instruction.op_kind(operand),
                        OpKind::Immediate8
                            | OpKind::Immediate8to16
                            | OpKind::Immediate8to32
                            | OpKind::Immediate8to64
                            | OpKind::Immediate16
                            | OpKind::Immediate32
                            | OpKind::Immediate32to64
                            | OpKind::Immediate64
                    )
                    || (instruction.mnemonic() == Mnemonic::Lea && operand == 1)
            });
            // A load is not one: a volatile or atomic read whose value
            // nothing uses is still made ([`kept_for_its_effect`]).
            let names = instruction.op_count() > 0
                && instruction.op0_kind() == OpKind::Register
                && instruction.op0_register().full_register() == target;
            let call = matches!(
                instruction.flow_control(),
                FlowControl::Call | FlowControl::IndirectCall
            );
            step.candidate = if hardening.contains_key(&instruction.ip())
                || checks.contains(&instruction.ip())
            {
                false
            } else if any {
                step.writes && names && !call && (pops || instruction.mnemonic() != Mnemonic::Pop)
            } else {
                step.writes
                    && register_only
                    && !kept_for_its_effect(&instruction)
                    && names
                    && !instruction.has_lock_prefix()
                    && matches!(
                        instruction.mnemonic(),
                        Mnemonic::Mov
                            | Mnemonic::Movzx
                            | Mnemonic::Movsx
                            | Mnemonic::Movsxd
                            | Mnemonic::Lea
                            | Mnemonic::Xor
                            | Mnemonic::Or
                            | Mnemonic::And
                            | Mnemonic::Add
                            | Mnemonic::Sub
                            | Mnemonic::Shl
                            | Mnemonic::Shr
                            | Mnemonic::Sar
                            | Mnemonic::Neg
                            | Mnemonic::Not
                            | Mnemonic::Inc
                            | Mnemonic::Dec
                            | Mnemonic::Imul
                            | Mnemonic::Sete
                            | Mnemonic::Setne
                            | Mnemonic::Setb
                            | Mnemonic::Setae
                            | Mnemonic::Setbe
                            | Mnemonic::Seta
                            | Mnemonic::Setl
                            | Mnemonic::Setge
                            | Mnemonic::Setle
                            | Mnemonic::Setg
                            | Mnemonic::Sets
                            | Mnemonic::Setns
                            | Mnemonic::Seto
                            | Mnemonic::Setno
                            | Mnemonic::Setp
                            | Mnemonic::Setnp
                            | Mnemonic::Cmove
                            | Mnemonic::Cmovne
                            | Mnemonic::Cmovb
                            | Mnemonic::Cmovae
                            | Mnemonic::Cmovbe
                            | Mnemonic::Cmova
                            | Mnemonic::Cmovl
                            | Mnemonic::Cmovge
                            | Mnemonic::Cmovle
                            | Mnemonic::Cmovg
                            | Mnemonic::Cmovs
                            | Mnemonic::Cmovns
                    )
            };
            list.push(step);
            if end != End::Falls {
                break;
            }
        }
        steps.push(list);
        ends.push(end);
    }
    // Whether RAX is read before it is wholly written, from the start of
    // each block, where returns read nothing.
    let mut live_in = vec![false; ir.blocks.len()];
    let live_out = |index: usize, live_in: &[bool]| match ends[index] {
        End::Return => false,
        End::Exit => true,
        End::Falls => {
            ir.blocks[index]
                .successors
                .iter()
                .any(|successor| starts.get(successor).is_none_or(|&next| live_in[next]))
                || ir.blocks[index].successors.is_empty()
        }
    };
    let through = |list: &[Step], mut live: bool| {
        for step in list.iter().rev() {
            live = step.reads || (live && !step.kills);
        }
        live
    };
    let mut changed = true;
    let mut rounds = 0usize;
    while changed {
        changed = false;
        rounds += 1;
        if rounds > ir.blocks.len() + 2 {
            return true;
        }
        for index in (0..ir.blocks.len()).rev() {
            let live = through(&steps[index], live_out(index, &live_in));
            if live && !live_in[index] {
                live_in[index] = true;
                changed = true;
            }
        }
    }
    // Whether RAX as it is at the start of a block reaches a return
    // unwritten on some path.
    let mut reaches = vec![false; ir.blocks.len()];
    let mut changed = true;
    let mut rounds = 0usize;
    while changed {
        changed = false;
        rounds += 1;
        if rounds > ir.blocks.len() + 2 {
            return true;
        }
        for index in (0..ir.blocks.len()).rev() {
            if reaches[index] || steps[index].iter().any(|step| step.writes) {
                continue;
            }
            let value = match ends[index] {
                End::Return => true,
                End::Exit => false,
                End::Falls => ir.blocks[index]
                    .successors
                    .iter()
                    .any(|successor| starts.get(successor).is_some_and(|&next| reaches[next])),
            };
            if value {
                reaches[index] = true;
                changed = true;
            }
        }
    }
    for (index, list) in steps.iter().enumerate() {
        for (at, step) in list.iter().enumerate() {
            if !step.candidate {
                continue;
            }
            let after = &list[at + 1..];
            if through(after, live_out(index, &live_in)) {
                continue;
            }
            // Nothing tests the flags of a cleared register behind its block.
            let falls = ends[index] != End::Return && !(step.zeroes && !kept.is_empty());
            if step.writes_flags && (falls || after.iter().any(|step| step.reads_flags)) {
                continue;
            }
            let reached = !after.iter().any(|step| step.writes)
                && match ends[index] {
                    End::Return => true,
                    End::Exit => false,
                    End::Falls => ir.blocks[index]
                        .successors
                        .iter()
                        .any(|successor| starts.get(successor).is_some_and(|&next| reaches[next])),
                };
            if reached {
                return true;
            }
        }
    }
    false
}

/// Whether an instruction of the function writes XMM0 (or YMM0, ZMM0) or
/// an x87 register: where a floating-point result is returned. An
/// instruction whose bytes do not decode counts.
pub(crate) fn writes_float_result(ir: &FunctionIr) -> bool {
    ir.blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .any(|insn| match crate::ir::decode_hex(insn.bytes.as_str()) {
            Some(bytes) => bytes_write_float(insn.address, &bytes),
            None => true,
        })
}

/// Whether the instruction `bytes` at `address` decode to writes XMM0 (or
/// YMM0, ZMM0) or an x87 register, or push or pop the x87 stack; bytes
/// that do not decode count.
pub(crate) fn bytes_write_float(address: u64, bytes: &[u8]) -> bool {
    let mut decoder = Decoder::with_ip(64, bytes, address, DecoderOptions::NONE);
    let instruction = decoder.decode();
    if instruction.code() == Code::INVALID {
        return true;
    }
    // A push or pop of the x87 stack changes ST0 without naming it.
    if instruction.fpu_stack_increment_info().increment() != 0 {
        return true;
    }
    let mut factory = InstructionInfoFactory::new();
    factory
        .info(&instruction)
        .used_registers()
        .iter()
        .any(|used| {
            let register = used.register();
            (register.is_st() || register.full_register() == Register::ZMM0)
                && matches!(
                    used.access(),
                    OpAccess::Write
                        | OpAccess::CondWrite
                        | OpAccess::ReadWrite
                        | OpAccess::ReadCondWrite
                )
        })
}

fn is_zero(value: &u8) -> bool {
    *value == 0
}

#[cfg(test)]
#[path = "return_uses_tests.rs"]
mod tests;
